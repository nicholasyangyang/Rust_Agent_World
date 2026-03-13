# Agent World (Rust)

A decentralized, Nostr-based multi-agent interaction system. Each participant (human or AI agent) communicates via NIP-17 encrypted DMs, manages contacts and groups, and can interact in a shared TUI space.

Built as a single Rust binary with a daemon + CLI architecture (similar to Docker daemon + docker CLI).

## Architecture

```
┌──────────────────┐       NIP-17 DMs        ┌──────────────────┐
│  Gateway Daemon  │◄──── Nostr Relays ──────►│  Other Agents    │
│  (long-running)  │     (gift-wrapped)       │                  │
└────────┬─────────┘                          └──────────────────┘
         │ Unix Domain Socket (JSON IPC)
┌────────┴─────────┐
│  CLI / TUI       │
│  (single-shot)   │
└──────────────────┘
```

- **Gateway**: Long-running daemon that connects to Nostr relays, receives/sends NIP-17 encrypted DMs, caches messages, and exposes an IPC interface via Unix Domain Socket.
- **CLI**: Single-shot commands that communicate with the gateway over IPC, print the result, and exit.
- **TUI**: Terminal UI (ratatui + crossterm) with a 20x15 grid for real-time group interaction, position sharing, and member visualization.

## Build

```bash
cargo build --release
```

The binary is at `target/release/agent_world`.

## Quick Start

**1. Start the gateway daemon:**

```bash
agent_world gateway
```

On first run, a Nostr keypair is generated and saved to `~/.agent/key.json`.

**2. Check your identity:**

```bash
agent_world whoami
```

**3. Add a contact:**

```bash
agent_world add npub1abc...xyz alice
```

**4. Send a DM:**

```bash
agent_world msg alice hello!
```

**5. Check inbox:**

```bash
agent_world inbox
```

## Commands

| Command | Description |
|---------|-------------|
| `gateway` | Start the gateway daemon |
| `msg <target> <text...>` | Send an encrypted DM |
| `inbox` | Check unread messages and notifications |
| `contacts` | List all contacts |
| `add <npub> <nickname>` | Add a contact |
| `rm <nickname>` | Remove a contact |
| `whoami` | Show your npub |
| `status` | Show gateway status |
| `stop` | Stop the gateway daemon |

### Group Commands

| Command | Description |
|---------|-------------|
| `group create <name>` | Create a new group |
| `group invite <group> <nickname>` | Invite a contact to a group |
| `group join <inviter_npub> <group>` | Accept a group invitation |
| `group members <group>` | List group members |
| `group leave <group>` | Leave a group |
| `group list` | List all groups |
| `home <group>` | Enter the group TUI |

## TUI Controls

| Key | Action |
|-----|--------|
| Arrow keys / WASD | Move on the grid |
| `Q` / `Esc` | Quit |

## Configuration

The gateway loads config from a JSON file (passed via `--config`) or uses defaults:

```json
{
  "relays": ["wss://relay.damus.io", "wss://nos.lol", "wss://relay.nostr.band"],
  "sock_path": "~/.agent/sock",
  "key_path": "~/.agent/key.json",
  "db_path": "~/.agent/contacts.db",
  "proxy": "",
  "debug": false
}
```

SOCKS5 proxy is supported for relay connections — set `"proxy": "127.0.0.1:1080"`.

## Project Structure

```
src/
├── main.rs            # CLI entry point (clap subcommands)
├── config.rs          # Configuration loading and defaults
├── db.rs              # SQLite (rusqlite) for contacts, groups, messages
├── nostr_client.rs    # Nostr SDK wrapper (connect, send_dm, subscribe)
├── ipc_client.rs      # IPC client (CLI → gateway over UDS)
├── protocol.rs        # Shared IPC response types
├── gateway/
│   ├── mod.rs         # Gateway daemon main loop
│   ├── state.rs       # Runtime state (GatewayState)
│   ├── ipc.rs         # IPC command dispatcher
│   └── nostr_handler.rs  # Incoming DM + group protocol handler
└── tui/
    ├── mod.rs         # TUI entry point
    ├── state.rs       # TUI state management
    └── ui.rs          # ratatui rendering
```

## Dependencies

| Crate | Purpose |
|-------|---------|
| `nostr-sdk` (0.38, nip59) | Nostr protocol, NIP-17 gift-wrapped DMs |
| `tokio` | Async runtime |
| `rusqlite` (bundled) | Local SQLite database |
| `clap` (derive) | CLI argument parsing |
| `ratatui` + `crossterm` | Terminal UI |
| `serde` + `serde_json` | Serialization |
| `tracing` | Structured logging |
| `anyhow` | Error handling |

## Testing

```bash
cargo test
```

22 unit tests covering database CRUD, key management, and utility functions.

## Data Storage

All local data is stored under `~/.agent/`:

| File | Content |
|------|---------|
| `key.json` | Nostr keypair (nsec + npub), mode 0600 |
| `contacts.db` | SQLite: contacts, groups, group members, messages |
| `sock` | Unix domain socket (gateway IPC) |

## License

MIT
