use anyhow::{Context, Result};
use kopipe_core::{ClipboardBackend, ClipboardPayload, ContentKind, KopipeConfig, PasteStep};
use kopipe_ipc::{
    RecorderError, UiCommand, UiResponse, bind_listener, default_socket_path,
    default_ui_socket_path, handle_connection, send_ui_command,
};
use kopipe_platform::{
    ClipboardRecording, PlatformClipboardBackend, is_gui_session_available, run_clipboard_watcher,
};
use kopipe_store::Store;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

mod ipc;
mod lookup;
mod sync_setup;
mod workers;
#[cfg(test)]
mod tests;

pub(crate) use ipc::{color_entry, record_entry};
use ipc::dispatch_request;
use workers::{SyncWorkerSpec, WorkerGate, spawn_sync_worker, spawn_tailscale_mcp_worker, tailscale_mcp_spec};
enum ClipboardEcho {
    Paste(String),
    Rich { plain: String, html: String },
    Vault(String),
}

impl ClipboardEcho {
    fn is_vault(&self) -> bool {
        matches!(self, Self::Vault(_))
    }

    fn matches(&self, hash: &str) -> bool {
        match self {
            Self::Paste(expected) | Self::Vault(expected) => expected == hash,
            Self::Rich { plain, html } => plain == hash || html == hash,
        }
    }
}

/// One paste, read in full before the first keystroke.
struct Paste {
    payload: ClipboardPayload,
    echo: String,
    /// The saved clip whose use this counts.
    clip: Option<ulid::Ulid>,
}

struct DaemonState {
    store: Arc<Mutex<Store>>,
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
    new_work: lookup::NewWork,
    sync_key_path: std::path::PathBuf,
    sync_worker: WorkerGate<SyncWorkerSpec>,
    sync_health: Mutex<kopipe_core::SyncHealth>,
    pairing: crate::pairing::Pairing,
    mcp_http_worker: WorkerGate<Option<crate::mcp_http::TailscaleMcpConfig>>,
}

impl DaemonState {
    fn store(&self) -> Result<MutexGuard<'_, Store>> {
        self.store.lock().ok().context("store lock poisoned")
    }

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

    fn prepare(&self, step: PasteStep) -> Result<Paste> {
        Ok(match step {
            PasteStep::Text { text } => Paste {
                echo: kopipe_core::history_text_hash(&text),
                payload: ClipboardPayload::text(text),
                clip: None,
            },
            PasteStep::RichText { plain, html } => {
                anyhow::ensure!(html.len() <= kopipe_core::MAX_HTML_CONTENT_BYTES, "HTML exceeds size limit");
                Paste {
                    echo: kopipe_core::history_text_hash(&plain),
                    payload: ClipboardPayload::rich_text(plain, html),
                    clip: None,
                }
            }
            PasteStep::Files { uris } => Paste {
                echo: blake3::hash(uris.as_bytes()).to_hex().to_string(),
                payload: ClipboardPayload::files(uris),
                clip: None,
            },
            PasteStep::Item { id, from_trash } => {
                let (item, payload) = self.store()?.clip_for_paste(id, from_trash)?;
                let echo = match (item.kind, item.text_content) {
                    (ContentKind::Image | ContentKind::File, _) | (_, None) => item.content_hash,
                    // Older manual entries included MIME metadata in their stored hash.
                    (_, Some(text)) => kopipe_core::history_text_hash(&text),
                };
                Paste { payload, echo, clip: (!from_trash).then_some(id) }
            }
            PasteStep::ImageBlob { blob_hash } => {
                let bytes = self
                    .store()?
                    .blobs()
                    .get(&blob_hash)?
                    .filter(|b| !b.is_empty())
                    .context("the image is missing")?;
                let payload = ClipboardPayload { entries: [("image/png".to_string(), bytes)].into() };
                Paste { payload, echo: blob_hash, clip: None }
            }
        })
    }

    fn copy(&self, paste: Paste) -> Result<()> {
        // wl-copy can also advertise the HTML bytes as plain text.
        let echo = match paste.payload.entries.get("text/html") {
            Some(bytes) if cfg!(target_os = "linux") => ClipboardEcho::Rich {
                plain: paste.echo,
                html: blake3::hash(bytes).to_hex().to_string(),
            },
            _ => ClipboardEcho::Paste(paste.echo),
        };
        self.write_clipboard(&paste.payload, echo)?;
        // A usage update must neither precede the write nor turn a successful write into a retry.
        if let Some(id) = paste.clip
            && let Ok(store) = self.store()
        {
            let _ = store.mark_used(id);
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
        let sync_spec = SyncWorkerSpec::from_config(&fresh, &self.sync_key_path);
        let mcp_spec = tailscale_mcp_spec(&fresh);
        let vault_policy = fresh.privacy.vault_key_storage;
        if let Ok(mut guard) = self.config.write() {
            *guard = fresh;
        }
        if let Ok(store) = self.store() {
            store.set_key_storage(vault_policy);
        }
        // Clear it first: a failed resume leaves recording paused, but the config is valid.
        if let Ok(mut pause) = self.config_pause.lock()
            && pause.take() == Some(true)
        {
            self.recording.resume()?;
        }
        self.sync_worker.update(sync_spec);
        self.mcp_http_worker.update(mcp_spec);
        self.new_work.notify();
        Ok(())
    }

    fn config_invalid(&self) -> bool {
        self.config_pause.lock().map_or(true, |pause| pause.is_some())
    }

    /// Resolve OS keyring / Vault key strictly OUTSIDE `Mutex<Store>` so a locked keyring prompt
    /// never blocks clipboard capture, IPC search, or paste operations (W5).
    fn ensure_vault_key_unlocked(&self) -> Result<()> {
        let backend = {
            let store = self.store()?;
            kopipe_store::OsKeyring::for_path(store.vault_key_path())
        };
        self.ensure_vault_key_unlocked_with(&backend)
    }

    fn ensure_vault_key_unlocked_with(
        &self,
        backend: &dyn kopipe_store::KeyringBackend,
    ) -> Result<()> {
        let plan = {
            let store = self.store()?;
            store.vault_unlock_plan()?
        };
        if let Some(plan) = plan {
            let bytes = kopipe_store::resolve_vault_key_bytes_unlocked(&plan, backend)?;
            let store = self.store()?;
            store.install_unlocked_vault_key(bytes)?;
        }
        Ok(())
    }
}

pub fn run_daemon() -> Result<()> {
    let recording = ClipboardRecording::default();
    let loaded = KopipeConfig::load();
    // Defaults would record apps and patterns that the user excluded, and could violate vault_key_storage.
    let initial_vault_policy = loaded.as_ref().ok().map(|c| c.privacy.vault_key_storage);
    let config_pause = loaded.is_err().then_some(true);
    if let Err(err) = &loaded {
        tracing::error!("recording paused until config.toml is fixed: {err:#}");
        recording.pause();
    }
    let initial_cfg = loaded.unwrap_or_default();
    let config = Arc::new(RwLock::new(initial_cfg.clone()));
    let store = Store::open_default_with_policy(initial_vault_policy).context("open kopipe store")?;
    let socket_path = default_socket_path();
    let listener = bind_listener(&socket_path)?;

    // Warm the embedded Japanese Romaji dictionary in the background so first search is instant.
    thread::spawn(kopipe_core::warm_romaji_dictionary);

    // Pre-warm the resident GPUI UI server in the background when running in a Wayland session
    // so even the very first `kopipe toggle` opens without cold-start latency.
    if is_gui_session_available() {
        thread::spawn(spawn_warm_ui_server);
    }

    let sync_key_path = crate::sync::default_sync_key_path();
    let state = Arc::new(DaemonState {
        store: Arc::new(Mutex::new(store)),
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
        new_work: Default::default(),
        sync_worker: WorkerGate::new(SyncWorkerSpec::from_config(&initial_cfg, &sync_key_path)),
        sync_key_path,
        sync_health: Default::default(),
        pairing: Default::default(),
        mcp_http_worker: WorkerGate::new(tailscale_mcp_spec(&initial_cfg)),
    });
    lookup::spawn_workers(&state);

    // Watch config.toml metadata so manual edits take effect automatically in daemon & resident UI.
    let cfg_watch_state = state.clone();
    thread::spawn(move || {
        let cfg_path = kopipe_core::default_config_path();
        let file_stamp = || {
            std::fs::metadata(&cfg_path)
                .ok()
                .map(|m| (m.modified().ok(), m.len()))
        };
        let mut last_stamp = file_stamp();
        loop {
            thread::sleep(Duration::from_millis(1500));
            let current_stamp = file_stamp();
            if current_stamp != last_stamp {
                last_stamp = current_stamp;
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
            if ipc::should_quarantine_entry(&cfg, &entry).is_some()
                && let Err(err) = ingest_state.ensure_vault_key_unlocked()
            {
                tracing::warn!("failed to unlock Vault key for secret quarantine: {err:#}");
                continue;
            }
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
                        ingest_state.new_work.notify();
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

    // Spawn offline-first Tailscale sync worker (hub server or client sync loop).
    spawn_sync_worker(state.clone());

    // Spawn optional Tailscale Streamable HTTP MCP server (Secret Vault tools always disabled).
    spawn_tailscale_mcp_worker(state.clone());

    tracing::info!("kopipe daemon listening on {}", socket_path.display());
    loop {
        match listener.accept() {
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
    match send_ui_command(&ui_sock, &UiCommand::DaemonStarted) {
        Ok(UiResponse::Error { .. }) => {
            // v1.1.0 does not know this message, so replace that popup with the current one.
            let _ = send_ui_command(&ui_sock, &UiCommand::Quit);
            for _ in 0..20 {
                if !ui_sock.exists() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        Ok(_) => return,
        Err(_) => {}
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

