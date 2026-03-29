use std::env;
use std::path::PathBuf;

use serde::Deserialize;

use crate::filter::SenderAllowlist;

/// On-disk TOML representation.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ConfigFile {
    imap_host: Option<String>,
    imap_port: Option<u16>,
    imap_user: Option<String>,
    imap_mailbox: Option<String>,
    imap_idle_timeout_secs: Option<u64>,
    google_client_id: Option<String>,
    google_client_secret: Option<String>,
    sender_allowlist: Vec<String>,
}

/// Runtime configuration for courier.
///
/// Loaded from `~/.config/courier/config.toml` with env var overrides.
/// Credentials (refresh tokens) are stored separately in the system keychain.
#[derive(Debug)]
pub struct Config {
    /// IMAP server hostname (default: `imap.gmail.com`).
    pub imap_host: String,
    /// IMAP server port (default: `993`).
    pub imap_port: u16,
    /// Email address to monitor.
    pub imap_user: String,
    /// Mailbox to watch (default: `INBOX`).
    pub imap_mailbox: String,
    /// Seconds before re-issuing IDLE (default: `300`).
    pub imap_idle_timeout_secs: u64,
    /// Google OAuth2 client ID (from Google Cloud Console).
    pub google_client_id: String,
    /// Google OAuth2 client secret.
    pub google_client_secret: String,
    /// Only forward emails from these senders. Must be non-empty.
    pub sender_allowlist: SenderAllowlist,
}

/// Returns the path to the config file.
pub fn config_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("courier")
        .join("config.toml")
}

impl Config {
    /// Load configuration from TOML file and environment variables.
    ///
    /// Environment variables take precedence over the config file.
    /// Returns an error if required fields are missing or invalid.
    pub fn load() -> anyhow::Result<Self> {
        let file = Self::load_file()?;
        let path = config_path();

        let imap_user = env::var("IMAP_USER")
            .ok()
            .or(file.imap_user)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "imap_user is required — set it in {} or IMAP_USER env var",
                    path.display()
                )
            })?;

        let google_client_id = env::var("GOOGLE_CLIENT_ID")
            .ok()
            .or(file.google_client_id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "google_client_id is required — set it in {} or GOOGLE_CLIENT_ID env var\n\
                     Create OAuth credentials at https://console.cloud.google.com/apis/credentials",
                    path.display()
                )
            })?;

        let google_client_secret = env::var("GOOGLE_CLIENT_SECRET")
            .ok()
            .or(file.google_client_secret)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "google_client_secret is required — set it in {} or GOOGLE_CLIENT_SECRET env var",
                    path.display()
                )
            })?;

        let sender_allowlist = SenderAllowlist::from_list(&file.sender_allowlist);
        if sender_allowlist.is_empty() {
            anyhow::bail!(
                "sender_allowlist is required in {}\n\
                 Add at least one entry to control which senders can push messages into your session.\n\
                 Examples:\n  \
                   sender_allowlist = [\"alice@example.com\", \"@trusted.org\"]\n  \
                   sender_allowlist = [\"*\"]  # allow all (not recommended)",
                path.display()
            );
        }

        Ok(Self {
            imap_host: env::var("IMAP_HOST")
                .ok()
                .or(file.imap_host)
                .unwrap_or_else(|| "imap.gmail.com".into()),
            imap_port: env::var("IMAP_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .or(file.imap_port)
                .unwrap_or(993),
            imap_user,
            imap_mailbox: env::var("IMAP_MAILBOX")
                .ok()
                .or(file.imap_mailbox)
                .unwrap_or_else(|| "INBOX".into()),
            imap_idle_timeout_secs: env::var("IMAP_IDLE_TIMEOUT")
                .ok()
                .and_then(|t| t.parse().ok())
                .or(file.imap_idle_timeout_secs)
                .unwrap_or(300),
            google_client_id,
            google_client_secret,
            sender_allowlist,
        })
    }

    fn load_file() -> anyhow::Result<ConfigFile> {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(contents) => toml::from_str(&contents)
                .map_err(|e| anyhow::anyhow!("failed to parse {}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ConfigFile::default()),
            Err(e) => Err(anyhow::anyhow!("failed to read {}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_config_file_complete() {
        let toml_str = r#"
            imap_user = "alice@gmail.com"
            imap_host = "imap.custom.com"
            imap_port = 995
            google_client_id = "my-id"
            google_client_secret = "my-secret"
            sender_allowlist = [
                "@company.com",
                "boss@gmail.com",
                "@github.com",
            ]
        "#;
        let file: ConfigFile = toml::from_str(toml_str).unwrap();
        assert_eq!(file.imap_user.unwrap(), "alice@gmail.com");
        assert_eq!(file.imap_host.unwrap(), "imap.custom.com");
        assert_eq!(file.imap_port.unwrap(), 995);
        assert_eq!(file.google_client_id.unwrap(), "my-id");
        assert_eq!(file.google_client_secret.unwrap(), "my-secret");
        assert_eq!(file.sender_allowlist.len(), 3);
    }

    #[test]
    fn parse_config_file_defaults() {
        let file: ConfigFile = toml::from_str("").unwrap();
        assert!(file.imap_user.is_none());
        assert!(file.imap_host.is_none());
        assert!(file.imap_port.is_none());
        assert!(file.sender_allowlist.is_empty());
    }

    #[test]
    fn empty_allowlist_is_rejected() {
        let allowlist = SenderAllowlist::from_list(&[]);
        assert!(allowlist.is_empty());
    }

    #[test]
    fn wildcard_allowlist_is_not_empty() {
        let allowlist = SenderAllowlist::from_list(&["*".into()]);
        assert!(!allowlist.is_empty());
    }

    #[test]
    fn config_path_is_under_dot_config() {
        let path = config_path();
        let path_str = path.to_string_lossy();
        assert!(path_str.contains(".config/courier/config.toml"));
    }
}
