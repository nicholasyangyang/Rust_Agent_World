//! ratatui draw functions for the TUI.

use super::state::{TUIState, GRID_H};
use ratatui::prelude::*;
use ratatui::widgets::*;
use std::collections::HashMap;

pub fn draw(frame: &mut Frame, state: &TUIState) {
    let area = frame.area();

    // Layout: grid on top, status + members on bottom
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(GRID_H as u16 + 2), // grid + border
            Constraint::Length(3),                // status bar
            Constraint::Min(4),                   // member list
        ])
        .split(area);

    draw_grid(frame, chunks[0], state);
    draw_status(frame, chunks[1], state);
    draw_members(frame, chunks[2], state);
}

fn draw_grid(frame: &mut Frame, area: Rect, state: &TUIState) {
    let title = format!(" 🏠 {} ", state.group);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded);

    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Build a grid of characters
    let mut grid: HashMap<(i32, i32), String> = HashMap::new();

    // Other players
    for (npub, &(x, y)) in &state.positions {
        let label = state.grid_label(npub);
        grid.insert((x, y), format!("○ {}", label));
    }

    // Self (overwrites if same position)
    grid.insert(
        (state.my_x, state.my_y),
        format!("★ {}", state.grid_label(&state.own_npub)),
    );

    // Render each row
    for gy in 0..inner.height as i32 {
        if gy >= GRID_H {
            break;
        }
        let max_col = inner.width;

        // Find entities on this row
        let mut placed: Vec<(i32, &str)> = Vec::new();
        for ((ex, ey), name) in &grid {
            if *ey == gy {
                placed.push((*ex, name.as_str()));
            }
        }
        placed.sort_by_key(|(x, _)| *x);

        // Build the line
        let line = " ".repeat(max_col as usize);
        let mut chars: Vec<char> = line.chars().collect();

        for (ex, name) in placed {
            let pos = (ex * 3).max(0) as usize;
            let label: Vec<char> = name.chars().collect();
            for (i, &ch) in label.iter().enumerate() {
                if pos + i < chars.len() {
                    chars[pos + i] = ch;
                }
            }
        }

        let line_str: String = chars.into_iter().collect();
        frame.render_widget(
            Paragraph::new(line_str),
            Rect::new(inner.x, inner.y + gy as u16, inner.width, 1),
        );
    }
}

fn draw_status(frame: &mut Frame, area: Rect, state: &TUIState) {
    let members = state.positions.len() + 1;
    let status_text = format!(
        " ←↑↓→: move │ q: quit │ Pos: ({},{}) │ Members: {} ",
        state.my_x, state.my_y, members
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded);
    let paragraph = Paragraph::new(status_text).block(block);
    frame.render_widget(paragraph, area);
}

fn draw_members(frame: &mut Frame, area: Rect, state: &TUIState) {
    let all_npubs = state.all_npubs();
    let mut items: Vec<ListItem> = Vec::new();

    for npub in &all_npubs {
        let is_self = npub == &state.own_npub;
        let symbol = if is_self { "★" } else { "○" };
        let name = state.display_name(npub);
        let entry = if name != *npub {
            if is_self {
                format!(" {} {} ({}) (你)", symbol, name, npub)
            } else {
                format!(" {} {} ({})", symbol, name, npub)
            }
        } else if is_self {
            format!(" {} {} (你)", symbol, npub)
        } else {
            format!(" {} {}", symbol, npub)
        };
        items.push(ListItem::new(entry));
    }

    // Add debug lines if any
    for dline in state.debug_lines.iter().rev().take(2) {
        items.push(ListItem::new(format!(" [D] {}", dline)));
    }

    let block = Block::default()
        .title(" 成员列表 ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded);
    let list = List::new(items).block(block);
    frame.render_widget(list, area);
}
