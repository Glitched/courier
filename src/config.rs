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

pub struct Config {
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_user: String,
    pub imap_mailbox: String,
    pub imap_idle_timeout_secs: u64,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub sender_allowlist: SenderAllowlist,
}

fn config_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("courier")
        .join("config.toml")
}

impl Config {
    pub fn load() -> anyhow::Result<Self> {
        let file = Self::load_file();

        let imap_user = env::var("IMAP_USER")
            .ok()
            .or(file.imap_user)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "imap_user is required — set it in {} or IMAP_USER env var",
                    config_path().display()
                )
            })?;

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
            google_client_id: env::var("GOOGLE_CLIENT_ID")
                .ok()
                .or(file.google_client_id)
                .unwrap_or_else(|| "YOUR_CLIENT_ID".into()),
            google_client_secret: env::var("GOOGLE_CLIENT_SECRET")
                .ok()
                .or(file.google_client_secret)
                .unwrap_or_else(|| "YOUR_CLIENT_SECRET".into()),
            sender_allowlist: SenderAllowlist::from_list(&file.sender_allowlist),
        })
    }

    fn load_file() -> ConfigFile {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(contents) => toml::from_str(&contents).unwrap_or_else(|e| {
                tracing::warn!("Failed to parse {}: {e}", path.display());
                ConfigFile::default()
            }),
            Err(_) => ConfigFile::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn with_env<F: FnOnce()>(vars: &[(&str, &str)], f: F) {
        let _guard = ENV_LOCK.lock().unwrap();
        let keys: Vec<&str> = vars.iter().map(|(k, _)| *k).collect();
        // SAFETY: we hold ENV_LOCK so no concurrent access to env vars
        unsafe {
            for (k, v) in vars {
                env::set_var(k, v);
            }
        }
        f();
        unsafe {
            for k in &keys {
                env::remove_var(k);
            }
        }
    }

    #[test]
    fn defaults_with_required_user() {
        with_env(&[("IMAP_USER", "test@gmail.com")], || {
            let config = Config::load().unwrap();
            assert_eq!(config.imap_host, "imap.gmail.com");
            assert_eq!(config.imap_port, 993);
            assert_eq!(config.imap_mailbox, "INBOX");
            assert_eq!(config.imap_idle_timeout_secs, 300);
        });
    }

    #[test]
    fn missing_user_is_error() {
        with_env(&[], || {
            assert!(Config::load().is_err());
        });
    }

    #[test]
    fn overrides() {
        with_env(
            &[
                ("IMAP_USER", "test@gmail.com"),
                ("IMAP_HOST", "imap.custom.com"),
                ("IMAP_PORT", "995"),
                ("IMAP_MAILBOX", "SENT"),
                ("IMAP_IDLE_TIMEOUT", "600"),
            ],
            || {
                let config = Config::load().unwrap();
                assert_eq!(config.imap_host, "imap.custom.com");
                assert_eq!(config.imap_port, 995);
                assert_eq!(config.imap_mailbox, "SENT");
                assert_eq!(config.imap_idle_timeout_secs, 600);
            },
        );
    }

    #[test]
    fn invalid_port_uses_default() {
        with_env(
            &[("IMAP_USER", "test@gmail.com"), ("IMAP_PORT", "not_a_number")],
            || {
                let config = Config::load().unwrap();
                assert_eq!(config.imap_port, 993);
            },
        );
    }

    #[test]
    fn parse_config_file() {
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
        assert_eq!(file.sender_allowlist.len(), 3);
        assert_eq!(file.sender_allowlist[0], "@company.com");
        assert_eq!(file.sender_allowlist[1], "boss@gmail.com");
    }
}
