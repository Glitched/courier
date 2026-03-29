# Courier

A Rust [Claude Code channel](https://docs.anthropic.com/en/docs/claude-code/channels) that monitors your Gmail inbox via IMAP IDLE and pushes new emails into your Claude Code session in real time.

When an email arrives from an allowed sender, it appears in your session as a `<channel source="courier">` event that Claude can read and act on.

## How it works

```
Email arrives → Gmail IMAP IDLE notifies → Courier parses it → Claude Code receives it
```

Courier runs as an MCP server spawned by Claude Code. It authenticates to Gmail via OAuth2 (XOAUTH2), holds an IMAP IDLE connection, and emits channel notifications over the MCP protocol when new messages arrive.

## Setup

### Prerequisites

- Rust toolchain (`cargo`)
- A Gmail account
- A Google Cloud project with the Gmail API enabled

### 1. Create Google OAuth credentials

1. Go to [Google Cloud Console](https://console.cloud.google.com)
2. Create a project (or use an existing one)
3. Enable the **Gmail API** (APIs & Services > Library)
4. Configure the **OAuth consent screen** (External, add `https://mail.google.com/` scope, add your email as a test user)
5. Create **OAuth credentials** (APIs & Services > Credentials > OAuth client ID > Desktop app)
6. Copy the Client ID and Client Secret

### 2. Configure courier

```bash
mkdir -p ~/.config/courier
cp config.example.toml ~/.config/courier/config.toml
# Edit with your Gmail address, OAuth credentials, and sender allowlist
```

### 3. Build and authorize

```bash
cargo build --release
./target/release/courier setup    # Opens browser for Google OAuth
./target/release/courier check    # Verify IMAP connection works
```

### 4. Add to Claude Code

Add courier to your `.mcp.json` (project-level or `~/.claude/.mcp.json`):

```json
{
  "mcpServers": {
    "courier": {
      "command": "/path/to/courier/target/release/courier"
    }
  }
}
```

Then start Claude Code with the channel flag:

```bash
claude --dangerously-load-development-channels server:courier
```

### 5. Test it

Send an email from an allowed sender to your monitored Gmail address. It should appear in your Claude Code session within seconds.

## Configuration

Courier reads from `~/.config/courier/config.toml`. Environment variables override config file values.

| Setting | Env var | Default | Description |
|---|---|---|---|
| `imap_user` | `IMAP_USER` | (required) | Gmail address to monitor |
| `google_client_id` | `GOOGLE_CLIENT_ID` | (required) | OAuth2 client ID |
| `google_client_secret` | `GOOGLE_CLIENT_SECRET` | (required) | OAuth2 client secret |
| `sender_allowlist` | — | (required) | List of allowed senders |
| `imap_host` | `IMAP_HOST` | `imap.gmail.com` | IMAP server |
| `imap_port` | `IMAP_PORT` | `993` | IMAP port |
| `imap_mailbox` | `IMAP_MAILBOX` | `INBOX` | Mailbox to watch |
| `imap_idle_timeout_secs` | `IMAP_IDLE_TIMEOUT` | `300` | IDLE re-issue interval |

See [`config.example.toml`](config.example.toml) for a complete example.

## Sender allowlist

The `sender_allowlist` is required and controls which emails reach Claude. This prevents prompt injection — without it, anyone who emails you could put arbitrary text in front of Claude.

```toml
sender_allowlist = [
    "alice@example.com",    # exact match
    "@trusted-domain.com",  # any sender at this domain
    "*",                    # allow all (not recommended)
]
```

## Debugging

Set `COURIER_LOG` to enable file logging:

```bash
COURIER_LOG=1 claude --dangerously-load-development-channels server:courier
# Logs to /tmp/courier.log

COURIER_LOG=/path/to/file.log claude ...
# Logs to custom path
```

## Commands

| Command | Description |
|---|---|
| `courier` | Run as MCP server (used by Claude Code) |
| `courier setup` | Interactive OAuth2 authorization flow |
| `courier check` | Test IMAP connection and print mailbox status |

## Security

- **OAuth2 with PKCE** — no passwords stored, refresh tokens in system keychain
- **Sender allowlist** — required, prevents prompt injection from unknown senders
- **macOS Keychain** — credentials stored via the `keyring` crate (macOS Keychain, 1Password CLI compatible)
- **Sandbox exclusion** — courier needs network access to Gmail; add it to Claude Code's `sandbox.excludedCommands` in `~/.claude/settings.json`

## Notes

- Refresh tokens for Google apps in "Testing" mode expire after 7 days. Re-run `courier setup` to refresh. Publishing the OAuth app removes this limitation.
- Gmail may drop IDLE connections after ~10 minutes. Courier re-issues IDLE every 5 minutes by default and reconnects automatically on disconnection.
- Currently macOS only (keychain dependency). Linux and Windows support is planned.

## License

MIT
