use std::collections::BTreeMap;
use std::sync::Arc;

use rmcp::model::{
    CustomNotification, ServerCapabilities, ServerInfo, ServerNotification, Implementation,
};
use rmcp::service::{Peer, RoleServer, ServiceError};

use crate::config::Config;
use crate::email::ParsedEmail;

/// MCP server that declares the `claude/channel` capability and emits
/// email notifications into the Claude Code session.
#[derive(Clone)]
pub struct CourierServer {
    pub config: Arc<Config>,
    pub peer: Arc<tokio::sync::OnceCell<Peer<RoleServer>>>,
}

impl CourierServer {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            peer: Arc::new(tokio::sync::OnceCell::new()),
        }
    }
}

impl rmcp::handler::server::ServerHandler for CourierServer {
    fn get_info(&self) -> ServerInfo {
        let mut experimental = BTreeMap::new();
        experimental.insert("claude/channel".to_string(), serde_json::Map::new());

        let capabilities = ServerCapabilities::builder()
            .enable_experimental_with(experimental)
            .build();

        ServerInfo::new(capabilities)
            .with_server_info(Implementation::new(
                "courier",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Courier monitors your email inbox via IMAP IDLE. \
                 When new emails arrive, they appear as <channel source=\"courier\"> events \
                 with from, subject, and body text. Events are one-way: read them and act, \
                 no reply tool is available yet."
                    .to_string(),
            )
    }

    fn on_initialized(
        &self,
        context: rmcp::service::NotificationContext<RoleServer>,
    ) -> impl std::future::Future<Output = ()> + Send + '_ {
        let peer = context.peer.clone();
        let config = self.config.clone();
        let peer_cell = self.peer.clone();
        async move {
            let _ = peer_cell.set(peer.clone());
            tracing::info!("MCP initialized, starting IMAP IDLE loop");
            tokio::spawn(async move {
                crate::imap::run_with_reconnect(config, peer).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::handler::server::ServerHandler;

    fn make_server() -> CourierServer {
        CourierServer::new(Arc::new(crate::config::Config {
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            imap_user: "test@gmail.com".into(),
            imap_mailbox: "INBOX".into(),
            imap_idle_timeout_secs: 300,
            google_client_id: "test-id".into(),
            google_client_secret: "test-secret".into(),
            sender_allowlist: crate::filter::SenderAllowlist::from_list(&["*".into()]),
        }))
    }

    #[test]
    fn get_info_has_channel_capability() {
        let server = make_server();
        let info = server.get_info();

        let experimental = info.capabilities.experimental.as_ref().unwrap();
        assert!(
            experimental.contains_key("claude/channel"),
            "expected claude/channel in experimental capabilities"
        );
    }

    #[test]
    fn get_info_server_name() {
        let server = make_server();
        let info = server.get_info();

        assert_eq!(info.server_info.name, "courier");
    }

    #[test]
    fn get_info_has_instructions() {
        let server = make_server();
        let info = server.get_info();

        let instructions = info.instructions.as_ref().unwrap();
        assert!(instructions.contains("IMAP IDLE"));
        assert!(instructions.contains("email"));
    }
}

pub async fn emit_email_notification(
    peer: &Peer<RoleServer>,
    email: &ParsedEmail,
) -> Result<(), ServiceError> {
    let params = serde_json::json!({
        "content": email.formatted_content(),
        "meta": {
            "from": &email.from,
            "subject": &email.subject,
            "message_id": &email.message_id,
            "ts": email.date_iso8601(),
        }
    });

    peer.send_notification(ServerNotification::CustomNotification(
        CustomNotification::new("notifications/claude/channel", Some(params)),
    ))
    .await
}
