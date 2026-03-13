//! Gateway runtime state.

use nostr_sdk::Client;
use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{Mutex, Notify};

/// Runtime state for the gateway daemon.
///
/// `nostr_client` is nostr-sdk's `Client` which is internally Arc-based
/// and thread-safe — no Mutex wrapper needed. This avoids the deadlock
/// where the subscription task would hold the lock forever.
pub struct GatewayState {
    pub nostr_client: Client,
    pub db: Arc<Mutex<Connection>>,
    pub own_npub: String,
    pub message_queue: Arc<Mutex<Vec<serde_json::Value>>>,
    pub group_subscribers: Arc<Mutex<HashMap<String, Vec<OwnedWriteHalf>>>>,
    pub shutdown: Arc<Notify>,
    pub connected_relays: Arc<Mutex<Vec<String>>>,
    pub msg_count: Arc<Mutex<u64>>,
}

impl GatewayState {
    pub fn new(nostr_client: Client, db: Connection, own_npub: String) -> Self {
        Self {
            nostr_client,
            db: Arc::new(Mutex::new(db)),
            own_npub,
            message_queue: Arc::new(Mutex::new(Vec::new())),
            group_subscribers: Arc::new(Mutex::new(HashMap::new())),
            shutdown: Arc::new(Notify::new()),
            connected_relays: Arc::new(Mutex::new(Vec::new())),
            msg_count: Arc::new(Mutex::new(0)),
        }
    }
}
