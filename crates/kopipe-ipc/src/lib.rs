use anyhow::{Context, Result};
use kopipe_core::{
    HistoryItem, HistoryQuery, PasteStrategy, SecretAuditRecord, SecretItem, SecretSummary,
    Snippet, SnippetBundle, StatsSummary, WindowContext,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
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
    Bootstrap {
        history_limit: usize,
    },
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
    ReloadConfig,
    ListSecrets {
        query: String,
    },
    AddSecret {
        label: String,
        value: String,
        source_app: Option<String>,
    },
    DeleteSecret {
        id: Ulid,
    },
    ToggleSecretPin {
        id: Ulid,
    },
    CopySecret {
        id: Ulid,
        strategy: PasteStrategy,
        target: Option<WindowContext>,
    },
    RequestSecretAccess {
        id: Ulid,
        requester: String,
        reason: Option<String>,
    },
    SubmitSecretApproval {
        request_id: String,
        decision: String,
    },
    ListSecretAudits {
        limit: usize,
    },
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
    Bootstrap {
        paused: bool,
        host_id: String,
        hostname: String,
        items: Vec<HistoryItem>,
        snippets: SnippetBundle,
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
    Deleted {
        deleted: bool,
    },
    Stats {
        summary: StatsSummary,
    },
    SecretList {
        secrets: Vec<SecretSummary>,
    },
    SecretSaved {
        secret: SecretSummary,
    },
    SecretAccessGranted {
        item: SecretItem,
        decision: String,
    },
    SecretAccessDenied {
        reason: String,
    },
    SecretAuditList {
        records: Vec<SecretAuditRecord>,
    },
    Ok,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    Ping,
    Toggle,
    Open {
        tab: String,
    },
    Close,
    ReloadConfig,
    PromptSecretApproval {
        request_id: String,
        secret_id: Ulid,
        secret_label: String,
        masked_preview: String,
        requester: String,
        reason: Option<String>,
    },
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiResponse {
    Pong,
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

pub fn default_ui_socket_path() -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir).join("kopipe-ui.sock");
    }
    PathBuf::from("/tmp/kopipe-ui.sock")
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
    send_request_with_timeout(socket_path, req, Duration::from_secs(5))
}

pub fn send_request_with_timeout(
    socket_path: &Path,
    req: &IpcRequest,
    timeout: Duration,
) -> Result<IpcResponse> {
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connect to kopipe daemon at {}", socket_path.display()))?;
    stream.set_read_timeout(Some(timeout))?;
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

const MAX_IPC_LINE_BYTES: u64 = 16 * 1024 * 1024;

fn read_bounded_line<R: Read>(stream: R) -> Result<Option<String>> {
    let mut reader = BufReader::new(stream.take(MAX_IPC_LINE_BYTES + 1));
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > MAX_IPC_LINE_BYTES && !line.ends_with('\n') {
        anyhow::bail!("IPC message exceeds maximum size ({MAX_IPC_LINE_BYTES} bytes)");
    }
    Ok(Some(line))
}

pub fn handle_connection<F>(mut stream: UnixStream, handler: F) -> Result<()>
where
    F: FnOnce(IpcRequest) -> IpcResponse,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(line) = read_bounded_line(stream.try_clone()?)? else {
        return Ok(());
    };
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

pub fn bind_ui_listener(socket_path: &Path) -> Result<UnixListener> {
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        if send_ui_command(socket_path, &UiCommand::Ping).is_ok() {
            anyhow::bail!(
                "kopipe UI server is already running at {}",
                socket_path.display()
            );
        }
        let _ = fs::remove_file(socket_path);
    }
    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("bind UI unix socket at {}", socket_path.display()))?;
    #[cfg(unix)]
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn send_ui_command(socket_path: &Path, cmd: &UiCommand) -> Result<UiResponse> {
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connect to kopipe UI server at {}", socket_path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;

    let mut line = serde_json::to_string(cmd)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line)?;
    let resp: UiResponse =
        serde_json::from_str(resp_line.trim()).context("decode UI IPC response")?;
    Ok(resp)
}

pub fn handle_ui_connection<F>(mut stream: UnixStream, handler: F) -> Result<()>
where
    F: FnOnce(UiCommand) -> UiResponse,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let Some(line) = read_bounded_line(stream.try_clone()?)? else {
        return Ok(());
    };
    let response = match serde_json::from_str::<UiCommand>(line.trim()) {
        Ok(cmd) => handler(cmd),
        Err(err) => UiResponse::Error {
            message: format!("invalid UI IPC command: {err}"),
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

    #[test]
    fn ui_control_socket_roundtrip_toggle_and_open() {
        let sock = std::env::temp_dir().join(format!("kopipe-ui-test-{}.sock", Ulid::new()));
        let listener = bind_ui_listener(&sock).expect("bind ui socket");

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().expect("accept");
                handle_ui_connection(stream, |cmd| match cmd {
                    UiCommand::Toggle => UiResponse::Ok,
                    UiCommand::Open { tab } if tab == "colors" => UiResponse::Ok,
                    _ => UiResponse::Error {
                        message: "unexpected".to_string(),
                    },
                })
                .expect("handle ui");
            }
        });

        assert_eq!(
            send_ui_command(&sock, &UiCommand::Toggle).expect("toggle"),
            UiResponse::Ok
        );
        assert_eq!(
            send_ui_command(
                &sock,
                &UiCommand::Open {
                    tab: "colors".to_string()
                }
            )
            .expect("open"),
            UiResponse::Ok
        );
        server.join().expect("join server");
        let _ = fs::remove_file(&sock);
    }
}
