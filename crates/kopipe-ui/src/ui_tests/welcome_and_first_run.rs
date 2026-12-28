use super::*;

#[gpui_kit::test]
fn first_paste_guide_follows_recording_state_and_manual_entry(cx: &mut TestAppContext) {
    use crate::DaemonStatus;
    let _env = TempKopipeEnv::new("welcome");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_some());
        assert!(w.try_find("recording-offline").is_some());
        assert!(w.try_find("resume-recording").is_none());
        w.click("first-add", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
        w.press("escape", cx);
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Paused;
            v.compact_mode = true;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("recording-offline").is_none());
        assert!(w.try_find("resume-recording").is_some());
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Live;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("first-paste-guide").is_some());
        assert!(w.try_find("resume-recording").is_none());
        w.click("kopipe-search-input", cx);
        w.press("ctrl-shift-a", cx);
        w.input("My first note", cx);
        w.press("ctrl-s", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_none());
        assert_eq!(view.read(cx).app.items.len(), 1);
        assert_eq!(view.read(cx).app.items[0].text_content.as_deref(), Some("My first note"));
    });
}

#[gpui_kit::test]
fn first_paste_failed_recorder_offers_refresh_and_manual_entry(cx: &mut TestAppContext) {
    use crate::DaemonStatus;
    use kopipe_ipc::RecorderError;

    let _env = TempKopipeEnv::new("failed-recorder");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        for (paused, error) in [
            (false, RecorderError::MissingDataControl),
            (true, RecorderError::Stopped),
        ] {
            view.update(cx, |v, cx| {
                v.daemon_status = DaemonStatus::from_daemon(paused, Some(error));
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("recording-failed").is_some());
            assert!(w.try_find("recording-offline").is_none());
            assert!(w.try_find("resume-recording").is_none());
            assert!(w.try_find("refresh-recording").is_some());
            let v = view.read(cx);
            assert!(v.build_palette_commands().iter().any(|command| {
                command.title == v.l10n().refresh_recording()
            }));
        }
        w.click("first-add", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
        w.press("escape", cx);
        w.click("daemon-status-pill", cx);
        assert!(!view.read(cx).changing_recording);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("recording-failed").is_none());
        assert!(w.try_find("recording-offline").is_some());
    });
}

#[gpui_kit::test]
fn first_paste_refresh_finds_first_copies_and_daemon_stop(cx: &mut TestAppContext) {
    use crate::DaemonStatus;

    let env = TempKopipeEnv::new("refresh");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert!(w.try_find("refresh-recording").is_some(), "no way to refresh recording");
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Live;
            cx.notify();
        });
    });
    env.seed_sample_store();
    interact(cx, window, |w, cx| w.click("refresh-recording", cx));
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert_eq!(view.read(cx).app.items.len(), 5);
        assert!(w.try_find("first-paste-guide").is_none());
    });
}

#[gpui_kit::test]
fn first_paste_daemon_start_preserves_unsaved_text(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::Instant;

    let env = TempKopipeEnv::new("restart");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    interact(cx, window, |w, cx| {
        w.click("first-add", cx);
        w.input("unsaved", cx);
    });
    env.seed_sample_store();
    cx.update(|cx| {
        assert!(dispatch(&mut active, UiCommand::DaemonStarted, Instant::now(), cx).is_none());
    });
    cx.run_until_parked();
    interact(cx, window, |_, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.items.len(), 5);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &state.right_mode else {
            panic!("refresh closed the draft");
        };
        assert_eq!(body_input.read(cx).value().to_string(), "unsaved");
    });
}

#[gpui_kit::test]
fn first_paste_resume_detects_stopped_daemon(cx: &mut TestAppContext) {
    use crate::DaemonStatus;

    let _env = TempKopipeEnv::new("resume");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Paused;
            cx.notify();
        });
        w.render_frame(cx);
        w.click("resume-recording", cx);
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Paused);
    });
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert!(w.try_find("recording-offline").is_some());
    });
}

#[gpui_kit::test]
fn an_empty_tab_leads_to_history(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("empty-tab");
    record_test_clip(&Store::open_default().unwrap(), "not a favorite");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Pinned);
    interact(cx, window, |w, cx| {
        assert!(w.try_find("empty-message").is_some());
        assert!(w.try_find("clear-empty-search").is_none());
        w.click("broaden-history", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.visible_len(), 1);
    });
}

#[gpui_kit::test]
fn empty_search_can_broaden_or_clear_without_retyping(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("empty-search");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Images);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_none());
        w.click("broaden-history", cx);
        assert_eq!(view.read(cx).app.query, "kensaku");
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-a", cx);
        w.input("no-such-record", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("broaden-history").is_none());
        w.click("clear-empty-search", cx);
        assert!(view.read(cx).app.query.is_empty());
        assert_eq!(view.read(cx).app.visible_len(), 5);
        w.input("github", cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.query, "github");
        assert_eq!(view.app.visible_len(), 1);
    });
}

#[gpui_kit::test]
fn disabled_shell_history_and_unreadable_config_fail_closed(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-config");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        view.update(cx, |this, cx| {
            this.app.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "echo hiddencommand".to_string(),
                cwd: None,
                shell: "bash".to_string(),
                timestamp_ms: Some(now_ms()),
                frequency: 1,
            }];
            let mut config = this.app.config.clone();
            config.features.shell_history = false;
            this.apply_config(config, w, cx);
            assert!(this.app.shell_history.is_empty());
        });
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-i", cx);
        w.input("hiddencommand", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_none());
        w.press("escape", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        let path = kopipe_core::default_config_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "[mcp").unwrap();
        w.press("ctrl-shift-enter", cx);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("bundle-copy").is_none());
        assert!(w.try_find("bundle-confirm").is_some());
    });
    assert!(Store::open_default().unwrap().find_bundles("", true).unwrap().is_empty());
}
