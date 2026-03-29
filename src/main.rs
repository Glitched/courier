mod auth;
mod config;
mod email;
mod filter;
mod imap;
mod mcp;

use std::sync::Arc;

use clap::{Parser, Subcommand};
use rmcp::ServiceExt;

#[derive(Parser)]
#[command(name = "courier", about = "IMAP IDLE email channel for Claude Code")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the interactive OAuth2 setup flow
    Setup,
    /// Test IMAP connection and report mailbox status
    Check,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let file_appender = tracing_appender::rolling::never("/tmp", "courier.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::DEBUG.into()),
        )
        .with_writer(non_blocking)
        .with_ansi(false)
        .init();

    let config = Arc::new(config::Config::load()?);
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Setup) => {
            auth::setup(&config).await?;
        }
        Some(Commands::Check) => {
            imap::check(&config).await?;
        }
        None => {
            // Default: run as MCP server (spawned by Claude Code)
            let server = mcp::CourierServer::new(config);
            let service = server
                .serve(rmcp::transport::io::stdio())
                .await
                .map_err(|e| anyhow::anyhow!("MCP serve failed: {e}"))?;

            tracing::info!("Courier MCP server running");
            let _ = service.waiting().await?;
        }
    }

    Ok(())
}
