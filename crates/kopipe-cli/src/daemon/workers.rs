use super::{ClipboardEcho, DaemonState};
use anyhow::Result;
use kopipe_core::{KopipeConfig, PasteStep};
use kopipe_ipc::IpcResponse;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SyncWorkerSpec {
    sync: kopipe_core::SyncConfig,
    privacy: kopipe_core::PrivacyConfig,
    sync_key_fingerprint: Option<String>,
}

impl SyncWorkerSpec {
    pub(super) fn from_config(cfg: &KopipeConfig, sync_key_path: &std::path::Path) -> Self {
        let sync_key_fingerprint = if cfg.sync.enabled && !cfg.sync.relay_only {
            kopipe_store::sync_crypto::sync_key_status(
                cfg.privacy.vault_key_storage,
                sync_key_path,
            )
            .fingerprint
        } else {
            None
        };
        Self {
            sync: cfg.sync.clone(),
            privacy: cfg.privacy.clone(),
            sync_key_fingerprint,
        }
    }
}

pub(super) fn tailscale_mcp_spec(cfg: &KopipeConfig) -> Option<crate::mcp_http::TailscaleMcpConfig> {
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
pub(super) struct WorkerGate<S> {
    state: Mutex<GateState<S>>,
    changed: Condvar,
}

impl<S: Clone + PartialEq> WorkerGate<S> {
    pub(super) fn new(initial: S) -> Self {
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

    pub(super) fn update(&self, next: S) -> bool {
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
    pub(super) fn stop(&self) {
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
    pub(super) fn generation(&self) -> u64 {
        self.state.lock().map(|g| g.generation).unwrap_or(0)
    }

    pub(super) fn begin_run(&self) -> Option<(S, u64, Arc<AtomicBool>)> {
        let mut guard = self.state.lock().ok()?;
        if guard.stopped {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.active_shutdown = Some(flag.clone());
        Some((guard.desired.clone(), guard.generation, flag))
    }

    pub(super) fn end_run(&self, flag: &Arc<AtomicBool>) {
        if let Ok(mut guard) = self.state.lock()
            && guard
                .active_shutdown
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, flag))
        {
            guard.active_shutdown = None;
        }
    }

    pub(super) fn wait_for_change(&self, seen_gen: u64, timeout: Option<Duration>) -> bool {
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


pub(super) fn hub_needs_tailscale(hub: &str) -> bool {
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

pub(super) fn spawn_sync_worker(state: Arc<DaemonState>) -> thread::JoinHandle<()> {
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
                    super::sync_setup::record_health(&state, Ok(()));
                    let result = crate::sync::run_sync_hub_with_key_path(
                        state.store.clone(),
                        hub_cfg,
                        &state.sync_key_path,
                        shutdown.clone(),
                    );
                    let requested_stop = shutdown.load(Ordering::Acquire);
                    state.sync_worker.end_run(&shutdown);
                    if let Err(err) = result {
                        super::sync_setup::record_health(&state, Err(&err));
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
                        let report = match crate::sync::sync_once_with_hub_shared(
                            &state.store,
                            &spec.sync,
                            &spec.privacy,
                            &ts_status,
                            &state.sync_key_path,
                        ) {
                            Ok(rep) => {
                                super::sync_setup::record_health(&state, Ok(()));
                                Some(rep)
                            }
                            Err(err) => {
                                super::sync_setup::record_health(&state, Err(&err));
                                if err
                                    .downcast_ref::<crate::sync::SyncKeyMismatchError>()
                                    .is_some()
                                {
                                    tracing::error!(
                                        "sync paused due to Sync Key mismatch (import the matching key or reset the relay store, then reload config): {err:#}"
                                    );
                                    if !state.sync_worker.wait_for_change(seen_gen, None) {
                                        break;
                                    }
                                    continue;
                                }
                                tracing::debug!(
                                    "sync cycle skipped (offline or hub unreachable): {err:#}"
                                );
                                None
                            }
                        };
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

pub(super) fn spawn_tailscale_mcp_worker(state: Arc<DaemonState>) -> thread::JoinHandle<()> {
    spawn_tailscale_mcp_worker_with(state, crate::mcp_http::run_tailscale_mcp_server)
}

pub(super) fn spawn_tailscale_mcp_worker_with<F>(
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


pub(super) fn handle_sync_now(state: &DaemonState) -> IpcResponse {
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
    let report = match crate::sync::sync_once_with_hub_shared(
        &state.store,
        &cfg.sync,
        &cfg.privacy,
        &ts_status,
        &state.sync_key_path,
    ) {
        Ok(rep) => {
            super::sync_setup::record_health(state, Ok(()));
            rep
        }
        Err(err) => {
            super::sync_setup::record_health(state, Err(&err));
            return IpcResponse::Error {
                message: format!("sync failed: {err:#}"),
            };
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

