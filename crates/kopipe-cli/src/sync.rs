use crate::http_util::{
    HttpClientRequest, HttpRequest, check_bearer_auth, http_request, read_http_request,
    write_http_read_error, write_http_response, write_json_bytes, write_json_response,
    write_json_response_with_headers,
};
use anyhow::{Context, Result, bail};
use kopipe_core::{
    EncryptedSyncEvent, KopipeConfig, PrivacyConfig, SYNC_PROTOCOL_VERSION, SyncConfig, SyncEvent,
    SyncPullRequest, SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncStatusResponse,
    TailscaleStatus,
};
use kopipe_platform::{
    query_tailscale_status, record_remote_shell_command, resolve_bind_addr, resolve_hub_endpoint,
};
use kopipe_store::{KeyPurpose, Store, SyncCipher, SyncIngestResult, SyncPeerUpdate};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
#[cfg(test)]
use std::net::SocketAddr;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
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
const BLOB_AEAD_OVERHEAD: usize = 12 + 16;

#[derive(Debug, Clone, Default)]
pub struct SyncCycleReport {
    pub hub: String,
    pub pushed_events: usize,
    pub pushed_blobs: usize,
    pub pulled_events: usize,
    pub pulled_blobs: usize,
    pub newest_remote_history: Option<kopipe_core::HistoryItem>,
}

#[derive(Clone)]
struct HubContext {
    store: Arc<Mutex<Store>>,
    cfg: KopipeConfig,
    cipher: Option<Arc<SyncCipher>>,
}

struct ClientEndpoint<'a> {
    host: &'a str,
    port: u16,
    sync_cfg: &'a SyncConfig,
    privacy: &'a PrivacyConfig,
    cipher: &'a SyncCipher,
}

pub fn default_sync_key_path() -> PathBuf {
    KeyPurpose::Sync.default_file_path()
}

pub fn load_sync_cipher_from(privacy: &PrivacyConfig, key_path: &Path) -> Result<SyncCipher> {
    kopipe_store::sync_crypto::load_sync_cipher(privacy.vault_key_storage, key_path)
}

pub fn load_default_sync_cipher(privacy: &PrivacyConfig) -> Result<SyncCipher> {
    load_sync_cipher_from(privacy, &default_sync_key_path())
}

/// Bind and run the kopipe Sync Protocol v2 (E2EE) Hub HTTP server on the configured bind IP.
/// When `config.sync.relay_only` is true, runs as a zero-knowledge relay without needing a Sync Key.
pub fn run_sync_hub(
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    run_sync_hub_with_key_path(store, config, &default_sync_key_path(), shutdown)
}

pub fn run_sync_hub_with_key_path(
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    sync_key_path: &Path,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let cipher = if config.sync.relay_only {
        None
    } else {
        Some(Arc::new(
            load_sync_cipher_from(&config.privacy, sync_key_path).context(
                "Sync Hub requires an E2EE Sync Key (run `kopipe sync init --hub`, `kopipe sync key import`, or enable `sync.relay_only = true`)",
            )?,
        ))
    };
    let ts_status = if bind_needs_tailscale(&config.sync.bind) {
        query_tailscale_status()
    } else {
        TailscaleStatus::unavailable("direct bind")
    };
    let addr = resolve_bind_addr(&config.sync.bind, config.sync.port, &ts_status)?;
    let listener = TcpListener::bind(addr)
        .with_context(|| format!("bind kopipe sync hub on {addr}"))?;
    tracing::info!(
        relay_only = config.sync.relay_only,
        protocol = SYNC_PROTOCOL_VERSION,
        "kopipe sync hub listening on http://{addr}"
    );
    serve_sync_listener_with_cipher(listener, store, config, cipher, shutdown)
}

fn bind_needs_tailscale(bind: &str) -> bool {
    let trimmed = bind.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("tailscale")
}

/// Serve a pre-bound TCP listener with an explicitly provided cipher (`None` for relay-only mode).
pub fn serve_sync_listener_with_cipher(
    listener: TcpListener,
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    cipher: Option<Arc<SyncCipher>>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    if !config.sync.relay_only && cipher.is_none() {
        bail!("Sync Hub requires a SyncCipher unless sync.relay_only is enabled");
    }
    let ctx = HubContext {
        store,
        cfg: config,
        cipher,
    };
    listener.set_nonblocking(true)?;
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = stream.set_nonblocking(false);
                let conn_ctx = ctx.clone();
                thread::spawn(move || {
                    if let Err(err) = handle_hub_connection(stream, &conn_ctx) {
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

fn handle_hub_connection(mut stream: TcpStream, ctx: &HubContext) -> Result<()> {
    let max_body = ctx
        .cfg
        .sync
        .max_blob_bytes
        .saturating_add(BLOB_AEAD_OVERHEAD)
        .max(MAX_JSON_BODY);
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
            let guard = ctx.store.lock().ok().context("store lock poisoned")?;
            (guard.host_id().to_string(), guard.hostname().to_string())
        };
        return write_json_response(
            &mut stream,
            200,
            "OK",
            &json!({
                "ok": true,
                "role": if ctx.cfg.sync.relay_only { "relay" } else { "hub" },
                "relay_only": ctx.cfg.sync.relay_only,
                "protocol_version": SYNC_PROTOCOL_VERSION,
                "e2ee": true,
                "key_id": ctx.cipher.as_ref().map(|c| c.key_id()),
                "host_id": host_id,
                "hostname": hostname,
                "secrets_synced": false,
            }),
        );
    }

    if !check_bearer_auth(&req, &ctx.cfg.sync.auth_token) {
        return write_json_response_with_headers(
            &mut stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", "Bearer")],
            &json!({ "error": "unauthorized" }),
        );
    }

    if req.path.starts_with("/api/v1/sync/") {
        return write_json_response_with_headers(
            &mut stream,
            426,
            "Upgrade Required",
            &[("Upgrade", "kopipe-sync-v2")],
            &json!({
                "error": "Sync protocol v1 (plaintext) is no longer supported. Upgrade both Hub and Client to kopipe Sync v2 (E2EE) and configure a shared Sync Key.",
                "required_protocol": SYNC_PROTOCOL_VERSION,
            }),
        );
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/v2/sync/status") => handle_hub_status(&mut stream, ctx),
        ("POST", "/api/v2/sync/push") => handle_hub_push(&mut stream, &req, ctx),
        ("POST", "/api/v2/sync/pull") => handle_hub_pull(&mut stream, &req, ctx),
        (method, path) if path.starts_with("/api/v2/sync/blobs/") => {
            let wire_id = path.trim_start_matches("/api/v2/sync/blobs/");
            handle_hub_blob(&mut stream, method, wire_id, &req, ctx)
        }
        _ => write_json_response(
            &mut stream,
            404,
            "Not Found",
            &json!({ "error": "not found" }),
        ),
    }
}

fn handle_hub_status(stream: &mut TcpStream, ctx: &HubContext) -> Result<()> {
    let resp = {
        let guard = ctx.store.lock().ok().context("store lock poisoned")?;
        SyncStatusResponse {
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            hub_host_id: guard.host_id().to_string(),
            hub_hostname: guard.hostname().to_string(),
            relay_only: ctx.cfg.sync.relay_only,
            key_id: ctx.cipher.as_ref().map(|c| c.key_id().to_string()),
            host_seqs: guard.sync_host_seqs()?,
            total_events: guard.sync_total_count()?,
        }
    };
    write_json_bytes(stream, 200, "OK", &serde_json::to_vec(&resp)?)
}

fn handle_hub_push(stream: &mut TcpStream, req: &HttpRequest, ctx: &HubContext) -> Result<()> {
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
    if push.protocol_version != SYNC_PROTOCOL_VERSION {
        return write_json_response_with_headers(
            stream,
            426,
            "Upgrade Required",
            &[("Upgrade", "kopipe-sync-v2")],
            &json!({
                "error": format!(
                    "Unsupported sync protocol version '{}'; expected '{}'",
                    push.protocol_version, SYNC_PROTOCOL_VERSION
                ),
                "required_protocol": SYNC_PROTOCOL_VERSION,
            }),
        );
    }

    if ctx.cfg.sync.relay_only {
        for ev in &push.events {
            if ev.key_id.trim().is_empty() || ev.ciphertext.trim().is_empty() {
                return write_json_response(
                    stream,
                    400,
                    "Bad Request",
                    &json!({ "error": "encrypted envelope missing key_id or ciphertext" }),
                );
            }
        }
        let (ingest, host_seqs): (SyncIngestResult, _) = {
            let guard = ctx.store.lock().ok().context("store lock poisoned")?;
            let res = guard.ingest_relay_events(&push.events)?;
            record_push_peers(&guard, &push.events);
            let _ = guard.compact_sync_events(
                ctx.cfg.sync.max_sync_events,
                ctx.cfg.sync.event_retention_days,
                true,
            );
            let seqs = guard.sync_host_seqs()?;
            (res, seqs)
        };
        return write_json_bytes(
            stream,
            200,
            "OK",
            &serde_json::to_vec(&SyncPushResponse {
                protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
                accepted: ingest.accepted,
                skipped: ingest.skipped,
                host_seqs,
            })?,
        );
    }

    let Some(cipher) = ctx.cipher.as_deref() else {
        return write_json_response(
            stream,
            500,
            "Internal Server Error",
            &json!({ "error": "sync hub cipher unavailable" }),
        );
    };

    // Decrypt and authenticate all envelopes before locking the store.
    let mut decrypted: Vec<SyncEvent> = Vec::with_capacity(push.events.len());
    for env in &push.events {
        if env.key_id != cipher.key_id() {
            return write_json_response(
                stream,
                403,
                "Forbidden",
                &json!({
                    "error": format!(
                        "Sync key mismatch (client key_id={}, hub key_id={})",
                        env.key_id,
                        cipher.key_id()
                    )
                }),
            );
        }
        match cipher.decrypt_event(env) {
            Ok(ev) => decrypted.push(ev),
            Err(err) => {
                return write_json_response(
                    stream,
                    400,
                    "Bad Request",
                    &json!({ "error": format!("failed to decrypt sync event: {err}") }),
                );
            }
        }
    }

    let (ingest, host_seqs): (SyncIngestResult, _) = {
        let guard = ctx.store.lock().ok().context("store lock poisoned")?;
        let res = guard.ingest_remote_events(&decrypted, &ctx.cfg.sync, &ctx.cfg.privacy)?;
        record_push_peers(&guard, &push.events);
        let _ = guard.compact_sync_events(
            ctx.cfg.sync.max_sync_events,
            ctx.cfg.sync.event_retention_days,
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
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            accepted: ingest.accepted,
            skipped: ingest.skipped,
            host_seqs,
        })?,
    )
}

fn record_push_peers(guard: &Store, events: &[EncryptedSyncEvent]) {
    let synced_at = now_ms();
    let mut push_peers: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
    for ev in events {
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
}

fn record_pull_peer(guard: &Store, pull: &SyncPullRequest, sent: u64) {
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
}

fn handle_hub_pull(stream: &mut TcpStream, req: &HttpRequest, ctx: &HubContext) -> Result<()> {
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

    if ctx.cfg.sync.relay_only {
        let (events, has_more) = {
            let guard = ctx.store.lock().ok().context("store lock poisoned")?;
            let (events, has_more) = guard.relay_events_since(&pull.since, limit)?;
            record_pull_peer(&guard, &pull, events.len() as u64);
            (events, has_more)
        };
        return write_json_bytes(
            stream,
            200,
            "OK",
            &serde_json::to_vec(&SyncPullResponse {
                protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
                events,
                has_more,
            })?,
        );
    }

    let Some(cipher) = ctx.cipher.as_deref() else {
        return write_json_response(
            stream,
            500,
            "Internal Server Error",
            &json!({ "error": "sync hub cipher unavailable" }),
        );
    };

    let (plain_events, has_more) = {
        let guard = ctx.store.lock().ok().context("store lock poisoned")?;
        let (events, has_more) = guard.sync_events_since(&pull.since, limit)?;
        for event in &events {
            for plain_hash in event.payload.referenced_blob_hashes() {
                if is_valid_hex_hash(&plain_hash) {
                    let wire_id = cipher.blob_wire_id(&plain_hash);
                    let _ = guard.register_sync_blob_id(&wire_id, &plain_hash);
                }
            }
        }
        record_pull_peer(&guard, &pull, events.len() as u64);
        (events, has_more)
    };

    let encrypted: Vec<EncryptedSyncEvent> = plain_events
        .iter()
        .map(|ev| cipher.encrypt_event(ev))
        .collect::<Result<_>>()?;

    write_json_bytes(
        stream,
        200,
        "OK",
        &serde_json::to_vec(&SyncPullResponse {
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            events: encrypted,
            has_more,
        })?,
    )
}

fn is_valid_hex_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn handle_hub_blob(
    stream: &mut TcpStream,
    method: &str,
    wire_id: &str,
    req: &HttpRequest,
    ctx: &HubContext,
) -> Result<()> {
    if !is_valid_hex_hash(wire_id) {
        return write_json_response(
            stream,
            400,
            "Bad Request",
            &json!({ "error": "invalid blob wire_id" }),
        );
    }
    let max_wire_bytes = ctx.cfg.sync.max_blob_bytes.saturating_add(BLOB_AEAD_OVERHEAD);

    if ctx.cfg.sync.relay_only {
        return match method {
            "HEAD" => {
                let exists = {
                    let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                    guard.has_opaque_relay_blob(wire_id)
                };
                if exists {
                    write_http_response(stream, 200, "OK", "application/octet-stream", &[])
                } else {
                    write_http_response(stream, 404, "Not Found", "application/octet-stream", &[])
                }
            }
            "GET" => {
                let bytes = {
                    let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                    guard.get_opaque_relay_blob(wire_id)?
                };
                match bytes {
                    Some(data) => {
                        write_http_response(stream, 200, "OK", "application/octet-stream", &data)
                    }
                    None => write_json_response(
                        stream,
                        404,
                        "Not Found",
                        &json!({ "error": "blob not found" }),
                    ),
                }
            }
            "PUT" => {
                if req.body.len() > max_wire_bytes {
                    return write_json_response(
                        stream,
                        413,
                        "Payload Too Large",
                        &json!({ "error": "encrypted blob exceeds max_blob_bytes" }),
                    );
                }
                if req.body.len() < BLOB_AEAD_OVERHEAD {
                    return write_json_response(
                        stream,
                        400,
                        "Bad Request",
                        &json!({ "error": "truncated encrypted blob" }),
                    );
                }
                {
                    let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                    guard.put_opaque_relay_blob(wire_id, &req.body)?;
                }
                write_json_response(stream, 200, "OK", &json!({ "ok": true, "wire_id": wire_id }))
            }
            _ => write_json_response(
                stream,
                405,
                "Method Not Allowed",
                &json!({ "error": "method not allowed" }),
            ),
        };
    }

    let Some(cipher) = ctx.cipher.as_deref() else {
        return write_json_response(
            stream,
            500,
            "Internal Server Error",
            &json!({ "error": "sync hub cipher unavailable" }),
        );
    };

    match method {
        "HEAD" => {
            let exists = {
                let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                match guard.resolve_sync_blob_plain_hash(wire_id)? {
                    Some(plain_hash) => guard.blobs().get(&plain_hash)?.is_some(),
                    None => false,
                }
            };
            if exists {
                write_http_response(stream, 200, "OK", "application/octet-stream", &[])
            } else {
                write_http_response(stream, 404, "Not Found", "application/octet-stream", &[])
            }
        }
        "GET" => {
            let plain = {
                let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                match guard.resolve_sync_blob_plain_hash(wire_id)? {
                    Some(plain_hash) => guard
                        .blobs()
                        .get(&plain_hash)?
                        .map(|bytes| (plain_hash, bytes)),
                    None => None,
                }
            };
            match plain {
                Some((plain_hash, data)) => {
                    let (_, encrypted) = cipher.encrypt_blob(&plain_hash, &data)?;
                    write_http_response(stream, 200, "OK", "application/octet-stream", &encrypted)
                }
                None => write_json_response(
                    stream,
                    404,
                    "Not Found",
                    &json!({ "error": "blob not found" }),
                ),
            }
        }
        "PUT" => {
            if req.body.len() > max_wire_bytes {
                return write_json_response(
                    stream,
                    413,
                    "Payload Too Large",
                    &json!({ "error": "encrypted blob exceeds max_blob_bytes" }),
                );
            }
            let (plain_hash, plaintext) = match cipher.decrypt_blob(wire_id, &req.body) {
                Ok(v) => v,
                Err(err) => {
                    return write_json_response(
                        stream,
                        400,
                        "Bad Request",
                        &json!({ "error": format!("blob decryption failed: {err}") }),
                    );
                }
            };
            if plaintext.len() > ctx.cfg.sync.max_blob_bytes {
                return write_json_response(
                    stream,
                    413,
                    "Payload Too Large",
                    &json!({ "error": "blob exceeds max_blob_bytes" }),
                );
            }
            {
                let guard = ctx.store.lock().ok().context("store lock poisoned")?;
                guard.blobs().put(&plaintext)?;
                guard.register_sync_blob_id(wire_id, &plain_hash)?;
            }
            write_json_response(stream, 200, "OK", &json!({ "ok": true, "wire_id": wire_id }))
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

/// Perform one full offline-safe E2EE push + pull cycle against the configured Tailscale sync hub.
pub fn sync_once_with_hub(
    store: &Store,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    ts_status: &TailscaleStatus,
) -> Result<SyncCycleReport> {
    let cipher = load_default_sync_cipher(privacy)?;
    let (host, port) = resolve_hub_endpoint(&sync_cfg.hub, sync_cfg.port, ts_status)?;
    sync_once_to_endpoint_with_cipher(store, sync_cfg, privacy, &cipher, &host, port)
}

/// Same as `sync_once_with_hub`, acquiring `Mutex<Store>` only for brief DB reads/writes
/// and never across network I/O so clipboard capture and IPC stay responsive.
pub fn sync_once_with_hub_shared(
    store: &Mutex<Store>,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    ts_status: &TailscaleStatus,
    sync_key_path: &Path,
) -> Result<SyncCycleReport> {
    let cipher = load_sync_cipher_from(privacy, sync_key_path)?;
    let (host, port) = resolve_hub_endpoint(&sync_cfg.hub, sync_cfg.port, ts_status)?;
    let endpoint = ClientEndpoint {
        host: &host,
        port,
        sync_cfg,
        privacy,
        cipher: &cipher,
    };
    sync_once_to_endpoint_inner(store, &endpoint)
}

pub fn sync_once_to_endpoint_with_cipher(
    store: &Store,
    sync_cfg: &SyncConfig,
    privacy: &PrivacyConfig,
    cipher: &SyncCipher,
    host: &str,
    port: u16,
) -> Result<SyncCycleReport> {
    let endpoint = ClientEndpoint {
        host,
        port,
        sync_cfg,
        privacy,
        cipher,
    };
    sync_once_to_endpoint_inner(store, &endpoint)
}

fn sync_once_to_endpoint_inner<S: SyncStoreAccess>(
    store: &S,
    ep: &ClientEndpoint<'_>,
) -> Result<SyncCycleReport> {
    let mut report = SyncCycleReport {
        hub: format!("{}:{}", ep.host, ep.port),
        ..Default::default()
    };

    // 1. Fetch hub vector clock and verify Sync Protocol v2 + key_id compatibility (zero lock held).
    let status_resp = http_request(
        &HttpClientRequest::new(ep.host, ep.port, "GET", "/api/v2/sync/status")
            .auth_token(&ep.sync_cfg.auth_token)
            .max_response_bytes(MAX_JSON_BODY),
    )?;
    if status_resp.status == 426 {
        bail!(
            "sync hub requires protocol upgrade (HTTP 426): {}",
            String::from_utf8_lossy(&status_resp.body)
        );
    }
    if status_resp.status != 200 {
        bail!(
            "sync hub status returned HTTP {}: {}",
            status_resp.status,
            String::from_utf8_lossy(&status_resp.body)
        );
    }
    let mut hub_status: SyncStatusResponse =
        serde_json::from_slice(&status_resp.body).context("decode sync hub status")?;
    if hub_status.protocol_version != SYNC_PROTOCOL_VERSION {
        bail!(
            "Incompatible sync hub protocol '{}' (expected '{}'). Upgrade both Hub and Client.",
            hub_status.protocol_version,
            SYNC_PROTOCOL_VERSION
        );
    }
    if let Some(hub_key_id) = hub_status.key_id.as_deref()
        && hub_key_id != ep.cipher.key_id()
    {
        bail!(
            "Sync key mismatch with hub {} (hub key_id={}, local key_id={}). Import the same Sync Key via `kopipe sync key import`.",
            hub_status.hub_hostname,
            hub_key_id,
            ep.cipher.key_id()
        );
    }

    // 2. Push local pending events in batches (encrypting and uploading missing image blobs first).
    let mut uploaded_blobs = HashSet::new();
    loop {
        let (batch, candidate_blobs) = store.with_store(|s| {
            let batch = s.sync_events_to_push(
                &hub_status.host_seqs,
                ep.sync_cfg,
                ep.privacy,
                MAX_EVENTS_PER_BATCH,
            )?;
            let mut blobs = Vec::new();
            for event in &batch {
                for hash in event.payload.referenced_blob_hashes() {
                    if !is_valid_hex_hash(&hash) || !uploaded_blobs.insert(hash.clone()) {
                        continue;
                    }
                    if let Some(bytes) = s.blobs().get(&hash)?
                        && bytes.len() <= ep.sync_cfg.max_blob_bytes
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
        for (plain_hash, plain_bytes) in candidate_blobs {
            let wire_id = ep.cipher.blob_wire_id(&plain_hash);
            let head = http_request(
                &HttpClientRequest::new(
                    ep.host,
                    ep.port,
                    "HEAD",
                    &format!("/api/v2/sync/blobs/{wire_id}"),
                )
                .auth_token(&ep.sync_cfg.auth_token)
                .max_response_bytes(1024),
            )?;
            if head.status == 404 {
                let (_, encrypted_blob) = ep.cipher.encrypt_blob(&plain_hash, &plain_bytes)?;
                let put = http_request(
                    &HttpClientRequest::new(
                        ep.host,
                        ep.port,
                        "PUT",
                        &format!("/api/v2/sync/blobs/{wire_id}"),
                    )
                    .auth_token(&ep.sync_cfg.auth_token)
                    .content_type(Some("application/octet-stream"))
                    .body(&encrypted_blob)
                    .max_response_bytes(4096),
                )?;
                if put.status == 200 {
                    report.pushed_blobs += 1;
                }
            }
        }

        let ids: Vec<_> = batch.iter().map(|e| e.id).collect();
        let encrypted_events: Vec<EncryptedSyncEvent> = batch
            .iter()
            .map(|ev| ep.cipher.encrypt_event(ev))
            .collect::<Result<_>>()?;
        let req_body = serde_json::to_vec(&SyncPushRequest {
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            events: encrypted_events,
        })?;
        let push_resp = http_request(
            &HttpClientRequest::new(ep.host, ep.port, "POST", "/api/v2/sync/push")
                .auth_token(&ep.sync_cfg.auth_token)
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

    // 3. Pull encrypted remote events from the hub in batches, decrypting outside the store lock.
    let mut downloaded_blobs = HashSet::new();
    let max_wire_blob = ep
        .sync_cfg
        .max_blob_bytes
        .saturating_add(BLOB_AEAD_OVERHEAD)
        .max(1024);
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
            &HttpClientRequest::new(ep.host, ep.port, "POST", "/api/v2/sync/pull")
                .auth_token(&ep.sync_cfg.auth_token)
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
        if pulled.protocol_version != SYNC_PROTOCOL_VERSION {
            bail!(
                "Incompatible sync pull protocol '{}' (expected '{}')",
                pulled.protocol_version,
                SYNC_PROTOCOL_VERSION
            );
        }
        if pulled.events.is_empty() {
            break;
        }

        let decrypted_events: Vec<SyncEvent> = pulled
            .events
            .iter()
            .map(|env| ep.cipher.decrypt_event(env))
            .collect::<Result<_>>()?;

        // Identify missing blobs under a brief lock, fetch and decrypt over HTTP unlocked, then persist.
        let missing_blobs = store.with_store(|s| {
            let mut missing = Vec::new();
            for event in &decrypted_events {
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
        for plain_hash in missing_blobs {
            let wire_id = ep.cipher.blob_wire_id(&plain_hash);
            let blob_resp = http_request(
                &HttpClientRequest::new(
                    ep.host,
                    ep.port,
                    "GET",
                    &format!("/api/v2/sync/blobs/{wire_id}"),
                )
                .auth_token(&ep.sync_cfg.auth_token)
                .max_response_bytes(max_wire_blob),
            )?;
            if blob_resp.status == 200
                && let Ok((dec_hash, plaintext)) = ep.cipher.decrypt_blob(&wire_id, &blob_resp.body)
                && dec_hash.eq_ignore_ascii_case(&plain_hash)
            {
                verified_blobs.push(plaintext);
            }
        }

        let ingest = store.with_store(|s| {
            for body in &verified_blobs {
                s.blobs().put(body)?;
            }
            s.ingest_remote_events(&decrypted_events, ep.sync_cfg, ep.privacy)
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

    let hub_role = if hub_status.relay_only { "relay" } else { "hub" };
    let _ = store.with_store(|s| {
        let _ = s.record_sync_peer(&SyncPeerUpdate {
            host_id: &hub_status.hub_host_id,
            hostname: &hub_status.hub_hostname,
            role: hub_role,
            synced_at_ms: now_ms(),
            last_pushed_events: report.pushed_events as u64,
            last_pulled_events: report.pulled_events as u64,
            total_events_delta: report.pushed_events as u64,
        });
        let _ = s.compact_sync_events(
            ep.sync_cfg.max_sync_events,
            ep.sync_cfg.event_retention_days,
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

/// Helper for tests to bind a hub listener on an explicit SocketAddr with an explicit cipher.
#[cfg(test)]
pub fn spawn_sync_hub_thread(
    addr: SocketAddr,
    store: Arc<Mutex<Store>>,
    config: KopipeConfig,
    cipher: Option<Arc<SyncCipher>>,
) -> Result<(SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>)> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = shutdown.clone();
    let handle = thread::spawn(move || {
        let _ = serve_sync_listener_with_cipher(listener, store, config, cipher, flag);
    });
    Ok((bound, shutdown, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::{BundleDraft, NewHistoryEntry, SyncRole};
    use kopipe_store::key_store::generate_random_key;

    fn test_cipher() -> Arc<SyncCipher> {
        Arc::new(SyncCipher::from_bytes(&generate_random_key().unwrap()).unwrap())
    }

    #[test]
    fn e2e_hub_and_client_sync_over_http_excludes_secrets_and_syncs_encrypted_blobs() -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client_store = Store::open_in_memory()?;
        let shared_cipher = test_cipher();
        let wrong_cipher = test_cipher();

        let mut cfg = KopipeConfig::default();
        cfg.sync.enabled = true;
        cfg.sync.role = SyncRole::Hub;
        cfg.sync.auth_token = "test-secret-token".into();

        // Seed Omarchy (hub) with a clip, an image blob, a notes-only bundle, and a secret.
        let (hub_clip, hub_img, hub_share_id) = {
            let s = hub_store.lock().unwrap();
            let clip = s.record_history(NewHistoryEntry::text(
                "foot",
                "term",
                "from omarchy hub".to_string(),
            ))?;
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

            let _ = s.record_secret(
                "AWS Key".into(),
                "aws_access_key".into(),
                "AKIAIOSFODNN7EXAMPLE".into(),
                None,
                24,
            )?;
            (clip, img, published.share_id.unwrap())
        };

        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store.clone(),
            cfg.clone(),
            Some(shared_cipher.clone()),
        )?;

        // Legacy v1 endpoint must be rejected with HTTP 426 Upgrade Required.
        let v1_resp = http_request(
            &HttpClientRequest::new("127.0.0.1", bound.port(), "GET", "/api/v1/sync/status")
                .auth_token(&cfg.sync.auth_token)
                .max_response_bytes(4096),
        )?;
        assert_eq!(v1_resp.status, 426);

        // Seed omatop (client) with its own clip and its own secret.
        let client_clip = client_store.record_history(NewHistoryEntry::text(
            "ghostty",
            "term",
            "from omatop".to_string(),
        ))?;
        let _ = client_store.record_secret(
            "Local Token".into(),
            "github_pat".into(),
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
            None,
            24,
        )?;

        // Wrong Bearer token must fail cleanly.
        let mut wrong_cfg = cfg.sync.clone();
        wrong_cfg.auth_token = "wrong".into();
        assert!(
            sync_once_to_endpoint_with_cipher(
                &client_store,
                &wrong_cfg,
                &cfg.privacy,
                &shared_cipher,
                "127.0.0.1",
                bound.port(),
            )
            .is_err()
        );

        // Wrong Sync Key must fail fast with key mismatch error.
        let key_err = sync_once_to_endpoint_with_cipher(
            &client_store,
            &cfg.sync,
            &cfg.privacy,
            &wrong_cipher,
            "127.0.0.1",
            bound.port(),
        )
        .unwrap_err();
        assert!(key_err.to_string().contains("Sync key mismatch"));

        // Correct token + Sync Key performs full bidirectional E2EE sync.
        let report = sync_once_to_endpoint_with_cipher(
            &client_store,
            &cfg.sync,
            &cfg.privacy,
            &shared_cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert!(report.pushed_events >= 1);
        assert!(report.pulled_events >= 3);
        assert_eq!(report.pulled_blobs, 1);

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
        assert_eq!(client_store.list_secrets("")?.len(), 1);

        {
            let s = hub_store.lock().unwrap();
            assert_eq!(
                s.get_history_item(client_clip.id)?
                    .and_then(|i| i.text_content)
                    .as_deref(),
                Some("from omatop")
            );
            assert_eq!(s.list_secrets("")?.len(), 1);
        }

        let report2 = sync_once_to_endpoint_with_cipher(
            &client_store,
            &cfg.sync,
            &cfg.privacy,
            &shared_cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(report2.pushed_events, 0);
        assert_eq!(report2.pulled_events, 0);

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn zero_knowledge_relay_hub_relays_text_and_images_without_sync_key() -> Result<()> {
        let relay_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client_a = Store::open_in_memory()?;
        let client_b = Store::open_in_memory()?;
        let shared_cipher = test_cipher();
        let wrong_cipher = test_cipher();

        let mut relay_cfg = KopipeConfig::default();
        relay_cfg.sync.enabled = true;
        relay_cfg.sync.role = SyncRole::Hub;
        relay_cfg.sync.relay_only = true;
        relay_cfg.sync.auth_token = "relay-tok".into();

        // Start Relay-Only Hub with NO SyncCipher (None).
        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            relay_store.clone(),
            relay_cfg.clone(),
            None,
        )?;

        let health = probe_hub_health("127.0.0.1", bound.port()).expect("health");
        assert_eq!(health["relay_only"], true);
        assert_eq!(health["e2ee"], true);
        assert!(health["key_id"].is_null());

        // Client A records a text clip and a PNG screenshot.
        let clip_a = client_a.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "top-secret-via-zero-knowledge-relay".into(),
        ))?;
        let png_bytes = b"\x89PNG\r\n\x1a\nzero-knowledge-screenshot-data".to_vec();
        let mut img_entry = NewHistoryEntry::text("grim", "screenshot", "img".into());
        img_entry.kind = kopipe_core::ContentKind::Image;
        img_entry.text_content = None;
        img_entry.blob_bytes = Some(png_bytes.clone());
        img_entry.content_hash = blake3::hash(&png_bytes).to_hex().to_string();
        img_entry.byte_size = png_bytes.len() as u64;
        let img_a = client_a.record_history(img_entry)?;
        let plain_blob_hash = img_a.blob_hash.clone().unwrap();

        // Client A pushes encrypted envelopes + encrypted blob to Relay Hub.
        let push_rep = sync_once_to_endpoint_with_cipher(
            &client_a,
            &relay_cfg.sync,
            &relay_cfg.privacy,
            &shared_cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(push_rep.pushed_events, 2);
        assert_eq!(push_rep.pushed_blobs, 1);

        // Relay Hub has ZERO plaintext history, ZERO plaintext blobs, and opaque encrypted blob only.
        {
            let rs = relay_store.lock().unwrap();
            assert_eq!(rs.history_count()?, 0);
            assert!(rs.blobs().get(&plain_blob_hash)?.is_none());
            let wire_id = shared_cipher.blob_wire_id(&plain_blob_hash);
            let opaque = rs.get_opaque_relay_blob(&wire_id)?.expect("opaque relay blob");
            assert!(!opaque.windows(png_bytes.len()).any(|w| w == png_bytes.as_slice()));
        }

        // A client with the wrong Sync Key fails to decrypt pulled envelopes.
        let wrong_client = Store::open_in_memory()?;
        assert!(
            sync_once_to_endpoint_with_cipher(
                &wrong_client,
                &relay_cfg.sync,
                &relay_cfg.privacy,
                &wrong_cipher,
                "127.0.0.1",
                bound.port(),
            )
            .is_err()
        );

        // Client B (with the shared Sync Key) pulls and decrypts both text clip and PNG image!
        let pull_rep = sync_once_to_endpoint_with_cipher(
            &client_b,
            &relay_cfg.sync,
            &relay_cfg.privacy,
            &shared_cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(pull_rep.pulled_events, 2);
        assert_eq!(pull_rep.pulled_blobs, 1);
        assert_eq!(
            client_b
                .get_history_item(clip_a.id)?
                .and_then(|i| i.text_content)
                .as_deref(),
            Some("top-secret-via-zero-knowledge-relay")
        );
        assert_eq!(
            client_b.blobs().get(&plain_blob_hash)?.as_deref(),
            Some(png_bytes.as_slice())
        );

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn shared_sync_does_not_hold_store_lock_during_slow_network_io() -> Result<()> {
        use std::sync::mpsc;

        let dir = std::env::temp_dir().join(format!("kopipe-sync-io-test-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir)?;
        let key_path = dir.join("sync.key");
        let (_, cipher, _) =
            kopipe_store::sync_crypto::ensure_sync_key(kopipe_core::VaultKeyStorage::File, &key_path, false)?;
        let key_id = cipher.key_id().to_string();

        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let (seen_tx, seen_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        // Mock slow Hub that pauses on /api/v2/sync/status until released.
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
                    relay_only: false,
                    key_id: Some(key_id),
                    host_seqs: BTreeMap::new(),
                    total_events: 0,
                })?,
            )?;
            if let Ok((mut s2, _)) = listener.accept() {
                let req2 = read_http_request(&s2, 64 * 1024)?;
                if req2.path == "/api/v2/sync/push" {
                    write_json_bytes(
                        &mut s2,
                        200,
                        "OK",
                        &serde_json::to_vec(&SyncPushResponse {
                            protocol_version: SYNC_PROTOCOL_VERSION.into(),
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
                            &serde_json::to_vec(&SyncPullResponse {
                                protocol_version: SYNC_PROTOCOL_VERSION.into(),
                                events: Vec::new(),
                                has_more: false,
                            })?,
                        )?;
                    }
                } else {
                    write_json_bytes(
                        &mut s2,
                        200,
                        "OK",
                        &serde_json::to_vec(&SyncPullResponse {
                            protocol_version: SYNC_PROTOCOL_VERSION.into(),
                            events: Vec::new(),
                            has_more: false,
                        })?,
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
        let privacy = PrivacyConfig {
            vault_key_storage: kopipe_core::VaultKeyStorage::File,
            ..Default::default()
        };

        let store_for_sync = client_store.clone();
        let key_path_clone = key_path.clone();
        let sync_thread = thread::spawn(move || {
            sync_once_with_hub_shared(
                &store_for_sync,
                &sync_cfg,
                &privacy,
                &TailscaleStatus::unavailable("direct"),
                &key_path_clone,
            )
        });

        seen_rx.recv_timeout(Duration::from_secs(3))?;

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
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
