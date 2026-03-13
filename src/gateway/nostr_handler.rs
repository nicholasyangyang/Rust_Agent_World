//! Incoming DM handler + group protocol dispatch.

use super::state::GatewayState;
use crate::db;
use crate::nostr_client::{self, npub_short};
use serde_json::json;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tracing::{debug, info, warn};

/// Process an incoming NIP-17 DM.
pub async fn handle_incoming_dm(state: &Arc<GatewayState>, sender_npub: &str, content: &str) {
    {
        let mut count = state.msg_count.lock().await;
        *count += 1;
    }

    // Try to parse as group protocol message
    if let Ok(data) = serde_json::from_str::<serde_json::Value>(content) {
        if data.is_object() && data.get("type").is_some() {
            handle_group_message(state, sender_npub, &data).await;
            return;
        }
    }

    // Plain text DM — save to DB only
    let db = state.db.lock().await;
    let dname = db::get_display_name(&db, sender_npub).unwrap_or_else(|_| npub_short(sender_npub));
    let _ = db::save_message(&db, sender_npub, content, false, None);
    info!("📩 DM from {}: {}", dname, &content[..content.len().min(80)]);
}

async fn handle_group_message(state: &Arc<GatewayState>, sender_npub: &str, data: &serde_json::Value) {
    let msg_type = data["type"].as_str().unwrap_or("");
    let group = data["group"].as_str().unwrap_or("").to_string();

    let dname = {
        let db = state.db.lock().await;
        db::get_display_name(&db, sender_npub).unwrap_or_else(|_| npub_short(sender_npub))
    };

    match msg_type {
        "group_invite" => {
            let mut queue = state.message_queue.lock().await;
            queue.push(json!({
                "type": "group_invite",
                "group": group,
                "from": sender_npub,
            }));
            info!("📨 Group invite to '{}' from {}", group, dname);
        }
        "group_accept" => {
            let should_sync = {
                let db = state.db.lock().await;
                if db::group_exists(&db, &group).unwrap_or(false) {
                    let _ = db::add_member(&db, &group, sender_npub);
                    true
                } else {
                    false
                }
            };

            if should_sync {
                let members = {
                    let db = state.db.lock().await;
                    db::get_members(&db, &group).unwrap_or_default()
                };
                broadcast_members_sync(state, &group, &members, None).await;
                let mut queue = state.message_queue.lock().await;
                queue.push(json!({
                    "type": "group_accept",
                    "group": group,
                    "from": sender_npub,
                }));
                info!("✓ {} joined group '{}'", dname, group);
            }
        }
        "group_members_sync" => {
            let members: Vec<String> = data["members"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();

            {
                let db = state.db.lock().await;
                let _ = db::sync_members(&db, &group, &members);
            }

            let mut queue = state.message_queue.lock().await;
            queue.push(json!({
                "type": "group_members_sync",
                "group": group,
                "members": members,
            }));
            info!("🔄 Group '{}' synced: {} members", group, members.len());
        }
        "group_position" => {
            let x = data["x"].as_i64().unwrap_or(0) as i32;
            let y = data["y"].as_i64().unwrap_or(0) as i32;
            let event = json!({
                "type": "position",
                "group": group,
                "npub": sender_npub,
                "x": x,
                "y": y,
            });
            push_to_group_subscribers(state, &group, &event).await;
            debug!("📍 {} moved to ({},{}) in '{}'", dname, x, y, group);
        }
        "group_leave" => {
            {
                let db = state.db.lock().await;
                if db::group_exists(&db, &group).unwrap_or(false) {
                    let _ = db::remove_member(&db, &group, sender_npub);
                }
            }

            let mut queue = state.message_queue.lock().await;
            queue.push(json!({
                "type": "group_leave",
                "group": group,
                "from": sender_npub,
            }));

            let event = json!({
                "type": "leave",
                "group": group,
                "npub": sender_npub,
            });
            drop(queue);
            push_to_group_subscribers(state, &group, &event).await;
            info!("👋 {} left group '{}'", dname, group);
        }
        _ => {
            debug!("Unknown group message type: {}", msg_type);
        }
    }
}

/// Send group_members_sync to all members via NIP-17.
/// Uses fire-and-forget spawned tasks — no lock held, no sequential blocking (fixes I1/I5).
pub async fn broadcast_members_sync(
    state: &Arc<GatewayState>,
    group: &str,
    members: &[String],
    exclude: Option<&str>,
) {
    let payload = serde_json::to_string(&json!({
        "type": "group_members_sync",
        "group": group,
        "members": members,
    }))
    .unwrap();

    let client = state.nostr_client.clone();
    let own_npub = state.own_npub.clone();
    let members: Vec<String> = members
        .iter()
        .filter(|npub| *npub != &own_npub && Some(npub.as_str()) != exclude)
        .cloned()
        .collect();

    tokio::spawn(async move {
        for npub in &members {
            if let Err(e) = nostr_client::send_dm(&client, npub, &payload).await {
                warn!("Failed to sync to {}: {}", npub_short(npub), e);
            }
        }
    });
}

/// Push event to TUI subscribers for a group.
pub async fn push_to_group_subscribers(
    state: &Arc<GatewayState>,
    group: &str,
    event: &serde_json::Value,
) {
    let mut subs = state.group_subscribers.lock().await;
    if let Some(writers) = subs.get_mut(group) {
        let payload = format!("{}\n", serde_json::to_string(event).unwrap());
        let bytes = payload.as_bytes();
        let mut dead = Vec::new();
        for (i, w) in writers.iter_mut().enumerate() {
            if w.write_all(bytes).await.is_err() {
                dead.push(i);
            }
        }
        // Remove dead writers in reverse order
        for i in dead.into_iter().rev() {
            writers.swap_remove(i);
        }
    }
}
