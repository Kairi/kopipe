use anyhow::{Context, Result};
use kopipe_core::{
    HistoryItem, HistoryQuery, PasteStrategy, SecretAuditRecord, SecretItem, SecretSummary, Snippet,
    SnippetBundle, StatsSummary, WindowContext,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(windows)]
use std::net::{TcpListener, TcpStream};
#[cfg(unix)]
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
    ListTrash {
        limit: usize,
    },
    RestoreHistoryItem {
        id: Ulid,
    },
    PurgeHistoryItem {
        id: Ulid,
    },
    ClearUnpinned,
    PasteItem {
        id: Ulid,
        #[serde(default)]
        from_trash: bool,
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
    SetImageOcrText {
        id: Ulid,
        ocr_text: String,
    },
}

/// Only these public reasons may leave the watcher. Never forward backend errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecorderError {
    MissingDataControl,
    #[serde(other)]
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong,
    Status {
        paused: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recorder_error: Option<RecorderError>,
        history_count: u64,
        pinned_count: u64,
        sync_record_count: u64,
        host_id: String,
        hostname: String,
    },
    Bootstrap {
        paused: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recorder_error: Option<RecorderError>,
        host_id: String,
        hostname: String,
        items: Vec<HistoryItem>,
        #[serde(default)]
        trashed_items: Vec<HistoryItem>,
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
    DaemonStarted,
    RecorderStopped,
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

fn default_runtime_dir() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
            && !runtime_dir.is_empty()
        {
            return PathBuf::from(runtime_dir);
        }
        std::env::temp_dir()
    }
    #[cfg(windows)]
    {
        kopipe_core::default_data_dir().join("run")
    }
}

pub fn default_socket_path() -> PathBuf {
    default_runtime_dir().join("kopipe.sock")
}

pub fn default_ui_socket_path() -> PathBuf {
    default_runtime_dir().join("kopipe-ui.sock")
}

pub fn default_ui_pid_path() -> PathBuf {
    default_runtime_dir().join("kopipe-ui.pid")
}

pub struct IpcStream {
    #[cfg(unix)]
    inner: UnixStream,
    #[cfg(windows)]
    inner: TcpStream,
    #[cfg(windows)]
    expected_token: String,
}

pub struct IpcListener {
    #[cfg(unix)]
    inner: UnixListener,
    #[cfg(windows)]
    inner: TcpListener,
    #[cfg(windows)]
    token: String,
    #[cfg(windows)]
    endpoint_path: PathBuf,
}

#[cfg(windows)]
impl Drop for IpcListener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.endpoint_path);
    }
}

impl IpcListener {
    pub fn accept(&self) -> std::io::Result<IpcStream> {
        #[cfg(unix)]
        {
            let (stream, _) = self.inner.accept()?;
            Ok(IpcStream { inner: stream })
        }
        #[cfg(windows)]
        {
            let (stream, _) = self.inner.accept()?;
            Ok(IpcStream {
                inner: stream,
                expected_token: self.token.clone(),
            })
        }
    }

    pub fn incoming(&self) -> IpcIncoming<'_> {
        IpcIncoming { listener: self }
    }
}

pub struct IpcIncoming<'a> {
    listener: &'a IpcListener,
}

impl Iterator for IpcIncoming<'_> {
    type Item = std::io::Result<IpcStream>;

    fn next(&mut self) -> Option<Self::Item> {
        Some(self.listener.accept())
    }
}

#[cfg(windows)]
fn parse_windows_endpoint(path: &Path) -> Result<(String, String)> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("read kopipe IPC endpoint at {}", path.display()))?;
    let mut lines = raw.lines();
    let addr = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("missing IPC address in {}", path.display()))?;
    let token = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("missing IPC token in {}", path.display()))?;
    Ok((addr.to_string(), token.to_string()))
}

#[cfg(windows)]
fn bind_windows_endpoint(socket_path: &Path, label: &str) -> Result<IpcListener> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .with_context(|| format!("bind local {label} TCP listener"))?;
    let addr = listener.local_addr()?;
    let token = format!("{}{}", Ulid::new(), Ulid::new());
    let tmp_path = socket_path.with_extension(format!("tmp.{}", Ulid::new()));
    fs::write(&tmp_path, format!("{addr}\n{token}\n"))
        .with_context(|| format!("write temporary {label} endpoint {}", tmp_path.display()))?;
    fs::rename(&tmp_path, socket_path)
        .with_context(|| format!("publish {label} endpoint {}", socket_path.display()))?;
    Ok(IpcListener {
        inner: listener,
        token,
        endpoint_path: socket_path.to_path_buf(),
    })
}

pub fn bind_listener(socket_path: &Path) -> Result<IpcListener> {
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
    #[cfg(unix)]
    {
        let listener = UnixListener::bind(socket_path)
            .with_context(|| format!("bind unix socket at {}", socket_path.display()))?;
        fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
        Ok(IpcListener { inner: listener })
    }
    #[cfg(windows)]
    {
        bind_windows_endpoint(socket_path, "daemon")
    }
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardWriteError {
    Failed,
    Unconfirmed,
}

impl std::fmt::Display for ClipboardWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Failed => "could not write to the clipboard",
            Self::Unconfirmed => "clipboard write unconfirmed, check before retrying",
        })
    }
}

impl std::error::Error for ClipboardWriteError {}

/// Only fall back before sending. A lost reply may follow a successful write and auto-paste.
pub fn write_clipboard_or_local(
    socket_path: &Path,
    req: &IpcRequest,
    local: impl FnOnce() -> Result<()>,
) -> Result<(), ClipboardWriteError> {
    let Some(client) = connect_if_running(socket_path).map_err(|_| ClipboardWriteError::Failed)?
    else {
        return local().map_err(|_| ClipboardWriteError::Failed);
    };
    match exchange(client, req, REQUEST_TIMEOUT) {
        Ok(IpcResponse::Ok) => Ok(()),
        Ok(IpcResponse::Error { .. }) => Err(ClipboardWriteError::Failed),
        Ok(_) | Err(_) => Err(ClipboardWriteError::Unconfirmed),
    }
}

fn connect_if_running(socket_path: &Path) -> Result<Option<IpcStream>> {
    match connect_daemon(socket_path) {
        Ok(client) => Ok(Some(client)),
        Err(err) if daemon_absent(&err) => Ok(None),
        Err(err) => Err(err),
    }
}

fn daemon_absent(connect_error: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    connect_error.downcast_ref::<std::io::Error>().is_some_and(|io| {
        matches!(io.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
    })
}

/// Only `Ok(None)` permits a local retry. Once connected, a lost reply can
/// mean the daemon committed the change before the connection closed.
pub fn send_request_if_running(socket_path: &Path, req: &IpcRequest) -> Result<Option<IpcResponse>> {
    if !socket_path.try_exists()? {
        return Ok(None);
    }
    connect_if_running(socket_path)?
        .map(|client| exchange(client, req, REQUEST_TIMEOUT))
        .transpose()
}

pub fn send_request(socket_path: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    send_request_with_timeout(socket_path, req, REQUEST_TIMEOUT)
}

pub fn send_request_with_timeout(
    socket_path: &Path,
    req: &IpcRequest,
    timeout: Duration,
) -> Result<IpcResponse> {
    exchange(connect_daemon(socket_path)?, req, timeout)
}

fn connect_daemon(socket_path: &Path) -> Result<IpcStream> {
    #[cfg(unix)]
    {
        let inner = UnixStream::connect(socket_path)
            .with_context(|| format!("connect to kopipe daemon at {}", socket_path.display()))?;
        Ok(IpcStream { inner })
    }
    #[cfg(windows)]
    {
        let (addr, token) = parse_windows_endpoint(socket_path)?;
        let inner = TcpStream::connect(&addr)
            .with_context(|| format!("connect to kopipe daemon at {addr}"))?;
        Ok(IpcStream { inner, expected_token: token })
    }
}

fn exchange(client: IpcStream, req: &IpcRequest, timeout: Duration) -> Result<IpcResponse> {
    let mut stream = client.inner;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut line = String::new();
    #[cfg(windows)]
    {
        line.push_str(&client.expected_token);
        line.push('\n');
    }
    line.push_str(&serde_json::to_string(req)?);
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

pub const MAX_IPC_LINE_BYTES: u64 = 16 * 1024 * 1024;

fn read_bounded_line<R: BufRead>(reader: &mut R) -> Result<Option<String>> {
    let mut line = String::new();
    let n = reader.take(MAX_IPC_LINE_BYTES + 1).read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > MAX_IPC_LINE_BYTES && !line.ends_with('\n') {
        anyhow::bail!("IPC message exceeds maximum size ({MAX_IPC_LINE_BYTES} bytes)");
    }
    Ok(Some(line))
}

pub fn handle_connection<F>(mut stream: IpcStream, handler: F) -> Result<()>
where
    F: FnOnce(IpcRequest) -> IpcResponse,
{
    let _ = stream.inner.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.inner.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.inner.try_clone()?);
    #[cfg(windows)]
    {
        let Some(auth_line) = read_bounded_line(&mut reader)? else {
            return Ok(());
        };
        if auth_line.trim() != stream.expected_token {
            let mut out = serde_json::to_string(&IpcResponse::Error {
                message: "unauthorized IPC client".to_string(),
            })?;
            out.push('\n');
            stream.inner.write_all(out.as_bytes())?;
            stream.inner.flush()?;
            return Ok(());
        }
    }
    let Some(line) = read_bounded_line(&mut reader)? else {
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
    stream.inner.write_all(out.as_bytes())?;
    stream.inner.flush()?;
    Ok(())
}

pub fn bind_ui_listener(socket_path: &Path) -> Result<IpcListener> {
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
    #[cfg(unix)]
    {
        let listener = UnixListener::bind(socket_path)
            .with_context(|| format!("bind UI unix socket at {}", socket_path.display()))?;
        fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
        Ok(IpcListener { inner: listener })
    }
    #[cfg(windows)]
    {
        bind_windows_endpoint(socket_path, "UI")
    }
}

pub fn send_ui_command(socket_path: &Path, cmd: &UiCommand) -> Result<UiResponse> {
    #[cfg(unix)]
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connect to kopipe UI server at {}", socket_path.display()))?;
    #[cfg(windows)]
    let (mut stream, token) = {
        let (addr, token) = parse_windows_endpoint(socket_path)?;
        let stream = TcpStream::connect(&addr)
            .with_context(|| format!("connect to kopipe UI server at {addr}"))?;
        (stream, token)
    };
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;

    let mut line = String::new();
    #[cfg(windows)]
    {
        line.push_str(&token);
        line.push('\n');
    }
    line.push_str(&serde_json::to_string(cmd)?);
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

pub fn handle_ui_connection<F>(mut stream: IpcStream, handler: F) -> Result<()>
where
    F: FnOnce(UiCommand) -> UiResponse,
{
    let _ = stream.inner.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.inner.set_write_timeout(Some(Duration::from_secs(2)));
    let mut reader = BufReader::new(stream.inner.try_clone()?);
    #[cfg(windows)]
    {
        let Some(auth_line) = read_bounded_line(&mut reader)? else {
            return Ok(());
        };
        if auth_line.trim() != stream.expected_token {
            let mut out = serde_json::to_string(&UiResponse::Error {
                message: "unauthorized UI IPC client".to_string(),
            })?;
            out.push('\n');
            stream.inner.write_all(out.as_bytes())?;
            stream.inner.flush()?;
            return Ok(());
        }
    }
    let Some(line) = read_bounded_line(&mut reader)? else {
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
    stream.inner.write_all(out.as_bytes())?;
    stream.inner.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn recorder_failure_survives_status_and_bootstrap_without_changing_legacy_replies() {
        use serde_json::json;
        for mut reply in [
            json!({
                "type": "status", "paused": false, "host_id": "id", "hostname": "host",
                "history_count": 1, "pinned_count": 0, "sync_record_count": 0
            }),
            json!({
                "type": "bootstrap", "paused": true, "host_id": "id", "hostname": "host",
                "items": [], "trashed_items": [], "snippets": {"folders": [], "snippets": []}
            }),
        ] {
            let round_trip = |value| {
                serde_json::to_value(serde_json::from_value::<IpcResponse>(value).unwrap()).unwrap()
            };
            assert_eq!(round_trip(reply.clone()), reply);
            reply["recorder_error"] = json!("missing_data_control");
            assert_eq!(round_trip(reply.clone()), reply);
        }
    }

    #[test]
    fn older_paste_requests_only_access_active_history() {
        let req = serde_json::json!({
            "type": "paste_item",
            "id": Ulid::new(),
            "strategy": "copy_only",
            "target": null
        });
        assert!(matches!(
            serde_json::from_value::<IpcRequest>(req).unwrap(),
            IpcRequest::PasteItem { from_trash: false, .. }
        ));
    }

    #[test]
    fn daemon_rejects_legacy_bundle_access() {
        for request in [
            r#"{"type":"get_latest_context_bundle"}"#,
            r#"{"type":"create_context_bundle","name":"Draft","item_ids":[],"combined_text":"test"}"#,
        ] {
            assert!(serde_json::from_str::<IpcRequest>(request).is_err());
        }
    }

    #[test]
    fn only_missing_or_refused_connections_allow_local_writes() {
        use std::io::{Error, ErrorKind};
        let failed = |kind| anyhow::Error::new(Error::from(kind)).context("connect");
        assert!(!daemon_absent(&failed(ErrorKind::PermissionDenied)));
        assert!(!daemon_absent(&failed(ErrorKind::TimedOut)));
        assert!(!daemon_absent(&failed(ErrorKind::BrokenPipe)));
        assert!(daemon_absent(&failed(ErrorKind::ConnectionRefused)));
        assert!(daemon_absent(&failed(ErrorKind::NotFound)));
    }

    #[test]
    fn clipboard_writes_only_fall_back_before_sending() {
        let sock = std::env::temp_dir().join(format!("{}.sock", Ulid::new()));
        let req = IpcRequest::PasteText {
            text: "private".into(),
            strategy: PasteStrategy::Auto,
            target: None,
        };
        let mut local_writes = 0;
        let mut write = || write_clipboard_or_local(&sock, &req, || {
            local_writes += 1;
            Ok(())
        });
        assert_eq!(write(), Ok(()));
        let listener = bind_listener(&sock).unwrap();
        let server = thread::spawn(move || {
            for reply in [
                IpcResponse::Ok,
                IpcResponse::Error { message: "private".into() },
                IpcResponse::Pong,
            ] {
                handle_connection(listener.accept().unwrap(), |_| reply).unwrap();
            }
            let stream = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.inner);
            #[cfg(windows)]
            read_bounded_line(&mut reader).unwrap().unwrap();
            read_bounded_line(&mut reader).unwrap().unwrap();
            // Disconnect after consuming the request, without replying.
        });
        assert_eq!(write(), Ok(()));
        assert_eq!(write(), Err(ClipboardWriteError::Failed));
        assert_eq!(write(), Err(ClipboardWriteError::Unconfirmed));
        assert_eq!(write(), Err(ClipboardWriteError::Unconfirmed));
        assert_eq!(local_writes, 1);
        server.join().unwrap();
        let _ = fs::remove_file(&sock);
    }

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
            let stream = listener.accept().expect("accept");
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
                let stream = listener.accept().expect("accept");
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
