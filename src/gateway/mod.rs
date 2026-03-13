//! Gateway daemon: connects to Nostr relays, handles NIP-17 DMs,
//! exposes IPC via Unix Domain Socket for CLI.

pub mod ipc;
pub mod nostr_handler;
pub mod state;

use crate::config::{expand_tilde, GatewayConfig};
use crate::db;
use crate::nostr_client::{connect_nostr, load_or_create_keys, subscribe_and_handle};
use nostr_sdk::ToBech32;
use state::GatewayState;

use anyhow::Result;
use std::sync::Arc;
use tokio::net::UnixListener;
use tracing::error;

/// Run the gateway daemon.
pub async fn run_gateway(cfg: GatewayConfig) -> Result<()> {
    let sock_path = expand_tilde(&cfg.sock_path);
    let key_path = cfg.key_path.clone();
    let db_path = expand_tilde(&cfg.db_path);

    // Ensure directories
    if let Some(parent) = sock_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // Check for existing gateway
    if sock_path.exists() {
        match tokio::time::timeout(
            std::time::Duration::from_secs(1),
            tokio::net::UnixStream::connect(&sock_path),
        )
        .await
        {
            Ok(Ok(_)) => {
                println!("✗ gateway 已在运行");
                return Ok(());
            }
            _ => {
                let _ = std::fs::remove_file(&sock_path);
            }
        }
    }

    // Load keys
    let keys = load_or_create_keys(&key_path)?;
    let own_npub = keys.public_key().to_bech32()?;

    // Init DB
    let db_path_str = db_path.to_str().unwrap_or("contacts.db");
    let conn = tokio::task::spawn_blocking({
        let db_path_str = db_path_str.to_string();
        move || db::init_db(&db_path_str)
    })
    .await??;

    // Connect to Nostr — Client is thread-safe (internally Arc), no Mutex needed
    let (nostr_client, connected_relays) =
        connect_nostr(&keys, &cfg.relays, &cfg.proxy).await?;

    let state = Arc::new(GatewayState::new(nostr_client, conn, own_npub.clone()));
    {
        let mut relays = state.connected_relays.lock().await;
        *relays = connected_relays.clone();
    }

    // Print status
    let proxy_str = if cfg.proxy.is_empty() {
        "none".to_string()
    } else {
        cfg.proxy.clone()
    };
    let relay_names: Vec<String> = connected_relays
        .iter()
        .map(|r| r.split("//").nth(1).unwrap_or(r).to_string())
        .collect();
    println!("✓ Agent World Gateway");
    println!("  npub: {}", own_npub);
    println!(
        "  Relays: {} connected ({})",
        connected_relays.len(),
        relay_names.join(", ")
    );
    println!("  Proxy: {}", proxy_str);
    println!("  Socket: {}", sock_path.display());
    println!("  Waiting for messages...\n");

    let sock_path_cleanup = sock_path.clone();

    // Setup signal handlers
    let shutdown = state.shutdown.clone();
    let shutdown_signal = shutdown.clone();
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        shutdown_signal.notify_one();
    });

    // Start IPC server
    let listener = UnixListener::bind(&sock_path)?;

    // Start Nostr listener — uses Client directly, no mutex lock held
    let state_nostr = state.clone();
    let keys_for_sub = keys.clone();
    let nostr_task = tokio::spawn(async move {
        let state_handler = state_nostr.clone();
        if let Err(e) = subscribe_and_handle(
            &state_nostr.nostr_client,
            &keys_for_sub,
            move |sender, content| {
                let state = state_handler.clone();
                async move {
                    nostr_handler::handle_incoming_dm(&state, &sender, &content).await;
                }
            },
        )
        .await
        {
            error!("Nostr subscription error: {}", e);
        }
    });

    // Accept IPC connections
    let state_ipc = state.clone();
    let ipc_task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let state = state_ipc.clone();
                    tokio::spawn(async move {
                        ipc::handle_ipc(stream, state).await;
                    });
                }
                Err(e) => {
                    error!("IPC accept error: {}", e);
                }
            }
        }
    });

    // Wait for shutdown
    shutdown.notified().await;

    println!("\n✓ Gateway 正在关闭...");
    nostr_task.abort();
    ipc_task.abort();

    let _ = state.nostr_client.disconnect().await;
    let _ = std::fs::remove_file(&sock_path_cleanup);
    println!("✓ Gateway 已停止");

    Ok(())
}
