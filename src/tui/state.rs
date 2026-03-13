//! TUI state management.

use std::collections::HashMap;

pub const GRID_W: i32 = 20;
pub const GRID_H: i32 = 15;

pub struct TUIState {
    pub group: String,
    pub own_npub: String,
    pub my_x: i32,
    pub my_y: i32,
    pub positions: HashMap<String, (i32, i32)>, // npub -> (x, y)
    pub contact_map: HashMap<String, String>,    // npub -> nickname
    pub debug_lines: Vec<String>,
}

impl TUIState {
    pub fn new(group: String) -> Self {
        Self {
            group,
            own_npub: "you".to_string(),
            my_x: GRID_W / 2,
            my_y: GRID_H / 2,
            positions: HashMap::new(),
            contact_map: HashMap::new(),
            debug_lines: Vec::new(),
        }
    }

    pub fn display_name(&self, npub: &str) -> String {
        self.contact_map
            .get(npub)
            .cloned()
            .unwrap_or_else(|| npub.to_string())
    }

    pub fn grid_label(&self, npub: &str) -> String {
        if npub == self.own_npub {
            return "(你)".to_string();
        }
        if let Some(nick) = self.contact_map.get(npub) {
            return nick.clone();
        }
        format!("{}..", &npub[..npub.len().min(8)])
    }

    pub fn all_npubs(&self) -> Vec<String> {
        let mut npubs = vec![self.own_npub.clone()];
        for npub in self.positions.keys() {
            if npub != &self.own_npub {
                npubs.push(npub.clone());
            }
        }
        npubs
    }
}
