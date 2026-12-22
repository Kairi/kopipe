use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, HistoryQuery, KopipeConfig,
    PasteBackend, PasteStrategy, SecretSummary, Snippet, SnippetBundle, WindowContext,
};
use kopipe_ipc::{
    ClipboardWriteError, IpcRequest, IpcResponse, default_socket_path, send_request,
    write_clipboard_or_local,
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
impl ClipboardBackend for PlatformClipboardBackend {
    fn set_content(&self, _: &ClipboardPayload) -> anyhow::Result<()> {
        anyhow::bail!("test clipboard locked")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonStatus {
    Live,
    Paused,
    Offline,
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
        host_id,
        hostname,
        items,
        trashed_items: _, // Older daemons include only the newest deletions.
        snippets,
    }) = send_request(&sock, &IpcRequest::Bootstrap { history_limit: 500 })
    {
        return InitialData {
            status: if paused {
                DaemonStatus::Paused
            } else {
                DaemonStatus::Live
            },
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

pub type ClipboardResult = Result<(), ClipboardWriteError>;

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
}

pub fn toggle_secret_pin(id: Ulid) -> Option<bool> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::PinState { pinned }) =
        send_request(&sock, &IpcRequest::ToggleSecretPin { id })
    {
        return Some(pinned);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.toggle_secret_pin(id).ok().flatten())
}

pub fn delete_secret(id: Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::DeleteSecret { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.delete_secret(id);
    }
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
        Ok(IpcResponse::Status { paused: true, .. }) => DaemonStatus::Paused,
        Ok(IpcResponse::Status { .. }) => DaemonStatus::Live,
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
        DaemonStatus::Offline => return None,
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
    let sock = default_socket_path();
    if let Ok(IpcResponse::PinState { pinned }) =
        send_request(&sock, &IpcRequest::TogglePin { id })
    {
        return Some(pinned);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.toggle_pin(id).ok().flatten())
}

fn change_history(
    request: IpcRequest,
    local: impl FnOnce(&Store) -> anyhow::Result<bool>,
) -> bool {
    let socket = default_socket_path();
    if !matches!(socket.try_exists(), Ok(false)) {
        let result = send_request(&socket, &request);
        if let Ok(IpcResponse::Deleted { deleted }) = result {
            return deleted;
        }
        if !can_run_locally(result) {
            return false;
        }
    }
    Store::open_default()
        .and_then(|store| local(&store))
        .unwrap_or(false)
}

pub fn delete_history_item(id: Ulid) -> bool {
    change_history(IpcRequest::Delete { id }, |store| store.soft_delete(id))
}

pub fn restore_history_item(id: Ulid) -> bool {
    change_history(IpcRequest::RestoreHistoryItem { id }, |store| store.restore_history_item(id))
}

pub fn purge_history_item(id: Ulid) -> bool {
    change_history(IpcRequest::PurgeHistoryItem { id }, |store| store.purge_history_item(id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySaveError {
    Empty,
    BundleReference,
    Sensitive,
    Excluded,
    Unavailable,
}

fn validate_history_text(text: &str) -> Result<KopipeConfig, HistorySaveError> {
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
    Ok(config)
}

pub fn update_history_text(id: Ulid, text: String) -> Result<HistoryItem, HistorySaveError> {
    let config = validate_history_text(&text)?;
    let store = Store::open_default().map_err(|_| HistorySaveError::Unavailable)?;
    let original = store.get_history_item(id)
        .map_err(|_| HistorySaveError::Unavailable)?
        .ok_or(HistorySaveError::Unavailable)?;
    if original.source_app.as_deref().is_some_and(|app| config.is_app_excluded(app))
        || kopipe_core::has_sensitive_mime_hint(&original.mime_types)
    {
        return Err(HistorySaveError::Excluded);
    }
    let socket = default_socket_path();
    if !matches!(socket.try_exists(), Ok(false)) {
        let response = send_request(&socket, &IpcRequest::UpdateHistoryText { id, text: text.clone() });
        if let Ok(IpcResponse::HistoryUpdated { item }) = response {
            return Ok(item);
        }
        if !can_run_locally(response) {
            return Err(HistorySaveError::Unavailable);
        }
    }
    store.update_history_text(id, text)
        .map_err(|_| HistorySaveError::Unavailable)?
        .ok_or(HistorySaveError::Unavailable)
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
    if let Ok(IpcResponse::SnippetSaved { snippet }) = send_request(&sock, &req) {
        return Some(snippet);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.upsert_snippet(None, folder_name.as_deref(), title, body, None).ok())
}

pub fn delete_snippet(id: Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::DeleteSnippet { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.delete_snippet(id);
    }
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
    if send_request(&sock, &IpcRequest::MarkSnippetUsed { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.mark_snippet_used(id);
    }
}

fn can_run_locally(response: anyhow::Result<IpcResponse>) -> bool {
    use std::io::ErrorKind;
    response.is_err_and(|err| {
        err.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(io.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
        })
    })
}

fn paste_after_write(
    write: anyhow::Result<()>,
    strategy: PasteStrategy,
    paste: impl FnOnce(),
) -> anyhow::Result<()> {
    write?;
    if strategy != PasteStrategy::CopyOnly {
        paste();
    }
    Ok(())
}

fn local_paste(
    payload: ClipboardPayload,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> anyhow::Result<()> {
    let write = PlatformClipboardBackend.set_content(&payload);
    paste_after_write(write, strategy, || {
        let backend = PlatformWindowBackend::new(KopipeConfig::load_or_default());
        let _ = backend.paste_into(target.as_ref(), strategy);
    })
}

pub fn paste_item(
    item: &HistoryItem,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let sock = default_socket_path();
    let req = IpcRequest::PasteItem {
        id: item.id,
        from_trash: item.deleted_at_ms.is_some(),
        strategy,
        target: target.clone(),
    };
    write_clipboard_or_local(&sock, &req, || {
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
        local_paste(ClipboardPayload { entries }, strategy, target)
    })
}

pub fn paste_text(
    text: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let sock = default_socket_path();
    let req = IpcRequest::PasteText {
        text: text.clone(),
        strategy,
        target: target.clone(),
    };
    write_clipboard_or_local(&sock, &req, || {
        local_paste(ClipboardPayload::text(text), strategy, target)
    })
}

pub fn paste_file_uri(
    file_uri: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let sock = default_socket_path();
    let req = IpcRequest::PasteFileUri {
        file_uri: file_uri.clone(),
        strategy,
        target: target.clone(),
    };
    write_clipboard_or_local(&sock, &req, || {
        let mut entries = BTreeMap::new();
        entries.insert("text/uri-list".to_string(), file_uri.as_bytes().to_vec());
        local_paste(ClipboardPayload { entries }, strategy, target)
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
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.set_image_ocr_text(id, &ocr_text);
    }
}

pub fn add_history_text(text: String, source_app: &str) -> Result<HistoryItem, HistorySaveError> {
    let config = validate_history_text(&text)?;
    if config.is_app_excluded(source_app) {
        return Err(HistorySaveError::Excluded);
    }
    let kind = kopipe_core::classify_text(text.trim());
    let content_hash = ClipboardPayload::text(&text).content_hash();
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
    Store::open_default()
        .and_then(|store| store.record_history(entry))
        .map_err(|_| HistorySaveError::Unavailable)
}

pub fn add_secret(label: String, value: String) -> Option<SecretSummary> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::SecretSaved { secret }) = send_request(
        &sock,
        &IpcRequest::AddSecret {
            label: label.clone(),
            value: value.clone(),
            source_app: Some("kopipe-ui".to_string()),
        },
    ) {
        return Some(secret);
    }
    let ttl = KopipeConfig::load_or_default().privacy.secret_ttl_hours;
    Store::open_default()
        .ok()?
        .record_secret(label, "manual".to_string(), value, Some("kopipe-ui".to_string()), ttl)
        .ok()
}

pub fn paste_image_file(
    png_path: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    save_to_history: bool,
) -> ClipboardResult {
    let sock = default_socket_path();
    let req = IpcRequest::PasteImageFile {
        png_path: png_path.clone(),
        strategy,
        target: target.clone(),
        save_to_history,
    };
    write_clipboard_or_local(&sock, &req, || {
        let bytes = std::fs::read(&png_path)?;
        anyhow::ensure!(!bytes.is_empty(), "empty image");
        let mut entries = BTreeMap::new();
        entries.insert("image/png".to_string(), bytes);
        local_paste(ClipboardPayload { entries }, strategy, target)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn never_paste_previous_clipboard_content_after_a_failed_write() {
        let mut sent = 0;
        let mut send = || sent += 1;
        assert!(paste_after_write(
            Err(anyhow::anyhow!("clipboard locked")),
            PasteStrategy::Auto,
            &mut send,
        ).is_err());
        paste_after_write(Ok(()), PasteStrategy::CopyOnly, &mut send).unwrap();
        paste_after_write(Ok(()), PasteStrategy::Auto, &mut send).unwrap();
        assert_eq!(sent, 1);
    }

    #[test]
    fn never_repeat_a_rejected_or_possibly_delivered_paste() {
        assert!(!can_run_locally(Ok(IpcResponse::Ok)));
        assert!(!can_run_locally(Ok(IpcResponse::Error {
            message: "deleted".into(),
        })));
        let failed = |kind| Err(anyhow::Error::new(Error::from(kind)).context("IPC"));
        assert!(!can_run_locally(failed(ErrorKind::TimedOut)));
        assert!(!can_run_locally(failed(ErrorKind::BrokenPipe)));
        assert!(can_run_locally(failed(ErrorKind::ConnectionRefused)));
        assert!(can_run_locally(failed(ErrorKind::NotFound)));
    }
}
