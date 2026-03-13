//! Agent World — single binary with subcommands.

mod config;
mod db;
mod gateway;
mod ipc_client;
mod nostr_client;
mod protocol;
mod tui;

use clap::{Parser, Subcommand};
use config::expand_tilde;
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "agent_world", about = "Agent World CLI (Nostr)")]
struct Cli {
    /// Path to config JSON
    #[arg(long)]
    config: Option<PathBuf>,

    /// Enable debug output
    #[arg(long)]
    debug: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the gateway daemon
    Gateway,
    /// Send NIP-17 encrypted DM
    Msg {
        target: String,
        text: Vec<String>,
    },
    /// Check unread messages
    Inbox,
    /// List contacts
    Contacts,
    /// Add a contact
    Add {
        npub: String,
        nickname: String,
    },
    /// Remove a contact
    Rm {
        nickname: String,
    },
    /// Show own npub
    Whoami,
    /// Group management
    #[command(subcommand)]
    Group(GroupCommands),
    /// Enter group Home TUI
    Home {
        group_name: String,
    },
    /// Show gateway status
    Status,
    /// Stop gateway
    Stop,
}

#[derive(Subcommand)]
enum GroupCommands {
    /// Create a group
    Create { name: String },
    /// Invite contact to group
    Invite {
        group_name: String,
        nickname: String,
    },
    /// Accept group invite
    Join {
        inviter_npub: String,
        group_name: String,
    },
    /// List group members
    Members { group_name: String },
    /// Leave a group
    Leave { group_name: String },
    /// List all groups
    List,
}

fn get_sock_path(config_path: Option<&Path>) -> PathBuf {
    let cfg = config::load_gateway_config(config_path).unwrap_or_default();
    expand_tilde(&cfg.sock_path)
}

fn send(sock: &Path, cmd: &str, args: serde_json::Value) -> serde_json::Value {
    match ipc_client::send_ipc_sync(sock, cmd, args) {
        Ok(resp) => resp,
        Err(_) => {
            eprintln!("✗ gateway 未运行，请先启动: agent_world gateway");
            std::process::exit(1);
        }
    }
}

fn main() {
    let cli = Cli::parse();

    // Setup logging
    let level = if cli.debug { "debug" } else { "info" };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level)),
        )
        .init();

    let config_path = cli.config.as_deref();
    let sock = get_sock_path(config_path);

    match cli.command {
        Commands::Gateway => {
            let cfg = config::load_gateway_config(config_path).unwrap_or_default();
            let rt = tokio::runtime::Runtime::new().expect("Failed to create runtime");
            if let Err(e) = rt.block_on(gateway::run_gateway(cfg)) {
                eprintln!("Gateway error: {}", e);
                std::process::exit(1);
            }
        }

        Commands::Msg { target, text } => {
            let resp = send(&sock, "msg", json!({"target": target, "text": text.join(" ")}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Inbox => {
            let resp = send(&sock, "inbox", json!({}));
            let messages = resp["messages"].as_array();
            let notifications = resp["notifications"].as_array();

            let has_msgs = messages.map_or(false, |m| !m.is_empty());
            let has_notifs = notifications.map_or(false, |n| !n.is_empty());

            if !has_msgs && !has_notifs {
                println!("📬 暂无新消息");
                return;
            }

            if let Some(notifs) = notifications {
                if !notifs.is_empty() {
                    println!("📬 {} 条通知:", notifs.len());
                    for n in notifs {
                        let t = n["type"].as_str().unwrap_or("");
                        match t {
                            "group_invite" => {
                                let from = n["from"].as_str().unwrap_or("?");
                                let short = &from[..from.len().min(12)];
                                println!(
                                    "  📨 收到群组 '{}' 邀请 (来自 {}..)",
                                    n["group"].as_str().unwrap_or("?"),
                                    short
                                );
                            }
                            "group_accept" => {
                                let from = n["from"].as_str().unwrap_or("?");
                                let short = &from[..from.len().min(12)];
                                println!(
                                    "  ✓ {}.. 加入了 '{}'",
                                    short,
                                    n["group"].as_str().unwrap_or("?")
                                );
                            }
                            "group_leave" => {
                                let from = n["from"].as_str().unwrap_or("?");
                                let short = &from[..from.len().min(12)];
                                println!(
                                    "  👋 {}.. 离开了 '{}'",
                                    short,
                                    n["group"].as_str().unwrap_or("?")
                                );
                            }
                            _ => println!("  {}: {}", t, n),
                        }
                    }
                }
            }

            if let Some(msgs) = messages {
                if !msgs.is_empty() {
                    println!("📬 {} 条消息:", msgs.len());
                    for m in msgs {
                        let from = m["from_npub"].as_str().unwrap_or("?");
                        let text = m["text"].as_str().unwrap_or("");
                        let group = m["group_name"].as_str();
                        let short = &from[..from.len().min(12)];
                        if let Some(g) = group {
                            println!("  [{}] {}.. : {}", g, short, text);
                        } else {
                            println!("  [{}..] {}", short, text);
                        }
                    }
                }
            }
        }

        Commands::Contacts => {
            let resp = send(&sock, "contacts", json!({}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Add { npub, nickname } => {
            let resp = send(&sock, "add_contact", json!({"npub": npub, "nickname": nickname}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Rm { nickname } => {
            let resp = send(&sock, "rm_contact", json!({"nickname": nickname}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Whoami => {
            let resp = send(&sock, "whoami", json!({}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Group(subcmd) => match subcmd {
            GroupCommands::Create { name } => {
                let resp = send(&sock, "group_create", json!({"name": name}));
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
            GroupCommands::Invite {
                group_name,
                nickname,
            } => {
                let resp = send(
                    &sock,
                    "group_invite",
                    json!({"group": group_name, "nickname": nickname}),
                );
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
            GroupCommands::Join {
                inviter_npub,
                group_name,
            } => {
                let resp = send(
                    &sock,
                    "group_join",
                    json!({"npub": inviter_npub, "group": group_name}),
                );
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
            GroupCommands::Members { group_name } => {
                let resp = send(&sock, "group_members", json!({"group": group_name}));
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
            GroupCommands::Leave { group_name } => {
                let resp = send(&sock, "group_leave", json!({"group": group_name}));
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
            GroupCommands::List => {
                let resp = send(&sock, "groups", json!({}));
                println!("{}", resp["output"].as_str().unwrap_or(""));
            }
        },

        Commands::Home { group_name } => {
            let sock_str = sock.to_str().unwrap_or("~/.agent/sock");
            if let Err(e) = tui::run_tui(&group_name, sock_str, cli.debug) {
                eprintln!("TUI error: {}", e);
                std::process::exit(1);
            }
        }

        Commands::Status => {
            let resp = send(&sock, "status", json!({}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }

        Commands::Stop => {
            let resp = send(&sock, "stop", json!({}));
            println!("{}", resp["output"].as_str().unwrap_or(""));
        }
    }
}
