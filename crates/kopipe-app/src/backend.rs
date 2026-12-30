use anyhow::Context as _;
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, FolderEdit, GlobalShortcutsInspection, HistoryItem,
    KopipeConfig, PasteStep, PasteStrategy, SecretSummary, ShortcutsConfig, Snippet, SnippetBundle,
    UiLanguage, WindowContext,
};
use kopipe_ipc::{
    ClipboardWriteError, IpcRequest, IpcResponse, RecorderError, default_socket_path, send_request,
    send_request_if_running, write_clipboard_or_local,
};
use kopipe_platform::{
    PlatformWindowBackend, RecentFile, ShellHistoryEntry, paste_in_order,
    scan_recent_files, scan_shell_history,
};
#[cfg(not(any(test, feature = "test-support")))]
use kopipe_platform::PlatformClipboardBackend;
use kopipe_store::Store;
use std::process::{Child, Command};
use ulid::Ulid;

// No headless test may alter the desktop clipboard or send a paste keystroke.
#[cfg(any(test, feature = "test-support"))]
struct PlatformClipboardBackend;

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    pub static CLIPBOARD_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub static OPENED_URLS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "test-support"))]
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
    pub hostname: String,
    pub items: Vec<HistoryItem>,
    pub snippets: SnippetBundle,
}

pub const HISTORY_PAGE: usize = 500;

pub fn load_initial_data() -> InitialData {
    let sock = default_socket_path();
    if let Ok(IpcResponse::Bootstrap {
        paused,
        recorder_error,
        host_id: _,
        hostname,
        items,
        trashed_items: _, // Older daemons include only the newest deletions.
        snippets,
    }) = send_request(&sock, &IpcRequest::Bootstrap { history_limit: HISTORY_PAGE })
    {
        return InitialData {
            status: DaemonStatus::from_daemon(paused, recorder_error),
            hostname,
            items,
            snippets,
        };
    }

    // Fallback: open local SQLite store once if daemon is offline or older.
    if let Ok(store) = Store::open_default() {
        let hostname = store.hostname().to_string();
        let items = store.popup_history(HISTORY_PAGE).unwrap_or_default();
        let snippets = store.list_snippets("").unwrap_or(SnippetBundle {
            folders: Vec::new(),
            snippets: Vec::new(),
        });
        return InitialData {
            status: DaemonStatus::Offline,
            hostname,
            items,
            snippets,
        };
    }

    InitialData {
        status: DaemonStatus::Offline,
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
pub struct LocalPaste {
    target: Option<WindowContext>,
    strategy: PasteStrategy,
    rest: Vec<ClipboardPayload>,
}

impl LocalPaste {
    pub fn send(self) {
        let window = PlatformWindowBackend::new(KopipeConfig::load_or_default());
        let write = |payload| PlatformClipboardBackend.set_content(&payload);
        if paste_in_order(&window, self.target.as_ref(), self.strategy, self.rest, write).is_err() {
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

pub fn submit_secret_approval(request_id: String, decision: &str) -> anyhow::Result<()> {
    let decision = decision.to_string();
    send_request(&default_socket_path(), &IpcRequest::SubmitSecretApproval { request_id, decision }).map(drop)
}

pub fn inspect_global_shortcuts(keys: &ShortcutsConfig) -> GlobalShortcutsInspection {
    #[cfg(any(test, feature = "test-support"))]
    {
        let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
        let cfg_dir = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let hypr_file = cfg_dir.join("hypr/hyprland.lua").is_file()
            || cfg_dir.join("hypr/hyprland.conf").is_file();
        let sway_file = cfg_dir.join("sway/config").is_file();
        let (desktop, manages_shortcuts) = if hypr_file {
            (kopipe_core::DesktopKind::Hyprland, true)
        } else if sway_file {
            (kopipe_core::DesktopKind::Sway, true)
        } else {
            (kopipe_core::DesktopKind::Hyprland, false)
        };
        kopipe_core::GlobalShortcutsInspection {
            desktop,
            manages_shortcuts,
            toggle: kopipe_core::ShortcutSlotStatus {
                bound: manages_shortcuts && !keys.toggle.is_off(),
                conflict: None,
            },
            toggle_details: kopipe_core::ShortcutSlotStatus {
                bound: manages_shortcuts && !keys.toggle_details.is_off(),
                conflict: None,
            },
            toggle_command: "kopipe toggle".to_owned(),
            details_command: "kopipe toggle --details".to_owned(),
            note: None,
        }
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        kopipe_platform::inspect_global_shortcuts(keys)
    }
}

/// Saves `config`, which was made from `before`, keeping compositor backups until TOML save succeeds.
pub fn save_and_reload_config(before: &KopipeConfig, config: &KopipeConfig) -> anyhow::Result<()> {
    save_and_reload_config_with_options(before, config, false)
}

/// Saves `config`, optionally forcing compositor shortcut re-installation even if `before.shortcuts == config.shortcuts`.
pub fn save_and_reload_config_with_options(
    before: &KopipeConfig,
    config: &KopipeConfig,
    force_install_shortcuts: bool,
) -> anyhow::Result<()> {
    config.keybindings.validate()?;
    // The UI falls back to defaults when the file has a typo, and its copy is old after an edit
    // by hand. Never save over either.
    anyhow::ensure!(
        KopipeConfig::load()? == *before,
        "config.toml was changed elsewhere. Reopen kopipe and try again."
    );
    kopipe_platform::change_shortcuts_and_save(
        &before.shortcuts,
        &config.shortcuts,
        force_install_shortcuts,
        || config.save(),
    )?;
    let sock = default_socket_path();
    let _ = send_request(&sock, &IpcRequest::ReloadConfig);
    Ok(())
}

pub fn open_config_file() {
    let path = kopipe_core::default_config_path();
    if !path.exists() {
        let _ = KopipeConfig::default().save();
    }
    let _ = open_url(path);
}

fn open_url(url: impl AsRef<std::ffi::OsStr>) -> std::io::Result<Child> {
    let url = url.as_ref();
    #[cfg(target_os = "macos")]
    return Command::new("open").arg(url).spawn();
    // Not `cmd /C start`: cmd would run whatever follows an `&` in the URL.
    #[cfg(target_os = "windows")]
    return Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(url).spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    return Command::new("xdg-open").arg(url).spawn();
}

pub fn open_urls(urls: Vec<String>) {
    #[cfg(any(test, feature = "test-support"))]
    OPENED_URLS.set(urls);
    #[cfg(not(any(test, feature = "test-support")))]
    std::thread::spawn(move || {
        use std::time::{Duration, Instant};
        for url in urls {
            let Ok(mut opener) = open_url(url) else { return };
            // A browser that is still starting can refuse the next address. The
            // opener itself can run as long as that browser, so stop waiting then.
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(1) && matches!(opener.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    });
}

pub fn recording_status() -> DaemonStatus {
    match send_request(&default_socket_path(), &IpcRequest::Status) {
        Ok(IpcResponse::Status { paused, recorder_error, .. }) => {
            DaemonStatus::from_daemon(paused, recorder_error)
        }
        _ => DaemonStatus::Offline,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncNowSummary {
    pub hub: String,
    pub pushed_events: usize,
    pub pulled_events: usize,
}

#[derive(Debug, Clone)]
pub struct SyncDashboardSnapshot {
    pub local_host_id: String,
    pub local_hostname: String,
    pub pending_local_events: u64,
    pub total_sync_events: u64,
    pub synced_peers: Vec<kopipe_core::SyncPeerRecord>,
    pub tailscale: kopipe_core::TailscaleStatus,
    pub sync_key_status: kopipe_store::KeyStatus,
    pub refreshed_at_ms: i64,
}

pub fn load_vault_key_status(policy: kopipe_core::VaultKeyStorage) -> kopipe_store::KeyStatus {
    let path = kopipe_store::KeyPurpose::Vault.default_file_path();
    let backend = kopipe_store::OsKeyring::for_path(&path);
    kopipe_store::key_store::inspect_key_status(
        kopipe_store::KeyPurpose::Vault,
        policy,
        &path,
        &backend,
    )
}

pub fn load_sync_dashboard() -> SyncDashboardSnapshot {
    let refreshed_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let policy = KopipeConfig::load_or_default().privacy.vault_key_storage;
    let sync_key_path = kopipe_store::KeyPurpose::Sync.default_file_path();
    let sync_key_status = kopipe_store::sync_crypto::sync_key_status(policy, &sync_key_path);

    #[cfg(any(test, feature = "test-support"))]
    let tailscale = kopipe_core::TailscaleStatus::unavailable("test-support");
    #[cfg(not(any(test, feature = "test-support")))]
    let tailscale = kopipe_platform::query_tailscale_status();

    match Store::open_default() {
        Ok(store) => SyncDashboardSnapshot {
            local_host_id: store.host_id().to_string(),
            local_hostname: store.hostname().to_string(),
            pending_local_events: store.sync_pending_count().unwrap_or(0),
            total_sync_events: store.sync_total_count().unwrap_or(0),
            synced_peers: store.list_sync_peers().unwrap_or_default(),
            tailscale,
            sync_key_status,
            refreshed_at_ms,
        },
        Err(_) => SyncDashboardSnapshot {
            local_host_id: String::new(),
            local_hostname: "local".to_string(),
            pending_local_events: 0,
            total_sync_events: 0,
            synced_peers: Vec::new(),
            tailscale,
            sync_key_status,
            refreshed_at_ms,
        },
    }
}

pub fn sync_setup(
    action: kopipe_core::SyncSetupAction,
) -> anyhow::Result<kopipe_core::SyncSetupState> {
    let request = IpcRequest::SyncSetup { action };
    let timeout = std::time::Duration::from_secs(10);
    match kopipe_ipc::send_request_with_timeout(&default_socket_path(), &request, timeout)? {
        IpcResponse::SyncSetup { state } => Ok(*state),
        IpcResponse::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected sync setup response from daemon"),
    }
}

pub fn trigger_sync_now() -> anyhow::Result<SyncNowSummary> {
    let sock = default_socket_path();
    match kopipe_ipc::send_request_with_timeout(
        &sock,
        &IpcRequest::SyncNow,
        std::time::Duration::from_secs(15),
    ) {
        Ok(IpcResponse::SyncCompleted {
            hub,
            pushed_events,
            pulled_events,
        }) => {
            return Ok(SyncNowSummary {
                hub,
                pushed_events,
                pulled_events,
            });
        }
        Ok(IpcResponse::Error { message }) => anyhow::bail!(message),
        Ok(_) => anyhow::bail!("unexpected sync response from daemon"),
        Err(_) => {}
    }

    #[cfg(any(test, feature = "test-support"))]
    anyhow::bail!("kopipe daemon is not running");

    #[cfg(not(any(test, feature = "test-support")))]
    {
        let exe = std::env::current_exe().context("resolve kopipe binary for sync")?;
        let out = Command::new(exe)
            .args(["sync", "now", "--json"])
            .output()
            .context("run `kopipe sync now --json`")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if stderr.is_empty() {
                anyhow::bail!("sync failed (exit {})", out.status);
            }
            anyhow::bail!(stderr);
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let hub = extract_json_str(&stdout, "hub")
            .or_else(|| extract_json_str(&stdout, "role"))
            .unwrap_or_else(|| "sync".to_string());
        let pushed_events = extract_json_usize(&stdout, "pushed_events").unwrap_or(0);
        let pulled_events = extract_json_usize(&stdout, "pulled_events").unwrap_or(0);
        Ok(SyncNowSummary {
            hub,
            pushed_events,
            pulled_events,
        })
    }
}

#[cfg(not(any(test, feature = "test-support")))]
fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let after_key = json.split_once(&needle)?.1;
    let after_colon = after_key.split_once(':')?.1.trim_start();
    let rest = after_colon.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(not(any(test, feature = "test-support")))]
fn extract_json_usize(json: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\"");
    let after_key = json.split_once(&needle)?.1;
    let after_colon = after_key.split_once(':')?.1.trim_start();
    let digits: String = after_colon
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

pub fn recent_history() -> Vec<HistoryItem> {
    Store::open_default()
        .and_then(|store| store.popup_history(HISTORY_PAGE))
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

/// Reads the text of a saved image now, instead of waiting for the daemon.
pub fn read_image_text(id: Ulid, path: &std::path::Path, language: UiLanguage) -> anyhow::Result<HistoryItem> {
    let languages = kopipe_platform::ocr_languages(language)?;
    let text = kopipe_platform::read_image_text(&std::fs::read(path)?, &languages)?;
    Store::open_default()?.set_image_text(id, &text, &languages)?.context("the image was deleted")
}

/// Opens a page that the user asked for and keeps what it says.
pub fn load_page(id: Ulid, url: &str) -> Option<HistoryItem> {
    let page = kopipe_platform::read_page(url, kopipe_platform::LinkAccess::Requested).ok()?;
    let item = Store::open_default()
        .and_then(|store| store.save_page(id, url, page.title, page.description, page.picture.as_deref()))
        .ok()??;
    item.link.as_ref().is_some_and(|link| !link.is_empty()).then_some(item)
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
    Changed,
    BundleReference,
    Sensitive,
    Excluded,
    Unavailable,
}

fn validate_history_text(text: &str) -> Result<(KopipeConfig, Store), HistorySaveError> {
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
    Ok((config, store))
}

pub fn update_history_text(id: Ulid, text: String, expected_hash: &str) -> Result<HistoryItem, HistorySaveError> {
    let (config, store) = validate_history_text(&text)?;
    let original = store.get_history_item(id)
        .map_err(|_| HistorySaveError::Unavailable)?
        .ok_or(HistorySaveError::Unavailable)?;
    if original.source_app.as_deref().is_some_and(|app| config.is_app_excluded(app))
        || kopipe_core::has_sensitive_mime_hint(&original.mime_types)
    {
        return Err(HistorySaveError::Excluded);
    }
    if original.content_hash != expected_hash {
        return Err(HistorySaveError::Changed);
    }
    let request = IpcRequest::UpdateHistoryText { id, text: text.clone(), expected_hash: Some(expected_hash.into()) };
    match send_request_if_running(&default_socket_path(), &request) {
        Ok(Some(IpcResponse::HistoryUpdated { item })) => Ok(item),
        Ok(None) => store.update_history_text_if_current(id, text, Some(expected_hash))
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
    upsert_snippet_with_image(None, folder_name, title, body, None, None)
}

pub fn upsert_snippet_with_image(
    id: Option<Ulid>,
    folder_name: Option<String>,
    title: String,
    body: String,
    shortcut_keyword: Option<String>,
    image_blob_hash: Option<String>,
) -> Option<Snippet> {
    let sock = default_socket_path();
    let req = IpcRequest::UpsertSnippet {
        id,
        folder_name: folder_name.clone(),
        title: title.clone(),
        body: body.clone(),
        shortcut_keyword: shortcut_keyword.clone(),
        image_blob_hash: image_blob_hash.clone(),
    };
    match send_request_if_running(&sock, &req) {
        Ok(Some(IpcResponse::SnippetSaved { snippet })) => Some(snippet),
        Ok(None) => Store::open_default()
            .ok()?
            .upsert_snippet_with_image(id, folder_name.as_deref(), title, body, shortcut_keyword, image_blob_hash)
            .ok(),
        _ => None,
    }
}

pub fn paste_image_blob(
    blob_hash: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    paste_steps(vec![PasteStep::ImageBlob { blob_hash }], strategy, target)
}

pub fn edit_folders(edit: FolderEdit) -> Option<SnippetBundle> {
    match send_request_if_running(&default_socket_path(), &IpcRequest::EditSnippetFolders { edit: edit.clone() }) {
        Ok(Some(IpcResponse::SnippetList { bundle })) => Some(bundle),
        Ok(None) => Store::open_default().ok()?.edit_snippet_folders(&edit).ok(),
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

/// `write_local` puts the first paste on the clipboard and returns the others.
fn write_for_paste(
    request: &IpcRequest,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    write_local: impl FnOnce() -> anyhow::Result<Vec<ClipboardPayload>>,
) -> ClipboardResult {
    // The daemon sends its own shortcut. Only its pre-send fallback can schedule one here.
    let mut paste = None;
    write_clipboard_or_local(&default_socket_path(), request, || {
        let rest = write_local()?;
        if strategy != PasteStrategy::CopyOnly {
            paste = Some(LocalPaste { target, strategy, rest });
        }
        Ok(())
    })?;
    Ok(paste)
}

fn write_one(payload: ClipboardPayload) -> anyhow::Result<Vec<ClipboardPayload>> {
    PlatformClipboardBackend.set_content(&payload)?;
    Ok(Vec::new())
}

pub fn paste_item(
    item: &HistoryItem,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let (id, from_trash) = (item.id, item.deleted_at_ms.is_some());
    let req = IpcRequest::PasteItem { id, from_trash, strategy, target: target.clone() };
    write_for_paste(&req, strategy, target, || {
        write_one(Store::open_default()?.clip_for_paste(id, from_trash)?.1)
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
    write_for_paste(&req, strategy, target, || write_one(ClipboardPayload::text(text)))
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
    write_for_paste(&req, strategy, target, || write_one(ClipboardPayload::files(file_uri)))
}

/// Pastes a selection that needs more than one clipboard write.
pub fn paste_steps(
    steps: Vec<PasteStep>,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> ClipboardResult {
    let req = IpcRequest::PasteSteps { steps: steps.clone(), strategy, target: target.clone() };
    write_for_paste(&req, strategy, target, || {
        let store = Store::open_default()?;
        let mut payloads = steps
            .into_iter()
            .map(|step| match step {
                PasteStep::Text { text } => Ok(ClipboardPayload::text(text)),
                PasteStep::RichText { plain, html } => Ok(ClipboardPayload::rich_text(plain, html)),
                PasteStep::Files { uris } => Ok(ClipboardPayload::files(uris)),
                PasteStep::Item { id, from_trash } => Ok(store.clip_for_paste(id, from_trash)?.1),
                PasteStep::ImageBlob { blob_hash } => {
                    let bytes = store
                        .blobs()
                        .get(&blob_hash)?
                        .filter(|b| !b.is_empty())
                        .context("the image is missing")?;
                    Ok(ClipboardPayload { entries: [("image/png".to_string(), bytes)].into() })
                }
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter();
        write_one(payloads.next().context("nothing to paste")?)?;
        Ok(payloads.collect())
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

pub fn add_history_text(text: String, source_app: &str) -> Result<(HistoryItem, bool), HistorySaveError> {
    let (config, store) = validate_history_text(&text)?;
    if config.is_app_excluded(source_app) {
        return Err(HistorySaveError::Excluded);
    }
    store.record_manual_text(source_app, text).map_err(|_| HistorySaveError::Unavailable)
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
        write_one(ClipboardPayload { entries: [("image/png".to_string(), bytes)].into() })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempKopipeEnv;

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
                Ok(Vec::new())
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
