use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use async_imap::extensions::idle::IdleResponse;
use futures::TryStreamExt;
use rmcp::service::{Peer, RoleServer};
use tokio::net::TcpStream;

use crate::auth;
use crate::config::Config;
use crate::email::ParsedEmail;

type TlsStream = tokio_native_tls::TlsStream<TcpStream>;
type ImapSession = async_imap::Session<TlsStream>;

struct XOAuth2 {
    response: String,
}

impl XOAuth2 {
    fn new(user: &str, access_token: &str) -> Self {
        Self {
            response: auth::xoauth2_string(user, access_token),
        }
    }
}

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;

    fn process(&mut self, challenge: &[u8]) -> Self::Response {
        if !challenge.is_empty() {
            tracing::warn!(
                "XOAUTH2 challenge received: {}",
                String::from_utf8_lossy(challenge)
            );
        }
        std::mem::take(&mut self.response)
    }
}

async fn connect(config: &Config) -> Result<ImapSession> {
    let access_token = auth::get_access_token(config).await?;

    tracing::info!("Connecting TCP to {}:{}", config.imap_host, config.imap_port);
    let tcp = TcpStream::connect((config.imap_host.as_str(), config.imap_port)).await?;
    tracing::info!("TCP connected, starting TLS handshake");
    let tls_connector = native_tls::TlsConnector::new()?;
    let tls_connector = tokio_native_tls::TlsConnector::from(tls_connector);
    let tls_stream = tls_connector
        .connect(&config.imap_host, tcp)
        .await
        .context("TLS handshake failed")?;
    tracing::info!("TLS connected, reading server greeting");

    let mut client = async_imap::Client::new(tls_stream);
    let _greeting = client
        .read_response()
        .await?
        .context("no server greeting")?;
    tracing::info!("Server greeting received, authenticating XOAUTH2");

    let authenticator = XOAuth2::new(&config.imap_user, &access_token);

    let session = client
        .authenticate("XOAUTH2", authenticator)
        .await
        .map_err(|(err, _client)| err)
        .context("IMAP XOAUTH2 authentication failed — try running `courier setup`")?;

    tracing::info!("IMAP authenticated as {}", config.imap_user);
    Ok(session)
}

async fn get_initial_uid(session: &mut ImapSession) -> Result<Option<u32>> {
    let uids = session.uid_search("ALL").await.context("UID SEARCH failed")?;
    Ok(uids.into_iter().max())
}

async fn fetch_and_notify_new(
    session: &mut ImapSession,
    peer: &Peer<RoleServer>,
    last_uid: &mut Option<u32>,
    config: &Config,
) -> Result<()> {
    let search_query = match *last_uid {
        Some(uid) => format!("UID {}:*", uid + 1),
        None => "UID 1:*".to_string(),
    };

    let uids = session
        .uid_search(&search_query)
        .await
        .context("UID SEARCH failed")?;

    for uid in uids {
        if last_uid.is_some_and(|lu| uid <= lu) {
            continue;
        }

        let fetch_query = format!("{uid}");
        let messages = session
            .uid_fetch(&fetch_query, "(UID RFC822)")
            .await
            .context("UID FETCH failed")?;

        let messages: Vec<_> = messages.try_collect().await?;

        for msg in &messages {
            if let Some(body) = msg.body() {
                match ParsedEmail::parse(body, uid) {
                    Ok(parsed) => {
                        if !config.sender_allowlist.is_empty()
                            && !config.sender_allowlist.is_allowed(&parsed.from)
                        {
                            tracing::debug!(
                                uid,
                                from = %parsed.from,
                                "Sender not in allowlist, dropping"
                            );
                            continue;
                        }
                        tracing::info!(
                            uid,
                            from = %parsed.from,
                            subject = %parsed.subject,
                            "New email, emitting channel notification"
                        );
                        if let Err(e) = crate::mcp::emit_email_notification(peer, &parsed).await {
                            tracing::error!("Failed to emit notification: {e}");
                        }
                    }
                    Err(e) => {
                        tracing::warn!(uid, "Failed to parse email: {e}");
                    }
                }
            }
        }

        *last_uid = Some(uid.max(last_uid.unwrap_or(0)));
    }

    Ok(())
}

async fn run_idle_loop(
    config: &Config,
    peer: &Peer<RoleServer>,
    last_uid: &mut Option<u32>,
) -> Result<()> {
    let mut session = connect(config).await?;
    tracing::info!("Selecting mailbox {}", config.imap_mailbox);
    session
        .select(&config.imap_mailbox)
        .await
        .context("SELECT mailbox failed")?;
    tracing::info!("Mailbox selected");

    if last_uid.is_none() {
        *last_uid = get_initial_uid(&mut session).await?;
        tracing::info!(last_uid = ?last_uid, "Initial UID checkpoint set");
    }

    let idle_timeout = Duration::from_secs(config.imap_idle_timeout_secs);

    loop {
        tracing::info!("Entering IDLE (timeout {}s)", config.imap_idle_timeout_secs);
        let mut idle_handle = session.idle();
        idle_handle.init().await.context("IDLE init failed")?;

        let (idle_future, _stop) = idle_handle.wait_with_timeout(idle_timeout);
        let idle_result = idle_future.await?;

        session = idle_handle.done().await?;

        match idle_result {
            IdleResponse::NewData(data) => {
                let text = format!("{:?}", data);
                tracing::info!("IDLE woke: {}", text);
                // Check for new messages on any IDLE wake, not just EXISTS
                fetch_and_notify_new(&mut session, peer, last_uid, config).await?;
            }
            IdleResponse::Timeout => {
                tracing::info!("IDLE timeout, re-entering");
            }
            IdleResponse::ManualInterrupt => {
                tracing::info!("IDLE manually interrupted, exiting");
                break;
            }
        }
    }

    session.logout().await?;
    Ok(())
}

/// Test the IMAP connection and print mailbox status.
pub async fn check(config: &Config) -> Result<()> {
    eprintln!("Connecting to {}:{}...", config.imap_host, config.imap_port);

    eprintln!("Refreshing OAuth access token...");
    let mut session = connect(config).await?;
    eprintln!("Authenticated as {}", config.imap_user);

    let mailbox = session.select(&config.imap_mailbox).await?;
    eprintln!(
        "Mailbox {}: {} messages, {} recent",
        config.imap_mailbox,
        mailbox.exists,
        mailbox.recent
    );

    let uids = session.uid_search("ALL").await?;
    let max_uid = uids.iter().max();
    eprintln!("Highest UID: {:?}", max_uid);

    if !config.sender_allowlist.is_empty() {
        eprintln!("Sender allowlist is configured");
    } else {
        eprintln!("WARNING: No sender allowlist configured — all emails will be forwarded");
    }

    session.logout().await?;
    eprintln!("Connection OK!");
    Ok(())
}

pub async fn run_with_reconnect(config: Arc<Config>, peer: Peer<RoleServer>) {
    let mut backoff = Duration::from_secs(1);
    let max_backoff = Duration::from_secs(60);
    let mut last_uid: Option<u32> = None;

    loop {
        match run_idle_loop(&config, &peer, &mut last_uid).await {
            Ok(()) => {
                tracing::info!("IMAP IDLE loop exited cleanly");
                break;
            }
            Err(e) => {
                tracing::warn!("IMAP error: {e:#}. Reconnecting in {backoff:?}");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(max_backoff);
            }
        }
    }
}
