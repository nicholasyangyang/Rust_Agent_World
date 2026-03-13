//! IPC protocol types shared between gateway and CLI.

use serde::{Deserialize, Serialize};

/// IPC response from gateway to CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notifications: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contacts: Option<Vec<serde_json::Value>>,
    /// Extra: used for "subscribed" ack
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub msg_type: Option<String>,
}

impl IpcResponse {
    pub fn ok(output: impl Into<String>) -> Self {
        Self {
            ok: true,
            output: Some(output.into()),
            messages: None,
            notifications: None,
            contacts: None,
            msg_type: None,
        }
    }

    pub fn err(output: impl Into<String>) -> Self {
        Self {
            ok: false,
            output: Some(output.into()),
            messages: None,
            notifications: None,
            contacts: None,
            msg_type: None,
        }
    }

    pub fn ok_no_output() -> Self {
        Self {
            ok: true,
            output: None,
            messages: None,
            notifications: None,
            contacts: None,
            msg_type: None,
        }
    }
}
