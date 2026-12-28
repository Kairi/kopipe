use crate::http_util::{
    HttpClientRequest, HttpRequest, check_bearer_auth, http_request, read_http_request,
    write_http_read_error, write_http_response, write_json_bytes, write_json_response,
    write_json_response_with_headers,
};
use anyhow::{Context, Result, bail};
use kopipe_core::{
    KopipeConfig, PrivacyConfig, SYNC_PROTOCOL_VERSION, SyncConfig, SyncPullRequest,
    SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncStatusResponse, TailscaleStatus,
};
use kopipe_platform::{
    query_tailscale_status, record_remote_shell_command, resolve_bind_addr, resolve_hub_endpoint,
};
use kopipe_store::{Store, SyncIngestResult, SyncPeerUpdate};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
#[cfg(test)]
use std::net::SocketAddr;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const MAX_JSON_BODY: usize = 32 * 1024 * 1024;
const MAX_EVENTS_PER_BATCH: usize = 100;

#[derive(Debug, Clone, Default)]
pub struct SyncCycleReport {
    pub hub: String,
    pub pushed_events: usize,
    pub pushed_blobs: usize,
    pub pulled_events: usize,
    pub pulled_blobs: usize,
    pub newest_remote_history: Option<kopipe_core::HistoryItem>,
}

/// Bind and run the Atuin-inspired kopipe Sync Hub HTTP server on the configured Tailscale IP.
pub fn run_sync_hub(
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let ts_status = if bind_needs_tailscale(&config.sync.bind) {
        query_tailscale_status()
    } else {
        TailscaleStatus::unavailable("direct bind")
    };
    let addr = resolve_bind_addr(&config.sync.bind, config.sync.port, &ts_status)?;
    let listener = TcpListener::bind(addr)
        .with_context(|| format!("bind kopipe sync hub on {addr}"))?;
    tracing::info!("kopipe sync hub listening on http://{addr}");
    serve_sync_listener(listener, store, config, shutdown)
}

fn bind_needs_tailscale(bind: &str) -> bool {
    let trimmed = bind.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("tailscale")
}

/// Bind to a specific address (used by tests and explicit overrides).
pub fn serve_sync_listener(
    listener: TcpListener,
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    listener.set_nonblocking(true)?;
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = stream.set_nonblocking(false);
                let store = store.clone();
                let cfg = config.clone();
                thread::spawn(move || {
                    if let Err(err) = handle_hub_connection(stream, &store, &cfg) {
                        tracing::debug!("sync hub connection error: {err:#}");
                    }
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                tracing::warn!("sync hub accept error: {err:#}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

fn handle_hub_connection(
    mut stream: TcpStream,
    store: &Arc<Mutex<Store>>,
    cfg: &KopipeConfig,
) -> Result<()> {
    let max_body = cfg.sync.max_blob_bytes.max(MAX_JSON_BODY);
    let req = match read_http_request(&stream, max_body) {
        Ok(req) => req,
        Err(err) => {
            if write_http_read_error(&mut stream, &err)? {
                return Ok(());
            }
            return Err(err);
        }
    };

    if req.method == "GET" && req.path == "/health" {
        let (host_id, hostname) = {
            let guard = store.lock().ok().context("store lock poisoned")?;
            (guard.host_id().to_string(), guard.hostname().to_string())
        };
        return write_json_response(
            &mut stream,
            200,
            "OK",
            &json!({
                "ok": true,
                "role": "hub",
                "protocol_version": SYNC_PROTOCOL_VERSION,
                "host_id": host_id,
                "hostname": hostname,
                "secrets_synced": false,
            }),
        );
    }

    if !check_bearer_auth(&req, &cfg.sync.auth_token) {
        return write_json_response_with_headers(
            &mut stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", "Bearer")],
            &json!({ "error": "unauthorized" }),
        );
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/v1/sync/status") => handle_hub_status(&mut stream, store),
        ("POST", "/api/v1/sync/push") => handle_hub_push(&mut stream, &req, store, cfg),
        ("POST", "/api/v1/sync/pull") => handle_hub_pull(&mut stream, &req, store),
        (method, path) if path.starts_with("/api/v1/sync/blobs/") => {
            let hash = path.trim_start_matches("/api/v1/sync/blobs/");
            handle_hub_blob(&mut stream, method, hash, &req, store, cfg.sync.max_blob_bytes)
        }
        _ => write_json_response(
            &mut stream,
            404,
            "Not Found",
            &json!({ "error": "not found" }),
        ),
    }
}

fn handle_hub_status(stream: &mut TcpStream, store: &Arc<Mutex<Store>>) -> Result<()> {
    let resp = {
        let guard = store.lock().ok().context("store lock poisoned")?;
        SyncStatusResponse {
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            hub_host_id: guard.host_id().to_string(),
            hub_hostname: guard.hostname().to_string(),
            host_seqs: guard.sync_host_seqs()?,
            total_events: guard.sync_total_count()?,
        }
    };
    write_json_bytes(stream, 200, "OK", &serde_json::to_vec(&resp)?)
}

fn handle_hub_push(
    stream: &mut TcpStream,
    req: &HttpRequest,
    store: &Arc<Mutex<Store>>,
    cfg: &KopipeConfig,
) -> Result<()> {
    let push: SyncPushRequest = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(err) => {
            return write_json_response(
                stream,
                400,
                "Bad Request",
                &json!({ "error": format!("invalid push payload: {err}") }),
            );
        }
    };

    let (ingest, host_seqs): (SyncIngestResult, _) = {
        let guard = store.lock().ok().context("store lock poisoned")?;
        let res = guard.ingest_remote_events(&push.events, &cfg.sync, &cfg.privacy)?;
        let synced_at = now_ms();
        let mut push_peers: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
        for ev in &push.events {
            if ev.host_id != guard.host_id() {
                let entry = push_peers
                    .entry(ev.host_id.as_str())
                    .or_insert((ev.hostname.as_str(), 0));
                if !ev.hostname.trim().is_empty() {
                    entry.0 = ev.hostname.as_str();
                }
                entry.1 += 1;
            }
        }
        for (peer_host_id, (peer_hostname, count)) in push_peers {
            let _ = guard.record_sync_peer(&SyncPeerUpdate {
                host_id: peer_host_id,
                hostname: peer_hostname,
                role: "client",
                synced_at_ms: synced_at,
                last_pushed_events: 0,
                last_pulled_events: count,
                total_events_delta: 0,
            });
        }
        let _ = guard.compact_sync_events(
            cfg.sync.max_sync_events,
            cfg.sync.event_retention_days,
            true,
        );
        let seqs = guard.sync_host_seqs()?;
        (res, seqs)
    };

    for cmd in &ingest.remote_shell_commands {
        let _ = record_remote_shell_command(
            &cmd.command,
            &cmd.shell,
            cmd.cwd.as_deref(),
            cmd.timestamp_ms,
        );
    }

    write_json_bytes(
        stream,
        200,
        "OK",
        &serde_json::to_vec(&SyncPushResponse {
            accepted: ingest.accepted,
            skipped: ingest.skipped,
            host_seqs,
        })?,
    )
}

fn handle_hub_pull(
    stream: &mut TcpStream,
    req: &HttpRequest,
    store: &Arc<Mutex<Store>>,
) -> Result<()> {
    let pull: SyncPullRequest = match serde_json::from_slice(&req.body) {
        Ok(p) => p,
        Err(err) => {
            return write_json_response(
                stream,
                400,
                "Bad Request",
                &json!({ "error": format!("invalid pull payload: {err}") }),
            );
        }
    };
    let limit = if pull.limit == 0 {
        MAX_EVENTS_PER_BATCH
    } else {
        pull.limit.min(500)
    };
    let (events, has_more) = {
        let guard = store.lock().ok().context("store lock poisoned")?;
        let (events, has_more) = guard.sync_events_since(&pull.since, limit)?;
        if let Some(client_host_id) = pull.client_host_id.as_deref().map(str::trim)
            && !client_host_id.is_empty()
            && client_host_id != guard.host_id()
        {
            let client_hostname = pull
                .client_hostname
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(client_host_id);
            let sent = events.len() as u64;
            let _ = guard.record_sync_peer(&SyncPeerUpdate {
                host_id: client_host_id,
                hostname: client_hostname,
                role: "client",
                synced_at_ms: now_ms(),
                last_pushed_events: sent,
                last_pulled_events: 0,
                total_events_delta: sent,
            });
        }
        (events, has_more)
    };
    write_json_bytes(
        stream,
        200,
        "OK",
        &serde_json::to_vec(&SyncPullResponse { events, has_more })?,
    )
}

fn is_valid_hex_hash(hash: &str) -> bool {
    !hash.is_empty()
        && hash.len() <= 128
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn handle_hub_blob(
    stream: &mut TcpStream,
    method: &str,
    hash: &str,
    req: &HttpRequest,
    store: &Arc<Mutex<Store>>,
    max_blob_bytes: usize,
) -> Result<()> {
    if !is_valid_hex_hash(hash) {
        return write_json_response(
            stream,
            400,
            "Bad Request",
            &json!({ "error": "invalid blob hash" }),
        );
    }

    match method {
        "HEAD" => {
            let exists = {
                let guard = store.lock().ok().context("store lock poisoned")?;
                guard.blobs().get(hash)?.is_some()
            };
            if exists {
                write_http_response(stream, 200, "OK", "application/octet-stream", &[])
            } else {
                write_http_response(stream, 404, "Not Found", "application/octet-stream", &[])
            }
        }
        "GET" => {
            let bytes = {
                let guard = store.lock().ok().context("store lock poisoned")?;
                guard.blobs().get(hash)?
            };
            match bytes {
                Some(data) => write_http_response(stream, 200, "OK", "application/octet-stream", &data),
                None => write_json_response(
                    stream,
                    404,
                    "Not Found",
                    &json!({ "error": "blob not found" }),
                ),
            }
        }
        "PUT" => {
            if req.body.len() > max_blob_bytes {
                return write_json_response(
                    stream,
                    413,
                    "Payload Too Large",
                    &json!({ "error": "blob exceeds max_blob_bytes" }),
                );
            }
            let actual = blake3::hash(&req.body).to_hex().to_string();
            if !actual.eq_ignore_ascii_case(hash) {
                return write_json_response(
                    stream,
                    400,
                    "Bad Request",
                    &json!({ "error": "blob hash mismatch" }),
                );
            }
            let stored = {
                let guard = store.lock().ok().context("store lock poisoned")?;
                guard.blobs().put(&req.body)?
            };
            write_json_response(stream, 200, "OK", &json!({ "ok": true, "hash": stored }))
        }
        _ => write_json_response(
            stream,
            405,
            "Method Not Allowed",
            &json!({ "error": "method not allowed" }),
        ),
    }
}

trait SyncStoreAccess {
    fn with_store<R>(&self, f: impl FnOnce(&Store) -> Result<R>) -> Result<R>;
}

impl SyncStoreAccess for Store {
    fn with_store<R>(&self, f: impl FnOnce(&Store) -> Result<R>) -> Result<R> {
        f(self)
    }
}

impl SyncStoreAccess for Mutex<Store> {
    fn with_store<R>(&self, f: impl FnOnce(&Store) -> Result<R>) -> Result<R> {
        let guard = self.lock().ok().context("store lock poisoned")?;
        f(&guard)
    }
}

/// Perform one full offline-safe push + pull cycle against the configured Tailscale sync hub.
pub fn sync_once_with_hub(
    store: &Store,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    ts_status: &TailscaleStatus,
) -> Result<SyncCycleReport> {
    let (host, port) = resolve_hub_endpoint(&sync_cfg.hub, sync_cfg.port, ts_status)?;
    sync_once_to_endpoint(store, sync_cfg, privacy, &host, port)
}

/// Same as `sync_once_with_hub`, acquiring `Mutex<Store>` only for brief DB reads/writes
/// and never across network I/O so clipboard capture and IPC stay responsive.
pub fn sync_once_with_hub_shared(
    store: &Mutex<Store>,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    ts_status: &TailscaleStatus,
) -> Result<SyncCycleReport> {
    let (host, port) = resolve_hub_endpoint(&sync_cfg.hub, sync_cfg.port, ts_status)?;
    sync_once_to_endpoint_inner(store, sync_cfg, privacy, &host, port)
}

pub fn sync_once_to_endpoint(
    store: &Store,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    host: &str,
    port: u16,
) -> Result<SyncCycleReport> {
    sync_once_to_endpoint_inner(store, sync_cfg, privacy, host, port)
}

fn sync_once_to_endpoint_inner<S: SyncStoreAccess>(
    store: &S,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    host: &str,
    port: u16,
) -> Result<SyncCycleReport> {
    let mut report = SyncCycleReport {
        hub: format!("{host}:{port}"),
        ..Default::default()
    };

    // 1. Fetch hub vector clock (zero store lock held during HTTP I/O).
    let status_resp = http_request(
        &HttpClientRequest::new(host, port, "GET", "/api/v1/sync/status")
            .auth_token(&sync_cfg.auth_token)
            .max_response_bytes(MAX_JSON_BODY),
    )?;
    if status_resp.status != 200 {
        bail!(
            "sync hub status returned HTTP {}: {}",
            status_resp.status,
            String::from_utf8_lossy(&status_resp.body)
        );
    }
    let mut hub_status: SyncStatusResponse = serde_json::from_slice(&status_resp.body)
        .context("decode sync hub status")?;

    // 2. Push local pending events in batches (uploading missing image blobs first).
    let mut uploaded_blobs = HashSet::new();
    loop {
        let (batch, candidate_blobs) = store.with_store(|s| {
            let batch = s.sync_events_to_push(
                &hub_status.host_seqs,
                sync_cfg,
                privacy,
                MAX_EVENTS_PER_BATCH,
            )?;
            let mut blobs = Vec::new();
            for event in &batch {
                for hash in event.payload.referenced_blob_hashes() {
                    if !is_valid_hex_hash(&hash) || !uploaded_blobs.insert(hash.clone()) {
                        continue;
                    }
                    if let Some(bytes) = s.blobs().get(&hash)?
                        && bytes.len() <= sync_cfg.max_blob_bytes
                    {
                        blobs.push((hash, bytes));
                    }
                }
            }
            Ok((batch, blobs))
        })?;
        if batch.is_empty() {
            break;
        }
        for (hash, bytes) in candidate_blobs {
            let head = http_request(
                &HttpClientRequest::new(
                    host,
                    port,
                    "HEAD",
                    &format!("/api/v1/sync/blobs/{hash}"),
                )
                .auth_token(&sync_cfg.auth_token)
                .max_response_bytes(1024),
            )?;
            if head.status == 404 {
                let put = http_request(
                    &HttpClientRequest::new(
                        host,
                        port,
                        "PUT",
                        &format!("/api/v1/sync/blobs/{hash}"),
                    )
                    .auth_token(&sync_cfg.auth_token)
                    .content_type(Some("application/octet-stream"))
                    .body(&bytes)
                    .max_response_bytes(4096),
                )?;
                if put.status == 200 {
                    report.pushed_blobs += 1;
                }
            }
        }

        let ids: Vec<_> = batch.iter().map(|e| e.id).collect();
        let req_body = serde_json::to_vec(&SyncPushRequest { events: batch })?;
        let push_resp = http_request(
            &HttpClientRequest::new(host, port, "POST", "/api/v1/sync/push")
                .auth_token(&sync_cfg.auth_token)
                .content_type(Some("application/json"))
                .body(&req_body)
                .max_response_bytes(MAX_JSON_BODY),
        )?;
        if push_resp.status != 200 {
            bail!(
                "sync hub push returned HTTP {}: {}",
                push_resp.status,
                String::from_utf8_lossy(&push_resp.body)
            );
        }
        let parsed: SyncPushResponse = serde_json::from_slice(&push_resp.body)?;
        store.with_store(|s| s.mark_sync_events_pushed(&ids))?;
        report.pushed_events += parsed.accepted;
        hub_status.host_seqs = parsed.host_seqs;
        if ids.len() < MAX_EVENTS_PER_BATCH {
            break;
        }
    }

    // 3. Pull remote events from the hub in batches.
    let mut downloaded_blobs = HashSet::new();
    loop {
        let req_body = store.with_store(|s| {
            let since = s.sync_host_seqs()?;
            Ok(serde_json::to_vec(&SyncPullRequest {
                since,
                limit: MAX_EVENTS_PER_BATCH,
                client_host_id: Some(s.host_id().to_string()),
                client_hostname: Some(s.hostname().to_string()),
            })?)
        })?;
        let pull_resp = http_request(
            &HttpClientRequest::new(host, port, "POST", "/api/v1/sync/pull")
                .auth_token(&sync_cfg.auth_token)
                .content_type(Some("application/json"))
                .body(&req_body)
                .max_response_bytes(MAX_JSON_BODY),
        )?;
        if pull_resp.status != 200 {
            bail!(
                "sync hub pull returned HTTP {}: {}",
                pull_resp.status,
                String::from_utf8_lossy(&pull_resp.body)
            );
        }
        let pulled: SyncPullResponse = serde_json::from_slice(&pull_resp.body)?;
        if pulled.events.is_empty() {
            break;
        }

        // Identify missing blobs under a brief lock, fetch over HTTP unlocked, then persist.
        let missing_blobs = store.with_store(|s| {
            let mut missing = Vec::new();
            for event in &pulled.events {
                for hash in event.payload.referenced_blob_hashes() {
                    if !is_valid_hex_hash(&hash) || !downloaded_blobs.insert(hash.clone()) {
                        continue;
                    }
                    if s.blobs().get(&hash)?.is_none() {
                        missing.push(hash);
                    }
                }
            }
            Ok(missing)
        })?;
        let mut verified_blobs = Vec::new();
        for hash in missing_blobs {
            let blob_resp = http_request(
                &HttpClientRequest::new(
                    host,
                    port,
                    "GET",
                    &format!("/api/v1/sync/blobs/{hash}"),
                )
                .auth_token(&sync_cfg.auth_token)
                .max_response_bytes(sync_cfg.max_blob_bytes.max(1024)),
            )?;
            if blob_resp.status == 200 {
                let actual = blake3::hash(&blob_resp.body).to_hex().to_string();
                if actual.eq_ignore_ascii_case(&hash) {
                    verified_blobs.push(blob_resp.body);
                }
            }
        }

        let ingest = store.with_store(|s| {
            for body in &verified_blobs {
                s.blobs().put(body)?;
            }
            s.ingest_remote_events(&pulled.events, sync_cfg, privacy)
        })?;
        report.pulled_blobs += verified_blobs.len();
        report.pulled_events += ingest.accepted;
        if let Some(newest) = ingest.newest_remote_history {
            let replace = report
                .newest_remote_history
                .as_ref()
                .is_none_or(|prev| newest.last_used_at_ms >= prev.last_used_at_ms);
            if replace {
                report.newest_remote_history = Some(newest);
            }
        }
        for cmd in &ingest.remote_shell_commands {
            let _ = record_remote_shell_command(
                &cmd.command,
                &cmd.shell,
                cmd.cwd.as_deref(),
                cmd.timestamp_ms,
            );
        }

        if !pulled.has_more {
            break;
        }
    }

    let _ = store.with_store(|s| {
        let _ = s.record_sync_peer(&SyncPeerUpdate {
            host_id: &hub_status.hub_host_id,
            hostname: &hub_status.hub_hostname,
            role: "hub",
            synced_at_ms: now_ms(),
            last_pushed_events: report.pushed_events as u64,
            last_pulled_events: report.pulled_events as u64,
            total_events_delta: report.pushed_events as u64,
        });
        let _ = s.compact_sync_events(
            sync_cfg.max_sync_events,
            sync_cfg.event_retention_days,
            false,
        );
        Ok(())
    });

    Ok(report)
}

/// Probe a peer's sync hub `/health` endpoint quickly (used by `kopipe sync peers` / `status`).
pub fn probe_hub_health(host: &str, port: u16) -> Option<serde_json::Value> {
    let resp = http_request(
        &HttpClientRequest::new(host, port, "GET", "/health").max_response_bytes(8192),
    )
    .ok()?;
    if resp.status == 200 {
        serde_json::from_slice(&resp.body).ok()
    } else {
        None
    }
}

/// Helper for tests and CLI to bind a hub listener on an explicit SocketAddr.
#[cfg(test)]
pub fn spawn_sync_hub_thread(
    addr: SocketAddr,
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
) -> Result<(SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>)> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = shutdown.clone();
    let handle = thread::spawn(move || {
        let _ = serve_sync_listener(listener, store, config, flag);
    });
    Ok((bound, shutdown, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::{BundleDraft, NewHistoryEntry, SyncRole};

    #[test]
    fn e2e_hub_and_client_sync_over_http_excludes_secrets_and_syncs_blobs() -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client_store = Store::open_in_memory()?;

        let mut cfg = KopipeConfig::default();
        cfg.sync.enabled = true;
        cfg.sync.role = SyncRole::Hub;
        cfg.sync.auth_token = "test-secret-token".into();

        // Seed Omarchy (hub) with a clip, an image blob, a notes-only bundle, and a secret.
        let (hub_clip, hub_img, hub_share_id) = {
            let s = hub_store.lock().unwrap();
            let clip = s.record_history(NewHistoryEntry::text("foot", "term", "from omarchy hub".to_string()))?;
            let img_bytes = b"\x89PNG\r\n\x1a\nfake-image-payload-for-blob-sync".to_vec();
            let mut img_entry = NewHistoryEntry::text("grim", "screenshot", "img".to_string());
            img_entry.kind = kopipe_core::ContentKind::Image;
            img_entry.text_content = None;
            img_entry.blob_bytes = Some(img_bytes.clone());
            img_entry.content_hash = blake3::hash(&img_bytes).to_hex().to_string();
            img_entry.byte_size = img_bytes.len() as u64;
            let img = s.record_history(img_entry)?;

            let mut draft = BundleDraft::new("Omarchy notes".into());
            draft.tried = "Tested hub".into();
            let published = s.publish_bundle(&draft, 0)?;

            // Secret on hub must NEVER sync.
            let _ = s.record_secret(
                "AWS Key".into(),
                "aws_access_key".into(),
                "AKIAIOSFODNN7EXAMPLE".into(),
                None,
                24,
            )?;
            (clip, img, published.share_id.unwrap())
        };

        let (bound, shutdown, handle) =
            spawn_sync_hub_thread("127.0.0.1:0".parse()?, hub_store.clone(), cfg.clone())?;

        // Seed omatop (client) with its own clip and its own secret.
        let client_clip =
            client_store.record_history(NewHistoryEntry::text("ghostty", "term", "from omatop".to_string()))?;
        let _ = client_store.record_secret(
            "Local Token".into(),
            "github_pat".into(),
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
            None,
            24,
        )?;

        // Wrong token must fail cleanly.
        let mut wrong_cfg = cfg.sync.clone();
        wrong_cfg.auth_token = "wrong".into();
        assert!(
            sync_once_to_endpoint(&client_store, &wrong_cfg, &cfg.privacy, "127.0.0.1", bound.port())
                .is_err()
        );

        // Correct token performs full bidirectional sync.
        let report =
            sync_once_to_endpoint(&client_store, &cfg.sync, &cfg.privacy, "127.0.0.1", bound.port())?;
        assert!(report.pushed_events >= 1);
        assert!(report.pulled_events >= 3);
        assert_eq!(report.pulled_blobs, 1);

        // omatop received omarchy's clip, image blob, and notes-only shared bundle — and NO hub secrets.
        assert_eq!(
            client_store
                .get_history_item(hub_clip.id)?
                .and_then(|i| i.text_content)
                .as_deref(),
            Some("from omarchy hub")
        );
        let blob_hash = hub_img.blob_hash.as_deref().unwrap();
        assert!(client_store.blobs().get(blob_hash)?.is_some());
        let shared = client_store
            .get_shared_bundle(hub_share_id)?
            .expect("synced bundle");
        assert_eq!(shared.name, "Omarchy notes");
        assert!(shared.entries.is_empty());
        assert_eq!(client_store.list_secrets("")?.len(), 1); // only its own local secret

        // omarchy hub received omatop's clip — and NO client secrets.
        {
            let s = hub_store.lock().unwrap();
            assert_eq!(
                s.get_history_item(client_clip.id)?
                    .and_then(|i| i.text_content)
                    .as_deref(),
                Some("from omatop")
            );
            assert_eq!(s.list_secrets("")?.len(), 1); // only its own local secret
        }

        // Second sync is a clean no-op.
        let report2 =
            sync_once_to_endpoint(&client_store, &cfg.sync, &cfg.privacy, "127.0.0.1", bound.port())?;
        assert_eq!(report2.pushed_events, 0);
        assert_eq!(report2.pulled_events, 0);

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn shared_sync_does_not_hold_store_lock_during_slow_network_io() -> Result<()> {
        use std::sync::mpsc;

        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let (seen_tx, seen_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        // Mock slow Hub that pauses on /api/v1/sync/status until released.
        let hub_thread = thread::spawn(move || -> Result<()> {
            let (mut s1, _) = listener.accept()?;
            let _req1 = read_http_request(&s1, 64 * 1024)?;
            let _ = seen_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            write_json_bytes(
                &mut s1,
                200,
                "OK",
                &serde_json::to_vec(&SyncStatusResponse {
                    protocol_version: SYNC_PROTOCOL_VERSION.into(),
                    hub_host_id: "slow-hub".into(),
                    hub_hostname: "slow-hub".into(),
                    host_seqs: BTreeMap::new(),
                    total_events: 0,
                })?,
            )?;
            // Second request: /api/v1/sync/pull (client has no events to push before recording)
            if let Ok((mut s2, _)) = listener.accept() {
                let req2 = read_http_request(&s2, 64 * 1024)?;
                if req2.path == "/api/v1/sync/push" {
                    write_json_bytes(
                        &mut s2,
                        200,
                        "OK",
                        &serde_json::to_vec(&SyncPushResponse {
                            accepted: 1,
                            skipped: 0,
                            host_seqs: BTreeMap::new(),
                        })?,
                    )?;
                    if let Ok((mut s3, _)) = listener.accept() {
                        let _ = read_http_request(&s3, 64 * 1024)?;
                        write_json_bytes(
                            &mut s3,
                            200,
                            "OK",
                            &serde_json::to_vec(&SyncPullResponse::default())?,
                        )?;
                    }
                } else {
                    write_json_bytes(
                        &mut s2,
                        200,
                        "OK",
                        &serde_json::to_vec(&SyncPullResponse::default())?,
                    )?;
                }
            }
            Ok(())
        });

        let client_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let mut sync_cfg = SyncConfig {
            enabled: true,
            role: SyncRole::Client,
            hub: format!("127.0.0.1:{port}"),
            ..Default::default()
        };
        sync_cfg.port = port;
        let privacy = PrivacyConfig::default();

        let store_for_sync = client_store.clone();
        let sync_thread = thread::spawn(move || {
            sync_once_with_hub_shared(
                &store_for_sync,
                &sync_cfg,
                &privacy,
                &TailscaleStatus::unavailable("direct"),
            )
        });

        // Wait until the slow Hub has received the HTTP request (sync is blocked in network I/O).
        seen_rx.recv_timeout(Duration::from_secs(3))?;

        // Store lock MUST be immediately acquirable for clipboard capture / IPC while HTTP is stalled!
        let lock_start = std::time::Instant::now();
        let guard = client_store
            .try_lock()
            .expect("store lock must NOT be held during sync HTTP I/O");
        guard.record_history(NewHistoryEntry::text(
            "ghostty",
            "term",
            "captured while sync network stalled".into(),
        ))?;
        drop(guard);
        assert!(
            lock_start.elapsed() < Duration::from_millis(50),
            "concurrent store access was delayed by sync I/O"
        );

        let _ = release_tx.send(());
        let report = sync_thread.join().unwrap()?;
        assert_eq!(report.pushed_events, 1);
        hub_thread.join().unwrap()?;
        Ok(())
    }
}
