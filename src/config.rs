//! Configuration loading and defaults.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    #[serde(default = "default_relays")]
    pub relays: Vec<String>,
    #[serde(default = "default_sock_path")]
    pub sock_path: String,
    #[serde(default = "default_key_path")]
    pub key_path: String,
    #[serde(default = "default_db_path")]
    pub db_path: String,
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub debug: bool,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            relays: default_relays(),
            sock_path: default_sock_path(),
            key_path: default_key_path(),
            db_path: default_db_path(),
            proxy: String::new(),
            debug: false,
        }
    }
}

fn default_relays() -> Vec<String> {
    vec![
        "wss://relay.damus.io".into(),
        "wss://nos.lol".into(),
        "wss://relay.nostr.band".into(),
    ]
}

fn default_sock_path() -> String {
    "~/.agent/sock".into()
}

fn default_key_path() -> String {
    "~/.agent/key.json".into()
}

fn default_db_path() -> String {
    "~/.agent/contacts.db".into()
}

/// Expand `~` in paths to the user's home directory.
pub fn expand_tilde(p: &str) -> PathBuf {
    if p.starts_with("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(&p[2..]);
        }
    }
    PathBuf::from(p)
}

/// Load gateway config: merge defaults with JSON file if it exists.
pub fn load_gateway_config(config_path: Option<&Path>) -> Result<GatewayConfig> {
    let mut cfg = GatewayConfig::default();

    // Try specified path, then default config location
    let path = config_path.map(|p| p.to_path_buf()).unwrap_or_else(|| {
        // Look for default_config/gateway_config.json next to binary
        let exe = std::env::current_exe().unwrap_or_default();
        let exe_dir = exe.parent().unwrap_or(Path::new("."));
        exe_dir.join("../default_config/gateway_config.json")
    });

    if path.exists() {
        let content = std::fs::read_to_string(&path)?;
        cfg = serde_json::from_str(&content)?;
    }
    Ok(cfg)
}
