use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    Status,
    Pause,
    Resume,
    ToggleUi,
    PickColor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong,
    Status {
        paused: bool,
        history_count: u64,
    },
    Ok,
    Error {
        message: String,
    },
}

pub fn default_socket_path() -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        PathBuf::from(runtime_dir).join("kopipe.sock")
    } else {
        PathBuf::from("/tmp/kopipe.sock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_roundtrip_serialization() {
        let req = IpcRequest::Status;
        let json = serde_json::to_string(&req).expect("serialize");
        let parsed: IpcRequest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(req, parsed);
    }
}
