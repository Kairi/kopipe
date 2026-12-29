use crate::http_util::{
    HttpClientRequest, HttpReadError, HttpRequest, check_bearer_auth, http_request,
    read_http_request, take_connection_slot, write_http_read_error, write_http_response, write_json_bytes,
    write_json_response, write_json_response_with_headers,
};
use anyhow::{Context, Result, bail};
use kopipe_core::{
    EncryptedSyncEvent, KopipeConfig, PrivacyConfig, SYNC_PROTOCOL_VERSION, SyncConfig, SyncEvent,
    SyncPayload, SyncPullRequest, SyncPullResponse, SyncPushRequest, SyncPushResponse,
    SyncStatusResponse, TailscaleStatus,
};
use kopipe_platform::{
    query_tailscale_status, record_remote_shell_command, resolve_bind_addr, resolve_hub_endpoint,
};
use kopipe_store::{KeyPurpose, Store, SyncCipher, SyncIngestResult, SyncPeerUpdate};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
#[cfg(test)]
use std::net::SocketAddr;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ulid::Ulid;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const MAX_JSON_BODY: usize = 32 * 1024 * 1024;
const MAX_BATCH_WIRE_BYTES: usize = 16 * 1024 * 1024;
const MAX_SINGLE_EVENT_WIRE_BYTES: usize = MAX_JSON_BODY - 64 * 1024;
const MAX_EVENTS_PER_BATCH: usize = 100;
const BLOB_AEAD_OVERHEAD: usize = 12 + 16;

/// Returned when the Hub or a pulled encrypted envelope uses a different Sync Key (`key_id`).
/// Callers (especially the daemon background worker) treat this as a persistent configuration
/// mismatch and pause automatic retries without advancing the sync cursor.
#[derive(Debug, Clone)]
pub struct SyncKeyMismatchError {
    pub detail: String,
}

impl fmt::Display for SyncKeyMismatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for SyncKeyMismatchError {}

#[derive(Debug, Clone, Default)]
pub struct SyncCycleReport {
    pub hub: String,
    pub pushed_events: usize,
    pub pushed_blobs: usize,
    pub pulled_events: usize,
    pub pulled_blobs: usize,
    pub rejected_events: usize,
    pub deferred_events: usize,
    pub skipped_oversized_events: usize,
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

/// How many computers a hub names to its clients.
const MAX_LISTED_PEERS: usize = 64;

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
/// When `config.sync.relay_only` is true, runs as an encrypted relay without needing a Sync Key.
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
    let slots = Arc::new(());
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let Some(slot) = take_connection_slot(&slots) else {
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let conn_ctx = ctx.clone();
                thread::spawn(move || {
                    let _slot = slot;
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
            // A relay reports the key of what it holds, so a peer with another key stops before pushing.
            key_id: match &ctx.cipher {
                Some(cipher) => Some(cipher.key_id().to_string()),
                None => guard.relay_key_id()?,
            },
            host_seqs: guard.sync_host_seqs()?,
            total_events: guard.sync_total_count()?,
            peers: guard.list_sync_peers()?.into_iter().take(MAX_LISTED_PEERS).collect(),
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
            let held = guard.relay_key_id()?;
            if let Some(expected) = held.as_ref().or(push.events.first().map(|ev| &ev.key_id))
                && let Some(other) = push.events.iter().find(|ev| ev.key_id != *expected)
            {
                let error = format!(
                    "Sync key mismatch (client key_id={}, relay holds key_id={expected}). Import the shared key, or run `kopipe sync reset-relay` on the relay after a key change.",
                    other.key_id
                );
                drop(guard);
                return write_json_response(stream, 403, "Forbidden", &json!({ "error": error }));
            }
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
        let mut acknowledged_ids = ingest.accepted_ids;
        acknowledged_ids.extend(ingest.duplicate_ids);
        return write_json_bytes(
            stream,
            200,
            "OK",
            &serde_json::to_vec(&SyncPushResponse {
                protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
                accepted: ingest.accepted,
                skipped: ingest.skipped,
                acknowledged_ids,
                rejected_ids: ingest.rejected_ids,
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

    let mut acknowledged_ids = ingest.accepted_ids;
    acknowledged_ids.extend(ingest.duplicate_ids);
    write_json_bytes(
        stream,
        200,
        "OK",
        &serde_json::to_vec(&SyncPushResponse {
            protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
            accepted: ingest.accepted,
            skipped: ingest.skipped,
            acknowledged_ids,
            rejected_ids: ingest.rejected_ids,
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

/// Cut a page at `max_batch_bytes`. An event too large to send at all is left out, so that the
/// newer events of that machine still arrive.
fn cap_encrypted_events_by_wire_bytes(
    events: Vec<EncryptedSyncEvent>,
    db_has_more: bool,
    max_batch_bytes: usize,
) -> Result<(Vec<EncryptedSyncEvent>, bool)> {
    let mut out = Vec::with_capacity(events.len());
    let mut has_more = db_has_more;
    let mut wire_bytes = 128usize; // JSON envelope overhead
    for ev in events {
        let ev_bytes = serde_json::to_vec(&ev)?.len() + 1;
        if ev_bytes > MAX_SINGLE_EVENT_WIRE_BYTES {
            tracing::warn!(
                event_id = %ev.id,
                bytes = ev_bytes,
                limit = MAX_SINGLE_EVENT_WIRE_BYTES,
                "sync event is too large to send; leaving it out"
            );
            continue;
        }
        if !out.is_empty() && wire_bytes + ev_bytes > max_batch_bytes {
            has_more = true;
            break;
        }
        wire_bytes += ev_bytes;
        out.push(ev);
    }
    Ok((out, has_more))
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
        let (raw_events, db_has_more) = {
            let guard = ctx.store.lock().ok().context("store lock poisoned")?;
            guard.relay_events_since(&pull.since, limit)?
        };
        let (events, has_more) =
            cap_encrypted_events_by_wire_bytes(raw_events, db_has_more, MAX_BATCH_WIRE_BYTES)?;
        {
            let guard = ctx.store.lock().ok().context("store lock poisoned")?;
            record_pull_peer(&guard, &pull, events.len() as u64);
        }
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

    let (plain_events, db_has_more) = {
        let guard = ctx.store.lock().ok().context("store lock poisoned")?;
        guard.sync_events_since(&pull.since, limit, &ctx.cfg.sync, &ctx.cfg.privacy)?
    };

    let encrypted_all: Vec<EncryptedSyncEvent> = plain_events
        .iter()
        .map(|ev| cipher.encrypt_event(ev))
        .collect::<Result<_>>()?;
    let (encrypted, has_more) =
        cap_encrypted_events_by_wire_bytes(encrypted_all, db_has_more, MAX_BATCH_WIRE_BYTES)?;

    {
        let guard = ctx.store.lock().ok().context("store lock poisoned")?;
        for event in &plain_events {
            for plain_hash in event.payload.referenced_blob_hashes() {
                if is_valid_hex_hash(&plain_hash) {
                    let wire_id = cipher.blob_wire_id(&plain_hash);
                    let _ = guard.register_sync_blob_id(&wire_id, &plain_hash);
                }
            }
        }
        record_pull_peer(&guard, &pull, encrypted.len() as u64);
    }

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
                    guard.touch_opaque_relay_blob(wire_id)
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
                let max_total = ctx.cfg.sync.max_relay_bytes;
                if max_total > 0 && req.body.len() as u64 > max_total {
                    return write_json_response(
                        stream,
                        413,
                        "Payload Too Large",
                        &json!({ "error": "encrypted blob exceeds max_relay_bytes" }),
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
                    guard.put_opaque_relay_blob(wire_id, &req.body, max_total)?;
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
        return Err(SyncKeyMismatchError {
            detail: format!(
                "Sync key mismatch with hub {} (hub key_id={}, local key_id={}). Import the same Sync Key via `kopipe sync key import`.",
                hub_status.hub_hostname,
                hub_key_id,
                ep.cipher.key_id()
            ),
        }
        .into());
    }

    // 2. Push local pending events in batches (uploading and confirming image blobs first).
    push_pending_events(store, ep, &mut hub_status, &mut report)?;

    // 3. Pull encrypted remote events from the hub in batches, decrypting outside the store lock.
    pull_remote_events(store, ep, &mut report)?;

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
        for peer in hub_status.peers.iter().take(MAX_LISTED_PEERS) {
            let _ = s.record_sync_peer(&SyncPeerUpdate {
                host_id: &peer.host_id,
                hostname: &peer.hostname,
                role: "client",
                // Its clock may be wrong. Never show a time in the future.
                synced_at_ms: peer.last_synced_at_ms.min(now_ms()),
                last_pushed_events: 0,
                last_pulled_events: 0,
                total_events_delta: 0,
            });
        }
        let _ = s.compact_sync_events(
            ep.sync_cfg.max_sync_events,
            ep.sync_cfg.event_retention_days,
            false,
        );
        Ok(())
    });

    Ok(report)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlobUploadState {
    Ready,
    RejectedTooLarge,
    Failed,
    /// Neither this machine nor the Hub has the image any more.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PullBlobState {
    Ready,
    Oversized,
    /// The Hub answered 404. Images reach it before their event, so it was deleted there.
    Gone,
    Failed,
}

type PushChunk = Vec<(Ulid, EncryptedSyncEvent)>;

fn chunk_encrypted_push_batches(
    encrypted: Vec<(Ulid, EncryptedSyncEvent)>,
    max_batch_bytes: usize,
) -> Result<(Vec<PushChunk>, usize)> {
    let mut batches: Vec<Vec<(Ulid, EncryptedSyncEvent)>> = Vec::new();
    let mut current: Vec<(Ulid, EncryptedSyncEvent)> = Vec::new();
    let mut current_bytes = 128usize;
    let mut skipped_oversized = 0usize;

    for (id, ev) in encrypted {
        let ev_bytes = serde_json::to_vec(&ev)?.len() + 1;
        if ev_bytes > MAX_SINGLE_EVENT_WIRE_BYTES {
            tracing::warn!(
                event_id = %id,
                bytes = ev_bytes,
                limit = MAX_SINGLE_EVENT_WIRE_BYTES,
                "deferring single sync event that exceeds HTTP JSON body limit"
            );
            skipped_oversized += 1;
            continue;
        }
        if !current.is_empty() && current_bytes + ev_bytes > max_batch_bytes {
            batches.push(std::mem::take(&mut current));
            current_bytes = 128usize;
        }
        current_bytes += ev_bytes;
        current.push((id, ev));
    }
    if !current.is_empty() {
        batches.push(current);
    }
    Ok((batches, skipped_oversized))
}

fn push_pending_events<S: SyncStoreAccess>(
    store: &S,
    ep: &ClientEndpoint<'_>,
    hub_status: &mut SyncStatusResponse,
    report: &mut SyncCycleReport,
) -> Result<()> {
    let mut scan_after_seq: i64 = 0;
    let mut blob_states: HashMap<String, BlobUploadState> = HashMap::new();
    let mut deferred_targets: HashSet<Ulid> = HashSet::new();
    let scan_through_seq =
        store.with_store(|s| Ok(s.sync_host_seqs()?.get(s.host_id()).copied().unwrap_or(0)))?;

    loop {
        let prev_scan = scan_after_seq;
        let (push_batch, pending_blobs) = store.with_store(|s| {
            let hub_seq = hub_status.host_seqs.get(s.host_id()).copied().unwrap_or(0);
            let batch = s.sync_events_to_push_batch(
                scan_after_seq,
                scan_through_seq,
                hub_seq,
                ep.sync_cfg,
                ep.privacy,
                MAX_EVENTS_PER_BATCH,
            )?;
            let mut to_upload: Vec<(String, Option<Vec<u8>>)> = Vec::new();
            let mut seen_in_batch = HashSet::new();
            for event in &batch.events {
                for hash in event.payload.referenced_blob_hashes() {
                    if !is_valid_hex_hash(&hash)
                        || blob_states.contains_key(&hash)
                        || !seen_in_batch.insert(hash.clone())
                    {
                        continue;
                    }
                    let bytes = s.blobs().get(&hash)?;
                    to_upload.push((hash, bytes));
                }
            }
            Ok((batch, to_upload))
        })?;
        scan_after_seq = push_batch.scanned_through_seq;

        if push_batch.events.is_empty() {
            if !push_batch.has_more || scan_after_seq <= prev_scan {
                break;
            }
            continue;
        }

        // Upload referenced blobs outside Store lock and record exact confirmation per hash.
        for (plain_hash, maybe_bytes) in pending_blobs {
            if let Some(plain_bytes) = &maybe_bytes
                && plain_bytes.len() > ep.sync_cfg.max_blob_bytes
            {
                tracing::warn!(
                    blob = %plain_hash,
                    bytes = plain_bytes.len(),
                    limit = ep.sync_cfg.max_blob_bytes,
                    "local image blob exceeds sync.max_blob_bytes; deferring referencing event"
                );
                blob_states.insert(plain_hash, BlobUploadState::RejectedTooLarge);
                continue;
            }
            let state = upload_blob_to_hub(ep, &plain_hash, maybe_bytes.as_deref(), report)?;
            blob_states.insert(plain_hash, state);
        }

        // Partition events: only push events whose referenced blobs are confirmed present on Hub.
        let mut sendable: Vec<SyncEvent> = Vec::with_capacity(push_batch.events.len());
        let mut deferred_ids = Vec::new();
        let mut gone_ids = Vec::new();
        for ev in push_batch.events {
            let states: Vec<_> = ev
                .payload
                .referenced_blob_hashes()
                .into_iter()
                .filter(|h| is_valid_hex_hash(h))
                .map(|h| blob_states.get(&h).copied().unwrap_or(BlobUploadState::Failed))
                .collect();
            // Later changes must not overtake a deferred one.
            let target = ev.payload.item_target().map(|(id, _)| id);
            if states.contains(&BlobUploadState::Gone) {
                gone_ids.push(ev.id);
            } else if target.is_some_and(|id| deferred_targets.contains(&id))
                || states.iter().any(|state| *state != BlobUploadState::Ready)
            {
                deferred_targets.extend(target);
                deferred_ids.push(ev.id);
            } else {
                sendable.push(ev);
            }
        }
        report.deferred_events += deferred_ids.len();
        store.with_store(|s| {
            s.mark_sync_events_pending(&deferred_ids)?;
            s.mark_sync_events_pushed(&gone_ids)?;
            let hub_seq = hub_status.host_seqs.get(s.host_id()).copied().unwrap_or(0);
            s.renumber_late_sync_events(&mut sendable, hub_seq)
        })?;

        if !sendable.is_empty() {
            let encrypted: Vec<(Ulid, EncryptedSyncEvent)> = sendable
                .iter()
                .map(|ev| Ok((ev.id, ep.cipher.encrypt_event(ev)?)))
                .collect::<Result<_>>()?;
            let (sub_batches, oversized_count) =
                chunk_encrypted_push_batches(encrypted, MAX_BATCH_WIRE_BYTES)?;
            report.deferred_events += oversized_count;

            for sub_batch in sub_batches {
                let batch_ids: Vec<Ulid> = sub_batch.iter().map(|(id, _)| *id).collect();
                let events: Vec<EncryptedSyncEvent> =
                    sub_batch.into_iter().map(|(_, ev)| ev).collect();
                let req_body = serde_json::to_vec(&SyncPushRequest {
                    protocol_version: SYNC_PROTOCOL_VERSION.to_string(),
                    events,
                })?;
                let push_resp = http_request(
                    &HttpClientRequest::new(ep.host, ep.port, "POST", "/api/v2/sync/push")
                        .auth_token(&ep.sync_cfg.auth_token)
                        .content_type(Some("application/json"))
                        .body(&req_body)
                        .max_response_bytes(MAX_JSON_BODY),
                )?;
                if push_resp.status == 403 {
                    let body_text = String::from_utf8_lossy(&push_resp.body);
                    if body_text.contains("Sync key mismatch") {
                        return Err(SyncKeyMismatchError {
                            detail: body_text.into_owned(),
                        }
                        .into());
                    }
                }
                if push_resp.status != 200 {
                    bail!(
                        "sync hub push returned HTTP {}: {}",
                        push_resp.status,
                        String::from_utf8_lossy(&push_resp.body)
                    );
                }
                let parsed: SyncPushResponse = serde_json::from_slice(&push_resp.body)?;
                let ack_ids = if !parsed.acknowledged_ids.is_empty()
                    || !parsed.rejected_ids.is_empty()
                {
                    parsed.acknowledged_ids
                } else if parsed.skipped == 0 && parsed.accepted == batch_ids.len() {
                    batch_ids
                } else {
                    Vec::new()
                };
                if !ack_ids.is_empty() {
                    store.with_store(|s| s.mark_sync_events_pushed(&ack_ids))?;
                }
                report.pushed_events += parsed.accepted;
                report.rejected_events += parsed.rejected_ids.len();
                hub_status.host_seqs = parsed.host_seqs;
            }
        }

        if !push_batch.has_more || scan_after_seq <= prev_scan {
            break;
        }
    }
    Ok(())
}

fn upload_blob_to_hub(
    ep: &ClientEndpoint<'_>,
    plain_hash: &str,
    plain_bytes: Option<&[u8]>,
    report: &mut SyncCycleReport,
) -> Result<BlobUploadState> {
    let wire_id = ep.cipher.blob_wire_id(plain_hash);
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
    if head.status == 200 {
        return Ok(BlobUploadState::Ready);
    }
    if head.status != 404 {
        tracing::warn!(
            blob = %plain_hash,
            status = head.status,
            "sync hub HEAD blob returned unexpected status; deferring referencing event"
        );
        return Ok(BlobUploadState::Failed);
    }
    let Some(plain_bytes) = plain_bytes else {
        tracing::warn!(
            blob = %plain_hash,
            "sync image is missing here and on the hub; dropping the referencing event"
        );
        return Ok(BlobUploadState::Gone);
    };
    let (_, encrypted_blob) = ep.cipher.encrypt_blob(plain_hash, plain_bytes)?;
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
    match put.status {
        200 => {
            report.pushed_blobs += 1;
            Ok(BlobUploadState::Ready)
        }
        413 => {
            tracing::warn!(
                blob = %plain_hash,
                bytes = plain_bytes.len(),
                "sync hub rejected image blob (HTTP 413: exceeds a size limit on the hub); deferring referencing event"
            );
            Ok(BlobUploadState::RejectedTooLarge)
        }
        status => {
            tracing::warn!(
                blob = %plain_hash,
                status,
                body = %String::from_utf8_lossy(&put.body),
                "sync hub PUT blob failed; deferring referencing event"
            );
            Ok(BlobUploadState::Failed)
        }
    }
}

fn pull_remote_events<S: SyncStoreAccess>(
    store: &S,
    ep: &ClientEndpoint<'_>,
    report: &mut SyncCycleReport,
) -> Result<()> {
    let max_wire_blob = ep.sync_cfg.max_blob_bytes.saturating_add(BLOB_AEAD_OVERHEAD);
    let mut prev_since: Option<BTreeMap<String, i64>> = None;

    loop {
        let (since, req_body) = store.with_store(|s| {
            let since = s.sync_host_seqs()?;
            let body = serde_json::to_vec(&SyncPullRequest {
                since: since.clone(),
                limit: MAX_EVENTS_PER_BATCH,
                client_host_id: Some(s.host_id().to_string()),
                client_hostname: Some(s.hostname().to_string()),
            })?;
            Ok((since, body))
        })?;
        if prev_since.as_ref() == Some(&since) {
            tracing::warn!(
                "sync pull cursor made zero progress across consecutive batches; stopping pull loop"
            );
            break;
        }
        prev_since = Some(since);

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

        // Verify key_id BEFORE mutating local state or advancing cursors (W1 fail-closed).
        let mut decrypted_events = Vec::with_capacity(pulled.events.len());
        let mut skipped_watermarks: Vec<(String, i64)> = Vec::new();
        for env in &pulled.events {
            if env.key_id != ep.cipher.key_id() {
                return Err(SyncKeyMismatchError {
                    detail: format!(
                        "Sync key mismatch on event from {} (event key_id={}, local key_id={}). Cursor was preserved; import the matching Sync Key with `kopipe sync key import`, or run `kopipe sync reset-relay` on the relay after a key change.",
                        env.hostname,
                        env.key_id,
                        ep.cipher.key_id()
                    ),
                }
                .into());
            }
            let event = ep.cipher.decrypt_event(env)?;
            if ep.sync_cfg.allows(event.tag) {
                decrypted_events.push(event);
            } else {
                // Switched off here: move past it without storing it or fetching its image.
                skipped_watermarks.push((event.host_id, event.seq));
            }
        }

        // Resolve referenced blobs under brief lock, then fetch and verify outside lock.
        let mut blob_declared_sizes: HashMap<String, u64> = HashMap::new();
        for event in &decrypted_events {
            if let SyncPayload::HistoryUpsert { item } = &event.payload
                && let Some(hash) = item.blob_hash.as_deref()
                && is_valid_hex_hash(hash)
            {
                blob_declared_sizes
                    .entry(hash.to_string())
                    .and_modify(|prev| *prev = (*prev).max(item.byte_size))
                    .or_insert(item.byte_size);
            }
        }

        let mut blob_states: HashMap<String, PullBlobState> = HashMap::new();
        let missing_blobs = store.with_store(|s| {
            let mut missing = Vec::new();
            for event in &decrypted_events {
                for hash in event.payload.referenced_blob_hashes() {
                    if !is_valid_hex_hash(&hash) || blob_states.contains_key(&hash) {
                        continue;
                    }
                    if s.blobs().get(&hash)?.is_some() {
                        blob_states.insert(hash, PullBlobState::Ready);
                    } else {
                        let declared = blob_declared_sizes.get(&hash).copied().unwrap_or(0);
                        blob_states.insert(hash.clone(), PullBlobState::Failed);
                        missing.push((hash, declared));
                    }
                }
            }
            Ok(missing)
        })?;

        let mut verified_blobs: Vec<Vec<u8>> = Vec::new();
        for (plain_hash, declared_bytes) in missing_blobs {
            if declared_bytes > ep.sync_cfg.max_blob_bytes as u64 {
                tracing::warn!(
                    blob = %plain_hash,
                    bytes = declared_bytes,
                    limit = ep.sync_cfg.max_blob_bytes,
                    "skipping remote image exceeding local sync.max_blob_bytes"
                );
                blob_states.insert(plain_hash, PullBlobState::Oversized);
                continue;
            }
            let wire_id = ep.cipher.blob_wire_id(&plain_hash);
            let resp = http_request(
                &HttpClientRequest::new(
                    ep.host,
                    ep.port,
                    "GET",
                    &format!("/api/v2/sync/blobs/{wire_id}"),
                )
                .auth_token(&ep.sync_cfg.auth_token)
                .max_response_bytes(max_wire_blob),
            );
            let state = match resp {
                Ok(blob_resp) if blob_resp.status == 413 => {
                    tracing::warn!(
                        blob = %plain_hash,
                        "remote image blob exceeded HTTP size limit (413); skipping oversized image"
                    );
                    PullBlobState::Oversized
                }
                Ok(blob_resp) if blob_resp.status == 404 => {
                    tracing::warn!(blob = %plain_hash, "remote image was deleted; skipping its event");
                    PullBlobState::Gone
                }
                Ok(blob_resp) if blob_resp.status == 200 => {
                    match ep.cipher.decrypt_blob(&wire_id, &blob_resp.body) {
                        Ok((dec_hash, plaintext)) if dec_hash.eq_ignore_ascii_case(&plain_hash) => {
                            if plaintext.len() > ep.sync_cfg.max_blob_bytes {
                                tracing::warn!(
                                    blob = %plain_hash,
                                    bytes = plaintext.len(),
                                    limit = ep.sync_cfg.max_blob_bytes,
                                    "decrypted remote image exceeds local sync.max_blob_bytes; skipping"
                                );
                                PullBlobState::Oversized
                            } else {
                                verified_blobs.push(plaintext);
                                PullBlobState::Ready
                            }
                        }
                        Ok(_) => {
                            tracing::warn!(
                                blob = %plain_hash,
                                "decrypted blob hash mismatch; deferring referencing event"
                            );
                            PullBlobState::Failed
                        }
                        Err(err) => {
                            tracing::warn!(
                                blob = %plain_hash,
                                "failed to decrypt remote blob: {err:#}; deferring referencing event"
                            );
                            PullBlobState::Failed
                        }
                    }
                }
                Ok(blob_resp) => {
                    tracing::warn!(
                        blob = %plain_hash,
                        status = blob_resp.status,
                        "sync hub GET blob failed; deferring referencing event"
                    );
                    PullBlobState::Failed
                }
                Err(err) => {
                    if matches!(
                        err.downcast_ref::<HttpReadError>(),
                        Some(HttpReadError::PayloadTooLarge(_))
                    ) {
                        tracing::warn!(
                            blob = %plain_hash,
                            limit = max_wire_blob,
                            "remote encrypted blob exceeds local sync.max_blob_bytes wire limit; skipping oversized image"
                        );
                        PullBlobState::Oversized
                    } else {
                        tracing::warn!(
                            blob = %plain_hash,
                            "failed to download remote blob: {err:#}; deferring referencing event"
                        );
                        PullBlobState::Failed
                    }
                }
            };
            blob_states.insert(plain_hash, state);
        }

        // Partition events in per-host sequence order:
        // - Oversized or deleted image -> skip event cleanly and advance watermark so subsequent clips arrive.
        // - Transient blob failure -> stop advancing that host so the image retries on next sync.
        let mut ready_events: Vec<SyncEvent> = Vec::with_capacity(decrypted_events.len());
        let mut blocked_hosts: HashMap<String, i64> = HashMap::new();
        let mut transient_blob_failures = 0usize;

        for ev in decrypted_events {
            if blocked_hosts.contains_key(&ev.host_id) {
                continue;
            }
            let mut has_oversized = false;
            let mut has_gone = false;
            let mut has_failed = false;
            for hash in ev.payload.referenced_blob_hashes() {
                if !is_valid_hex_hash(&hash) {
                    continue;
                }
                match blob_states.get(&hash).copied().unwrap_or(PullBlobState::Failed) {
                    PullBlobState::Ready => {}
                    PullBlobState::Oversized => has_oversized = true,
                    PullBlobState::Gone => has_gone = true,
                    PullBlobState::Failed => has_failed = true,
                }
            }
            if has_failed {
                blocked_hosts.insert(ev.host_id, ev.seq);
                transient_blob_failures += 1;
                continue;
            }
            if has_oversized || has_gone {
                skipped_watermarks.push((ev.host_id, ev.seq));
                report.skipped_oversized_events += usize::from(has_oversized);
                continue;
            }
            ready_events.push(ev);
        }

        let ingest = store.with_store(|s| {
            for body in &verified_blobs {
                s.blobs().put(body)?;
            }
            let ingest = s.ingest_remote_events(&ready_events, ep.sync_cfg, ep.privacy)?;
            for (host_id, seq) in &skipped_watermarks {
                if blocked_hosts.get(host_id).is_some_and(|failed| failed < seq) {
                    continue;
                }
                s.advance_remote_sync_watermark(host_id, *seq)?;
            }
            Ok(ingest)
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

        if transient_blob_failures > 0 {
            bail!(
                "failed to download {transient_blob_failures} sync image blob(s); referencing events were deferred for retry"
            );
        }
        if !pulled.has_more {
            break;
        }
    }
    Ok(())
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
    fn relay_only_hub_relays_text_and_images_without_sync_key() -> Result<()> {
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
                    peers: Vec::new(),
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
                            acknowledged_ids: Vec::new(),
                            rejected_ids: Vec::new(),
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

    fn test_image_entry(payload_len: usize) -> NewHistoryEntry {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(payload_len.max(8), 7);
        let mut entry = NewHistoryEntry::text("grim", "screenshot", "img".into());
        entry.kind = kopipe_core::ContentKind::Image;
        entry.text_content = None;
        entry.content_hash = blake3::hash(&bytes).to_hex().to_string();
        entry.byte_size = bytes.len() as u64;
        entry.blob_bytes = Some(bytes);
        entry
    }

    #[test]
    fn pull_terminates_cleanly_past_150_secret_filtered_events() -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let cipher = test_cipher();
        let cfg = KopipeConfig::default();
        {
            let s = hub_store.lock().unwrap();
            for i in 0..150 {
                s.record_history(NewHistoryEntry::text(
                    "foot",
                    "term",
                    format!("zzsecret-{i:04}"),
                ))?;
            }
            s.record_history(NewHistoryEntry::text(
                "foot",
                "term",
                "normal-clip-after-secrets".into(),
            ))?;
        }
        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store,
            cfg.clone(),
            Some(cipher.clone()),
        )?;

        let (tx, rx) = std::sync::mpsc::channel();
        let port = bound.port();
        let client_cipher = cipher.clone();
        thread::spawn(move || {
            let client = Store::open_in_memory().unwrap();
            let privacy = PrivacyConfig {
                secret_patterns: vec!["zzsecret".into()],
                ..Default::default()
            };
            let res = sync_once_to_endpoint_with_cipher(
                &client,
                &SyncConfig::default(),
                &privacy,
                &client_cipher,
                "127.0.0.1",
                port,
            )
            .map(|r| (r.pulled_events, client.history_count().unwrap()));
            let _ = tx.send(res);
        });

        let (pulled, count) = rx
            .recv_timeout(Duration::from_secs(8))
            .expect("pull must terminate without looping")?;
        assert_eq!(pulled, 1);
        assert_eq!(count, 1);

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn rejected_blob_push_is_deferred_and_retried_once_hub_limit_increases() -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client = Store::open_in_memory()?;
        let cipher = test_cipher();

        let img = client.record_history(test_image_entry(5000))?;
        let hash = img.blob_hash.clone().unwrap();
        let text = client.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "text still syncs immediately".into(),
        ))?;

        let mut small_cfg = KopipeConfig::default();
        small_cfg.sync.max_blob_bytes = 1000;
        let (bound1, shutdown1, handle1) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store.clone(),
            small_cfg,
            Some(cipher.clone()),
        )?;

        let r1 = sync_once_to_endpoint_with_cipher(
            &client,
            &SyncConfig::default(),
            &PrivacyConfig::default(),
            &cipher,
            "127.0.0.1",
            bound1.port(),
        )?;
        assert_eq!(r1.pushed_blobs, 0);
        assert_eq!(r1.deferred_events, 1);
        assert_eq!(r1.pushed_events, 1);
        assert_eq!(client.sync_pending_count()?, 1);
        {
            let h = hub_store.lock().unwrap();
            assert!(h.get_history_item(text.id)?.is_some());
            assert!(
                h.get_history_item(img.id)?.is_none(),
                "must not create broken image row without blob"
            );
            assert!(h.blobs().get(&hash)?.is_none());
        }
        shutdown1.store(true, Ordering::Relaxed);
        let _ = handle1.join();

        // Raise Hub's max_blob_bytes and re-sync: deferred image must now upload and arrive.
        let (bound2, shutdown2, handle2) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store.clone(),
            KopipeConfig::default(),
            Some(cipher.clone()),
        )?;
        let r2 = sync_once_to_endpoint_with_cipher(
            &client,
            &SyncConfig::default(),
            &PrivacyConfig::default(),
            &cipher,
            "127.0.0.1",
            bound2.port(),
        )?;
        assert_eq!(r2.pushed_blobs, 1);
        assert_eq!(r2.pushed_events, 1);
        assert_eq!(client.sync_pending_count()?, 0);
        {
            let h = hub_store.lock().unwrap();
            assert!(h.blobs().get(&hash)?.is_some());
            assert!(h.get_history_item(img.id)?.is_some());
        }

        shutdown2.store(true, Ordering::Relaxed);
        let _ = handle2.join();
        Ok(())
    }

    #[test]
    fn oversized_remote_blob_is_skipped_without_blocking_subsequent_clips_and_respects_exact_boundary()
    -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let cipher = test_cipher();
        let (img_id, text_id) = {
            let h = hub_store.lock().unwrap();
            let img = h.record_history(test_image_entry(3354))?;
            let txt = h.record_history(NewHistoryEntry::text("foot", "term", "plain".into()))?;
            (img.id, txt.id)
        };
        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store,
            KopipeConfig::default(),
            Some(cipher.clone()),
        )?;

        // Limit 1 byte below plaintext size (3353): image skipped cleanly, subsequent text still arrives.
        let small_client = Store::open_in_memory()?;
        let small_sync = SyncConfig {
            max_blob_bytes: 3353,
            ..Default::default()
        };
        let rep_small = sync_once_to_endpoint_with_cipher(
            &small_client,
            &small_sync,
            &PrivacyConfig::default(),
            &cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(rep_small.skipped_oversized_events, 1);
        assert!(small_client.get_history_item(img_id)?.is_none());
        assert!(small_client.get_history_item(text_id)?.is_some());

        // Exact boundary (3354 bytes plaintext + 28 bytes AEAD wire overhead): BOTH image and text arrive!
        let exact_client = Store::open_in_memory()?;
        let exact_sync = SyncConfig {
            max_blob_bytes: 3354,
            ..Default::default()
        };
        let rep_exact = sync_once_to_endpoint_with_cipher(
            &exact_client,
            &exact_sync,
            &PrivacyConfig::default(),
            &cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(rep_exact.skipped_oversized_events, 0);
        assert_eq!(rep_exact.pulled_blobs, 1);
        assert!(exact_client.get_history_item(img_id)?.is_some());
        assert!(exact_client.get_history_item(text_id)?.is_some());

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn hub_policy_rejection_is_not_marked_pushed_on_client() -> Result<()> {
        let hub_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client = Store::open_in_memory()?;
        let cipher = test_cipher();

        let rejected = client.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "corp-only-secret-123".into(),
        ))?;
        let allowed = client.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "regular-note".into(),
        ))?;

        let mut hub_cfg = KopipeConfig::default();
        hub_cfg.privacy.secret_patterns = vec!["corp-only-secret".into()];
        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            hub_store.clone(),
            hub_cfg,
            Some(cipher.clone()),
        )?;

        let rep = sync_once_to_endpoint_with_cipher(
            &client,
            &SyncConfig::default(),
            &PrivacyConfig::default(),
            &cipher,
            "127.0.0.1",
            bound.port(),
        )?;
        assert_eq!(rep.pushed_events, 1);
        assert_eq!(rep.rejected_events, 1);
        assert_eq!(
            client.sync_pending_count()?,
            1,
            "policy-rejected event must NOT be marked synced"
        );
        {
            let h = hub_store.lock().unwrap();
            assert!(h.get_history_item(rejected.id)?.is_none());
            assert!(h.get_history_item(allowed.id)?.is_some());
        }

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn relay_hub_drops_purged_history_ciphertext_and_key_mismatch_preserves_cursor() -> Result<()> {
        let relay_store = Arc::new(Mutex::new(Store::open_in_memory()?));
        let client_a = Store::open_in_memory()?;
        let client_b = Store::open_in_memory()?;
        let cipher_1 = test_cipher();
        let cipher_2 = test_cipher();

        let mut relay_cfg = KopipeConfig::default();
        relay_cfg.sync.relay_only = true;
        let (bound, shutdown, handle) = spawn_sync_hub_thread(
            "127.0.0.1:0".parse()?,
            relay_store.clone(),
            relay_cfg.clone(),
            None,
        )?;

        let id = client_a
            .record_history(NewHistoryEntry::text("foot", "term", "gone-soon".into()))?
            .id;
        sync_once_to_endpoint_with_cipher(
            &client_a,
            &relay_cfg.sync,
            &PrivacyConfig::default(),
            &cipher_1,
            "127.0.0.1",
            bound.port(),
        )?;
        client_a.soft_delete(id)?;
        client_a.purge_history_item(id)?;
        sync_once_to_endpoint_with_cipher(
            &client_a,
            &relay_cfg.sync,
            &PrivacyConfig::default(),
            &cipher_1,
            "127.0.0.1",
            bound.port(),
        )?;

        let (remaining, _) = relay_store
            .lock()
            .unwrap()
            .relay_events_since(&BTreeMap::new(), 100)?;
        let leaked = remaining
            .iter()
            .filter(|e| {
                cipher_1
                    .decrypt_event(e)
                    .is_ok_and(|ev| serde_json::to_string(&ev.payload).unwrap().contains("gone-soon"))
            })
            .count();
        assert_eq!(leaked, 0, "purged text ciphertext must not remain on relay");

        // Wrong-key client fails with SyncKeyMismatchError and leaves its cursor untouched.
        let err = sync_once_to_endpoint_with_cipher(
            &client_b,
            &relay_cfg.sync,
            &PrivacyConfig::default(),
            &cipher_2,
            "127.0.0.1",
            bound.port(),
        )
        .unwrap_err();
        assert!(err.downcast_ref::<SyncKeyMismatchError>().is_some());
        assert!(client_b.sync_host_seqs()?.is_empty());

        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn byte_bounded_batch_splitting_splits_large_encrypted_events() -> Result<()> {
        let cipher = test_cipher();
        let make_ev = |seq: i64, size: usize| -> Result<(Ulid, EncryptedSyncEvent)> {
            let id = Ulid::new();
            let ev = SyncEvent {
                id,
                host_id: "host-a".into(),
                hostname: "host-a".into(),
                tag: kopipe_core::SyncTag::History,
                seq,
                timestamp_ms: seq,
                payload: SyncPayload::ShellCommand {
                    command: "x".repeat(size),
                    shell: "zsh".into(),
                    cwd: None,
                    timestamp_ms: seq,
                },
            };
            Ok((id, cipher.encrypt_event(&ev)?))
        };

        let items = vec![make_ev(1, 1000)?, make_ev(2, 1000)?, make_ev(3, 1000)?];
        let (push_batches, skipped) = chunk_encrypted_push_batches(items.clone(), 2500)?;
        assert_eq!(skipped, 0);
        assert!(
            push_batches.len() >= 2,
            "3 large events must split across multiple push batches"
        );
        assert_eq!(
            push_batches.iter().map(Vec::len).sum::<usize>(),
            3
        );

        let pull_events: Vec<EncryptedSyncEvent> = items.into_iter().map(|(_, e)| e).collect();
        let (capped, has_more) = cap_encrypted_events_by_wire_bytes(pull_events, false, 2500)?;
        assert!(capped.len() < 3);
        assert!(has_more);
        Ok(())
    }

    fn serve_hub(
        store: &Arc<Mutex<Store>>,
        edit: impl FnOnce(&mut KopipeConfig),
        cipher: Option<Arc<SyncCipher>>,
    ) -> Result<u16> {
        let mut cfg = KopipeConfig::default();
        edit(&mut cfg);
        Ok(spawn_sync_hub_thread("127.0.0.1:0".parse()?, store.clone(), cfg, cipher)?.0.port())
    }

    fn sync_with(store: &Store, cipher: &SyncCipher, port: u16) -> Result<SyncCycleReport> {
        sync_once_to_endpoint_with_cipher(
            store,
            &SyncConfig::default(),
            &PrivacyConfig::default(),
            cipher,
            "127.0.0.1",
            port,
        )
    }

    fn text(value: &str) -> NewHistoryEntry {
        NewHistoryEntry::text("foot", "term", value.into())
    }

    #[test]
    fn retried_image_reaches_a_peer_that_already_passed_it() -> Result<()> {
        let hub = Arc::new(Mutex::new(Store::open_in_memory()?));
        let cipher = test_cipher();
        let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
        let image = a.record_history(test_image_entry(5000))?.id;
        let trashed = a.record_history(test_image_entry(6000))?.id;
        // Edits are ordered by millisecond.
        thread::sleep(Duration::from_millis(5));
        a.soft_delete(trashed)?;
        let clip = a.record_history(text("newer"))?.id;

        let port = serve_hub(&hub, |c| c.sync.max_blob_bytes = 1000, Some(cipher.clone()))?;
        sync_with(&a, &cipher, port)?;
        sync_with(&b, &cipher, port)?;
        assert!(b.get_history_item(clip)?.is_some());
        assert!(b.get_history_item(image)?.is_none());

        let port = serve_hub(&hub, |_| {}, Some(cipher.clone()))?;
        sync_with(&a, &cipher, port)?;
        sync_with(&b, &cipher, port)?;
        assert!(b.get_history_item(image)?.is_some());
        // The delete waited for its image, so the clip did not come back as a live one.
        assert!(b.get_history_item(trashed)?.is_none_or(|item| item.deleted_at_ms.is_some()));
        assert_eq!(a.sync_pending_count()?, 0);

        // A reset Hub receives everything again and the peers keep up.
        let fresh = Arc::new(Mutex::new(Store::open_in_memory()?));
        let port = serve_hub(&fresh, |_| {}, Some(cipher.clone()))?;
        sync_with(&a, &cipher, port)?;
        let last = a.record_history(text("after reset"))?.id;
        sync_with(&a, &cipher, port)?;
        sync_with(&b, &cipher, port)?;
        assert!(b.get_history_item(last)?.is_some());
        Ok(())
    }

    #[test]
    fn image_deleted_on_the_hub_does_not_block_newer_clips() -> Result<()> {
        let hub = Arc::new(Mutex::new(Store::open_in_memory()?));
        let cipher = test_cipher();
        let clip = {
            let h = hub.lock().unwrap();
            let hash = h.record_history(test_image_entry(5000))?.blob_hash.unwrap();
            std::fs::remove_file(h.blobs().blob_path(&hash))?;
            h.record_history(text("newer"))?.id
        };
        let port = serve_hub(&hub, |_| {}, Some(cipher.clone()))?;
        let peer = Store::open_in_memory()?;
        sync_with(&peer, &cipher, port)?;
        assert!(peer.get_history_item(clip)?.is_some());
        Ok(())
    }

    #[test]
    fn a_full_relay_drops_old_images_and_keeps_syncing() -> Result<()> {
        let relay = Arc::new(Mutex::new(Store::open_in_memory()?));
        let port = serve_hub(
            &relay,
            |c| {
                c.sync.relay_only = true;
                c.sync.max_relay_bytes = 7000;
            },
            None,
        )?;
        let cipher = test_cipher();
        let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
        let old = a.record_history(test_image_entry(5000))?.id;
        sync_with(&a, &cipher, port)?;
        thread::sleep(Duration::from_millis(20));
        let new = a.record_history(test_image_entry(6000))?.id;
        let too_large = a.record_history(test_image_entry(9000))?.id;
        let clip = a.record_history(text("newer"))?.id;
        assert_eq!(sync_with(&a, &cipher, port)?.deferred_events, 1);

        sync_with(&b, &cipher, port)?;
        let arrived = |id| b.get_history_item(id).map(|item| item.is_some());
        assert!(!arrived(old)? && arrived(new)? && !arrived(too_large)? && arrived(clip)?);
        let kept = a.get_history_item(old)?.unwrap().blob_hash.unwrap();
        assert!(a.blobs().get(&kept)?.is_some());
        Ok(())
    }

    #[test]
    fn relay_refuses_a_second_key_until_it_is_reset() -> Result<()> {
        let relay = Arc::new(Mutex::new(Store::open_in_memory()?));
        let own = relay.lock().unwrap().record_history(text("relay machine's own clip"))?.id;
        let port = serve_hub(&relay, |c| c.sync.relay_only = true, None)?;
        let (old, new) = (test_cipher(), test_cipher());
        let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
        a.record_history(text("before"))?;
        sync_with(&a, &old, port)?;
        sync_with(&b, &old, port)?;

        let id = a.record_history(text("after"))?.id;
        let err = sync_with(&a, &new, port).unwrap_err();
        assert!(err.downcast_ref::<SyncKeyMismatchError>().is_some());
        assert_eq!(a.sync_pending_count()?, 1);
        assert_eq!(relay.lock().unwrap().relay_key_id()?.as_deref(), Some(old.key_id()));

        relay.lock().unwrap().reset_relay()?;
        sync_with(&a, &new, port)?;
        sync_with(&b, &new, port)?;
        assert!(b.get_history_item(id)?.is_some());
        assert!(relay.lock().unwrap().get_history_item(own)?.is_some());
        Ok(())
    }

    #[test]
    fn an_event_too_large_to_send_is_left_out_of_the_page() -> Result<()> {
        let event = |seq, size| EncryptedSyncEvent {
            id: Ulid::new(),
            host_id: "h".into(),
            hostname: "h".into(),
            tag: kopipe_core::SyncTag::Bundle,
            seq,
            timestamp_ms: 0,
            key_id: "k".into(),
            ciphertext: "x".repeat(size),
            item_token: None,
            is_purge: false,
        };
        let page = vec![event(1, MAX_SINGLE_EVENT_WIRE_BYTES), event(2, 10)];
        let (kept, has_more) =
            cap_encrypted_events_by_wire_bytes(page, false, MAX_BATCH_WIRE_BYTES)?;
        assert_eq!(kept.iter().map(|ev| ev.seq).collect::<Vec<_>>(), [2]);
        assert!(!has_more);
        Ok(())
    }

    #[test]
    fn switched_off_types_are_neither_served_nor_stored() -> Result<()> {
        let cipher = test_cipher();
        let source = Arc::new(Mutex::new(Store::open_in_memory()?));
        {
            let s = source.lock().unwrap();
            s.record_history(test_image_entry(5000))?;
            s.record_history(text("private to this machine"))?;
            s.upsert_snippet(None, None, "t".into(), "shared".into(), None)?;
        }
        let off = SyncConfig { sync_history: false, ..Default::default() };
        // Off on the Hub, then off on the client.
        for (hub_off, client_cfg) in [(true, SyncConfig::default()), (false, off)] {
            let port = serve_hub(&source, |c| c.sync.sync_history = !hub_off, Some(cipher.clone()))?;
            let client = Store::open_in_memory()?;
            let report = sync_once_to_endpoint_with_cipher(
                &client,
                &client_cfg,
                &PrivacyConfig::default(),
                &cipher,
                "127.0.0.1",
                port,
            )?;
            assert_eq!((report.pulled_events, report.pulled_blobs), (1, 0));
            assert_eq!(client.sync_total_count()?, 1);
            assert_eq!(client.history_count()?, 0);
            assert_eq!(client.list_snippets("")?.snippets[0].body, "shared");
        }
        Ok(())
    }
}
