//! TUI for group Home — ratatui-based coordinate grid.
//! Arrow keys to move, q to quit. Positions broadcast via NIP-17.

pub mod state;
pub mod ui;

use crate::ipc_client;
use state::{TUIState, GRID_H, GRID_W};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::execute;
use ratatui::prelude::*;
use serde_json::json;
use std::io;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;

/// Entry point: run the TUI.
pub fn run_tui(group: &str, sock_path: &str, debug: bool) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(tui_main(group, sock_path, debug))
}

async fn tui_main(group: &str, sock_path: &str, debug: bool) -> Result<()> {
    let sock = Path::new(sock_path);
    let mut state = TUIState::new(group.to_string());

    // Get own npub
    if let Ok(resp) = ipc_client::send_ipc(sock, "whoami", json!({})).await {
        if let Some(npub) = resp["output"].as_str() {
            state.own_npub = npub.to_string();
        }
    }

    // Load contacts
    if let Ok(resp) = ipc_client::send_ipc(sock, "contacts_raw", json!({})).await {
        if resp["ok"].as_bool() == Some(true) {
            if let Some(contacts) = resp["contacts"].as_array() {
                for c in contacts {
                    if let (Some(npub), Some(nick)) =
                        (c["npub"].as_str(), c["nickname"].as_str())
                    {
                        state.contact_map.insert(npub.to_string(), nick.to_string());
                    }
                }
            }
        }
    }

    // Get group members
    let _ = ipc_client::send_ipc(sock, "group_members", json!({"group": group})).await;

    // Subscribe to group events
    let sub_result = ipc_client::ipc_subscribe(sock, group).await;
    let (mut sub_reader, _sub_writer) = match sub_result {
        Ok((r, w)) => (Some(r), Some(w)),
        Err(e) => {
            if debug {
                state
                    .debug_lines
                    .push(format!("Subscribe failed: {}", e));
            }
            (None, None)
        }
    };

    // Send initial position
    let _ = ipc_client::send_ipc(
        sock,
        "group_position",
        json!({"group": group, "x": state.my_x, "y": state.my_y}),
    )
    .await;

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Main loop
    loop {
        // Draw
        terminal.draw(|f| ui::draw(f, &state))?;

        // Handle keyboard input (non-blocking, 50ms timeout)
        if event::poll(Duration::from_millis(50))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    let mut moved = false;
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Char('Q') => break,
                        KeyCode::Up if state.my_y > 0 => {
                            state.my_y -= 1;
                            moved = true;
                        }
                        KeyCode::Down if state.my_y < GRID_H - 1 => {
                            state.my_y += 1;
                            moved = true;
                        }
                        KeyCode::Left if state.my_x > 0 => {
                            state.my_x -= 1;
                            moved = true;
                        }
                        KeyCode::Right if state.my_x < GRID_W - 1 => {
                            state.my_x += 1;
                            moved = true;
                        }
                        _ => {}
                    }

                    if moved {
                        if let Err(e) = ipc_client::send_ipc(
                            sock,
                            "group_position",
                            json!({"group": group, "x": state.my_x, "y": state.my_y}),
                        )
                        .await
                        {
                            if debug {
                                state.debug_lines.push(format!("Send pos err: {}", e));
                            }
                        }
                    }
                }
            }
        }

        // Check for incoming events from subscription
        if let Some(ref mut reader) = sub_reader {
            match tokio::time::timeout(Duration::from_millis(10), async {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await;
                (line, n)
            })
            .await
            {
                Ok((line, Ok(n))) if n > 0 => {
                    if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) {
                        let evt_type = event["type"].as_str().unwrap_or("");
                        let npub = event["npub"].as_str().unwrap_or("").to_string();

                        match evt_type {
                            "position" if npub != state.own_npub => {
                                let x = event["x"].as_i64().unwrap_or(0) as i32;
                                let y = event["y"].as_i64().unwrap_or(0) as i32;
                                state.positions.insert(npub.clone(), (x, y));
                                if debug {
                                    state.debug_lines.push(format!(
                                        "Pos: {} → ({},{})",
                                        state.display_name(&npub),
                                        x,
                                        y
                                    ));
                                }
                            }
                            "leave" => {
                                state.positions.remove(&npub);
                                if debug {
                                    state
                                        .debug_lines
                                        .push(format!("Left: {}", state.display_name(&npub)));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Cleanup
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;

    Ok(())
}
