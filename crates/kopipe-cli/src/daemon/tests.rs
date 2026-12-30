use super::ipc::{handle_paste, handle_write_clipboard, should_quarantine_entry};
use super::*;
use kopipe_core::{
    NewHistoryEntry, PasswordManagerPolicy, PasteStrategy, WindowContext,
};
use kopipe_ipc::{IpcRequest, IpcResponse};
use std::sync::atomic::Ordering;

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
    let sync_key_path =
        std::env::temp_dir().join(format!("kopipe-daemon-test-sync-{}.key", ulid::Ulid::new()));
    test_state_with_sync_key(store, sync_key_path)
}

fn test_state_with_sync_key(store: Store, sync_key_path: std::path::PathBuf) -> Arc<DaemonState> {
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
        sync_health: Default::default(),
        pairing: Default::default(),
        sync_worker: WorkerGate::new(SyncWorkerSpec::from_config(&initial, &sync_key_path)),
        sync_key_path,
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
            html_content: None,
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
fn rich_paste_is_explicit_and_the_watcher_consumes_its_echo_once() -> Result<()> {
    let store = Store::open_in_memory()?;
    let (plain, html) = ("本文", "<b>本文</b>");
    let mut entry = observed_text(plain);
    entry.html_content = Some(html.into());
    let item = store.record_history(entry)?;
    let state = test_state(store);
    let normal = state.prepare(PasteStep::Item { id: item.id, from_trash: false })?;
    assert_eq!(normal.payload, ClipboardPayload::text(plain));
    let rich = || PasteStep::RichText { plain: plain.into(), html: html.into() };
    let paste = state.prepare(rich())?;
    assert_eq!(paste.payload.entries["text/html"], html.as_bytes());
    assert_eq!(paste.payload.entries["text/plain;charset=utf-8"], plain.as_bytes());
    assert_eq!(paste.echo, kopipe_core::history_text_hash(plain));
    state.copy(paste)?;
    assert!(echo(&state, plain));
    assert!(!echo(&state, plain));
    #[cfg(target_os = "linux")]
    {
        assert_eq!(copy_only(&state, rich()), IpcResponse::Ok);
        assert!(echo(&state, html));
        assert!(!echo(&state, plain));
    }
    Ok(())
}

#[test]
fn markup_follows_the_capture_setting_and_custom_secret_policy() -> Result<()> {
    let mut cfg = KopipeConfig::default();
    let store = Store::open_in_memory()?;
    let mut entry = observed_text("public");
    entry.html_content = Some("<a href='https://example.org/custom-secret'>public</a>".into());
    assert!(record_entry(&store, &cfg, entry.clone())?.unwrap().html_content.is_none());
    cfg.features.rich_text = true;
    cfg.privacy.secret_patterns.push("custom-secret".into());
    assert!(record_entry(&store, &cfg, entry.clone())?.unwrap().html_content.is_none());
    assert!(store.list_secrets("")?.is_empty());
    cfg.privacy.secret_patterns.clear();
    assert_eq!(record_entry(&store, &cfg, entry.clone())?.unwrap().html_content, entry.html_content);
    Ok(())
}

#[test]
fn failed_clipboard_write_does_not_count_as_a_use() {
    let store = Store::open_in_memory().unwrap();
    let item = store.record_history(NewHistoryEntry {
        source: None,
        kind: ContentKind::Image,
        mime_types: vec!["image/png".into()],
        text_content: None,
        html_content: None,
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
        html_content: None,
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
        html_content: None,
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
        html_content: None,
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
    let key_dir = std::env::temp_dir().join(format!("kopipe-daemon-sync-test-{}", ulid::Ulid::new()));
    std::fs::create_dir_all(&key_dir)?;
    let sync_key_path = key_dir.join("sync.key");
    let (_, shared_cipher, _) = kopipe_store::sync_crypto::ensure_sync_key(
        kopipe_core::VaultKeyStorage::File,
        &sync_key_path,
        false,
    )?;
    let shared_cipher = Arc::new(shared_cipher);
    let state = test_state_with_sync_key(Store::open_in_memory()?, sync_key_path);
    let worker = spawn_sync_worker(state.clone());

    let port_a = reserve_free_port();
    let port_b = reserve_free_port();

    // Starts disabled: port_a is not listening.
    assert!(crate::sync::probe_hub_health("127.0.0.1", port_a).is_none());

    // Enable Hub on port_a with token "tok1".
    let mut cfg = KopipeConfig::default();
    cfg.privacy.vault_key_storage = kopipe_core::VaultKeyStorage::File;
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
        &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v2/sync/status")
            .auth_token("wrong")
            .max_response_bytes(8192),
    )?;
    assert_eq!(unauth.status, 401);
    let ok = crate::http_util::http_request(
        &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v2/sync/status")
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
            &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v2/sync/status")
                .auth_token("tok2")
                .max_response_bytes(8192),
        )
        .is_ok_and(|r| r.status == 200)
    }));
    let old_tok = crate::http_util::http_request(
        &crate::http_util::HttpClientRequest::new("127.0.0.1", port_a, "GET", "/api/v2/sync/status")
            .auth_token("tok1")
            .max_response_bytes(8192),
    )?;
    assert_eq!(old_tok.status, 401);

    // Moving to port_b and switching to relay_only stops port_a and serves the relay on port_b.
    cfg.sync.port = port_b;
    cfg.sync.relay_only = true;
    state.apply_config(cfg.clone())?;
    assert!(wait_until(Duration::from_secs(3), || {
        crate::sync::probe_hub_health("127.0.0.1", port_b)
            .is_some_and(|h| h["relay_only"] == true)
            && crate::sync::probe_hub_health("127.0.0.1", port_a).is_none()
    }));

    // Switching role to Client stops the Hub listener and syncs E2EE events from a remote Hub.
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
        Some(shared_cipher),
    )?;

    cfg.sync.role = kopipe_core::SyncRole::Client;
    cfg.sync.relay_only = false;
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
    let _ = std::fs::remove_dir_all(&key_dir);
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

#[test]
fn unlocking_the_vault_leaves_the_store_available() -> Result<()> {
    struct Probe<'a>(&'a DaemonState, kopipe_store::MemoryKeyring);
    type Answer<T> = std::result::Result<T, kopipe_store::key_store::KeyringError>;
    impl kopipe_store::KeyringBackend for Probe<'_> {
        fn get(&self, service: &str, account: &str) -> Answer<Option<String>> {
            assert!(self.0.store.try_lock().is_ok(), "the store is locked during a keyring prompt");
            self.1.get(service, account)
        }
        fn set(&self, service: &str, account: &str, value: &str) -> Answer<()> {
            assert!(self.0.store.try_lock().is_ok(), "the store is locked during a keyring prompt");
            self.1.set(service, account, value)
        }
        fn delete(&self, service: &str, account: &str) -> Answer<()> {
            self.1.delete(service, account)
        }
    }
    let dir = std::env::temp_dir().join(format!("kopipe-unlock-{}", ulid::Ulid::new()));
    let state = test_state(Store::open_in_dir_with_policy(&dir, kopipe_core::VaultKeyStorage::Auto)?);
    let probe = Probe(&state, kopipe_store::MemoryKeyring::available());
    state.ensure_vault_key_unlocked_with(&probe)?;
    assert!(state.store()?.vault_unlock_plan()?.is_none());
    drop(state);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn a_lasting_secret_approval_stays_with_the_connection_that_got_it() {
    use super::ipc::handle_request_secret_access;
    let store = Store::open_in_memory().unwrap();
    let id = store
        .record_secret("token".into(), "manual".into(), "a-secret-value".into(), None, 1)
        .unwrap()
        .id;
    let state = test_state(store);
    state.session_secret_grants.lock().unwrap().insert("claude:first".into());
    let granted = handle_request_secret_access(&state, id, "Claude".into(), None, "first");
    assert!(matches!(granted, IpcResponse::SecretAccessGranted { .. }));
    // Another agent that gives the same name has to ask again.
    let key = |session: &str| format!("claude:{session}");
    let remembered = |session| super::ipc::remembered_approval(&state, &key(session), "", None);
    assert_eq!(remembered("first"), Some("approved_session"));
    assert_eq!(remembered("second"), None);
}

#[test]
fn an_allow_rule_matches_the_secret_and_not_the_name_an_agent_gives() {
    use super::ipc::handle_request_secret_access;
    let ask = |rule: &str| {
        let store = Store::open_in_memory().unwrap();
        let id = store
            .record_secret("Staging token".into(), "manual".into(), "a-secret-value".into(), None, 1)
            .unwrap()
            .id;
        let state = test_state(store);
        state.config.write().unwrap().mcp.secret_allow_rules = vec![rule.into()];
        handle_request_secret_access(&state, id, "claude-code".into(), None, "first")
    };
    // Nobody can answer here, so a request that needs approval is refused.
    assert!(matches!(ask("claude-code"), IpcResponse::SecretAccessDenied { .. }));
    for rule in ["staging", "MANUAL", "*"] {
        assert!(matches!(ask(rule), IpcResponse::SecretAccessGranted { .. }), "{rule}");
    }
}
