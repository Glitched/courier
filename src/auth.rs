use anyhow::{Context, Result};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, PkceCodeChallenge,
    RedirectUrl, RefreshToken, Scope, TokenResponse, TokenUrl,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

use crate::config::Config;

const KEYRING_SERVICE: &str = "courier";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REDIRECT_PORT: u16 = 8354;
const GMAIL_SCOPE: &str = "https://mail.google.com/";

fn keyring_entry(user: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, user).map_err(|e| anyhow::anyhow!("keyring error: {e}"))
}

macro_rules! make_client {
    ($config:expr) => {
        oauth2::basic::BasicClient::new(ClientId::new($config.google_client_id.clone()))
            .set_client_secret(ClientSecret::new($config.google_client_secret.clone()))
            .set_auth_uri(AuthUrl::new(AUTH_URL.into())?)
            .set_token_uri(TokenUrl::new(TOKEN_URL.into())?)
            .set_redirect_uri(RedirectUrl::new(format!(
                "http://127.0.0.1:{REDIRECT_PORT}/callback"
            ))?)
    };
}

/// Run the interactive OAuth2 setup flow. Opens a browser and stores the
/// refresh token in the system keychain.
pub async fn setup(config: &Config) -> Result<()> {
    let client = make_client!(config);
    let http_client = reqwest::Client::new();

    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();

    let (auth_url, _csrf_token) = client
        .authorize_url(CsrfToken::new_random)
        .add_scope(Scope::new(GMAIL_SCOPE.into()))
        .add_extra_param("access_type", "offline")
        .add_extra_param("prompt", "consent")
        .set_pkce_challenge(pkce_challenge)
        .url();

    eprintln!("Opening browser for Google authorization...");
    open::that(auth_url.as_str()).context("failed to open browser")?;

    // Listen for the OAuth callback
    let listener = TcpListener::bind(format!("127.0.0.1:{REDIRECT_PORT}")).await?;
    eprintln!("Waiting for authorization on port {REDIRECT_PORT}...");

    let (mut stream, _) = listener.accept().await?;

    // Read the HTTP request
    let mut buf = vec![0u8; 4096];
    let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await?;
    let request = String::from_utf8_lossy(&buf[..n]);

    // Extract the authorization code from the query string
    let code = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|path| {
            url::Url::parse(&format!("http://localhost{path}"))
                .ok()?
                .query_pairs()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| v.into_owned())
        })
        .context("no authorization code in callback")?;

    // Send a response to the browser
    let response = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
        <html><body><h2>Courier authorized!</h2><p>You can close this tab.</p></body></html>";
    stream.write_all(response.as_bytes()).await?;
    drop(stream);

    // Exchange the code for tokens
    let token_result = client
        .exchange_code(AuthorizationCode::new(code))
        .set_pkce_verifier(pkce_verifier)
        .request_async(&http_client)
        .await
        .map_err(|e| anyhow::anyhow!("token exchange failed: {e}"))?;

    let refresh_token = token_result
        .refresh_token()
        .context("no refresh token returned — make sure prompt=consent is set")?;

    // Store refresh token in keychain
    let entry = keyring_entry(&config.imap_user)?;
    entry
        .set_password(refresh_token.secret())
        .map_err(|e| anyhow::anyhow!("failed to store in keychain: {e}"))?;

    eprintln!(
        "Setup complete! Refresh token stored in keychain for {}",
        config.imap_user
    );
    Ok(())
}

/// Load the refresh token from keychain and exchange it for a fresh access token.
pub async fn get_access_token(config: &Config) -> Result<String> {
    tracing::info!("Loading refresh token from keychain for {}", config.imap_user);
    let entry = keyring_entry(&config.imap_user)?;
    let refresh_token_str = entry
        .get_password()
        .map_err(|e| anyhow::anyhow!("no refresh token in keychain for {}: {e} — run `courier setup` first", config.imap_user))?;
    tracing::info!("Refresh token loaded ({} bytes)", refresh_token_str.len());

    let client = make_client!(config);
    let http_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    tracing::info!("Exchanging refresh token at {}", TOKEN_URL);
    let token_result = client
        .exchange_refresh_token(&RefreshToken::new(refresh_token_str))
        .request_async(&http_client)
        .await
        .map_err(|e| anyhow::anyhow!("failed to refresh access token: {e} — you may need to re-run `courier setup`"))?;

    tracing::info!("Access token obtained successfully");
    Ok(token_result.access_token().secret().clone())
}

/// Build the XOAUTH2 SASL string for IMAP authentication.
pub fn xoauth2_string(user: &str, access_token: &str) -> String {
    format!("user={user}\x01auth=Bearer {access_token}\x01\x01")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xoauth2_format() {
        let result = xoauth2_string("user@gmail.com", "ya29.token123");
        assert_eq!(
            result,
            "user=user@gmail.com\x01auth=Bearer ya29.token123\x01\x01"
        );
    }

    #[test]
    fn xoauth2_has_correct_separators() {
        let result = xoauth2_string("a", "b");
        let bytes = result.as_bytes();
        // Should have exactly two \x01 separators plus a trailing \x01
        assert_eq!(bytes.iter().filter(|&&b| b == 0x01).count(), 3);
        assert_eq!(*bytes.last().unwrap(), 0x01);
    }
}
