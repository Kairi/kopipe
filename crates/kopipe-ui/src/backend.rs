use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, HistoryQuery, KopipeConfig,
    PasteBackend, PasteStrategy, SecretSummary, Snippet, SnippetBundle, WindowContext,
};
use kopipe_ipc::{
    ClipboardWriteError, IpcRequest, IpcResponse, RecorderError, default_socket_path, send_request,
    send_request_if_running, write_clipboard_or_local,
};
use kopipe_platform::{
    PlatformWindowBackend, RecentFile, ShellHistoryEntry,
    scan_recent_files, scan_shell_history,
};
#[cfg(not(test))]
use kopipe_platform::PlatformClipboardBackend;
use kopipe_store::{BlobStore, Store};
use std::collections::BTreeMap;
use std::process::Command;
use ulid::Ulid;

// No headless test may alter the desktop clipboard or send a paste keystroke.
#[cfg(test)]
struct PlatformClipboardBackend;

#[cfg(test)]
thread_local! {
    pub(super) static CLIPBOARD_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl ClipboardBackend for PlatformClipboardBackend {
    fn set_content(&self, _: &ClipboardPayload) -> anyhow::Result<()> {
        CLIPBOARD_WRITES.set(CLIPBOARD_WRITES.get() + 1);
        anyhow::bail!("test clipboard locked")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonStatus {
    Live,
    Paused,
    Offline,
    Failed(RecorderError),
}

impl DaemonStatus {
    pub fn from_daemon(paused: bool, error: Option<RecorderError>) -> Self {
        match (error, paused) {
            (Some(error), _) => Self::Failed(error),
            (None, true) => Self::Paused,
            (None, false) => Self::Live,
        }
    }

    pub fn can_toggle(self) -> bool {
        matches!(self, Self::Live | Self::Paused)
    }
}

pub struct InitialData {
    pub status: DaemonStatus,
    pub host_id: String,
    pub hostname: String,
    pub items: Vec<HistoryItem>,
    pub snippets: SnippetBundle,
}

pub fn load_initial_data() -> InitialData {
    let sock = default_socket_path();
    if let Ok(IpcResponse::Bootstrap {
        paused,
        recorder_error,
        host_id,
        hostname,
        items,
        trashed_items: _, // Older daemons include only the newest deletions.
        snippets,
    }) = send_request(&sock, &IpcRequest::Bootstrap { history_limit: 500 })
    {
        return InitialData {
            status: DaemonStatus::from_daemon(paused, recorder_error),
            host_id,
            hostname,
            items,
            snippets,
        };
    }

    // Fallback: open local SQLite store once if daemon is offline or older.
    let query = HistoryQuery {
        limit: 500,
        ..Default::default()
    };
    if let Ok(store) = Store::open_default() {
        let host_id = store.host_id().to_string();
        let hostname = store.hostname().to_string();
        let items = store.search_history(&query).unwrap_or_default();
        let snippets = store.list_snippets("").unwrap_or(SnippetBundle {
            folders: Vec::new(),
            snippets: Vec::new(),
        });
        return InitialData {
            status: DaemonStatus::Offline,
            host_id,
            hostname,
            items,
            snippets,
        };
    }

    InitialData {
        status: DaemonStatus::Offline,
        host_id: String::new(),
        hostname: "local".to_string(),
        items: Vec::new(),
        snippets: SnippetBundle {
            folders: Vec::new(),
            snippets: Vec::new(),
        },
    }
}

pub fn load_recent_files() -> Vec<RecentFile> {
    let config = KopipeConfig::load_or_default();
    if !config.features.recent_files {
        return Vec::new();
    }
    scan_recent_files(&config.sources.recent_file_dirs, 80)
}

pub fn load_shell_history(config: &KopipeConfig) -> Vec<ShellHistoryEntry> {
    if !config.features.shell_history {
        return Vec::new();
    }
    scan_shell_history(config.sources.shell_history_limit)
}

pub fn load_secrets() -> Vec<SecretSummary> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::SecretList { secrets }) = send_request(
        &sock,
        &IpcRequest::ListSecrets {
            query: String::new(),
        },
    ) {
        return secrets;
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.list_secrets("").ok())
        .unwrap_or_default()
}

pub type ClipboardResult = Result<Option<LocalPaste>, ClipboardWriteError>;

/// A one-shot shortcut to send after the popup has released focus.
pub(super) struct LocalPaste {
    target: Option<WindowContext>,
    strategy: PasteStrategy,
}

impl LocalPaste {
    pub(super) fn send(self) {
        let backend = PlatformWindowBackend::new(KopipeConfig::load_or_default());
        if backend.paste_into(self.target.as_ref(), self.strategy).is_err() {
            eprintln!("kopipe: copied to the clipboard, but auto-paste failed");
        }
    }
}

pub fn copy_secret(
    id: Ulid,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let req = IpcRequest::CopySecret { id, strategy, target };
    write_clipboard_or_local(&default_socket_path(), &req, || {
        let item = Store::open_default()?.get_secret_item(id)?
            .ok_or_else(|| anyhow::anyhow!("secret unavailable"))?;
        PlatformClipboardBackend.set_content(&ClipboardPayload::text(item.secret_value))
    })
    .map(|()| None)
}

pub fn toggle_secret_pin(id: Ulid) -> Option<bool> {
    change_pin(IpcRequest::ToggleSecretPin { id }, |store| store.toggle_secret_pin(id))
}

pub fn delete_secret(id: Ulid) -> bool {
    change_deletion(IpcRequest::DeleteSecret { id }, |store| store.delete_secret(id))
}

pub fn submit_secret_approval(request_id: String, decision: &str) {
    let sock = default_socket_path();
    let _ = send_request(
        &sock,
        &IpcRequest::SubmitSecretApproval {
            request_id,
            decision: decision.to_string(),
        },
    );
}

pub fn save_and_reload_config(config: &KopipeConfig) -> anyhow::Result<()> {
    config.save()?;
    let sock = default_socket_path();
    let _ = send_request(&sock, &IpcRequest::ReloadConfig);
    Ok(())
}

pub fn open_config_file() {
    let path = kopipe_core::default_config_path();
    if !path.exists() {
        let _ = KopipeConfig::default().save();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(&path).spawn();
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(&path)
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let _ = Command::new("xdg-open").arg(&path).spawn();
}

pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

pub fn recording_status() -> DaemonStatus {
    match send_request(&default_socket_path(), &IpcRequest::Status) {
        Ok(IpcResponse::Status { paused, recorder_error, .. }) => {
            DaemonStatus::from_daemon(paused, recorder_error)
        }
        _ => DaemonStatus::Offline,
    }
}

pub fn recent_history() -> Vec<HistoryItem> {
    Store::open_default()
        .and_then(|store| store.search_history(&HistoryQuery { limit: 500, ..Default::default() }))
        .unwrap_or_default()
}

pub fn toggle_daemon_pause(current: DaemonStatus) -> Option<DaemonStatus> {
    let (request, next) = match current {
        DaemonStatus::Paused => (IpcRequest::Resume, DaemonStatus::Live),
        DaemonStatus::Live => (IpcRequest::Pause, DaemonStatus::Paused),
        DaemonStatus::Offline | DaemonStatus::Failed(_) => return None,
    };
    matches!(
        send_request(&default_socket_path(), &request),
        Ok(IpcResponse::Ok)
    ).then_some(next)
}

pub fn reveal_secret_value(id: Ulid) -> Option<String> {
    Store::open_default()
        .ok()
        .and_then(|s| s.get_secret_item(id).ok().flatten())
        .map(|item| item.secret_value)
}

#[derive(Debug, Clone)]
pub struct UrlMetadata {
    pub title: Option<String>,
    pub description: Option<String>,
}

pub fn fetch_url_metadata(url: &str) -> Option<UrlMetadata> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--globoff",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--max-time",
            "3",
            "--range",
            "0-65535",
            "-A",
            "kopipe/1.0",
            trimmed,
        ])
        .output()
        .ok()?;
    if out.stdout.is_empty() {
        return None;
    }
    let html = String::from_utf8_lossy(&out.stdout);
    let title = extract_html_title(&html);
    let description = extract_meta_description(&html);
    if title.is_none() && description.is_none() {
        return None;
    }
    Some(UrlMetadata { title, description })
}

fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let gt = lower[start..].find('>')? + start + 1;
    let end = lower[gt..].find("</title>")? + gt;
    let raw = html[gt..end].trim();
    let cleaned = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let collapsed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

fn extract_meta_description(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    for needle in ["name=\"description\"", "property=\"og:description\""] {
        if let Some(pos) = lower.find(needle) {
            let tag_start = lower[..pos].rfind('<').unwrap_or(pos);
            let tag_end = lower[pos..].find('>').map(|o| pos + o).unwrap_or(html.len());
            let tag = &html[tag_start..tag_end];
            let tag_lower = &lower[tag_start..tag_end];
            if let Some(cpos) = tag_lower.find("content=") {
                let rest = &tag[cpos + 8..];
                let quote = rest.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &rest[1..];
                    if let Some(end_q) = inner.find(quote) {
                        let val = inner[..end_q].trim();
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn ocr_image_file(path: &std::path::Path) -> anyhow::Result<String> {
    let try_run = |lang: &str| {
        Command::new("tesseract")
            .arg(path)
            .arg("stdout")
            .args(["-l", lang])
            .output()
    };
    let out = match try_run("jpn+eng") {
        Ok(o) if o.status.success() => o,
        _ => try_run("eng").map_err(|e| {
            anyhow::anyhow!("tesseract not found (install tesseract-ocr to enable OCR): {e}")
        })?,
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("tesseract failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn toggle_pin(id: Ulid) -> Option<bool> {
    change_pin(IpcRequest::TogglePin { id }, |store| store.toggle_pin(id))
}

fn change_pin(
    request: IpcRequest,
    local: impl FnOnce(&Store) -> anyhow::Result<Option<bool>>,
) -> Option<bool> {
    match send_request_if_running(&default_socket_path(), &request) {
        Ok(Some(IpcResponse::PinState { pinned })) => Some(pinned),
        Ok(None) => local(&Store::open_default().ok()?).ok().flatten(),
        _ => None,
    }
}

fn change_deletion(
    request: IpcRequest,
    local: impl FnOnce(&Store) -> anyhow::Result<bool>,
) -> bool {
    match send_request_if_running(&default_socket_path(), &request) {
        Ok(Some(IpcResponse::Deleted { deleted })) => deleted,
        Ok(None) => Store::open_default().and_then(|store| local(&store)).unwrap_or(false),
        _ => false,
    }
}

pub fn delete_history_item(id: Ulid) -> bool {
    change_deletion(IpcRequest::Delete { id }, |store| store.soft_delete(id))
}

pub fn restore_history_item(id: Ulid) -> bool {
    change_deletion(IpcRequest::RestoreHistoryItem { id }, |store| store.restore_history_item(id))
}

pub fn purge_history_item(id: Ulid) -> bool {
    change_deletion(IpcRequest::PurgeHistoryItem { id }, |store| store.purge_history_item(id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySaveError {
    Empty,
    BundleReference,
    Sensitive,
    Excluded,
    Unavailable,
}

fn validate_history_text(text: &str) -> Result<(KopipeConfig, Store, String), HistorySaveError> {
    if text.trim().is_empty() {
        return Err(HistorySaveError::Empty);
    }
    if kopipe_core::contains_bundle_reference(text) {
        return Err(HistorySaveError::BundleReference);
    }
    let config = KopipeConfig::load().map_err(|_| HistorySaveError::Unavailable)?;
    if kopipe_core::contains_secret(text, &config.privacy) {
        return Err(HistorySaveError::Sensitive);
    }
    let store = Store::open_default().map_err(|_| HistorySaveError::Unavailable)?;
    let hash = kopipe_core::history_text_hash(text);
    if store.has_active_secret_hash(&hash, config.privacy.secret_detection)
        .map_err(|_| HistorySaveError::Unavailable)?
    {
        return Err(HistorySaveError::Sensitive);
    }
    Ok((config, store, hash))
}

pub fn update_history_text(id: Ulid, text: String) -> Result<HistoryItem, HistorySaveError> {
    let (config, store, _) = validate_history_text(&text)?;
    let original = store.get_history_item(id)
        .map_err(|_| HistorySaveError::Unavailable)?
        .ok_or(HistorySaveError::Unavailable)?;
    if original.source_app.as_deref().is_some_and(|app| config.is_app_excluded(app))
        || kopipe_core::has_sensitive_mime_hint(&original.mime_types)
    {
        return Err(HistorySaveError::Excluded);
    }
    let request = IpcRequest::UpdateHistoryText { id, text: text.clone() };
    match send_request_if_running(&default_socket_path(), &request) {
        Ok(Some(IpcResponse::HistoryUpdated { item })) => Ok(item),
        Ok(None) => store.update_history_text(id, text)
            .map_err(|_| HistorySaveError::Unavailable)?
            .ok_or(HistorySaveError::Unavailable),
        _ => Err(HistorySaveError::Unavailable),
    }
}

pub fn upsert_snippet(
    folder_name: Option<String>,
    title: String,
    body: String,
) -> Option<Snippet> {
    let sock = default_socket_path();
    let req = IpcRequest::UpsertSnippet {
        id: None,
        folder_name: folder_name.clone(),
        title: title.clone(),
        body: body.clone(),
        shortcut_keyword: None,
    };
    match send_request_if_running(&sock, &req) {
        Ok(Some(IpcResponse::SnippetSaved { snippet })) => Some(snippet),
        Ok(None) => Store::open_default().ok()?
            .upsert_snippet(None, folder_name.as_deref(), title, body, None).ok(),
        _ => None,
    }
}

pub fn delete_snippet(id: Ulid) -> bool {
    change_deletion(IpcRequest::DeleteSnippet { id }, |store| store.delete_snippet(id))
}

pub fn reload_snippets() -> SnippetBundle {
    let sock = default_socket_path();
    if let Ok(IpcResponse::SnippetList { bundle }) = send_request(
        &sock,
        &IpcRequest::ListSnippets {
            query: String::new(),
        },
    ) {
        return bundle;
    }
    Store::open_default()
        .and_then(|s| s.list_snippets(""))
        .unwrap_or(SnippetBundle {
            folders: Vec::new(),
            snippets: Vec::new(),
        })
}

pub fn mark_snippet_used(id: Ulid) {
    let sock = default_socket_path();
    if let Ok(None) = send_request_if_running(&sock, &IpcRequest::MarkSnippetUsed { id })
        && let Ok(store) = Store::open_default()
    {
        let _ = store.mark_snippet_used(id);
    }
}

fn write_for_paste(
    request: &IpcRequest,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    write_local: impl FnOnce() -> anyhow::Result<()>,
) -> ClipboardResult {
    // The daemon sends its own shortcut. Only its pre-send fallback can schedule one here.
    let mut paste = None;
    write_clipboard_or_local(&default_socket_path(), request, || {
        write_local()?;
        if strategy != PasteStrategy::CopyOnly {
            paste = Some(LocalPaste { target, strategy });
        }
        Ok(())
    })?;
    Ok(paste)
}

pub fn paste_item(
    item: &HistoryItem,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let req = IpcRequest::PasteItem {
        id: item.id,
        from_trash: item.deleted_at_ms.is_some(),
        strategy,
        target: target.clone(),
    };
    write_for_paste(&req, strategy, target, || {
        let mut entries = BTreeMap::new();
        match item.kind {
            ContentKind::Image => {
                if let Some(hash) = item.blob_hash.as_deref()
                    && let Ok(blobs) = BlobStore::open(kopipe_core::default_data_dir().join("blobs"))
                    && let Ok(Some(bytes)) = blobs.get(hash)
                    && !bytes.is_empty()
                {
                    let mime = item
                        .mime_types
                        .iter()
                        .find(|m| m.starts_with("image/"))
                        .cloned()
                        .unwrap_or_else(|| "image/png".to_string());
                    entries.insert(mime, bytes);
                }
            }
            ContentKind::File => {
                if let Some(text) = item.text_content.as_deref() {
                    entries.insert("text/uri-list".to_string(), text.as_bytes().to_vec());
                }
            }
            _ => {
                if let Some(text) = item.text_content.as_deref() {
                    entries.insert(
                        "text/plain;charset=utf-8".to_string(),
                        text.as_bytes().to_vec(),
                    );
                }
            }
        }
        if entries.is_empty() {
            anyhow::bail!("clipboard payload unavailable");
        }
        PlatformClipboardBackend.set_content(&ClipboardPayload { entries })
    })
}

pub fn paste_text(
    text: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let req = IpcRequest::PasteText {
        text: text.clone(),
        strategy,
        target: target.clone(),
    };
    write_for_paste(&req, strategy, target, || {
        PlatformClipboardBackend.set_content(&ClipboardPayload::text(text))
    })
}

pub fn paste_file_uri(
    file_uri: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let req = IpcRequest::PasteFileUri {
        file_uri: file_uri.clone(),
        strategy,
        target: target.clone(),
    };
    write_for_paste(&req, strategy, target, || {
        let mut entries = BTreeMap::new();
        entries.insert("text/uri-list".to_string(), file_uri.as_bytes().to_vec());
        PlatformClipboardBackend.set_content(&ClipboardPayload { entries })
    })
}

pub fn spawn_color_picker_and_reopen() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .args(["pick-color", "--reopen-ui"])
            .spawn();
    }
}

/// Spawn screen region OCR grabber to copy unselectable text from anywhere on screen.
pub fn spawn_unselectable_text_grabber() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("ocr").spawn();
    }
}


pub fn save_image_ocr_text(id: Ulid, ocr_text: String) {
    let sock = default_socket_path();
    let req = IpcRequest::SetImageOcrText {
        id,
        ocr_text: ocr_text.clone(),
    };
    if let Ok(None) = send_request_if_running(&sock, &req)
        && let Ok(store) = Store::open_default()
    {
        let _ = store.set_image_ocr_text(id, &ocr_text);
    }
}

pub fn add_history_text(text: String, source_app: &str) -> Result<HistoryItem, HistorySaveError> {
    let (config, store, content_hash) = validate_history_text(&text)?;
    if config.is_app_excluded(source_app) {
        return Err(HistorySaveError::Excluded);
    }
    let kind = kopipe_core::classify_text(text.trim());
    let byte_size = text.len() as u64;
    let entry = kopipe_core::NewHistoryEntry {
        source: Some(WindowContext {
            address: None,
            app_class: source_app.to_string(),
            title: "Manual Entry".to_string(),
        }),
        kind,
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        text_content: Some(text),
        blob_bytes: None,
        image_width: None,
        image_height: None,
        content_hash,
        byte_size,
    };
    store.record_history(entry)
        .map_err(|_| HistorySaveError::Unavailable)
}

pub fn add_secret(label: String, value: String) -> Option<SecretSummary> {
    let sock = default_socket_path();
    let req = IpcRequest::AddSecret {
        label: label.clone(),
        value: value.clone(),
        source_app: Some("kopipe-ui".to_string()),
    };
    match send_request_if_running(&sock, &req) {
        Ok(Some(IpcResponse::SecretSaved { secret })) => Some(secret),
        Ok(None) => {
            let ttl = KopipeConfig::load_or_default().privacy.secret_ttl_hours;
            Store::open_default().ok()?
                .record_secret(label, "manual".to_string(), value, Some("kopipe-ui".to_string()), ttl)
                .ok()
        }
        _ => None,
    }
}

pub fn paste_image_file(
    png_path: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    save_to_history: bool,
) -> ClipboardResult {
    let req = IpcRequest::PasteImageFile {
        png_path: png_path.clone(),
        strategy,
        target: target.clone(),
        save_to_history,
    };
    write_for_paste(&req, strategy, target, || {
        let bytes = std::fs::read(&png_path)?;
        anyhow::ensure!(!bytes.is_empty(), "empty image");
        let mut entries = BTreeMap::new();
        entries.insert("image/png".to_string(), bytes);
        PlatformClipboardBackend.set_content(&ClipboardPayload { entries })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_tests::TempKopipeEnv;

    #[test]
    fn only_a_successful_local_paste_returns_a_deferred_shortcut() {
        let _env = TempKopipeEnv::new("paste");
        let target = Some(WindowContext {
            address: Some("42".into()),
            app_class: "editor".into(),
            title: "sample".into(),
        });
        let mut writes = 0;
        let mut write = |strategy| {
            let request = IpcRequest::PasteText {
                text: "sample".into(),
                strategy,
                target: target.clone(),
            };
            write_for_paste(&request, strategy, target.clone(), || {
                writes += 1;
                Ok(())
            })
        };
        let paste = write(PasteStrategy::CtrlShiftV).unwrap().unwrap();
        assert_eq!(paste.target, target);
        assert_eq!(paste.strategy, PasteStrategy::CtrlShiftV);
        assert!(write(PasteStrategy::CopyOnly).unwrap().is_none());
        assert_eq!(writes, 2);
        // The headless clipboard rejects writes. Never paste previous content.
        assert!(matches!(
            paste_text("sample".into(), PasteStrategy::Auto, target),
            Err(ClipboardWriteError::Failed)
        ));
    }

    #[test]
    fn daemon_writes_never_return_a_local_shortcut() {
        let _env = TempKopipeEnv::new("ipc");
        let listener = kopipe_ipc::bind_listener(&default_socket_path()).unwrap();
        let daemon = std::thread::spawn(move || {
            for reply in [IpcResponse::Ok, IpcResponse::Pong] {
                kopipe_ipc::handle_connection(listener.accept().unwrap(), |_| reply).unwrap();
            }
        });
        let write = || paste_text("sample".into(), PasteStrategy::Auto, None);
        assert!(write().unwrap().is_none());
        assert!(matches!(write(), Err(ClipboardWriteError::Unconfirmed)));
        daemon.join().unwrap();
    }
}

#[cfg(test)]
mod mutations;
