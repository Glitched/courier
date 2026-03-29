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

fn init_logging() {
    use tracing_subscriber::EnvFilter;

    if std::env::var("COURIER_LOG").is_ok() {
        // File logging enabled via COURIER_LOG=<path> or COURIER_LOG=1 (defaults to /tmp/courier.log)
        let log_path = match std::env::var("COURIER_LOG").unwrap().as_str() {
            "1" | "true" => "/tmp/courier.log".to_string(),
            path => path.to_string(),
        };

        let parent = std::path::Path::new(&log_path)
            .parent()
            .unwrap_or(std::path::Path::new("/tmp"));
        let filename = std::path::Path::new(&log_path)
            .file_name()
            .unwrap_or(std::ffi::OsStr::new("courier.log"));

        let file_appender = tracing_appender::rolling::never(parent, filename);
        let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);

        tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::from_default_env().add_directive(tracing::Level::DEBUG.into()),
            )
            .with_writer(non_blocking)
            .with_ansi(false)
            .init();

        // The guard must outlive the program for the background writer thread to
        // flush remaining logs. Since init_logging() returns before main() exits,
        // we intentionally leak it to keep the writer alive.
        std::mem::forget(_guard);
    } else {
        // Default: log to stderr at WARN level (quiet for MCP subprocess use)
        tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::from_default_env().add_directive(tracing::Level::WARN.into()),
            )
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .init();
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_logging();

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
