//! IPC command dispatcher — handles CLI requests over Unix Domain Socket.

use super::state::GatewayState;
use crate::db;
use crate::nostr_client::{self, npub_short};
use crate::protocol::IpcResponse;
use serde_json::json;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tracing::{debug, info, warn};

/// Handle a single IPC connection.
pub async fn handle_ipc(stream: UnixStream, state: Arc<GatewayState>) {
    let (read_half, write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut write_half = write_half;

    let mut line = String::new();
    let read_result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_line(&mut line),
    )
    .await;

    let line = match read_result {
        Ok(Ok(n)) if n > 0 => line,
        _ => return,
    };

    let req: serde_json::Value = match serde_json::from_str(&line) {
        Ok(v) => v,
        Err(_) => return,
    };

    let cmd = req["cmd"].as_str().unwrap_or("");
    let args = req.get("args").cloned().unwrap_or(json!({}));
    debug!("IPC cmd: {} {:?}", cmd, args);

    // Streaming command for TUI
    if cmd == "group_subscribe" {
        let group = args["group"].as_str().unwrap_or("").to_string();
        let ack = json!({"ok": true, "type": "subscribed"});
        let payload = format!("{}\n", serde_json::to_string(&ack).unwrap());
        if write_half.write_all(payload.as_bytes()).await.is_err() {
            return;
        }
        let mut subs = state.group_subscribers.lock().await;
        subs.entry(group).or_default().push(write_half);
        return;
    }

    let response = handle_ipc_cmd(cmd, &args, &state).await;
    let payload = format!("{}\n", serde_json::to_string(&response).unwrap());
    let _ = write_half.write_all(payload.as_bytes()).await;
}

async fn handle_ipc_cmd(
    cmd: &str,
    args: &serde_json::Value,
    state: &Arc<GatewayState>,
) -> IpcResponse {
    match cmd {
        "status" => {
            let relay_count = state.connected_relays.lock().await.len();
            let msg_count = *state.msg_count.lock().await;
            IpcResponse::ok(format!(
                "npub: {}\nRelays: {} connected\nMessages received: {}",
                state.own_npub, relay_count, msg_count
            ))
        }

        "stop" => {
            state.shutdown.notify_one();
            IpcResponse::ok("✓ gateway 正在停止")
        }

        "whoami" => IpcResponse::ok(&state.own_npub),

        "inbox" => {
            let db = state.db.lock().await;
            let unread = db::get_unread(&db).unwrap_or_default();
            let _ = db::mark_all_read(&db);
            drop(db);

            let mut queue = state.message_queue.lock().await;
            let notifications: Vec<serde_json::Value> = queue.drain(..).collect();

            IpcResponse {
                ok: true,
                output: None,
                messages: Some(unread),
                notifications: Some(notifications),
                contacts: None,
                msg_type: None,
            }
        }

        "msg" => {
            let target_name = args["target"].as_str().unwrap_or("");
            let text = args["text"].as_str().unwrap_or("").to_string();

            let (npub, dname) = {
                let db = state.db.lock().await;
                match db::resolve_name(&db, target_name) {
                    Ok(Some(npub)) => {
                        let dname =
                            db::get_display_name(&db, &npub).unwrap_or_else(|_| npub_short(&npub));
                        (npub, dname)
                    }
                    _ => {
                        return IpcResponse::err(format!("✗ 未找到联系人: {}", target_name));
                    }
                }
            };

            // Fire and forget — Client is thread-safe, no mutex needed
            let client = state.nostr_client.clone();
            let npub_clone = npub.clone();
            let dname_clone = dname.clone();
            tokio::spawn(async move {
                match nostr_client::send_dm(&client, &npub_clone, &text).await {
                    Ok(_) => info!("✓ DM to {} delivered", dname_clone),
                    Err(e) => warn!("✗ DM to {} failed: {}", dname_clone, e),
                }
            });

            IpcResponse::ok(format!("✓ 已发送给 {}", dname))
        }

        "contacts" => {
            let db = state.db.lock().await;
            let contacts = db::get_contacts(&db).unwrap_or_default();
            if contacts.is_empty() {
                return IpcResponse::ok("暂无联系人");
            }
            let lines: Vec<String> = contacts
                .iter()
                .map(|c| {
                    let nick = c["nickname"].as_str().unwrap_or("?");
                    let npub = c["npub"].as_str().unwrap_or("?");
                    let short = &npub[..npub.len().min(20)];
                    format!("  @{}  {}..", nick, short)
                })
                .collect();
            IpcResponse::ok(format!("联系人:\n{}", lines.join("\n")))
        }

        "contacts_raw" => {
            let db = state.db.lock().await;
            let contacts = db::get_contacts(&db).unwrap_or_default();
            IpcResponse {
                ok: true,
                output: None,
                messages: None,
                notifications: None,
                contacts: Some(contacts),
                msg_type: None,
            }
        }

        "add_contact" => {
            let npub = args["npub"].as_str().unwrap_or("");
            let nickname = args["nickname"].as_str().unwrap_or("");
            if !npub.starts_with("npub1") || nickname.is_empty() {
                return IpcResponse::err("✗ 需要有效的 npub 和昵称");
            }
            let db = state.db.lock().await;
            match db::add_contact(&db, npub, nickname) {
                Ok(_) => IpcResponse::ok(format!("✓ 已添加 @{}", nickname)),
                Err(e) => IpcResponse::err(format!("✗ {}", e)),
            }
        }

        "rm_contact" => {
            let nickname = args["nickname"].as_str().unwrap_or("");
            let db = state.db.lock().await;
            match db::remove_contact(&db, nickname) {
                Ok(true) => IpcResponse::ok(format!("✓ 已删除 @{}", nickname)),
                Ok(false) => IpcResponse::err(format!("✗ 未找到 @{}", nickname)),
                Err(e) => IpcResponse::err(format!("✗ {}", e)),
            }
        }

        // --- Group commands ---
        "group_create" => {
            let name = args["name"].as_str().unwrap_or("");
            let db = state.db.lock().await;
            if db::group_exists(&db, name).unwrap_or(false) {
                return IpcResponse::err(format!("✗ 群组 '{}' 已存在", name));
            }
            match db::create_group(&db, name, &state.own_npub) {
                Ok(_) => IpcResponse::ok(format!("✓ 已创建群组 '{}'", name)),
                Err(e) => IpcResponse::err(format!("✗ {}", e)),
            }
        }

        "group_invite" => {
            let group = args["group"].as_str().unwrap_or("");
            let nickname = args["nickname"].as_str().unwrap_or("");

            let db = state.db.lock().await;
            let npub = match db::resolve_name(&db, nickname) {
                Ok(Some(n)) => n,
                _ => return IpcResponse::err(format!("✗ 未找到联系人: {}", nickname)),
            };
            if !db::group_exists(&db, group).unwrap_or(false) {
                return IpcResponse::err(format!("✗ 群组 '{}' 不存在", group));
            }
            drop(db);

            let payload = serde_json::to_string(&json!({
                "type": "group_invite",
                "group": group,
                "from_npub": state.own_npub,
            }))
            .unwrap();

            let client = state.nostr_client.clone();
            let npub_clone = npub.clone();
            tokio::spawn(async move {
                let _ = nostr_client::send_dm(&client, &npub_clone, &payload).await;
            });

            IpcResponse::ok(format!("✓ 已邀请 @{} 加入 '{}'", nickname, group))
        }

        "group_join" => {
            let inviter_npub = args["npub"].as_str().unwrap_or("");
            let group = args["group"].as_str().unwrap_or("");
            if inviter_npub.is_empty() || group.is_empty() {
                return IpcResponse::err("✗ 需要 npub 和群组名");
            }

            let payload = serde_json::to_string(&json!({
                "type": "group_accept",
                "group": group,
                "from_npub": state.own_npub,
            }))
            .unwrap();

            let client = state.nostr_client.clone();
            let npub_clone = inviter_npub.to_string();
            tokio::spawn(async move {
                let _ = nostr_client::send_dm(&client, &npub_clone, &payload).await;
            });

            let db = state.db.lock().await;
            if !db::group_exists(&db, group).unwrap_or(false) {
                let _ = db::create_group(&db, group, &state.own_npub);
            }

            IpcResponse::ok(format!("✓ 已接受加入 '{}'", group))
        }

        "group_members" => {
            let group = args["group"].as_str().unwrap_or("");
            let db = state.db.lock().await;
            if !db::group_exists(&db, group).unwrap_or(false) {
                return IpcResponse::err(format!("✗ 群组 '{}' 不存在", group));
            }
            let members = db::get_members(&db, group).unwrap_or_default();
            let mut lines = Vec::new();
            for m in &members {
                let dname = db::get_display_name(&db, m).unwrap_or_else(|_| npub_short(m));
                let marker = if m == &state.own_npub { " (你)" } else { "" };
                lines.push(format!("  {}{}", dname, marker));
            }
            IpcResponse::ok(format!("群组 '{}' 成员:\n{}", group, lines.join("\n")))
        }

        "group_leave" => {
            let group = args["group"].as_str().unwrap_or("").to_string();
            // Single DB lock for all operations (fix I3: TOCTOU)
            let members = {
                let db = state.db.lock().await;
                if !db::group_exists(&db, &group).unwrap_or(false) {
                    return IpcResponse::err(format!("✗ 群组 '{}' 不存在", group));
                }
                let members = db::get_members(&db, &group).unwrap_or_default();
                let _ = db::remove_member(&db, &group, &state.own_npub);
                let _ = db::delete_group(&db, &group);
                members
            };

            let payload = serde_json::to_string(&json!({
                "type": "group_leave",
                "group": group,
                "from_npub": state.own_npub,
            }))
            .unwrap();

            let client = state.nostr_client.clone();
            let own_npub = state.own_npub.clone();
            tokio::spawn(async move {
                for m in &members {
                    if m != &own_npub {
                        let _ = nostr_client::send_dm(&client, m, &payload).await;
                    }
                }
            });

            IpcResponse::ok(format!("✓ 已离开 '{}'", group))
        }

        "group_position" => {
            let group = args["group"].as_str().unwrap_or("").to_string();
            let x = args["x"].as_i64().unwrap_or(0);
            let y = args["y"].as_i64().unwrap_or(0);

            // Single DB lock for existence check + member fetch (fix I2)
            let members = {
                let db = state.db.lock().await;
                if !db::group_exists(&db, &group).unwrap_or(false) {
                    return IpcResponse::err(format!("✗ 群组 '{}' 不存在", group));
                }
                db::get_members(&db, &group).unwrap_or_default()
            };

            let payload = serde_json::to_string(&json!({
                "type": "group_position",
                "group": group,
                "x": x,
                "y": y,
                "from_npub": state.own_npub,
            }))
            .unwrap();

            let client = state.nostr_client.clone();
            let own_npub = state.own_npub.clone();
            tokio::spawn(async move {
                for m in &members {
                    if m != &own_npub {
                        let _ = nostr_client::send_dm(&client, m, &payload).await;
                    }
                }
            });

            IpcResponse::ok_no_output()
        }

        "groups" => {
            let db = state.db.lock().await;
            let groups = db::get_groups(&db).unwrap_or_default();
            if groups.is_empty() {
                return IpcResponse::ok("暂无群组");
            }
            let lines: Vec<String> = groups.iter().map(|g| format!("  {}", g)).collect();
            IpcResponse::ok(format!("群组列表:\n{}", lines.join("\n")))
        }

        _ => IpcResponse::err(format!("✗ 未知命令: {}", cmd)),
    }
}
