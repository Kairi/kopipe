use anyhow::{Context, Result};
use kopipe_core::{
    HistoryItem, HistoryQuery, PasteStrategy, Snippet, SnippetBundle, StatsSummary, WindowContext,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use ulid::Ulid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    Status,
    Pause,
    Resume,
    Search {
        query: HistoryQuery,
    },
    GetItem {
        id: Option<Ulid>,
    },
    WriteClipboard {
        text: String,
        record: bool,
        source_app: Option<String>,
    },
    TogglePin {
        id: Ulid,
    },
    Delete {
        id: Ulid,
    },
    ClearUnpinned,
    PasteItem {
        id: Ulid,
        strategy: PasteStrategy,
        target: Option<WindowContext>,
    },
    PasteText {
        text: String,
        strategy: PasteStrategy,
        target: Option<WindowContext>,
    },
    PasteFileUri {
        file_uri: String,
        strategy: PasteStrategy,
        target: Option<WindowContext>,
    },
    PasteImageFile {
        png_path: String,
        strategy: PasteStrategy,
        target: Option<WindowContext>,
        save_to_history: bool,
    },
    RecordColor {
        hex: String,
    },
    UpdateHistoryText {
        id: Ulid,
        text: String,
    },
    ListSnippets {
        query: String,
    },
    UpsertSnippet {
        id: Option<Ulid>,
        folder_name: Option<String>,
        title: String,
        body: String,
        shortcut_keyword: Option<String>,
    },
    DeleteSnippet {
        id: Ulid,
    },
    MarkSnippetUsed {
        id: Ulid,
    },
    Stats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong,
    Status {
        paused: bool,
        history_count: u64,
        pinned_count: u64,
        sync_record_count: u64,
        host_id: String,
        hostname: String,
    },
    HistoryList {
        items: Vec<HistoryItem>,
    },
    HistoryItemDetail {
        item: Option<HistoryItem>,
    },
    HistoryUpdated {
        item: HistoryItem,
    },
    SnippetList {
        bundle: SnippetBundle,
    },
    SnippetSaved {
        snippet: Snippet,
    },
    PinState {
        pinned: bool,
    },
    Cleared {
        count: usize,
    },
    Stats {
        summary: StatsSummary,
    },
    Ok,
    Error {
        message: String,
    },
}

pub fn default_socket_path() -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir).join("kopipe.sock");
    }
    PathBuf::from("/tmp/kopipe.sock")
}

pub fn default_ui_pid_path() -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir).join("kopipe-ui.pid");
    }
    PathBuf::from("/tmp/kopipe-ui.pid")
}

pub fn bind_listener(socket_path: &Path) -> Result<UnixListener> {
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        // Remove stale socket only if no live daemon responds.
        if send_request(socket_path, &IpcRequest::Ping).is_ok() {
            anyhow::bail!("kopipe daemon is already running at {}", socket_path.display());
        }
        let _ = fs::remove_file(socket_path);
    }
    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("bind unix socket at {}", socket_path.display()))?;
    #[cfg(unix)]
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn send_request(socket_path: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connect to kopipe daemon at {}", socket_path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line)?;
    let resp: IpcResponse =
        serde_json::from_str(resp_line.trim()).context("decode IPC response")?;
    Ok(resp)
}

pub fn handle_connection<F>(mut stream: UnixStream, handler: F) -> Result<()>
where
    F: FnOnce(IpcRequest) -> IpcResponse,
{
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Ok(());
    }
    let response = match serde_json::from_str::<IpcRequest>(line.trim()) {
        Ok(req) => handler(req),
        Err(err) => IpcResponse::Error {
            message: format!("invalid IPC request: {err}"),
        },
    };
    let mut out = serde_json::to_string(&response)?;
    out.push('\n');
    stream.write_all(out.as_bytes())?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn ipc_roundtrip_over_unix_socket_with_0600_permissions() {
        let sock = std::env::temp_dir().join(format!("kopipe-ipc-test-{}.sock", Ulid::new()));
        let listener = bind_listener(&sock).expect("bind socket");

        #[cfg(unix)]
        {
            let mode = fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            handle_connection(stream, |req| match req {
                IpcRequest::Ping => IpcResponse::Pong,
                _ => IpcResponse::Ok,
            })
            .expect("handle");
        });

        let resp = send_request(&sock, &IpcRequest::Ping).expect("send ping");
        assert_eq!(resp, IpcResponse::Pong);
        server.join().expect("join server");
        let _ = fs::remove_file(&sock);
    }
}
