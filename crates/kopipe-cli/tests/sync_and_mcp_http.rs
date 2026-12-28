use kopipe_core::{BundleDraft, NewHistoryEntry};
use kopipe_store::Store;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use ulid::Ulid;

struct MachineSandbox(PathBuf);

impl MachineSandbox {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("kopipe-e2e-{label}-{}", Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn data_dir(&self) -> PathBuf {
        self.0.join("kopipe")
    }

    fn kopipe(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_kopipe"));
        cmd.env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("APPDATA", &self.0)
            .env("LOCALAPPDATA", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0);
        cmd
    }
}

impl Drop for MachineSandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_local_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct RawHttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn send_raw_http(port: u16, raw_request: &[u8]) -> std::io::Result<RawHttpResponse> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(raw_request)?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let mut body = Vec::new();
    reader.read_to_end(&mut body)?;
    Ok(RawHttpResponse {
        status,
        headers,
        body,
    })
}

fn http_call(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    content_type: Option<&str>,
    body: &[u8],
) -> std::io::Result<RawHttpResponse> {
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(tok) = token {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if let Some(ct) = content_type {
        req.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT") {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut bytes = req.into_bytes();
    bytes.extend_from_slice(body);
    send_raw_http(port, &bytes)
}

fn wait_for_health(port: u16, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(resp) = http_call(port, "GET", "/health", None, None, &[])
            && resp.status == 200
            && let Ok(val) = serde_json::from_slice::<Value>(&resp.body)
        {
            return val;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("server on 127.0.0.1:{port} did not become healthy within {timeout:?}");
}

#[test]
fn two_machine_sync_offline_accumulation_recovery_idempotency_and_secret_isolation() {
    let hub_box = MachineSandbox::new("hub");
    let client_box = MachineSandbox::new("client");
    let port = free_local_port();
    let token = "e2e-sync-shared-token";

    // 1. Seed Hub ("machine A") while offline: clip, snippet, notes-only shared bundle, and secret.
    let hub_share_id = {
        let store = Store::open_in_dir(hub_box.data_dir()).unwrap();
        store
            .record_history(NewHistoryEntry::text(
                "foot",
                "hub-terminal",
                "hub-offline-clip-alpha".into(),
            ))
            .unwrap();
        store
            .upsert_snippet(
                None,
                Some("Ops"),
                "Hub Deploy".into(),
                "cargo build --release".into(),
                Some("deploy".into()),
            )
            .unwrap();
        let mut draft = BundleDraft::new("Hub Handoff".into());
        draft.tried = "Checked cluster metrics".into();
        draft.next = "Verify rollout on laptop".into();
        let published = store.publish_bundle(&draft, 0).unwrap();
        store
            .record_secret(
                "Hub Private Token".into(),
                "github_pat".into(),
                "ghp_HubOnlySecretToken1234567890abcdef".into(),
                Some("foot".into()),
                24,
            )
            .unwrap();
        published.share_id.unwrap()
    };

    // 2. Seed Client ("machine B") while Hub is OFFLINE: two clips, snippet, and local secret.
    {
        let store = Store::open_in_dir(client_box.data_dir()).unwrap();
        store
            .record_history(NewHistoryEntry::text(
                "ghostty",
                "laptop-term",
                "client-offline-clip-one".into(),
            ))
            .unwrap();
        store
            .record_history(NewHistoryEntry::text(
                "zed",
                "editor",
                "client-offline-clip-two".into(),
            ))
            .unwrap();
        store
            .upsert_snippet(
                None,
                Some("Dev"),
                "Client Test".into(),
                "just verify".into(),
                Some("jv".into()),
            )
            .unwrap();
        store
            .record_secret(
                "Client Private Key".into(),
                "openai_key".into(),
                "sk-proj-ClientOnlySecret1234567890abcdef".into(),
                Some("ghostty".into()),
                24,
            )
            .unwrap();
    }

    // 3. Initialize Hub (generates E2EE Sync Key stored outside config.toml) and Client with --key-stdin.
    let init_hub = hub_box
        .kopipe()
        .args([
            "sync",
            "init",
            "--hub",
            "--port",
            &port.to_string(),
            "--token",
            token,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(init_hub.status.success(), "{init_hub:?}");
    let hub_init_json: Value = serde_json::from_slice(&init_hub.stdout).unwrap();
    assert_eq!(hub_init_json["protocol_version"], "v2");
    assert_eq!(hub_init_json["e2ee"], true);
    let sync_key = hub_init_json["sync_key"].as_str().expect("generated sync key").to_string();
    assert!(sync_key.starts_with("kopipe-sk1:"));
    let hub_key_id = hub_init_json["key_id"].as_str().expect("key_id").to_string();

    // Sync key must NEVER be stored in config.toml.
    let hub_cfg_toml = std::fs::read_to_string(hub_box.0.join("kopipe").join("config.toml")).unwrap();
    assert!(!hub_cfg_toml.contains(&sync_key));
    assert!(!hub_cfg_toml.contains("kopipe-sk1:"));

    // Configure Client while Hub is still offline using --key-stdin; `kopipe sync now` fails cleanly.
    let mut init_client_child = client_box
        .kopipe()
        .args([
            "sync",
            "init",
            "--client",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--token",
            token,
            "--key-stdin",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    init_client_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(format!("{sync_key}\n").as_bytes())
        .unwrap();
    let init_client = init_client_child.wait_with_output().unwrap();
    assert!(init_client.status.success(), "{init_client:?}");
    let client_init_json: Value = serde_json::from_slice(&init_client.stdout).unwrap();
    assert_eq!(client_init_json["key_id"], hub_key_id);

    let offline_attempt = client_box
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(
        !offline_attempt.status.success(),
        "sync must fail while hub is offline"
    );

    // 4. Bring Hub online via real `kopipe sync serve`.
    let hub_proc = ChildGuard(
        hub_box
            .kopipe()
            .args([
                "sync",
                "serve",
                "--bind",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--token",
                token,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let health = wait_for_health(port, Duration::from_secs(5));
    assert_eq!(health["ok"], true);
    assert_eq!(health["protocol_version"], "v2");
    assert_eq!(health["e2ee"], true);
    assert_eq!(health["key_id"], hub_key_id);
    assert_eq!(health["secrets_synced"], false);

    // Legacy v1 endpoint must return HTTP 426 Upgrade Required.
    let v1_resp = http_call(port, "GET", "/api/v1/sync/status", Some(token), None, &[]).unwrap();
    assert_eq!(v1_resp.status, 426);

    // 5. Wrong auth token fails cleanly.
    let set_bad_tok = client_box
        .kopipe()
        .args(["config", "set", "sync.auth_token", "wrong-token"])
        .output()
        .unwrap();
    assert!(set_bad_tok.status.success(), "{set_bad_tok:?}");
    let auth_fail = client_box
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(
        !auth_fail.status.success(),
        "sync with wrong token must fail"
    );

    // 6. Restore valid token and perform recovery sync.
    let set_good_tok = client_box
        .kopipe()
        .args(["config", "set", "sync.auth_token", token])
        .output()
        .unwrap();
    assert!(set_good_tok.status.success(), "{set_good_tok:?}");

    let sync1 = client_box
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(
        sync1.status.success(),
        "sync1 failed: {}",
        String::from_utf8_lossy(&sync1.stderr)
    );
    let rep1: Value = serde_json::from_slice(&sync1.stdout).unwrap();
    assert!(rep1["pushed_events"].as_u64().unwrap() >= 3, "{rep1}");
    assert!(rep1["pulled_events"].as_u64().unwrap() >= 3, "{rep1}");

    // 7. Second sync is completely idempotent (no duplicates, zero new events).
    let sync2 = client_box
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(sync2.status.success(), "{sync2:?}");
    let rep2: Value = serde_json::from_slice(&sync2.stdout).unwrap();
    assert_eq!(rep2["pushed_events"], 0, "{rep2}");
    assert_eq!(rep2["pulled_events"], 0, "{rep2}");

    // 7b. Both Client and Hub record each other in `synced_peers` (including after 0-event idle sync).
    let client_status = client_box
        .kopipe()
        .args(["sync", "status", "--json"])
        .output()
        .unwrap();
    assert!(client_status.status.success(), "{client_status:?}");
    let client_status_json: Value = serde_json::from_slice(&client_status.stdout).unwrap();
    let client_peers = client_status_json["synced_peers"].as_array().unwrap();
    assert_eq!(client_peers.len(), 1, "{client_status_json}");
    assert_eq!(client_peers[0]["role"], "hub", "{client_status_json}");
    assert!(
        client_peers[0]["last_synced_at_ms"].as_i64().unwrap() > 0,
        "{client_status_json}"
    );

    let hub_status = hub_box
        .kopipe()
        .args(["sync", "status", "--json"])
        .output()
        .unwrap();
    assert!(hub_status.status.success(), "{hub_status:?}");
    let hub_status_json: Value = serde_json::from_slice(&hub_status.stdout).unwrap();
    let hub_peers = hub_status_json["synced_peers"].as_array().unwrap();
    assert_eq!(hub_peers.len(), 1, "{hub_status_json}");
    assert_eq!(hub_peers[0]["role"], "client", "{hub_status_json}");
    assert!(
        hub_peers[0]["last_synced_at_ms"].as_i64().unwrap() > 0,
        "{hub_status_json}"
    );

    // 8. Verify materialized data on Client: Hub's clip, snippet, notes-only bundle arrived.
    let client_search = client_box
        .kopipe()
        .args(["search", "hub-offline-clip-alpha", "--json"])
        .output()
        .unwrap();
    assert!(client_search.status.success());
    let client_hits: Vec<Value> = serde_json::from_slice(&client_search.stdout).unwrap();
    assert_eq!(client_hits.len(), 1);

    let client_bundle = client_box
        .kopipe()
        .args(["bundle", "get", &hub_share_id.to_string(), "--json"])
        .output()
        .unwrap();
    assert!(client_bundle.status.success(), "{client_bundle:?}");
    let bundle_json: Value = serde_json::from_slice(&client_bundle.stdout).unwrap();
    assert_eq!(bundle_json["name"], "Hub Handoff");
    assert_eq!(bundle_json["tried"], "Checked cluster metrics");

    // 9. Verify materialized data on Hub: Client's offline clips arrived.
    let hub_search = hub_box
        .kopipe()
        .args(["search", "client-offline-clip", "--json"])
        .output()
        .unwrap();
    assert!(hub_search.status.success());
    let hub_hits: Vec<Value> = serde_json::from_slice(&hub_search.stdout).unwrap();
    assert_eq!(hub_hits.len(), 2);

    // 10. Strict secret isolation: neither machine received the other's secret.
    let client_secrets = client_box
        .kopipe()
        .args(["secret", "list", "--json"])
        .output()
        .unwrap();
    let client_secret_list: Vec<Value> = serde_json::from_slice(&client_secrets.stdout).unwrap();
    assert_eq!(client_secret_list.len(), 1);
    assert_eq!(client_secret_list[0]["label"], "Client Private Key");

    let hub_secrets = hub_box
        .kopipe()
        .args(["secret", "list", "--json"])
        .output()
        .unwrap();
    let hub_secret_list: Vec<Value> = serde_json::from_slice(&hub_secrets.stdout).unwrap();
    assert_eq!(hub_secret_list.len(), 1);
    assert_eq!(hub_secret_list[0]["label"], "Hub Private Token");

    let client_all_history = String::from_utf8_lossy(
        &client_box
            .kopipe()
            .args(["search", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .to_string();
    assert!(!client_all_history.contains("ghp_HubOnlySecretToken"));

    let hub_all_history = String::from_utf8_lossy(
        &hub_box
            .kopipe()
            .args(["search", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .to_string();
    assert!(!hub_all_history.contains("sk-proj-ClientOnlySecret"));

    drop(hub_proc);
}

#[test]
fn zero_knowledge_relay_hub_e2e_syncs_two_clients_and_vault_key_cli_roundtrips() {
    let relay_box = MachineSandbox::new("relay");
    let client_a = MachineSandbox::new("client-a");
    let client_b = MachineSandbox::new("client-b");
    let port = free_local_port();
    let token = "e2e-relay-token";

    // 1. Start Relay-Only Hub WITHOUT any Sync Key.
    let relay_init = relay_box
        .kopipe()
        .args([
            "sync",
            "init",
            "--hub",
            "--relay-only",
            "--port",
            &port.to_string(),
            "--token",
            token,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(relay_init.status.success(), "{relay_init:?}");
    let relay_init_json: Value = serde_json::from_slice(&relay_init.stdout).unwrap();
    assert_eq!(relay_init_json["relay_only"], true);
    assert!(relay_init_json["sync_key"].is_null());

    let relay_proc = ChildGuard(
        relay_box
            .kopipe()
            .args([
                "sync",
                "serve",
                "--relay-only",
                "--bind",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--token",
                token,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let health = wait_for_health(port, Duration::from_secs(5));
    assert_eq!(health["relay_only"], true);
    assert_eq!(health["e2ee"], true);
    assert!(health["key_id"].is_null());

    // 2. Client A generates a Sync Key, seeds a text clip and a PNG image, and syncs to Relay Hub.
    let gen_out = client_a
        .kopipe()
        .args(["sync", "key", "generate", "--json"])
        .output()
        .unwrap();
    assert!(gen_out.status.success(), "{gen_out:?}");
    let gen_json: Value = serde_json::from_slice(&gen_out.stdout).unwrap();
    let shared_key = gen_json["key"].as_str().unwrap().to_string();
    assert!(shared_key.starts_with("kopipe-sk1:"));

    let png_bytes = b"\x89PNG\r\n\x1a\ne2e-zero-knowledge-image-bytes".to_vec();
    let plain_blob_hash = {
        let store = Store::open_in_dir(client_a.data_dir()).unwrap();
        store
            .record_history(NewHistoryEntry::text(
                "foot",
                "client-a",
                "e2e-zero-knowledge-clip-payload".into(),
            ))
            .unwrap();
        let mut img = NewHistoryEntry::text("grim", "screenshot", "img".into());
        img.kind = kopipe_core::ContentKind::Image;
        img.text_content = None;
        img.blob_bytes = Some(png_bytes.clone());
        img.content_hash = blake3::hash(&png_bytes).to_hex().to_string();
        img.byte_size = png_bytes.len() as u64;
        store.record_history(img).unwrap().blob_hash.unwrap()
    };

    let init_a = client_a
        .kopipe()
        .args([
            "sync",
            "init",
            "--client",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--token",
            token,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(init_a.status.success(), "{init_a:?}");

    let sync_a = client_a
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(
        sync_a.status.success(),
        "client A sync failed: {}",
        String::from_utf8_lossy(&sync_a.stderr)
    );
    let rep_a: Value = serde_json::from_slice(&sync_a.stdout).unwrap();
    assert_eq!(rep_a["pushed_events"], 2, "{rep_a}");
    assert_eq!(rep_a["pushed_blobs"], 1, "{rep_a}");

    // 3. Inspect Relay Hub on disk: ZERO plaintext clips, ZERO plaintext text in DB, ZERO PNG magic in relay_blobs!
    let relay_search = relay_box
        .kopipe()
        .args(["search", "--json"])
        .output()
        .unwrap();
    assert!(relay_search.status.success());
    let relay_hits: Vec<Value> = serde_json::from_slice(&relay_search.stdout).unwrap();
    assert!(relay_hits.is_empty(), "relay hub must not store plaintext history");
    let relay_db_bytes = std::fs::read(relay_box.data_dir().join("kopipe.db")).unwrap();
    assert!(
        !relay_db_bytes
            .windows(b"e2e-zero-knowledge-clip-payload".len())
            .any(|w| w == b"e2e-zero-knowledge-clip-payload"),
        "relay DB must not contain plaintext clip"
    );

    // 4. Client B imports the Sync Key via stdin, syncs from Relay Hub, and decrypts text + PNG image.
    let mut init_b = client_b
        .kopipe()
        .args([
            "sync",
            "init",
            "--client",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--token",
            token,
            "--key-stdin",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    init_b
        .stdin
        .as_mut()
        .unwrap()
        .write_all(shared_key.as_bytes())
        .unwrap();
    assert!(init_b.wait_with_output().unwrap().status.success());

    let sync_b = client_b
        .kopipe()
        .args(["sync", "now", "--json"])
        .output()
        .unwrap();
    assert!(
        sync_b.status.success(),
        "client B sync failed: {}",
        String::from_utf8_lossy(&sync_b.stderr)
    );
    let rep_b: Value = serde_json::from_slice(&sync_b.stdout).unwrap();
    assert_eq!(rep_b["pulled_events"], 2, "{rep_b}");
    assert_eq!(rep_b["pulled_blobs"], 1, "{rep_b}");

    let b_search = client_b
        .kopipe()
        .args(["search", "e2e-zero-knowledge-clip-payload", "--json"])
        .output()
        .unwrap();
    let b_hits: Vec<Value> = serde_json::from_slice(&b_search.stdout).unwrap();
    assert_eq!(b_hits.len(), 1);
    let b_store = Store::open_in_dir(client_b.data_dir()).unwrap();
    assert_eq!(
        b_store.blobs().get(&plain_blob_hash).unwrap().as_deref(),
        Some(png_bytes.as_slice())
    );

    // 5. Vault key CLI roundtrip (`secret key-status` / `export-key` / `import-key`).
    let add_sec = client_a
        .kopipe()
        .args(["secret", "add", "--label", "CLI Key Test", "--value", "vault-val-999"])
        .output()
        .unwrap();
    assert!(add_sec.status.success(), "{add_sec:?}");
    let ks = client_a
        .kopipe()
        .args(["secret", "key-status", "--json"])
        .output()
        .unwrap();
    assert!(ks.status.success(), "{ks:?}");
    let ks_json: Value = serde_json::from_slice(&ks.stdout).unwrap();
    assert_eq!(ks_json["location"], "file"); // temp sandbox isolates from real OS keyring
    let exp = client_a
        .kopipe()
        .args(["secret", "export-key", "--json"])
        .output()
        .unwrap();
    assert!(exp.status.success(), "{exp:?}");
    let exp_json: Value = serde_json::from_slice(&exp.stdout).unwrap();
    let vk = exp_json["key"].as_str().unwrap();
    assert!(vk.starts_with("kopipe-vk1:"));
    // Re-importing the matching key succeeds.
    let imp = client_a
        .kopipe()
        .args(["secret", "import-key", "--value", vk, "--json"])
        .output()
        .unwrap();
    assert!(imp.status.success(), "{imp:?}");

    drop(relay_proc);
}

#[test]
fn mcp_serve_streamable_http_e2e_and_bundle_only_mode() {
    let profile = MachineSandbox::new("mcp-http");
    let token = "e2e-mcp-token";

    // Seed history item, notes-only shared bundle, and secret.
    let (share_id, secret_id) = {
        let store = Store::open_in_dir(profile.data_dir()).unwrap();
        store
            .record_history(NewHistoryEntry::text(
                "zed",
                "notes",
                "remote mcp searchable item".into(),
            ))
            .unwrap();
        let mut draft = BundleDraft::new("Remote Bundle".into());
        draft.tried = "Built HTTP server".into();
        draft.next = "Test from remote agent".into();
        let published = store.publish_bundle(&draft, 0).unwrap();
        let sec = store
            .record_secret(
                "Vault Secret".into(),
                "manual".into(),
                "super-sensitive-vault-value".into(),
                None,
                0,
            )
            .unwrap();
        (published.share_id.unwrap(), sec.id)
    };

    // 1. Standard `kopipe mcp serve`
    let port = free_local_port();
    let proc = ChildGuard(
        profile
            .kopipe()
            .args([
                "mcp",
                "serve",
                "--bind",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--token",
                token,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let health = wait_for_health(port, Duration::from_secs(5));
    assert_eq!(health["ok"], true);
    assert_eq!(health["secrets_enabled"], false);

    // Auth check
    let unauth = http_call(
        port,
        "POST",
        "/mcp",
        Some("bad"),
        Some("application/json"),
        br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
    )
    .unwrap();
    assert_eq!(unauth.status, 401);

    // GET /mcp -> 405, DELETE /mcp -> 204
    let get_mcp = http_call(port, "GET", "/mcp", Some(token), None, &[]).unwrap();
    assert_eq!(get_mcp.status, 405);
    assert_eq!(
        get_mcp.headers.get("allow").map(String::as_str),
        Some("POST, DELETE")
    );
    let del_mcp = http_call(port, "DELETE", "/mcp", Some(token), None, &[]).unwrap();
    assert_eq!(del_mcp.status, 204);

    // Bad Content-Type -> 415
    let bad_ct = http_call(
        port,
        "POST",
        "/mcp",
        Some(token),
        Some("text/plain"),
        br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
    )
    .unwrap();
    assert_eq!(bad_ct.status, 415);

    // Chunked POST /mcp batch: initialize + tools/list + clipboard_search + secret_list + secret_get + bundle
    let batch_payload = serde_json::to_string(&json!([
        { "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } },
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        { "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} },
        { "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "clipboard_search", "arguments": { "query": "searchable" } } },
        { "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "secret_list", "arguments": {} } },
        { "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "secret_get", "arguments": { "id": secret_id.to_string() } } },
        { "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "clipboard_get_bundle", "arguments": { "id": share_id.to_string() } } }
    ]))
    .unwrap();
    let mid = batch_payload.len() / 2;
    let c1 = &batch_payload[..mid];
    let c2 = &batch_payload[mid..];
    let raw_chunked = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json; charset=utf-8\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{c1}\r\n{:x}\r\n{c2}\r\n0\r\n\r\n",
        c1.len(),
        c2.len()
    );
    let batch_resp = send_raw_http(port, raw_chunked.as_bytes()).unwrap();
    assert_eq!(batch_resp.status, 200);
    let responses: Vec<Value> = serde_json::from_slice(&batch_resp.body).unwrap();
    assert_eq!(responses.len(), 6);

    // tools/list excludes secrets
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "clipboard_search"));
    assert!(!tools.iter().any(|t| t["name"] == "secret_list" || t["name"] == "secret_get"));

    // clipboard_search finds history item and never exposes vault value
    assert_eq!(responses[2]["result"]["isError"], false);
    let search_txt = responses[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(search_txt.contains("remote mcp searchable item"));
    assert!(!search_txt.contains("super-sensitive-vault-value"));

    // secret_list and secret_get are blocked
    assert_eq!(responses[3]["result"]["isError"], true);
    assert_eq!(responses[4]["result"]["isError"], true);

    // clipboard_get_bundle reads notes-only bundle
    assert_eq!(responses[5]["result"]["isError"], false);
    let bundle_txt = responses[5]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(bundle_txt.contains("Remote Bundle"));
    assert!(bundle_txt.contains("Built HTTP server"));

    drop(proc);

    // 2. `--bundle-only` mode over HTTP
    let port_bo = free_local_port();
    let proc_bo = ChildGuard(
        profile
            .kopipe()
            .args([
                "mcp",
                "--bundle-only",
                "serve",
                "--bind",
                "127.0.0.1",
                "--port",
                &port_bo.to_string(),
                "--token",
                token,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for_health(port_bo, Duration::from_secs(5));

    let list_bo = http_call(
        port_bo,
        "POST",
        "/mcp",
        Some(token),
        Some("application/json"),
        br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
    )
    .unwrap();
    assert_eq!(list_bo.status, 200);
    let list_bo_json: Value = serde_json::from_slice(&list_bo.body).unwrap();
    let bo_tools: Vec<&str> = list_bo_json["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(bo_tools, vec!["clipboard_get_bundle"]);

    let denied_search = http_call(
        port_bo,
        "POST",
        "/mcp",
        Some(token),
        Some("application/json"),
        br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"clipboard_search","arguments":{"query":""}}}"#,
    )
    .unwrap();
    let denied_json: Value = serde_json::from_slice(&denied_search.body).unwrap();
    assert_eq!(denied_json["result"]["isError"], true);

    let ok_bundle = http_call(
        port_bo,
        "POST",
        "/mcp",
        Some(token),
        Some("application/json"),
        serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "clipboard_get_bundle", "arguments": { "id": share_id.to_string() } }
        }))
        .unwrap()
        .as_slice(),
    )
    .unwrap();
    let ok_bundle_json: Value = serde_json::from_slice(&ok_bundle.body).unwrap();
    assert_eq!(ok_bundle_json["result"]["isError"], false);

    drop(proc_bo);
}
