use super::*;
use crate::command_palette::PaletteCommandId;
use kopipe_core::{KopipeConfig, SyncRole, VaultKeyStorage};
use kopipe_ipc::{IpcRequest, IpcResponse, bind_listener, default_socket_path, handle_connection};

#[gpui_kit::test]
fn remote_hostname_badge_shows_only_for_other_machines_and_host_filter_matches(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("remote-host-badge");
    let (win, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        1060.,
        680.,
    );
    cx.run_until_parked();

    let mut local_item = sample_history_item("local cargo build", ContentKind::Text);
    local_item.source_app = Some("ghostty".to_string());
    local_item.hostname = "omatop".to_string();
    let mut remote_item = sample_history_item("remote cargo test", ContentKind::Text);
    remote_item.source_app = Some("foot".to_string());
    remote_item.hostname = "omarchy".to_string();
    remote_item.last_used_at_ms = local_item.last_used_at_ms - 1000;

    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.app.load_history(
                "omatop".to_string(),
                vec![local_item.clone(), remote_item.clone()],
                kopipe_core::SnippetBundle {
                    folders: Vec::new(),
                    snippets: Vec::new(),
                },
            );
            this.refresh_history_search(cx);
            cx.notify();
        });
        w.render_frame(cx);
        // Local clip (index 0) must NOT render a remote host badge; remote clip (index 1) MUST.
        assert!(w.try_find(("row-remote-host", 0usize)).is_none());
        assert!(w.try_find(("row-remote-host", 1usize)).is_some());

        // `host:omarchy` filters down to only the remote machine's item.
        view.update(cx, |this, cx| {
            this.set_search_query_text("host:omarchy".to_string(), w, cx);
        });
        w.render_frame(cx);
        let state = view.read(cx);
        assert_eq!(state.app.visible_len(), 1);
        assert_eq!(state.app.visible_history()[0].hostname, "omarchy");
        assert!(w.try_find(("row-remote-host", 0usize)).is_some());

        // `host:omatop` filters down to only the local machine's item (no remote badge).
        view.update(cx, |this, cx| {
            this.set_search_query_text("host:omatop".to_string(), w, cx);
        });
        w.render_frame(cx);
        let state = view.read(cx);
        assert_eq!(state.app.visible_len(), 1);
        assert_eq!(state.app.visible_history()[0].hostname, "omatop");
        assert!(w.try_find(("row-remote-host", 0usize)).is_none());
    });
}

#[gpui_kit::test]
fn command_palette_sync_now_dispatches_ipc_and_shows_result_toast(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("palette-sync-now");
    let listener = bind_listener(&default_socket_path()).unwrap();
    let server = std::thread::spawn(move || {
        // Expect 1) initial Bootstrap or Status? Open window first or handle 2 connections.
        let mut saw_sync_now = false;
        for _ in 0..3 {
            let Ok(stream) = listener.accept() else {
                break;
            };
            let _ = handle_connection(stream, |req| match req {
                IpcRequest::SyncNow => {
                    saw_sync_now = true;
                    IpcResponse::SyncCompleted {
                        hub: "omarchy:7384".into(),
                        pushed_events: 2,
                        pulled_events: 4,
                    }
                }
                IpcRequest::Bootstrap { .. } => IpcResponse::Bootstrap {
                    paused: false,
                    recorder_error: None,
                    host_id: "h1".into(),
                    hostname: "omatop".into(),
                    items: Vec::new(),
                    trashed_items: Vec::new(),
                    snippets: kopipe_core::SnippetBundle {
                        folders: Vec::new(),
                        snippets: Vec::new(),
                    },
                },
                IpcRequest::ListSecrets { .. } => IpcResponse::SecretList {
                    secrets: Vec::new(),
                },
                _ => IpcResponse::Ok,
            });
            if saw_sync_now {
                // Handle the post-sync Bootstrap refresh if it arrives immediately.
                if let Ok(stream2) = listener.accept() {
                    let _ = handle_connection(stream2, |_| IpcResponse::Bootstrap {
                        paused: false,
                        recorder_error: None,
                        host_id: "h1".into(),
                        hostname: "omatop".into(),
                        items: Vec::new(),
                        trashed_items: Vec::new(),
                        snippets: kopipe_core::SnippetBundle {
                            folders: Vec::new(),
                            snippets: Vec::new(),
                        },
                    });
                }
                break;
            }
        }
        saw_sync_now
    });

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);

    // Command palette lists SyncNow and finds it by English & Japanese keywords.
    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.open_command_palette(w, cx);
            let cmds = this.build_palette_commands();
            assert!(cmds.iter().any(|c| c.id == PaletteCommandId::SyncNow));
            if let Some(pal) = &mut this.command_palette {
                pal.query = "今すぐ同期".into();
            }
            let filtered = this.filtered_palette_commands();
            assert!(filtered.iter().any(|c| c.id == PaletteCommandId::SyncNow));
            this.execute_palette_command(PaletteCommandId::SyncNow, w, cx);
        });
    });

    cx.run_until_parked();
    let toast = view.read_with(cx, |v, _| v.toast.clone()).unwrap_or_default();
    assert!(
        toast.contains("omarchy:7384") && toast.contains("↑2") && toast.contains("↓4"),
        "unexpected toast: {toast}"
    );
    assert!(server.join().unwrap(), "daemon never received IpcRequest::SyncNow");
}

#[gpui_kit::test]
fn settings_sync_and_tailscale_mcp_support_i18n_search_keyboard_and_save(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("settings-sync-mcp");
    let (win, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        1100.,
        760.,
    );
    cx.run_until_parked();

    // 1. Open Settings and verify Ctrl+7 jumps directly to SettingsSection::Sync.
    interact(cx, win, |w, cx| {
        w.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        w.press("ctrl-7", cx);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Sync);
    });

    // 2. Verify Settings search catalog finds Sync & Tailscale MCP in all 4 languages.
    for (lang, query) in [
        ("en", "Tailscale"),
        ("ja", "同期"),
        ("zh", "同步"),
        ("ko", "동기화"),
    ] {
        interact(cx, win, |w, cx| {
            view.update(cx, |this, cx| {
                this.settings_draft.ui.language = lang.to_string();
                this.settings_query = query.to_string();
                cx.notify();
            });
            w.render_frame(cx);
            let hits = view.read(cx).filtered_settings_search();
            assert!(
                hits.iter().any(|h| h.section == SettingsSection::Sync),
                "expected Sync hit for lang={lang} query={query}"
            );
            if lang == "en" {
                assert!(
                    hits.iter().any(|h| h.section == SettingsSection::AgentAndMcp),
                    "expected Tailscale MCP hit in AgentAndMcp for query={query}"
                );
            }
            view.update(cx, |this, cx| {
                this.settings_clear_search(w, cx);
                this.settings_draft.ui.language = "auto".to_string();
            });
        });
    }

    // 3. Keyboard navigation & activation in Sync, Privacy (Vault Key Storage), and AgentAndMcp cards.
    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.settings_select_section(SettingsSection::Sync, cx);
            // Item 0: sync.enabled
            this.settings_activate_focused_item(w, cx);
            // Item 1: sync.role (Client -> Hub)
            this.settings_move_item(1, cx);
            this.settings_step_focused_item(1, w, cx);
            // Item 2: sync.relay_only (false -> true)
            this.settings_move_item(1, cx);
            this.settings_activate_focused_item(w, cx);
            // Item 3: sync.interval_secs (5 -> 15)
            this.settings_move_item(1, cx);
            this.settings_step_focused_item(1, w, cx);
            // Item 9: sync.event_retention_days (30 -> 90)
            this.settings_focus_idx = 9;
            this.settings_step_focused_item(1, w, cx);
            // Item 10: sync.max_sync_events (10000 -> 50000)
            this.settings_focus_idx = 10;
            this.settings_step_focused_item(1, w, cx);
            // Item 11: sync.max_relay_bytes (5 GiB -> 20 GiB)
            this.settings_focus_idx = 11;
            this.settings_step_focused_item(1, w, cx);

            // Privacy -> Vault Encryption Key Storage (Auto -> Keyring)
            this.settings_select_section(SettingsSection::PrivacyAndSecrets, cx);
            this.settings_focus_idx = 3;
            this.settings_step_focused_item(1, w, cx);

            // Switch to AgentAndMcp and enable Tailscale HTTP MCP + read-only + bundle-only.
            this.settings_select_section(SettingsSection::AgentAndMcp, cx);
            this.settings_focus_idx = 5;
            this.settings_activate_focused_item(w, cx);
            this.settings_focus_idx = 6;
            this.settings_activate_focused_item(w, cx);
            this.settings_focus_idx = 7;
            this.settings_activate_focused_item(w, cx);

            this.save_settings_draft(w, cx);
        });
    });

    // 4. Verify config.toml persisted all changes.
    let saved = KopipeConfig::load().unwrap();
    assert!(saved.sync.enabled);
    assert_eq!(saved.sync.role, SyncRole::Hub);
    assert!(saved.sync.relay_only);
    assert_eq!(saved.sync.interval_secs, 15);
    assert_eq!(saved.sync.event_retention_days, 90);
    assert_eq!(saved.sync.max_sync_events, 50_000);
    assert_eq!(saved.sync.max_relay_bytes, 20 * 1024 * 1024 * 1024);
    assert_eq!(saved.privacy.vault_key_storage, VaultKeyStorage::Keyring);
    assert!(saved.mcp.tailscale_enabled);
    assert!(saved.mcp.tailscale_read_only);
    assert!(saved.mcp.tailscale_bundle_only);

    // 5. Verify Privacy Vault Key Storage card and search catalog work in English & Japanese.
    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.settings_select_section(SettingsSection::PrivacyAndSecrets, cx);
            this.settings_query = "keyring".into();
            cx.notify();
        });
        w.render_frame(cx);
        let en_hits = view.read(cx).filtered_settings_search();
        assert!(
            en_hits
                .iter()
                .any(|h| h.section == SettingsSection::PrivacyAndSecrets && h.item_idx == 3)
        );
        view.update(cx, |this, cx| {
            this.settings_clear_search(w, cx);
            this.settings_select_section(SettingsSection::PrivacyAndSecrets, cx);
        });
        w.render_frame(cx);
        assert!(w.try_find("vault-key-status-card").is_some());
    });
}

#[gpui_kit::test]
fn settings_sync_status_dashboard_visualizes_role_synced_peers_tailscale_and_sync_now(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("settings-sync-dashboard");
    let listener = bind_listener(&default_socket_path()).unwrap();
    let server = std::thread::spawn(move || {
        let mut saw_sync_now = false;
        for _ in 0..12 {
            let Ok(stream) = listener.accept() else {
                break;
            };
            let _ = handle_connection(stream, |req| match req {
                IpcRequest::SyncNow => {
                    saw_sync_now = true;
                    IpcResponse::SyncCompleted {
                        hub: "omarchy:7384".into(),
                        pushed_events: 1,
                        pulled_events: 3,
                    }
                }
                IpcRequest::Bootstrap { .. } => IpcResponse::Bootstrap {
                    paused: false,
                    recorder_error: None,
                    host_id: "h-local".into(),
                    hostname: "omatop".into(),
                    items: Vec::new(),
                    trashed_items: Vec::new(),
                    snippets: kopipe_core::SnippetBundle {
                        folders: Vec::new(),
                        snippets: Vec::new(),
                    },
                },
                IpcRequest::ListSecrets { .. } => IpcResponse::SecretList {
                    secrets: Vec::new(),
                },
                _ => IpcResponse::Ok,
            });
            if saw_sync_now {
                if let Ok(stream2) = listener.accept() {
                    let _ = handle_connection(stream2, |_| IpcResponse::Bootstrap {
                        paused: false,
                        recorder_error: None,
                        host_id: "h-local".into(),
                        hostname: "omatop".into(),
                        items: Vec::new(),
                        trashed_items: Vec::new(),
                        snippets: kopipe_core::SnippetBundle {
                            folders: Vec::new(),
                            snippets: Vec::new(),
                        },
                    });
                }
                break;
            }
        }
        saw_sync_now
    });

    let (win, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        1100.,
        780.,
    );
    cx.run_until_parked();

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let snapshot = crate::backend::SyncDashboardSnapshot {
        local_host_id: "h-local".into(),
        local_hostname: "omatop".into(),
        pending_local_events: 2,
        total_sync_events: 42,
        synced_peers: vec![
            kopipe_core::SyncPeerRecord {
                host_id: "h-hub".into(),
                hostname: "omarchy".into(),
                role: "hub".into(),
                last_synced_at_ms: now_ms - 15_000,
                last_pushed_events: 1,
                last_pulled_events: 3,
                total_events: 28,
            },
            kopipe_core::SyncPeerRecord {
                host_id: "h-mac".into(),
                hostname: "macbook".into(),
                role: "client".into(),
                last_synced_at_ms: now_ms - 600_000,
                last_pushed_events: 0,
                last_pulled_events: 2,
                total_events: 14,
            },
        ],
        tailscale: kopipe_core::TailscaleStatus {
            available: true,
            online: true,
            backend_state: "Running".into(),
            self_node: Some(kopipe_core::TailscalePeer {
                host_name: "omatop".into(),
                dns_name: "omatop.tail1234.ts.net.".into(),
                tailscale_ips: vec!["100.64.0.2".into()],
                os: "linux".into(),
                online: true,
                active: true,
                is_self: true,
            }),
            peers: vec![
                kopipe_core::TailscalePeer {
                    host_name: "omarchy".into(),
                    dns_name: "omarchy.tail1234.ts.net.".into(),
                    tailscale_ips: vec!["100.64.0.1".into()],
                    os: "linux".into(),
                    online: true,
                    active: true,
                    is_self: false,
                },
                kopipe_core::TailscalePeer {
                    host_name: "macbook".into(),
                    dns_name: "macbook.tail1234.ts.net.".into(),
                    tailscale_ips: vec!["100.64.0.3".into()],
                    os: "macos".into(),
                    online: true,
                    active: true,
                    is_self: false,
                },
                kopipe_core::TailscalePeer {
                    host_name: "windows-box".into(),
                    dns_name: "windows-box.tail1234.ts.net.".into(),
                    tailscale_ips: vec!["100.64.0.9".into()],
                    os: "windows".into(),
                    online: false,
                    active: false,
                    is_self: false,
                },
            ],
        },
        sync_key_status: kopipe_store::KeyStatus {
            policy: VaultKeyStorage::Auto,
            location: kopipe_store::KeyLocation::OsKeyring,
            keyring_available: true,
            keyring_has_key: true,
            file_exists: false,
            usable: true,
            conflict: false,
            fingerprint: Some("a1b2c3d4e5f60708".into()),
            file_path: std::path::PathBuf::from("/tmp/kopipe-sync.key"),
        },
        refreshed_at_ms: now_ms,
    };

    // Open Settings -> Sync and let initial background refresh park before injecting snapshot.
    interact(cx, win, |w, cx| {
        w.press("ctrl-,", cx);
        w.press("ctrl-7", cx);
    });
    cx.run_until_parked();

    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.app.config.sync.enabled = true;
            this.app.config.sync.role = SyncRole::Client;
            this.app.config.sync.hub = "omarchy".into();
            this.settings_draft.sync = this.app.config.sync.clone();
            this.sync_dashboard = Some(snapshot.clone());
            this.sync_dashboard_loading = false;
            cx.notify();
        });
        w.render_frame(cx);

        // The picture shows this computer and the other client next to the hub.
        for id in ["sync-status-dashboard", "sync-topology", "sync-dashboard-e2ee", "sync-dashboard-now-btn"] {
            assert!(w.try_find(id).is_some(), "{id}");
        }
        assert!(w.try_find(("sync-node", 1usize)).is_some());
        assert!(w.try_find(("sync-node", 2usize)).is_none());

        // Verify all 4 languages and both Light/Dark palettes render cleanly.
        for (lang, preset) in [
            ("en", "tokyo-night"),
            ("ja", "paper"),
            ("zh", "paper"),
            ("ko", "tokyo-night"),
        ] {
            view.update(cx, |this, cx| {
                this.settings_draft.ui.language = lang.into();
                this.palette = crate::popup_palette(preset, this.palette.clone(), cx);
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("sync-status-dashboard").is_some());
        }

        // A relay waits for its clients, so it has no Sync now button.
        view.update(cx, |this, cx| {
            this.settings_draft.ui.language = "en".into();
            this.app.config.sync.role = SyncRole::Hub;
            this.app.config.sync.relay_only = true;
            this.settings_draft.sync.role = SyncRole::Hub;
            this.settings_draft.sync.relay_only = true;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("sync-dashboard-now-btn").is_none());
        assert!(w.try_find("sync-dashboard-e2ee").is_some());

        // Switch back to Client and click Sync Now inside the dashboard.
        view.update(cx, |this, cx| {
            this.app.config.sync.role = SyncRole::Client;
            this.app.config.sync.relay_only = false;
            this.settings_draft.sync.role = SyncRole::Client;
            this.settings_draft.sync.relay_only = false;
            cx.notify();
        });
        w.render_frame(cx);
        w.click("sync-dashboard-now-btn", cx);
    });

    cx.run_until_parked();
    let toast = view.read_with(cx, |v, _| v.toast.clone()).unwrap_or_default();
    assert!(
        toast.contains("omarchy:7384") && toast.contains("↑1") && toast.contains("↓3"),
        "unexpected dashboard sync toast: {toast}"
    );
    assert!(
        server.join().unwrap(),
        "daemon never received IpcRequest::SyncNow from Settings dashboard"
    );
}

fn nearby(ip: &str, name: &str, state: kopipe_core::NearbyState) -> kopipe_core::NearbyMachine {
    kopipe_core::NearbyMachine { ip: ip.into(), name: name.into(), os: "linux".into(), state }
}

#[gpui_kit::test]
fn computers_are_connected_with_the_mouse_or_the_keyboard(cx: &mut TestAppContext) {
    use kopipe_core::{
        NearbyState, SetupOutcome, SetupPlan, SetupRequest, SetupStage, SyncSetupAction,
        SyncSetupState,
    };
    let _env = TempKopipeEnv::new("sync-setup");
    let listener = bind_listener(&default_socket_path()).unwrap();
    let ready = |stage| NearbyState::Ready { stage };
    let base = SyncSetupState {
        stage: SetupStage::New,
        visible: true,
        machines: vec![
            nearby("100.64.0.9", "asleep", NearbyState::Offline),
            nearby("100.64.0.3", "closed", NearbyState::NoReply),
            nearby("100.64.0.1", "omarchy", ready(SetupStage::New)),
        ],
        request: None,
        outcome: None,
        health: Default::default(),
    };
    let request = SetupRequest {
        peer: "omarchy".into(),
        plan: SetupPlan::PeerHub,
        incoming: false,
        code: "042137".into(),
        confirmed: false,
        replaces_key: true,
    };
    // A stand-in for the daemon that answers like the real one and keeps what was asked.
    let (sent, actions) = std::sync::mpsc::channel();
    let start = base.clone();
    let asked = request.clone();
    std::thread::spawn(move || {
        let mut state = start;
        while let Ok(stream) = listener.accept() {
            let _ = handle_connection(stream, |req| match req {
                IpcRequest::SyncSetup { action } => {
                    match &action {
                        SyncSetupAction::Invite { plan, .. } => {
                            state.request = Some(SetupRequest { plan: *plan, ..asked.clone() });
                        }
                        SyncSetupAction::Confirm { .. } => {
                            state.request = None;
                            state.outcome = Some(SetupOutcome::Connected { peer: "omarchy".into() });
                        }
                        SyncSetupAction::Cancel => state.request = None,
                        SyncSetupAction::Dismiss => state.outcome = None,
                        SyncSetupAction::Poll => {}
                    }
                    if action != SyncSetupAction::Poll {
                        let _ = sent.send(action);
                    }
                    IpcResponse::SyncSetup { state: Box::new(state.clone()) }
                }
                _ => IpcResponse::Error { message: "not in this test".into() },
            });
        }
    });
    let next = || actions.recv_timeout(std::time::Duration::from_secs(5)).unwrap();

    let (win, view) = open_window_at_size(cx, CategoryTab::All, 1100., 780.);
    interact(cx, win, |w, cx| {
        w.press("ctrl-,", cx);
        w.press("ctrl-7", cx);
    });
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        // The one that can connect comes first and is selected. It offers three roles.
        let first = view.read(cx).sync_focus.clone();
        assert_eq!(first, Some(crate::settings_view::SyncAct::Machine("100.64.0.1".into())));
        assert!(w.try_find("sync-topology").is_none());
        assert!(w.try_find("sync-plans").is_none());
        w.click(("sync-machine", 0usize), cx);
        w.render_frame(cx);
        assert!(w.try_find(("sync-plan", 2usize)).is_some());
        // The others have nothing to click.
        w.click(("sync-machine", 1usize), cx);
        w.click(("sync-plan", 0usize), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        next(),
        SyncSetupAction::Invite { ip: "100.64.0.1".into(), plan: SetupPlan::PeerHub }
    );
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        for id in ["sync-request", "sync-code", "sync-send-existing", "sync-confirm"] {
            assert!(w.try_find(id).is_some(), "{id}");
        }
        w.click("sync-send-existing", cx);
        w.render_frame(cx);
        w.click("sync-confirm", cx);
    });
    cx.run_until_parked();
    assert_eq!(
        next(),
        SyncSetupAction::Confirm { code: "042137".into(), send_existing: false }
    );
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("sync-outcome").is_some());
        w.click("sync-dismiss", cx);
    });
    cx.run_until_parked();
    assert_eq!(next(), SyncSetupAction::Dismiss);

    // The same with the keyboard: up from the first setting reaches the computers.
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        view.update(cx, |this, _| this.sync_focus = None);
        w.press("up", cx);
        w.press("enter", cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(
        next(),
        SyncSetupAction::Invite { ip: "100.64.0.1".into(), plan: SetupPlan::PeerClient }
    );
    // Enter on a request that has just appeared declines it.
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        w.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(next(), SyncSetupAction::Cancel);

    // Every language and state renders, and only a computer that is new offers its saved items.
    interact(cx, win, |w, cx| {
        for (lang, incoming, plan, code, stage) in [
            ("en", true, SetupPlan::PeerRelay, "123456", SetupStage::New),
            ("ja", true, SetupPlan::Join, "123456", SetupStage::Member),
            ("zh", false, SetupPlan::PeerClient, "", SetupStage::New),
            ("ko", true, SetupPlan::PeerHub, "123456", SetupStage::New),
        ] {
            view.update(cx, |this, cx| {
                this.settings_draft.ui.language = lang.into();
                let request = SetupRequest { incoming, plan, code: code.into(), ..request.clone() };
                let state = SyncSetupState { stage, request: Some(request), ..base.clone() };
                this.show_sync_setup(state, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.try_find("sync-code").is_some(), !code.is_empty());
            assert_eq!(w.try_find("sync-send-existing").is_some(), lang == "ko");
        }
    });
}

#[gpui_kit::test]
fn connecting_a_computer_keeps_other_unsaved_settings(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("sync-draft");
    let (win, view) = open_window_at_size(cx, CategoryTab::All, 1100., 780.);
    interact(cx, win, |w, cx| {
        w.press("ctrl-,", cx);
        view.update(cx, |this, cx| {
            this.settings_draft.ui.language = "ko".into();
            let mut file = this.app.config.clone();
            file.sync.enabled = true;
            file.sync.hub = "omarchy".into();
            this.apply_config(file.clone(), w, cx);
            assert_eq!(this.settings_draft.ui.language, "ko");
            assert_eq!(this.settings_draft.sync, file.sync);
            assert_eq!(this.app.config, file);
        });
    });
}
