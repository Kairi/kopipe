use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, KopipeConfig, NewHistoryEntry,
    PasswordManagerPolicy, PasteBackend, PasteStrategy, SecretAccessPolicy, WindowContext,
    detect_secret_with_policy, has_sensitive_mime_hint,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, RecorderError, UiCommand, bind_listener, default_socket_path,
    default_ui_socket_path, handle_connection, send_ui_command,
};
use kopipe_platform::{
    ClipboardRecording, PlatformClipboardBackend, PlatformWindowBackend, is_gui_session_available,
    run_clipboard_watcher,
};
use kopipe_store::Store;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};
use std::thread;

enum ClipboardEcho {
    Paste(String),
    Vault(String),
}

impl ClipboardEcho {
    fn is_vault(&self) -> bool {
        matches!(self, Self::Vault(_))
    }

    fn matches(&self, hash: &str) -> bool {
        match self {
            Self::Paste(expected) | Self::Vault(expected) => expected == hash,
        }
    }
}

struct DaemonState {
    store: Mutex<Store>,
    config: Arc<RwLock<KopipeConfig>>,
    recording: ClipboardRecording,
    recorder_error: OnceLock<RecorderError>,
    /// Set while no valid config has loaded. True resumes recording once one does.
    config_pause: Mutex<Option<bool>>,
    pending_echoes: Mutex<VecDeque<ClipboardEcho>>,
    pending_approvals: Mutex<HashMap<String, mpsc::Sender<String>>>,
    session_secret_grants: Mutex<HashSet<String>>,
    timed_secret_grants: Mutex<HashMap<String, Instant>>,
    command_secret_grants: Mutex<HashSet<String>>,
    clipboard: Box<dyn ClipboardBackend>,
}

impl DaemonState {
    fn write_clipboard(&self, payload: &ClipboardPayload, echo: ClipboardEcho) -> Result<()> {
        // Serialize only writers and echo checks. A watcher can publish before
        // set_content returns, so don't let it decide until we know the result.
        let mut pending = self
            .pending_echoes
            .lock()
            .ok()
            .context("clipboard lock poisoned")?;
        self.clipboard.set_content(payload)?;
        if !self.recording.is_paused() || echo.is_vault() {
            // Bound the backlog if the watcher stops or skips a format.
            // Prefer discarding an ordinary paste over a delayed Vault write.
            const MAX_PENDING: usize = 64;
            pending.push_back(echo);
            if pending.len() > MAX_PENDING {
                let oldest = pending.iter().position(|old| !old.is_vault()).unwrap_or(0);
                pending.remove(oldest);
            }
        }
        Ok(())
    }

    fn is_clipboard_echo(&self, hash: &str) -> bool {
        let Ok(mut pending) = self.pending_echoes.lock() else {
            return true;
        };
        if let Some(index) = pending.iter().position(|echo| echo.matches(hash)) {
            // Watchers publish in selection order, but can coalesce writes.
            pending.drain(..=index);
            return true;
        }
        // An unrelated copy supersedes any missing echo. Keep Vault guards
        // because that copy may already have been queued before the secret.
        pending.retain(ClipboardEcho::is_vault);
        false
    }

    fn current_config(&self) -> KopipeConfig {
        self.config.read().map(|g| g.clone()).unwrap_or_default()
    }

    fn reload_config(&self) -> Result<()> {
        self.apply_config(KopipeConfig::load()?)?;
        let ui_sock = default_ui_socket_path();
        let _ = send_ui_command(&ui_sock, &UiCommand::ReloadConfig);
        Ok(())
    }

    fn apply_config(&self, fresh: KopipeConfig) -> Result<()> {
        if let Ok(mut guard) = self.config.write() {
            *guard = fresh;
        }
        if let Ok(mut pause) = self.config_pause.lock() {
            if *pause == Some(true) {
                self.recording.resume()?;
            }
            *pause = None;
        }
        Ok(())
    }

    fn config_invalid(&self) -> bool {
        self.config_pause.lock().map_or(true, |pause| pause.is_some())
    }
}

pub fn run_daemon() -> Result<()> {
    let recording = ClipboardRecording::default();
    let loaded = KopipeConfig::load();
    // Defaults would record apps and patterns that the user excluded.
    let config_pause = loaded.is_err().then_some(true);
    if let Err(err) = &loaded {
        tracing::error!("recording paused until config.toml is fixed: {err:#}");
        recording.pause();
    }
    let config = Arc::new(RwLock::new(loaded.unwrap_or_default()));
    let store = Store::open_default().context("open kopipe store")?;
    let socket_path = default_socket_path();
    let listener = bind_listener(&socket_path)?;

    // Warm the embedded Japanese Romaji dictionary in the background so first search is instant.
    thread::spawn(kopipe_core::warm_romaji_dictionary);

    // Pre-warm the resident GPUI UI server in the background when running in a Wayland session
    // so even the very first `kopipe toggle` opens without cold-start latency.
    if is_gui_session_available() {
        thread::spawn(spawn_warm_ui_server);
    }

    let state = Arc::new(DaemonState {
        store: Mutex::new(store),
        config: config.clone(),
        recording: recording.clone(),
        recorder_error: OnceLock::new(),
        config_pause: Mutex::new(config_pause),
        pending_echoes: Default::default(),
        pending_approvals: Mutex::new(HashMap::new()),
        session_secret_grants: Mutex::new(HashSet::new()),
        timed_secret_grants: Mutex::new(HashMap::new()),
        command_secret_grants: Mutex::new(HashSet::new()),
        clipboard: Box::new(PlatformClipboardBackend),
    });

    // Watch config.toml mtime so manual edits take effect automatically in daemon & resident UI.
    let cfg_watch_state = state.clone();
    thread::spawn(move || {
        let cfg_path = kopipe_core::default_config_path();
        let mut last_mtime: Option<SystemTime> = std::fs::metadata(&cfg_path)
            .ok()
            .and_then(|m| m.modified().ok());
        loop {
            thread::sleep(Duration::from_millis(1500));
            let current_mtime = std::fs::metadata(&cfg_path)
                .ok()
                .and_then(|m| m.modified().ok());
            if current_mtime != last_mtime {
                last_mtime = current_mtime;
                if let Err(err) = cfg_watch_state.reload_config() {
                    tracing::warn!("failed to reload config.toml: {err:#}");
                } else {
                    tracing::info!("reloaded config.toml");
                }
            }
        }
    });

    // Spawn native clipboard watcher thread.
    let (tx, rx) = mpsc::channel();
    let watcher_state = state.clone();
    thread::spawn(move || {
        let result = std::panic::catch_unwind(|| run_clipboard_watcher(config, recording, tx));
        let failure = watcher_exit_reason(result);
        let _ = watcher_state.recorder_error.set(failure);
        tracing::error!(
            "clipboard watcher exited: {}",
            crate::setup::recorder_hint(failure)
        );
        let _ = send_ui_command(&default_ui_socket_path(), &UiCommand::RecorderStopped);
    });

    // Spawn store-ingestion thread for observed clipboard entries.
    let ingest_state = state.clone();
    thread::spawn(move || {
        while let Ok(entry) = rx.recv() {
            // Avoid recording our own paste write back into history as a new copy event.
            if ingest_state.is_clipboard_echo(&entry.content_hash) {
                continue;
            }
            let cfg = ingest_state.current_config();
            if let Ok(store) = ingest_state.store.lock() {
                match record_entry(&store, &cfg, entry) {
                    Ok(None) => continue,
                    Ok(Some(item)) => {
                        tracing::debug!(
                            id = %item.id,
                            kind = item.kind.as_str(),
                            app = item.source_app.as_deref().unwrap_or("unknown"),
                            "recorded clipboard item"
                        );
                        if item.kind == ContentKind::Image
                            && let Some(hash) = item.blob_hash.clone()
                        {
                            let blob_path = kopipe_store::BlobStore::blob_path_in(
                                &kopipe_core::default_data_dir().join("blobs"),
                                &hash,
                            );
                            let item_id = item.id;
                            let ocr_state = ingest_state.clone();
                            thread::spawn(move || {
                                if let Some(text) = run_background_tesseract(&blob_path)
                                    && let Ok(st) = ocr_state.store.lock()
                                {
                                    let _ = st.set_image_ocr_text(item_id, &text);
                                }
                            });
                        }
                        let _ = store.enforce_retention(
                            cfg.history.max_history_items,
                            cfg.history.retention_days,
                        );
                    }
                    Err(err) => tracing::warn!("failed to store clipboard entry: {err:#}"),
                }
            }
        }
    });

    tracing::info!("kopipe daemon listening on {}", socket_path.display());
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let st = state.clone();
                thread::spawn(move || {
                    if let Err(err) = handle_connection(stream, |req| dispatch_request(&st, req)) {
                        tracing::debug!("IPC connection error: {err}");
                    }
                });
            }
            Err(err) => {
                tracing::warn!("IPC accept error: {err}");
            }
        }
    }

    Ok(())
}

fn watcher_exit_reason(result: thread::Result<Result<()>>) -> RecorderError {
    // The watcher must run for the daemon's lifetime. Even a clean return stops recording.
    match result {
        #[cfg(target_os = "linux")]
        Ok(Err(err)) if err.is::<kopipe_platform::MissingDataControl>() => {
            RecorderError::MissingDataControl
        }
        _ => RecorderError::Stopped,
    }
}

fn spawn_warm_ui_server() {
    let ui_sock = default_ui_socket_path();
    // Reuse a resident UI without discarding an open draft or approval prompt.
    if send_ui_command(&ui_sock, &UiCommand::DaemonStarted).is_ok() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["ui", "--background"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let _ = cmd.spawn();
    }
}

fn dispatch_request(state: &DaemonState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::Pause => {
            state.recording.pause();
            if let Ok(mut pause) = state.config_pause.lock()
                && pause.is_some()
            {
                *pause = Some(false);
            }
            if let Ok(mut pending) = state.pending_echoes.lock() {
                pending.retain(ClipboardEcho::is_vault);
            }
            IpcResponse::Ok
        }
        IpcRequest::Resume => {
            if state.config_invalid()
                && let Err(err) = state.reload_config()
            {
                return IpcResponse::Error {
                    message: format!("fix config.toml before recording: {err:#}"),
                };
            }
            if let Some(&failure) = state.recorder_error.get() {
                return IpcResponse::Error {
                    message: crate::setup::recorder_hint(failure).into(),
                };
            }
            match state.recording.resume() {
                Ok(()) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Status => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.stats() {
                Ok(stats) => IpcResponse::Status {
                    paused: state.recording.is_paused(),
                    recorder_error: state.recorder_error.get().copied(),
                    history_count: stats.total_items,
                    pinned_count: stats.pinned_items,
                    sync_record_count: stats.sync_record_count,
                    host_id: store.host_id().to_string(),
                    hostname: store.hostname().to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Bootstrap { history_limit } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            let query = kopipe_core::HistoryQuery {
                limit: history_limit,
                ..Default::default()
            };
            let items = match store.search_history(&query) {
                Ok(items) => items,
                Err(err) => {
                    return IpcResponse::Error {
                        message: err.to_string(),
                    };
                }
            };
            let snippets = match store.list_snippets("") {
                Ok(bundle) => bundle,
                Err(err) => {
                    return IpcResponse::Error {
                        message: err.to_string(),
                    };
                }
            };
            IpcResponse::Bootstrap {
                paused: state.recording.is_paused(),
                recorder_error: state.recorder_error.get().copied(),
                host_id: store.host_id().to_string(),
                hostname: store.hostname().to_string(),
                items,
                trashed_items: Vec::new(),
                snippets,
            }
        }
        IpcRequest::Search { query } => {
            let romaji = state.current_config().features.romaji_search;
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.search_history_with_romaji(&query, romaji) {
                Ok(items) => IpcResponse::HistoryList { items },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::GetItem { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            let res = match id {
                Some(ulid) => store.get_history_item(ulid),
                None => store
                    .search_history(&kopipe_core::HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })
                    .map(|mut list| list.pop()),
            };
            match res {
                Ok(item) => IpcResponse::HistoryItemDetail { item },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::WriteClipboard {
            text,
            record,
            source_app,
        } => handle_write_clipboard(state, text, record, source_app),
        IpcRequest::TogglePin { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.toggle_pin(id) {
                Ok(Some(pinned)) => IpcResponse::PinState { pinned },
                Ok(None) => IpcResponse::Error {
                    message: "item not found".to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Delete { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.soft_delete(id) {
                Ok(deleted) => IpcResponse::Deleted { deleted },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ListTrash { limit } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.list_trashed_history(limit) {
                Ok(items) => IpcResponse::HistoryList { items },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::RestoreHistoryItem { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.restore_history_item(id) {
                Ok(deleted) => IpcResponse::Deleted { deleted },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::PurgeHistoryItem { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.purge_history_item(id) {
                Ok(deleted) => IpcResponse::Deleted { deleted },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ClearUnpinned => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.clear_unpinned() {
                Ok(count) => IpcResponse::Cleared { count },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Stats => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.stats() {
                Ok(summary) => IpcResponse::Stats { summary },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ReloadConfig => match state.reload_config() {
            Ok(()) => IpcResponse::Ok,
            Err(err) => IpcResponse::Error {
                message: err.to_string(),
            },
        },
        IpcRequest::ListSecrets { query } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.list_secrets(&query) {
                Ok(secrets) => IpcResponse::SecretList { secrets },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::AddSecret {
            label,
            value,
            source_app,
        } => {
            let cfg = state.current_config();
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.record_secret(
                label,
                "manual".to_string(),
                value,
                source_app,
                cfg.privacy.secret_ttl_hours,
            ) {
                Ok(secret) => IpcResponse::SecretSaved { secret },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::DeleteSecret { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.delete_secret(id) {
                Ok(deleted) => IpcResponse::Deleted { deleted },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ToggleSecretPin { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.toggle_secret_pin(id) {
                Ok(Some(pinned)) => IpcResponse::PinState { pinned },
                Ok(None) => IpcResponse::Error {
                    message: format!("secret {id} not found"),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::CopySecret {
            id,
            strategy,
            target,
        } => {
            let item = {
                let Ok(store) = state.store.lock() else {
                    return IpcResponse::Error {
                        message: "store lock poisoned".to_string(),
                    };
                };
                match store.get_secret_item(id) {
                    Ok(Some(item)) => item,
                    Ok(None) => {
                        return IpcResponse::Error {
                            message: format!("secret {id} not found"),
                        };
                    }
                    Err(err) => {
                        return IpcResponse::Error {
                            message: err.to_string(),
                        };
                    }
                }
            };
            let hash = blake3::hash(item.secret_value.as_bytes()).to_hex().to_string();
            let payload = ClipboardPayload::text(item.secret_value);
            if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Vault(hash)) {
                return IpcResponse::Error {
                    message: format!("failed to set clipboard: {err}"),
                };
            }
            if strategy != PasteStrategy::CopyOnly {
                let hypr = PlatformWindowBackend::new(state.current_config());
                thread::spawn(move || {
                    if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                        tracing::warn!("auto-paste secret failed: {err:#}");
                    }
                });
            }
            IpcResponse::Ok
        }
        IpcRequest::SubmitSecretApproval {
            request_id,
            decision,
        } => {
            if let Ok(mut map) = state.pending_approvals.lock()
                && let Some(tx) = map.remove(&request_id)
            {
                let _ = tx.send(decision);
            }
            IpcResponse::Ok
        }
        IpcRequest::RequestSecretAccess {
            id,
            requester,
            reason,
        } => handle_request_secret_access(state, id, requester, reason),
        IpcRequest::SetImageOcrText { id, ocr_text } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.set_image_ocr_text(id, &ocr_text) {
                Ok(_) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ListSecretAudits { limit } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.list_secret_audits(limit) {
                Ok(records) => IpcResponse::SecretAuditList { records },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::PasteItem {
            id,
            from_trash,
            strategy,
            target,
        } => handle_paste_item(state, id, from_trash, strategy, target),
        IpcRequest::PasteText {
            text,
            strategy,
            target,
        } => handle_paste_text(state, text, strategy, target),
        IpcRequest::PasteFileUri {
            file_uri,
            strategy,
            target,
        } => handle_paste_file_uri(state, file_uri, strategy, target),
        IpcRequest::PasteImageFile {
            png_path,
            strategy,
            target,
            save_to_history,
        } => handle_paste_image_file(state, png_path, strategy, target, save_to_history),
        IpcRequest::RecordColor { hex } => handle_record_color(state, hex),
        IpcRequest::UpdateHistoryText { id, text } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.update_history_text(id, text) {
                Ok(Some(item)) => IpcResponse::HistoryUpdated { item },
                Ok(None) => IpcResponse::Error {
                    message: "item not found".to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ListSnippets { query } => {
            let romaji = state.current_config().features.romaji_search;
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.list_snippets_with_romaji(&query, romaji) {
                Ok(bundle) => IpcResponse::SnippetList { bundle },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::UpsertSnippet {
            id,
            folder_name,
            title,
            body,
            shortcut_keyword,
        } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.upsert_snippet(id, folder_name.as_deref(), title, body, shortcut_keyword) {
                Ok(snippet) => IpcResponse::SnippetSaved { snippet },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::DeleteSnippet { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.delete_snippet(id) {
                Ok(deleted) => IpcResponse::Deleted { deleted },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::MarkSnippetUsed { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.mark_snippet_used(id) {
                Ok(_) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
    }
}

pub(crate) fn record_entry(
    store: &Store,
    cfg: &KopipeConfig,
    entry: NewHistoryEntry,
) -> Result<Option<HistoryItem>> {
    let text = entry.text_content.as_deref();
    if text.is_some_and(kopipe_core::contains_private_command) {
        return Ok(None);
    }
    if protected_source(cfg, &entry)
        && (cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip || text.is_none())
    {
        return Ok(None);
    }
    if let Some(value) = text {
        let quarantine = should_quarantine_entry(cfg, &entry);
        // Manual entries always keep their original expiry. Re-detected secrets
        // still refresh below, but an ordinary copy can lose its source hint.
        let include_detected = cfg.privacy.secret_detection && quarantine.is_none();
        if entry.kind != ContentKind::Image
            && store.has_active_secret_hash(&entry.content_hash, include_detected)?
        {
            return Ok(None);
        }
        if let Some((detector, label)) = quarantine {
            store.record_secret(
                label,
                detector,
                value.to_owned(),
                entry.source.map(|source| source.app_class),
                cfg.privacy.secret_ttl_hours,
            )?;
            return Ok(None);
        }
    }
    store.record_history(entry).map(Some)
}

fn protected_source(cfg: &KopipeConfig, entry: &NewHistoryEntry) -> bool {
    has_sensitive_mime_hint(&entry.mime_types)
        || entry.source.as_ref().is_some_and(|s| cfg.is_app_excluded(&s.app_class))
}

fn should_quarantine_entry(
    cfg: &KopipeConfig,
    entry: &NewHistoryEntry,
) -> Option<(String, String)> {
    let text = entry.text_content.as_deref()?;
    if let Some(m) = detect_secret_with_policy(text, &cfg.privacy) {
        return Some((m.detector, m.label));
    }
    if cfg.privacy.password_manager_policy == PasswordManagerPolicy::Quarantine
        && protected_source(cfg, entry)
    {
        let app = entry
            .source
            .as_ref()
            .map(|s| s.app_class.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("password_manager");
        return Some((
            "password_manager".to_string(),
            format!("Password Manager ({app})"),
        ));
    }
    None
}

fn handle_write_clipboard(
    state: &DaemonState,
    text: String,
    record: bool,
    source_app: Option<String>,
) -> IpcResponse {
    let payload = ClipboardPayload::text(&text);
    let text_hash = kopipe_core::history_text_hash(&text);

    if record && !state.config_invalid() {
        let cfg = state.current_config();
        let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
        let entry = NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: app.clone(),
                title: "MCP Write".to_string(),
            }),
            kind: kopipe_core::classify_text(&text),
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            byte_size: text.len() as u64,
            content_hash: text_hash.clone(),
            text_content: Some(text.clone()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        };
        if let Ok(store) = state.store.lock()
            && let Ok(Some(_)) = record_entry(&store, &cfg, entry)
        {
            let _ = store.enforce_retention(cfg.history.max_history_items, cfg.history.retention_days);
        }
    }

    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(text_hash)) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }
    IpcResponse::Ok
}

fn handle_paste_text(
    state: &DaemonState,
    text: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let payload = ClipboardPayload::text(&text);
    let text_hash = kopipe_core::history_text_hash(&text);
    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(text_hash)) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }
    if strategy != PasteStrategy::CopyOnly {
        let hypr = PlatformWindowBackend::new(state.current_config());
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_paste_file_uri(
    state: &DaemonState,
    file_uri: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let mut entries = BTreeMap::new();
    entries.insert("text/uri-list".to_string(), file_uri.as_bytes().to_vec());
    let payload = ClipboardPayload { entries };
    let uri_hash = blake3::hash(file_uri.as_bytes()).to_hex().to_string();
    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(uri_hash)) {
        return IpcResponse::Error {
            message: format!("failed to set file clipboard: {err}"),
        };
    }
    if strategy != PasteStrategy::CopyOnly {
        let hypr = PlatformWindowBackend::new(state.current_config());
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste file failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_paste_image_file(
    state: &DaemonState,
    png_path: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    save_to_history: bool,
) -> IpcResponse {
    let bytes = match std::fs::read(&png_path) {
        Ok(b) if !b.is_empty() => b,
        Ok(_) => {
            return IpcResponse::Error {
                message: "edited image file is empty".to_string(),
            };
        }
        Err(err) => {
            return IpcResponse::Error {
                message: format!("failed to read edited image: {err}"),
            };
        }
    };

    let hash = blake3::hash(&bytes).to_hex().to_string();
    if save_to_history
        && let Ok(store) = state.store.lock()
    {
        let (width, height) = imagesize::blob_size(&bytes)
            .map(|sz| (Some(sz.width as u32), Some(sz.height as u32)))
            .unwrap_or((None, None));
        let label = match (width, height) {
            (Some(w), Some(h)) => format!("Edited Image {w}x{h} (image/png)"),
            _ => "Edited Image (image/png)".to_string(),
        };
        let _ = store.record_history(kopipe_core::NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: "kopipe".to_string(),
                title: "Image Editor".to_string(),
            }),
            kind: ContentKind::Image,
            mime_types: vec!["image/png".to_string()],
            text_content: Some(label),
            byte_size: bytes.len() as u64,
            blob_bytes: Some(bytes.clone()),
            image_width: width,
            image_height: height,
            content_hash: hash.clone(),
        });
    }

    let mut entries = BTreeMap::new();
    entries.insert("image/png".to_string(), bytes);
    let payload = ClipboardPayload { entries };
    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(hash)) {
        return IpcResponse::Error {
            message: format!("failed to copy edited image: {err}"),
        };
    }

    if strategy != PasteStrategy::CopyOnly {
        let hypr = PlatformWindowBackend::new(state.current_config());
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste edited image failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_record_color(state: &DaemonState, hex: String) -> IpcResponse {
    let trimmed = hex.trim().to_string();
    let entry = kopipe_core::NewHistoryEntry {
        source: Some(WindowContext {
            address: None,
            app_class: if cfg!(target_os = "linux") {
                "hyprpicker".to_string()
            } else {
                "color-picker".to_string()
            },
            title: "Color Picker".to_string(),
        }),
        kind: ContentKind::Color,
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        byte_size: trimmed.len() as u64,
        content_hash: blake3::hash(trimmed.as_bytes()).to_hex().to_string(),
        text_content: Some(trimmed),
        blob_bytes: None,
        image_width: None,
        image_height: None,
    };
    let Ok(store) = state.store.lock() else {
        return IpcResponse::Error {
            message: "store lock poisoned".to_string(),
        };
    };
    match store.record_history(entry) {
        Ok(item) => IpcResponse::HistoryUpdated { item },
        Err(err) => IpcResponse::Error {
            message: err.to_string(),
        },
    }
}

fn handle_paste_item(
    state: &DaemonState,
    id: ulid::Ulid,
    from_trash: bool,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let (item, blob_bytes) = {
        let Ok(store) = state.store.lock() else {
            return IpcResponse::Error {
                message: "store lock poisoned".to_string(),
            };
        };
        let item = match store.get_item_for_paste(id, from_trash) {
            Ok(Some(it)) => it,
            Ok(None) => {
                return IpcResponse::Error {
                    message: "item not found".to_string(),
                };
            }
            Err(err) => {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
        };
        let blob_bytes = if let Some(hash) = item.blob_hash.as_deref() {
            match store.blobs().get(hash) {
                Ok(b) => b,
                Err(err) => {
                    return IpcResponse::Error {
                        message: format!("failed to load blob: {err}"),
                    };
                }
            }
        } else {
            None
        };
        (item, blob_bytes)
    };

    let Some((payload, echo)) = item_to_clipboard_payload(item, blob_bytes) else {
        return IpcResponse::Error {
            message: "item has no clipboard payload".to_string(),
        };
    };

    if let Err(err) = state.write_clipboard(&payload, echo) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }

    // A usage update must neither precede the write nor turn a successful write into a retry.
    if !from_trash && let Ok(store) = state.store.lock() {
        let _ = store.mark_used(id);
    }

    if strategy != PasteStrategy::CopyOnly {
        let hypr = PlatformWindowBackend::new(state.current_config());
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste failed: {err:#}");
            }
        });
    }

    IpcResponse::Ok
}

fn item_to_clipboard_payload(
    item: HistoryItem,
    blob: Option<Vec<u8>>,
) -> Option<(ClipboardPayload, ClipboardEcho)> {
    let mut entries = BTreeMap::new();
    match item.kind {
        ContentKind::Image => {
            let bytes = blob.filter(|bytes| !bytes.is_empty())?;
            let mime = item
                .mime_types
                .into_iter()
                .find(|m| m.starts_with("image/"))
                .unwrap_or_else(|| "image/png".to_string());
            entries.insert(mime, bytes);
        }
        ContentKind::File => {
            entries.insert("text/uri-list".to_string(), item.text_content?.into_bytes());
        }
        _ => {
            // Older manual entries included MIME metadata in their stored hash.
            let text = item.text_content?;
            let echo = ClipboardEcho::Paste(kopipe_core::history_text_hash(&text));
            return Some((ClipboardPayload::text(text), echo));
        }
    }
    Some((
        ClipboardPayload { entries },
        ClipboardEcho::Paste(item.content_hash),
    ))
}

fn handle_request_secret_access(
    state: &DaemonState,
    id: ulid::Ulid,
    requester: String,
    reason: Option<String>,
) -> IpcResponse {
    let cfg = state.current_config();
    let item = {
        let Ok(store) = state.store.lock() else {
            return IpcResponse::Error {
                message: "store lock poisoned".to_string(),
            };
        };
        match store.get_secret_item(id) {
            Ok(Some(item)) => item,
            Ok(None) => {
                return IpcResponse::SecretAccessDenied {
                    reason: format!("secret {id} not found or expired"),
                };
            }
            Err(err) => {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
        }
    };

    let record_audit = |decision: &str| {
        if let Ok(store) = state.store.lock() {
            let _ = store.record_secret_audit(
                item.id,
                item.label.clone(),
                requester.clone(),
                decision.to_string(),
            );
        }
    };

    if cfg.mcp.secret_access_policy == SecretAccessPolicy::Deny {
        record_audit("denied");
        return IpcResponse::SecretAccessDenied {
            reason: "secret access is disabled by mcp.secret_access_policy = \"deny\"".to_string(),
        };
    }

    if cfg.mcp.secret_access_policy == SecretAccessPolicy::AllowSession {
        record_audit("approved_policy");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_policy".to_string(),
        };
    }

    // Check pre-configured allow rules
    let req_lower = requester.to_lowercase();
    let label_lower = item.label.to_lowercase();
    let det_lower = item.detector.to_lowercase();
    let matches_rule = cfg.mcp.secret_allow_rules.iter().any(|rule| {
        let r = rule.trim().to_lowercase();
        !r.is_empty()
            && (r == "*"
                || req_lower.contains(&r)
                || label_lower.contains(&r)
                || det_lower.contains(&r))
    });
    if matches_rule {
        record_audit("approved_rule");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_rule".to_string(),
        };
    }

    // Check active session grants
    if let Ok(grants) = state.session_secret_grants.lock()
        && grants.contains(&req_lower)
    {
        record_audit("approved_session");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_session".to_string(),
        };
    }

    // Check active 15-minute timed grants (scoped by secret_id + requester)
    let timed_key = format!("{}:{req_lower}", item.id);
    if let Ok(mut timed) = state.timed_secret_grants.lock() {
        if let Some(&expires) = timed.get(&timed_key) {
            if Instant::now() < expires {
                record_audit("approved_15m");
                return IpcResponse::SecretAccessGranted {
                    item,
                    decision: "approved_15m".to_string(),
                };
            } else {
                timed.remove(&timed_key);
            }
        }
    }

    // Check command-scoped grants (scoped by secret_id + requester + reason/command)
    let cmd_scope = reason
        .as_deref()
        .map(|r| r.trim().to_ascii_lowercase())
        .filter(|r| !r.is_empty());
    if let Some(ref scope) = cmd_scope
        && let Ok(cmd_grants) = state.command_secret_grants.lock()
        && cmd_grants.contains(&format!("{}:{req_lower}:{scope}", item.id))
    {
        record_audit("approved_command");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_command".to_string(),
        };
    }

    // Interactive Just-in-Time approval via resident GPUI overlay
    let request_id = ulid::Ulid::new().to_string();
    let (tx, rx) = mpsc::channel::<String>();
    if let Ok(mut map) = state.pending_approvals.lock() {
        map.insert(request_id.clone(), tx);
    }

    let ui_sock = default_ui_socket_path();
    let prompt_cmd = UiCommand::PromptSecretApproval {
        request_id: request_id.clone(),
        secret_id: item.id,
        secret_label: item.label.clone(),
        masked_preview: item.masked_preview.clone(),
        requester: requester.clone(),
        reason,
    };

    if send_ui_command(&ui_sock, &prompt_cmd).is_err() {
        if let Ok(mut map) = state.pending_approvals.lock() {
            map.remove(&request_id);
        }
        record_audit("denied");
        return IpcResponse::SecretAccessDenied {
            reason: "approval UI is not running; start kopipe daemon/ui or configure mcp.secret_access_policy".to_string(),
        };
    }

    let decision = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(d) => d,
        Err(_) => "timeout".to_string(),
    };
    if let Ok(mut map) = state.pending_approvals.lock() {
        map.remove(&request_id);
    }

    match decision.as_str() {
        "once" => {
            record_audit("approved_once");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_once".to_string(),
            }
        }
        "15m" => {
            if let Ok(mut timed) = state.timed_secret_grants.lock() {
                timed.insert(timed_key, Instant::now() + Duration::from_secs(15 * 60));
            }
            record_audit("approved_15m");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_15m".to_string(),
            }
        }
        "command" => {
            if let Some(scope) = cmd_scope
                && let Ok(mut cmd_grants) = state.command_secret_grants.lock()
            {
                cmd_grants.insert(format!("{}:{req_lower}:{scope}", item.id));
            }
            record_audit("approved_command");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_command".to_string(),
            }
        }
        "session" => {
            if let Ok(mut grants) = state.session_secret_grants.lock() {
                grants.insert(req_lower);
            }
            record_audit("approved_session");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_session".to_string(),
            }
        }
        "timeout" => {
            record_audit("timeout");
            IpcResponse::SecretAccessDenied {
                reason: "secret approval request timed out after 30s".to_string(),
            }
        }
        _ => {
            record_audit("denied");
            IpcResponse::SecretAccessDenied {
                reason: "user denied secret access".to_string(),
            }
        }
    }
}

fn run_background_tesseract(path: &std::path::Path) -> Option<String> {
    // Several images copied in a row must not start as many processes.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock();
    for lang in ["jpn+eng", "eng"] {
        if let Ok(out) = std::process::Command::new("tesseract")
            .arg(path)
            .arg("stdout")
            .args(["-l", lang, "--psm", "6"])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestClipboard;

    impl ClipboardBackend for TestClipboard {
        fn set_content(&self, payload: &ClipboardPayload) -> Result<()> {
            anyhow::ensure!(
                *payload != ClipboardPayload::text("blocked"),
                "clipboard busy"
            );
            Ok(())
        }
    }

    fn test_state(store: Store) -> DaemonState {
        DaemonState {
            store: Mutex::new(store),
            config: Default::default(),
            recording: Default::default(),
            recorder_error: OnceLock::new(),
            config_pause: Default::default(),
            pending_echoes: Default::default(),
            pending_approvals: Default::default(),
            session_secret_grants: Default::default(),
            timed_secret_grants: Default::default(),
            command_secret_grants: Default::default(),
            clipboard: Box::new(TestClipboard),
        }
    }

    fn echo(state: &DaemonState, text: &str) -> bool {
        state.is_clipboard_echo(&blake3::hash(text.as_bytes()).to_hex())
    }

    #[test]
    fn recorder_exit_reasons_discard_private_details() {
        let private = anyhow::anyhow!("private backend details");
        assert_eq!(watcher_exit_reason(Ok(Err(private))), RecorderError::Stopped);
        let panic = Err(Box::new("private panic") as Box<dyn std::any::Any + Send>);
        assert_eq!(watcher_exit_reason(panic), RecorderError::Stopped);
        #[cfg(target_os = "linux")]
        assert_eq!(
            watcher_exit_reason(Ok(Err(kopipe_platform::MissingDataControl.into()))),
            RecorderError::MissingDataControl
        );
    }

    #[test]
    fn recorder_clean_exit_survives_pause_and_cannot_be_resumed() {
        let state = test_state(Store::open_in_memory().unwrap());
        assert!(matches!(
            dispatch_request(&state, IpcRequest::Status),
            IpcResponse::Status { paused: false, recorder_error: None, .. }
        ));
        state.recorder_error.set(watcher_exit_reason(Ok(Ok(())))).unwrap();
        assert!(matches!(
            dispatch_request(&state, IpcRequest::Status),
            IpcResponse::Status { paused: false, recorder_error: Some(RecorderError::Stopped), .. }
        ));
        assert_eq!(dispatch_request(&state, IpcRequest::Pause), IpcResponse::Ok);
        assert!(matches!(
            dispatch_request(&state, IpcRequest::Resume),
            IpcResponse::Error { .. }
        ));
        assert!(matches!(
            dispatch_request(&state, IpcRequest::Bootstrap { history_limit: 10 }),
            IpcResponse::Bootstrap { paused: true, recorder_error: Some(RecorderError::Stopped), .. }
        ));
    }

    #[test]
    fn an_invalid_config_blocks_recording_until_a_valid_one_loads() {
        for user_paused in [false, true] {
            let state = test_state(Store::open_in_memory().unwrap());
            state.recording.pause();
            *state.config_pause.lock().unwrap() = Some(true);
            handle_write_clipboard(&state, "excluded".into(), true, None);
            assert_eq!(state.store.lock().unwrap().history_count().unwrap(), 0);
            if user_paused {
                dispatch_request(&state, IpcRequest::Pause);
            }

            state.apply_config(KopipeConfig::default()).unwrap();
            assert_eq!(state.recording.is_paused(), user_paused);
            handle_write_clipboard(&state, "allowed".into(), true, None);
            assert_eq!(state.store.lock().unwrap().history_count().unwrap(), 1);
        }
    }

    #[test]
    fn failed_write_does_not_hide_a_subsequent_copy() {
        let state = test_state(Store::open_in_memory().unwrap());
        let response = handle_paste_text(&state, "blocked".into(), PasteStrategy::CopyOnly, None);
        assert!(matches!(response, IpcResponse::Error { .. }));
        assert!(
            !echo(&state, "blocked"),
            "genuine copy lost after failed write"
        );
    }

    #[test]
    fn pause_discards_missing_echoes_and_paused_writes_do_not_arm_new_ones() {
        let state = test_state(Store::open_in_memory().unwrap());
        let result = handle_write_clipboard(&state, "earlier".into(), false, None);
        assert!(matches!(result, IpcResponse::Ok));
        let result = dispatch_request(&state, IpcRequest::Pause);
        assert!(matches!(result, IpcResponse::Ok));
        assert!(!echo(&state, "earlier"), "pre-pause echo remained pending");

        let result = handle_write_clipboard(&state, "draft".into(), false, None);
        assert!(matches!(result, IpcResponse::Ok));
        assert!(!echo(&state, "draft"), "paused write left a pending echo");
    }

    #[test]
    fn superseded_write_does_not_hide_a_later_copy() {
        let state = test_state(Store::open_in_memory().unwrap());
        let response = handle_write_clipboard(&state, "draft".into(), false, None);
        assert!(matches!(response, IpcResponse::Ok));
        assert!(!echo(&state, "another copy"));
        assert!(
            !echo(&state, "draft"),
            "genuine copy lost after another selection"
        );
    }

    #[test]
    fn coalesced_writes_expire_when_the_latest_echo_arrives() {
        let state = test_state(Store::open_in_memory().unwrap());
        for text in ["first", "second"] {
            let result = handle_paste_text(&state, text.into(), PasteStrategy::CopyOnly, None);
            assert!(matches!(result, IpcResponse::Ok));
        }
        assert!(echo(&state, "second"));
        assert!(!echo(&state, "first"));
        assert!(!echo(&state, "second"));
    }

    #[test]
    fn delayed_vault_echo_survives_a_second_write() {
        let store = Store::open_in_memory().unwrap();
        let secret = store
            .record_secret(
                "private".into(),
                "manual".into(),
                "passphrase".into(),
                None,
                0,
            )
            .unwrap();
        let state = test_state(store);
        let response = dispatch_request(
            &state,
            IpcRequest::CopySecret {
                id: secret.id,
                strategy: PasteStrategy::CopyOnly,
                target: None,
            },
        );
        assert!(matches!(response, IpcResponse::Ok));
        assert!(matches!(
            handle_write_clipboard(&state, "next".into(), false, None),
            IpcResponse::Ok
        ));
        assert!(
            echo(&state, "passphrase"),
            "Vault paste would enter history"
        );
        assert!(echo(&state, "next"));
        assert!(!echo(&state, "next"));
    }

    #[test]
    fn already_queued_selection_cannot_expose_a_vault_echo() {
        let state = test_state(Store::open_in_memory().unwrap());
        let secret = "passphrase";
        let hash = blake3::hash(secret.as_bytes()).to_hex().to_string();
        let payload = ClipboardPayload::text(secret);
        state
            .write_clipboard(&payload, ClipboardEcho::Vault(hash))
            .unwrap();
        for i in 0..100 {
            let result = handle_write_clipboard(&state, format!("paste {i}"), false, None);
            assert!(matches!(result, IpcResponse::Ok));
        }
        assert!(!echo(&state, "older selection"));
        assert!(echo(&state, secret));
    }

    #[test]
    fn legacy_manual_text_from_trash_does_not_echo_into_history() {
        let store = Store::open_in_memory().unwrap();
        let text = "  first\r\nsecond\r\n";
        let item = store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Text,
                mime_types: vec!["text/plain;charset=utf-8".into()],
                text_content: Some(text.into()),
                blob_bytes: None,
                image_width: None,
                image_height: None,
                content_hash: ClipboardPayload::text(text).content_hash(),
                byte_size: text.len() as u64,
            })
            .unwrap();
        assert!(store.soft_delete(item.id).unwrap());
        let state = test_state(store);
        let result = handle_paste_item(&state, item.id, true, PasteStrategy::CopyOnly, None);
        assert!(matches!(result, IpcResponse::Ok));
        assert!(echo(&state, text), "Trash copy would enter active history");
        assert!(!echo(&state, text), "later independent copy was suppressed");
    }

    #[test]
    fn failed_clipboard_write_does_not_count_as_a_use() {
        let store = Store::open_in_memory().unwrap();
        let item = store.record_history(NewHistoryEntry {
            source: None,
            kind: ContentKind::Image,
            mime_types: vec!["image/png".into()],
            text_content: None,
            blob_bytes: None,
            image_width: None,
            image_height: None,
            content_hash: "no-image-data".into(),
            byte_size: 0,
        }).unwrap();
        let state = test_state(store);
        let result = handle_paste_item(&state, item.id, false, PasteStrategy::CopyOnly, None);
        assert!(matches!(result, IpcResponse::Error { .. }));
        let current = state.store.lock().unwrap().get_history_item(item.id).unwrap().unwrap();
        assert_eq!(current.use_count, item.use_count);
    }

    fn observed_text(text: &str) -> NewHistoryEntry {
        NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: "editor".into(),
                title: "Notes".into(),
            }),
            kind: kopipe_core::classify_text(text),
            mime_types: vec!["text/plain;charset=utf-8".into()],
            text_content: Some(text.into()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
            content_hash: kopipe_core::history_text_hash(text),
            byte_size: text.len() as u64,
        }
    }

    #[test]
    fn independent_copies_of_manual_vault_values_stay_out_of_history() -> Result<()> {
        let cfg = KopipeConfig::default();
        let store = Store::open_in_memory()?;
        let value = "winter orchard";
        let saved = store.record_secret("note".into(), "manual".into(), value.into(), None, 0)?;
        assert!(should_quarantine_entry(&cfg, &observed_text(value)).is_none());
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        assert!(record_entry(&store, &cfg, observed_text("winter orchard "))?.is_some());
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        assert_eq!(store.history_count()?, 1);
        assert_eq!(store.list_secrets("")?, vec![saved.clone()]);
        assert!(store.delete_secret(saved.id)?);
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_some());
        Ok(())
    }

    #[test]
    fn saving_a_detected_value_manually_protects_it_across_policy_changes() -> Result<()> {
        let mut cfg = KopipeConfig::default();
        let store = Store::open_in_memory()?;
        let value = "export BUILD_TOKEN=abcdef123456789";
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        let detected = store.list_secrets("")?.pop().unwrap();
        cfg.privacy.secret_ttl_hours = 0;
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        let refreshed = store.list_secrets("")?.pop().unwrap();
        assert_eq!(refreshed.id, detected.id);
        assert_eq!(refreshed.detector, detected.detector);
        assert_eq!(refreshed.expires_at_ms, None);

        let saved = store.record_secret("build".into(), "manual".into(), value.into(), None, 1)?;
        assert_eq!(saved.id, detected.id);
        assert_eq!(saved.detector, "manual");
        assert_eq!(saved.label, "build");
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        cfg.privacy.secret_detection = false;
        assert!(record_entry(&store, &cfg, observed_text(value))?.is_none());
        assert_eq!(store.history_count()?, 0);
        assert_eq!(store.list_secrets("")?, vec![saved]);
        Ok(())
    }

    #[test]
    fn quarantines_password_manager_mime_hint_under_quarantine_policy() {
        let mut cfg = KopipeConfig::default();
        cfg.privacy.password_manager_policy = PasswordManagerPolicy::Quarantine;

        let entry = NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: "firefox".to_string(),
                title: "Bitwarden".to_string(),
            }),
            kind: ContentKind::Text,
            mime_types: vec![
                "text/plain;charset=utf-8".to_string(),
                "x-kde-passwordManagerHint".to_string(),
            ],
            text_content: Some("my-random-passphrase-123".to_string()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
            content_hash: "h".to_string(),
            byte_size: 24,
        };

        let q = should_quarantine_entry(&cfg, &entry).expect("should quarantine");
        assert_eq!(q.0, "password_manager");
        let store = Store::open_in_memory().unwrap();
        cfg.privacy.password_manager_policy = PasswordManagerPolicy::Skip;
        assert!(record_entry(&store, &cfg, entry.clone()).unwrap().is_none());
        assert_eq!(store.history_count().unwrap(), 0);
        assert!(store.list_secrets("").unwrap().is_empty());
        cfg.privacy.password_manager_policy = PasswordManagerPolicy::Quarantine;
        assert!(record_entry(&store, &cfg, entry.clone()).unwrap().is_none());
        let unhinted = observed_text(entry.text_content.as_deref().unwrap());
        assert!(record_entry(&store, &cfg, unhinted).unwrap().is_none());
        let mut image = entry;
        image.text_content = None;
        image.kind = ContentKind::Image;
        assert!(record_entry(&store, &cfg, image).unwrap().is_none());
        assert_eq!(store.history_count().unwrap(), 0);
        assert_eq!(store.list_secrets("").unwrap().len(), 1);
    }

    #[test]
    fn quarantines_detected_api_keys_regardless_of_source() {
        let cfg = KopipeConfig::default();
        let entry = NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: "mcp-agent".to_string(),
                title: "Write".to_string(),
            }),
            kind: ContentKind::Text,
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            text_content: Some("sk-proj-1234567890abcdefghijklmnopqrstuvwxyz".to_string()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
            content_hash: "h".to_string(),
            byte_size: 44,
        };

        let q = should_quarantine_entry(&cfg, &entry).expect("should detect secret");
        assert_eq!(q.0, "openai_key");

        let store = Store::open_in_memory().unwrap();
        let entry = observed_text("deploy log\nexport BUILD_TOKEN=abcdef123456789");
        assert!(record_entry(&store, &cfg, entry.clone()).unwrap().is_none());
        assert_eq!(store.history_count().unwrap(), 0);
        assert_eq!(store.list_secrets("").unwrap().len(), 1);

        let mut cfg = cfg;
        cfg.privacy.secret_detection = false;
        assert!(record_entry(&store, &cfg, entry).unwrap().is_some());
    }
}
