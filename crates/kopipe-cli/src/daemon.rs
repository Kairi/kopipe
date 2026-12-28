use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, KopipeConfig, NewHistoryEntry,
    PasswordManagerPolicy, PasteStep, PasteStrategy, SecretAccessPolicy, WindowContext,
    PROGRAM_WRITE_TITLE, detect_secret_with_policy, has_sensitive_mime_hint,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, RecorderError, UiCommand, UiResponse, bind_listener, default_socket_path,
    default_ui_socket_path, handle_connection, send_ui_command,
};
use kopipe_platform::{
    ClipboardRecording, PlatformClipboardBackend, PlatformWindowBackend, is_gui_session_available,
    paste_in_order, run_clipboard_watcher,
};
use kopipe_store::Store;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant};
use std::thread;

mod lookup;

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

/// One paste, read in full before the first keystroke.
struct Paste {
    payload: ClipboardPayload,
    echo: String,
    /// The saved clip whose use this counts.
    clip: Option<ulid::Ulid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SyncWorkerSpec {
    sync: kopipe_core::SyncConfig,
    privacy: kopipe_core::PrivacyConfig,
}

impl SyncWorkerSpec {
    fn from_config(cfg: &KopipeConfig) -> Self {
        Self {
            sync: cfg.sync.clone(),
            privacy: cfg.privacy.clone(),
        }
    }
}

fn tailscale_mcp_spec(cfg: &KopipeConfig) -> Option<crate::mcp_http::TailscaleMcpConfig> {
    cfg.mcp
        .tailscale_enabled
        .then(|| crate::mcp_http::TailscaleMcpConfig {
            bind: cfg.mcp.tailscale_bind.clone(),
            port: cfg.mcp.tailscale_port,
            auth_token: cfg.mcp.tailscale_auth_token.clone(),
            read_only: cfg.mcp.tailscale_read_only || cfg.mcp.default_read_only,
            bundle_only: cfg.mcp.tailscale_bundle_only,
        })
}

struct GateState<S> {
    generation: u64,
    desired: S,
    active_shutdown: Option<Arc<AtomicBool>>,
    stopped: bool,
}

/// Coordinates safe stop/restart of a background listener or polling worker
/// whenever its relevant subset of `KopipeConfig` changes.
struct WorkerGate<S> {
    state: Mutex<GateState<S>>,
    changed: Condvar,
}

impl<S: Clone + PartialEq> WorkerGate<S> {
    fn new(initial: S) -> Self {
        Self {
            state: Mutex::new(GateState {
                generation: 0,
                desired: initial,
                active_shutdown: None,
                stopped: false,
            }),
            changed: Condvar::new(),
        }
    }

    fn update(&self, next: S) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        if guard.desired == next {
            return false;
        }
        guard.desired = next;
        guard.generation += 1;
        if let Some(flag) = &guard.active_shutdown {
            flag.store(true, Ordering::Release);
        }
        self.changed.notify_all();
        true
    }

    #[cfg(test)]
    fn stop(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.stopped = true;
            guard.generation += 1;
            if let Some(flag) = &guard.active_shutdown {
                flag.store(true, Ordering::Release);
            }
            self.changed.notify_all();
        }
    }

    #[cfg(test)]
    fn generation(&self) -> u64 {
        self.state.lock().map(|g| g.generation).unwrap_or(0)
    }

    fn begin_run(&self) -> Option<(S, u64, Arc<AtomicBool>)> {
        let mut guard = self.state.lock().ok()?;
        if guard.stopped {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.active_shutdown = Some(flag.clone());
        Some((guard.desired.clone(), guard.generation, flag))
    }

    fn end_run(&self, flag: &Arc<AtomicBool>) {
        if let Ok(mut guard) = self.state.lock()
            && guard
                .active_shutdown
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, flag))
        {
            guard.active_shutdown = None;
        }
    }

    fn wait_for_change(&self, seen_gen: u64, timeout: Option<Duration>) -> bool {
        let Ok(guard) = self.state.lock() else {
            return false;
        };
        let guard = match timeout {
            Some(dur) => match self
                .changed
                .wait_timeout_while(guard, dur, |g| !g.stopped && g.generation == seen_gen)
            {
                Ok((g, _)) => g,
                Err(_) => return false,
            },
            None => match self
                .changed
                .wait_while(guard, |g| !g.stopped && g.generation == seen_gen)
            {
                Ok(g) => g,
                Err(_) => return false,
            },
        };
        !guard.stopped
    }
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
    sync_worker: WorkerGate<SyncWorkerSpec>,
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
        self.write_clipboard(&paste.payload, ClipboardEcho::Paste(paste.echo))?;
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
        let sync_spec = SyncWorkerSpec::from_config(&fresh);
        let mcp_spec = tailscale_mcp_spec(&fresh);
        if let Ok(mut guard) = self.config.write() {
            *guard = fresh;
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
    let initial_cfg = loaded.unwrap_or_default();
    let config = Arc::new(RwLock::new(initial_cfg.clone()));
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
        sync_worker: WorkerGate::new(SyncWorkerSpec::from_config(&initial_cfg)),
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

fn hub_needs_tailscale(hub: &str) -> bool {
    let raw = hub.trim();
    if raw.is_empty() {
        return false;
    }
    let stripped = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw)
        .trim_end_matches('/');
    let host = if let Some(rest) = stripped.strip_prefix('[') {
        rest.split_once(']').map_or(stripped, |(ip, _)| ip)
    } else if stripped.matches(':').count() == 1 {
        stripped.rsplit_once(':').map_or(stripped, |(h, _)| h)
    } else {
        stripped
    };
    host.parse::<std::net::IpAddr>().is_err() && !host.eq_ignore_ascii_case("localhost")
}

fn spawn_sync_worker(state: Arc<DaemonState>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        while let Some((spec, seen_gen, shutdown)) = state.sync_worker.begin_run() {
            if !spec.sync.enabled {
                state.sync_worker.end_run(&shutdown);
                if !state.sync_worker.wait_for_change(seen_gen, None) {
                    break;
                }
                continue;
            }
            match spec.sync.role {
                kopipe_core::SyncRole::Hub => {
                    let mut hub_cfg = state.current_config();
                    hub_cfg.sync = spec.sync;
                    hub_cfg.privacy = spec.privacy;
                    let result =
                        crate::sync::run_sync_hub(state.store.clone(), hub_cfg, shutdown.clone());
                    let requested_stop = shutdown.load(Ordering::Acquire);
                    state.sync_worker.end_run(&shutdown);
                    if let Err(err) = result {
                        tracing::debug!(
                            "sync hub waiting (offline or Tailscale unavailable): {err:#}"
                        );
                        if !state
                            .sync_worker
                            .wait_for_change(seen_gen, Some(Duration::from_secs(5)))
                        {
                            break;
                        }
                    } else if !requested_stop
                        && !state
                            .sync_worker
                            .wait_for_change(seen_gen, Some(Duration::from_secs(5)))
                    {
                        break;
                    }
                }
                kopipe_core::SyncRole::Client => {
                    state.sync_worker.end_run(&shutdown);
                    let interval = Duration::from_secs(spec.sync.interval_secs.max(1));
                    if !spec.sync.hub.trim().is_empty() {
                        let ts_status = if hub_needs_tailscale(&spec.sync.hub) {
                            kopipe_platform::query_tailscale_status()
                        } else {
                            kopipe_core::TailscaleStatus::unavailable("direct endpoint")
                        };
                        let report = state.store.lock().ok().and_then(|store| {
                            match crate::sync::sync_once_with_hub(
                                &store,
                                &spec.sync,
                                &spec.privacy,
                                &ts_status,
                            ) {
                                Ok(rep) => Some(rep),
                                Err(err) => {
                                    tracing::debug!(
                                        "sync cycle skipped (offline or hub unreachable): {err:#}"
                                    );
                                    None
                                }
                            }
                        });
                        if let Some(rep) = report {
                            if rep.pushed_events > 0 || rep.pulled_events > 0 {
                                tracing::info!(
                                    hub = %rep.hub,
                                    pushed = rep.pushed_events,
                                    pulled = rep.pulled_events,
                                    "completed Tailscale sync cycle"
                                );
                            }
                            if spec.sync.auto_copy_remote
                                && let Some(item) = rep.newest_remote_history
                                && let Ok(paste) = state.prepare(PasteStep::Item {
                                    id: item.id,
                                    from_trash: false,
                                })
                            {
                                let _ = state.write_clipboard(
                                    &paste.payload,
                                    ClipboardEcho::Paste(paste.echo),
                                );
                            }
                        }
                    }
                    if !state.sync_worker.wait_for_change(seen_gen, Some(interval)) {
                        break;
                    }
                }
            }
        }
    })
}

fn spawn_tailscale_mcp_worker(state: Arc<DaemonState>) -> thread::JoinHandle<()> {
    spawn_tailscale_mcp_worker_with(state, crate::mcp_http::run_tailscale_mcp_server)
}

fn spawn_tailscale_mcp_worker_with<F>(
    state: Arc<DaemonState>,
    run_server: F,
) -> thread::JoinHandle<()>
where
    F: Fn(crate::mcp_http::TailscaleMcpConfig, Arc<AtomicBool>) -> Result<()> + Send + 'static,
{
    thread::spawn(move || {
        while let Some((spec, seen_gen, shutdown)) = state.mcp_http_worker.begin_run() {
            let Some(http_cfg) = spec else {
                state.mcp_http_worker.end_run(&shutdown);
                if !state.mcp_http_worker.wait_for_change(seen_gen, None) {
                    break;
                }
                continue;
            };
            let result = run_server(http_cfg, shutdown.clone());
            let requested_stop = shutdown.load(Ordering::Acquire);
            state.mcp_http_worker.end_run(&shutdown);
            if let Err(err) = result {
                tracing::debug!(
                    "Tailscale MCP HTTP server waiting (offline or Tailscale unavailable): {err:#}"
                );
                if !state
                    .mcp_http_worker
                    .wait_for_change(seen_gen, Some(Duration::from_secs(5)))
                {
                    break;
                }
            } else if !requested_stop
                && !state
                    .mcp_http_worker
                    .wait_for_change(seen_gen, Some(Duration::from_secs(5)))
            {
                break;
            }
        }
    })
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

fn with_store(state: &DaemonState, run: impl FnOnce(&Store) -> Result<IpcResponse>) -> IpcResponse {
    state.store().and_then(|store| run(&store)).unwrap_or_else(|err| IpcResponse::Error {
        message: err.to_string(),
    })
}

/// Pastes what the clipboard holds now, then each of `rest`.
fn auto_paste(
    state: &Arc<DaemonState>,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    rest: impl IntoIterator<Item = Paste> + Send + 'static,
) {
    if strategy == PasteStrategy::CopyOnly {
        return;
    }
    let state = state.clone();
    thread::spawn(move || {
        let window = PlatformWindowBackend::new(state.current_config());
        if let Err(err) = paste_in_order(&window, target.as_ref(), strategy, rest, |paste| state.copy(paste)) {
            tracing::warn!("auto-paste failed: {err:#}");
        }
    });
}

fn dispatch_request(state: &Arc<DaemonState>, req: IpcRequest) -> IpcResponse {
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
        IpcRequest::Status => with_store(state, |store| {
            let stats = store.stats()?;
            Ok(IpcResponse::Status {
                paused: state.recording.is_paused(),
                recorder_error: state.recorder_error.get().copied(),
                history_count: stats.total_items,
                pinned_count: stats.pinned_items,
                sync_record_count: stats.sync_record_count,
                host_id: store.host_id().to_string(),
                hostname: store.hostname().to_string(),
            })
        }),
        IpcRequest::Bootstrap { history_limit } => with_store(state, |store| {
            // Older clients use zero to request the default history page.
            let items = store.popup_history(if history_limit == 0 { 200 } else { history_limit })?;
            let snippets = store.list_snippets("")?;
            Ok(IpcResponse::Bootstrap {
                paused: state.recording.is_paused(),
                recorder_error: state.recorder_error.get().copied(),
                host_id: store.host_id().to_string(),
                hostname: store.hostname().to_string(),
                items,
                trashed_items: Vec::new(),
                snippets,
            })
        }),
        IpcRequest::Search { query } => {
            let romaji = state.current_config().features.romaji_search;
            with_store(state, |store| {
                let items = store.search_history_with_romaji(&query, romaji)?;
                Ok(IpcResponse::HistoryList { items })
            })
        }
        IpcRequest::GetItem { id } => with_store(state, |store| {
            let item = match id {
                Some(ulid) => store.get_history_item(ulid),
                None => store
                    .search_history(&kopipe_core::HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })
                    .map(|mut list| list.pop()),
            }?;
            Ok(IpcResponse::HistoryItemDetail { item })
        }),
        IpcRequest::WriteClipboard {
            text,
            record,
            source_app,
        } => handle_write_clipboard(state, text, record, source_app),
        IpcRequest::TogglePin { id } => with_store(state, |store| {
            let pinned = store.toggle_pin(id)?.context("item not found")?;
            Ok(IpcResponse::PinState { pinned })
        }),
        IpcRequest::Delete { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.soft_delete(id)? })
        }),
        IpcRequest::ListTrash { limit } => with_store(state, |store| {
            Ok(IpcResponse::HistoryList { items: store.list_trashed_history(limit)? })
        }),
        IpcRequest::RestoreHistoryItem { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.restore_history_item(id)? })
        }),
        IpcRequest::PurgeHistoryItem { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.purge_history_item(id)? })
        }),
        IpcRequest::ClearUnpinned => with_store(state, |store| {
            Ok(IpcResponse::Cleared { count: store.clear_unpinned()? })
        }),
        IpcRequest::Stats => with_store(state, |store| {
            Ok(IpcResponse::Stats { summary: store.stats()? })
        }),
        IpcRequest::ReloadConfig => match state.reload_config() {
            Ok(()) => IpcResponse::Ok,
            Err(err) => IpcResponse::Error {
                message: err.to_string(),
            },
        },
        IpcRequest::SyncNow => handle_sync_now(state),
        IpcRequest::ListSecrets { query } => with_store(state, |store| {
            Ok(IpcResponse::SecretList { secrets: store.list_secrets(&query)? })
        }),
        IpcRequest::AddSecret {
            label,
            value,
            source_app,
        } => {
            let cfg = state.current_config();
            with_store(state, |store| {
                let secret = store.record_secret(
                    label,
                    "manual".to_string(),
                    value,
                    source_app,
                    cfg.privacy.secret_ttl_hours,
                )?;
                Ok(IpcResponse::SecretSaved { secret })
            })
        }
        IpcRequest::DeleteSecret { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.delete_secret(id)? })
        }),
        IpcRequest::ToggleSecretPin { id } => with_store(state, |store| {
            let pinned = store
                .toggle_secret_pin(id)?
                .with_context(|| format!("secret {id} not found"))?;
            Ok(IpcResponse::PinState { pinned })
        }),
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
            auto_paste(state, strategy, target, None);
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
        IpcRequest::ListSecretAudits { limit } => with_store(state, |store| {
            Ok(IpcResponse::SecretAuditList { records: store.list_secret_audits(limit)? })
        }),
        IpcRequest::PasteItem {
            id,
            from_trash,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Item { id, from_trash }], strategy, target),
        IpcRequest::PasteText {
            text,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Text { text }], strategy, target),
        IpcRequest::PasteFileUri {
            file_uri,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Files { uris: file_uri }], strategy, target),
        IpcRequest::PasteSteps {
            steps,
            strategy,
            target,
        } => handle_paste(state, steps, strategy, target),
        IpcRequest::PasteImageFile {
            png_path,
            strategy,
            target,
            save_to_history,
        } => handle_paste_image_file(state, png_path, strategy, target, save_to_history),
        IpcRequest::RecordColor { hex } => with_store(state, |store| {
            let item = store.record_history(color_entry(hex.trim().to_string()))?;
            Ok(IpcResponse::HistoryUpdated { item })
        }),
        IpcRequest::UpdateHistoryText { id, text, expected_hash } => with_store(state, |store| {
            let item = store.update_history_text_if_current(id, text, expected_hash.as_deref())?
                .context("item changed or missing")?;
            state.new_work.notify();
            Ok(IpcResponse::HistoryUpdated { item })
        }),
        IpcRequest::ListSnippets { query } => {
            let romaji = state.current_config().features.romaji_search;
            with_store(state, |store| {
                let bundle = store.list_snippets_with_romaji(&query, romaji)?;
                Ok(IpcResponse::SnippetList { bundle })
            })
        }
        IpcRequest::UpsertSnippet {
            id,
            folder_name,
            title,
            body,
            shortcut_keyword,
            image_blob_hash,
        } => with_store(state, |store| {
            let folder = folder_name.as_deref();
            let snippet = store.upsert_snippet_with_image(
                id,
                folder,
                title,
                body,
                shortcut_keyword,
                image_blob_hash,
            )?;
            Ok(IpcResponse::SnippetSaved { snippet })
        }),
        IpcRequest::EditSnippetFolders { edit } => with_store(state, |store| {
            Ok(IpcResponse::SnippetList { bundle: store.edit_snippet_folders(&edit)? })
        }),
        IpcRequest::DeleteSnippet { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.delete_snippet(id)? })
        }),
        IpcRequest::MarkSnippetUsed { id } => with_store(state, |store| {
            store.mark_snippet_used(id)?;
            Ok(IpcResponse::Ok)
        }),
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

fn handle_sync_now(state: &DaemonState) -> IpcResponse {
    let cfg = state.current_config();
    if !cfg.sync.enabled {
        return IpcResponse::Error {
            message: "Tailscale sync is disabled (enable it in Settings or run `kopipe sync init`)"
                .to_string(),
        };
    }
    if cfg.sync.role == kopipe_core::SyncRole::Hub {
        let _ = state.store.lock().map(|store| {
            store.compact_sync_events(cfg.sync.max_sync_events, cfg.sync.event_retention_days, true)
        });
        return IpcResponse::SyncCompleted {
            hub: format!("hub ({}:{})", cfg.sync.bind, cfg.sync.port),
            pushed_events: 0,
            pulled_events: 0,
        };
    }
    if cfg.sync.hub.trim().is_empty() {
        return IpcResponse::Error {
            message: "sync.hub is not configured (run `kopipe sync init --client <host>`)"
                .to_string(),
        };
    }
    let ts_status = if hub_needs_tailscale(&cfg.sync.hub) {
        kopipe_platform::query_tailscale_status()
    } else {
        kopipe_core::TailscaleStatus::unavailable("direct endpoint")
    };
    let report = {
        let Ok(store) = state.store.lock() else {
            return IpcResponse::Error {
                message: "store lock poisoned".to_string(),
            };
        };
        match crate::sync::sync_once_with_hub(&store, &cfg.sync, &cfg.privacy, &ts_status) {
            Ok(rep) => rep,
            Err(err) => {
                return IpcResponse::Error {
                    message: format!("sync failed: {err:#}"),
                };
            }
        }
    };
    if cfg.sync.auto_copy_remote
        && let Some(item) = report.newest_remote_history
        && let Ok(paste) = state.prepare(PasteStep::Item {
            id: item.id,
            from_trash: false,
        })
    {
        let _ = state.write_clipboard(&paste.payload, ClipboardEcho::Paste(paste.echo));
    }
    IpcResponse::SyncCompleted {
        hub: report.hub,
        pushed_events: report.pushed_events,
        pulled_events: report.pulled_events,
    }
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
        let entry = NewHistoryEntry::text(app, PROGRAM_WRITE_TITLE, text);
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

fn handle_paste(
    state: &Arc<DaemonState>,
    steps: Vec<PasteStep>,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let app = target.as_ref().map(|window| window.app_class.as_str());
    let strategy = match strategy {
        PasteStrategy::Auto => state.current_config().effective_paste_strategy(app),
        chosen => chosen,
    };
    let copy_first = || {
        anyhow::ensure!(
            steps.len() == 1 || strategy != PasteStrategy::CopyOnly,
            "the clipboard holds one of these at a time"
        );
        // Read everything first. A missing image must not leave half of a selection pasted.
        let mut pastes = steps.into_iter().map(|step| state.prepare(step)).collect::<Result<Vec<_>>>()?.into_iter();
        state.copy(pastes.next().context("nothing to paste")?).context("failed to set clipboard")?;
        Ok(pastes)
    };
    match copy_first() {
        Ok(rest) => auto_paste(state, strategy, target, rest),
        Err(err) => return IpcResponse::Error { message: format!("{err:#}") },
    }
    IpcResponse::Ok
}

fn handle_paste_image_file(
    state: &Arc<DaemonState>,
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
        state.new_work.notify();
    }

    let mut entries = BTreeMap::new();
    entries.insert("image/png".to_string(), bytes);
    let payload = ClipboardPayload { entries };
    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(hash)) {
        return IpcResponse::Error {
            message: format!("failed to copy edited image: {err}"),
        };
    }

    auto_paste(state, strategy, target, None);
    IpcResponse::Ok
}

pub(crate) fn color_entry(hex: String) -> NewHistoryEntry {
    let app = if cfg!(target_os = "linux") { "hyprpicker" } else { "color-picker" };
    NewHistoryEntry {
        kind: ContentKind::Color,
        ..NewHistoryEntry::text(app, "Color Picker", hex)
    }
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
    if let Ok(mut timed) = state.timed_secret_grants.lock()
        && let Some(&expires) = timed.get(&timed_key)
    {
        if Instant::now() < expires {
            record_audit("approved_15m");
            return IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_15m".to_string(),
            };
        }
        timed.remove(&timed_key);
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

    pub(super) fn test_state(store: Store) -> Arc<DaemonState> {
        let initial = KopipeConfig::default();
        Arc::new(DaemonState {
            store: Arc::new(Mutex::new(store)),
            config: Arc::new(RwLock::new(initial.clone())),
            recording: Default::default(),
            recorder_error: OnceLock::new(),
            config_pause: Default::default(),
            pending_echoes: Default::default(),
            pending_approvals: Default::default(),
            session_secret_grants: Default::default(),
            timed_secret_grants: Default::default(),
            command_secret_grants: Default::default(),
            clipboard: Box::new(TestClipboard),
            new_work: Default::default(),
            sync_worker: WorkerGate::new(SyncWorkerSpec::from_config(&initial)),
            mcp_http_worker: WorkerGate::new(tailscale_mcp_spec(&initial)),
        })
    }

    fn copy_only(state: &Arc<DaemonState>, step: PasteStep) -> IpcResponse {
        handle_paste(state, vec![step], PasteStrategy::CopyOnly, None)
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

            // Windows and macOS stay paused when the test host has no clipboard to read.
            let resumed = state.apply_config(KopipeConfig::default()).is_ok();
            assert_eq!(state.recording.is_paused(), user_paused || !resumed);
            handle_write_clipboard(&state, "allowed".into(), true, None);
            assert_eq!(state.store.lock().unwrap().history_count().unwrap(), 1);
        }
    }

    #[test]
    fn failed_write_does_not_hide_a_subsequent_copy() {
        let state = test_state(Store::open_in_memory().unwrap());
        let response = copy_only(&state, PasteStep::Text { text: "blocked".into() });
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
            let result = copy_only(&state, PasteStep::Text { text: text.into() });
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
        let result = copy_only(&state, PasteStep::Item { id: item.id, from_trash: true });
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
        let result = copy_only(&state, PasteStep::Item { id: item.id, from_trash: false });
        assert!(matches!(result, IpcResponse::Error { .. }));
        let current = state.store.lock().unwrap().get_history_item(item.id).unwrap().unwrap();
        assert_eq!(current.use_count, item.use_count);
    }

    #[test]
    fn a_selection_that_cannot_be_pasted_in_full_writes_nothing() {
        let state = test_state(Store::open_in_memory().unwrap());
        let text = |text: &str| PasteStep::Text { text: text.into() };
        let deleted = PasteStep::Item { id: ulid::Ulid::new(), from_trash: false };
        for (steps, strategy) in [
            (vec![text("first"), deleted], PasteStrategy::CtrlV),
            (vec![text("first"), text("second")], PasteStrategy::CopyOnly),
            (vec![], PasteStrategy::CtrlV),
        ] {
            let result = handle_paste(&state, steps, strategy, None);
            assert!(matches!(result, IpcResponse::Error { .. }));
            assert!(!echo(&state, "first"), "half of the selection reached the clipboard");
        }
    }

    pub(super) fn observed_text(text: &str) -> NewHistoryEntry {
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

    fn reserve_free_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        listener.local_addr().unwrap().port()
    }

    fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            thread::sleep(Duration::from_millis(25));
        }
        pred()
    }

    #[test]
    fn sync_worker_live_reloads_enable_token_port_role_and_disable() -> Result<()> {
        let state = test_state(Store::open_in_memory()?);
        let worker = spawn_sync_worker(state.clone());

        let port_a = reserve_free_port();
        let port_b = reserve_free_port();

        // Starts disabled: port_a is not listening.
        assert!(crate::sync::probe_hub_health("127.0.0.1", port_a).is_none());

        // Enable Hub on port_a with token "tok1".
        let mut cfg = KopipeConfig::default();
        cfg.sync.enabled = true;
        cfg.sync.role = kopipe_core::SyncRole::Hub;
        cfg.sync.bind = "127.0.0.1".into();
        cfg.sync.port = port_a;
        cfg.sync.auth_token = "tok1".into();
        state.apply_config(cfg.clone())?;

        assert!(wait_until(Duration::from_secs(3), || {
            crate::sync::probe_hub_health("127.0.0.1", port_a).is_some()
        }));
        let unauth = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v1/sync/status")
                .auth_token("wrong")
                .max_response_bytes(8192),
        )?;
        assert_eq!(unauth.status, 401);
        let ok = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v1/sync/status")
                .auth_token("tok1")
                .max_response_bytes(8192),
        )?;
        assert_eq!(ok.status, 200);

        // Unrelated UI config change must not restart the sync worker.
        let gen_before = state.sync_worker.generation();
        let mut ui_only = cfg.clone();
        ui_only.ui.font_size = 18.0;
        state.apply_config(ui_only)?;
        assert_eq!(state.sync_worker.generation(), gen_before);

        // Rotating auth_token on the same port restarts the Hub cleanly.
        cfg.sync.auth_token = "tok2".into();
        state.apply_config(cfg.clone())?;
        assert!(wait_until(Duration::from_secs(3), || {
            crate::http_util::http_request(
                &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v1/sync/status")
                    .auth_token("tok2")
                    .max_response_bytes(8192),
            )
            .is_ok_and(|r| r.status == 200)
        }));
        let old_tok = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v1/sync/status")
                .auth_token("tok1")
                .max_response_bytes(8192),
        )?;
        assert_eq!(old_tok.status, 401);

        // Moving to port_b stops port_a and serves on port_b.
        cfg.sync.port = port_b;
        state.apply_config(cfg.clone())?;
        assert!(wait_until(Duration::from_secs(3), || {
            crate::sync::probe_hub_health("127.0.0.1", port_b).is_some()
                && crate::sync::probe_hub_health("127.0.0.1", port_a).is_none()
        }));

        // Switching role to Client stops the Hub listener and syncs from a remote Hub.
        let remote_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let remote_clip = remote_store
            .lock()
            .unwrap()
            .record_history(NewHistoryEntry::text("foot", "term", "synced-after-role-switch".into()))?;
        let mut remote_cfg = KopipeConfig::default();
        remote_cfg.sync.enabled = true;
        remote_cfg.sync.role = kopipe_core::SyncRole::Hub;
        remote_cfg.sync.auth_token = "remote-tok".into();
        let (remote_addr, remote_shutdown, remote_handle) = crate::sync::spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            remote_store,
            remote_cfg,
        )?;

        cfg.sync.role = kopipe_core::SyncRole::Client;
        cfg.sync.hub = format!("127.0.0.1:{}", remote_addr.port());
        cfg.sync.auth_token = "remote-tok".into();
        cfg.sync.interval_secs = 1;
        state.apply_config(cfg.clone())?;

        assert!(wait_until(Duration::from_secs(3), || {
            crate::sync::probe_hub_health("127.0.0.1", port_b).is_none()
                && state
                    .store
                    .lock()
                    .unwrap()
                    .get_history_item(remote_clip.id)
                    .ok()
                    .flatten()
                    .is_some()
        }));

        // Disabling stops sync cleanly.
        cfg.sync.enabled = false;
        state.apply_config(cfg)?;
        state.sync_worker.stop();
        worker.join().expect("join sync worker");

        remote_shutdown.store(true, Ordering::Release);
        remote_handle.join().expect("join remote hub");
        Ok(())
    }

    #[test]
    fn tailscale_mcp_worker_live_reloads_token_modes_port_and_disable() -> Result<()> {
        let state = test_state(Store::open_in_memory()?);
        let worker = spawn_tailscale_mcp_worker(state.clone());

        let port_a = reserve_free_port();
        let port_b = reserve_free_port();

        let tools_list = |port: u16, token: &str| -> Option<(u16, Vec<String>)> {
            let body = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
            let resp = crate::http_util::http_request(
                &crate::http_util::HttpClientRequest::new("127.0.0.1", port, "POST", "/mcp")
                    .auth_token(token)
                    .content_type(Some("application/json"))
                    .body(body)
                    .max_response_bytes(1024 * 1024),
            )
            .ok()?;
            let names = serde_json::from_slice::<serde_json::Value>(&resp.body)
                .ok()
                .and_then(|v| v["result"]["tools"].as_array().cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter_map(|t| t["name"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some((resp.status, names))
        };

        // Enable full (non-read-only, non-bundle-only) remote MCP with token "mcp1".
        let mut cfg = KopipeConfig::default();
        cfg.mcp.tailscale_enabled = true;
        cfg.mcp.tailscale_bind = "127.0.0.1".into();
        cfg.mcp.tailscale_port = port_a;
        cfg.mcp.tailscale_auth_token = "mcp1".into();
        cfg.mcp.tailscale_read_only = false;
        cfg.mcp.tailscale_bundle_only = false;
        state.apply_config(cfg.clone())?;

        assert!(wait_until(Duration::from_secs(3), || {
            tools_list(port_a, "mcp1").is_some_and(|(s, names)| {
                s == 200
                    && names.iter().any(|n| n == "clipboard_write")
                    && !names.iter().any(|n| n == "secret_list" || n == "secret_get")
            })
        }));

        // Unrelated config change does not bump MCP worker generation.
        let gen_before = state.mcp_http_worker.generation();
        let mut unrelated = cfg.clone();
        unrelated.ui.compact_mode = true;
        state.apply_config(unrelated)?;
        assert_eq!(state.mcp_http_worker.generation(), gen_before);

        // Switching to read_only on same port removes write tools.
        cfg.mcp.tailscale_read_only = true;
        state.apply_config(cfg.clone())?;
        assert!(wait_until(Duration::from_secs(3), || {
            tools_list(port_a, "mcp1").is_some_and(|(s, names)| {
                s == 200
                    && !names.iter().any(|n| n == "clipboard_write")
                    && names.iter().any(|n| n == "clipboard_search")
            })
        }));

        // Switching to bundle_only + rotating auth_token + moving to port_b.
        cfg.mcp.tailscale_bundle_only = true;
        cfg.mcp.tailscale_auth_token = "mcp2".into();
        cfg.mcp.tailscale_port = port_b;
        state.apply_config(cfg.clone())?;
        assert!(wait_until(Duration::from_secs(3), || {
            tools_list(port_a, "mcp1").is_none()
                && tools_list(port_b, "mcp1").is_some_and(|(s, _)| s == 401)
                && tools_list(port_b, "mcp2")
                    .is_some_and(|(s, names)| s == 200 && names == vec!["clipboard_get_bundle"])
        }));

        // Disabling closes the listener.
        cfg.mcp.tailscale_enabled = false;
        state.apply_config(cfg)?;
        assert!(wait_until(Duration::from_secs(3), || {
            tools_list(port_b, "mcp2").is_none()
        }));

        state.mcp_http_worker.stop();
        worker.join().expect("join mcp http worker");
        Ok(())
    }
}
