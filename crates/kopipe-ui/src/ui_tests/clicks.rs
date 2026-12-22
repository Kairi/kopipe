use super::*;
use kopipe_ipc::{IpcRequest, IpcResponse, bind_listener, default_socket_path, handle_connection};

/// Answers one request like a running daemon. Join the thread to read the request.
fn serve_once() -> std::thread::JoinHandle<IpcRequest> {
    let listener = bind_listener(&default_socket_path()).unwrap();
    std::thread::spawn(move || {
        let mut seen = None;
        handle_connection(listener.accept().unwrap(), |req| {
            seen = Some(req);
            IpcResponse::Ok
        })
        .unwrap();
        seen.unwrap()
    })
}

#[gpui_kit::test]
fn clicking_a_row_drops_the_old_selection_and_colour_adjustment(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("row-click");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    for title in ["Second", "Third"] {
        store.upsert_snippet(None, Some("Work"), title.into(), title.into(), None).unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
            state.shell_history = ["one", "two", "three"].map(|command| kopipe_platform::ShellHistoryEntry {
                command: command.into(), shell: "bash".into(), cwd: None, timestamp_ms: Some(1), frequency: 1,
            }).to_vec();
            cx.notify();
        });
        for (tab, row) in [
            (CategoryTab::Snippets, "snip-row"),
            (CategoryTab::Shell, "shell-row"),
            (CategoryTab::Timeline, "timeline-row-body"),
            (CategoryTab::All, "history-row-body"),
        ] {
            view.update(cx, |state, cx| state.switch_to_tab(tab, w, cx));
            w.render_frame(cx);
            w.press("shift-down", cx);
            view.update(cx, |state, cx| {
                assert_eq!(state.multi_selected, [0, 1], "{row}");
                state.color_adjust = (15.0, 0.0, 0.0);
                cx.notify();
            });
            w.render_frame(cx);
            w.click((row, 2usize), cx);
            let state = view.read(cx);
            assert_eq!(state.selected_idx, 2, "{row}");
            assert!(state.multi_selected.is_empty(), "{row}");
            assert_eq!(state.color_adjust, (0.0, 0.0, 0.0), "{row}");
        }

        view.update(cx, |state, cx| {
            state.color_adjust = (15.0, 0.0, 0.0);
            state.switch_to_tab(CategoryTab::Colors, w, cx);
            assert_eq!(state.color_adjust, (0.0, 0.0, 0.0));
        });
    });
}

#[gpui_kit::test]
fn clicking_the_selected_row_pastes_it_except_in_the_timeline(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;

    let env = TempKopipeEnv::new("row-activate");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        for (tab, row, writes) in [
            (CategoryTab::All, "history-row-body", 1),
            (CategoryTab::Secrets, "secret-row", 1),
            (CategoryTab::Timeline, "timeline-row-body", 0),
        ] {
            view.update(cx, |state, cx| {
                state.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
                state.switch_to_tab(tab, w, cx);
            });
            w.render_frame(cx);
            CLIPBOARD_WRITES.set(0);
            w.click((row, 0usize), cx);
            assert_eq!(CLIPBOARD_WRITES.get(), writes, "{row}");
        }
        CLIPBOARD_WRITES.set(0);
        w.double_click(("timeline-row-body", 1usize), cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 1);
    });
}

#[gpui_kit::test]
fn timeline_buttons_paste_the_image_itself(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("timeline-buttons");
    for (button, strategy) in [
        ("timeline-copy", kopipe_core::PasteStrategy::CopyOnly),
        ("timeline-paste", kopipe_core::PasteStrategy::Auto),
    ] {
        let (win, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
        let image = sample_history_item("text found by OCR", ContentKind::Image);
        let daemon = serve_once();
        interact(cx, win, |w, cx| {
            view.update(cx, |state, cx| {
                state.items = vec![image.clone()];
                state.shell_history.clear();
                cx.notify();
            });
            w.render_frame(cx);
            w.click(button, cx);
        });
        match daemon.join().unwrap() {
            IpcRequest::PasteItem { id, strategy: sent, .. } => {
                assert_eq!((id, sent), (image.id, strategy), "{button}");
            }
            other => panic!("{button} sent {other:?}"),
        }
    }
}

#[gpui_kit::test]
fn an_undelivered_approval_keeps_the_request_on_screen(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("approval-send");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.pending_approval = Some(SecretApprovalPrompt {
                request_id: "req-1".into(),
                secret_id: Ulid::new(),
                secret_label: "key".into(),
                masked_preview: "sk-****".into(),
                requester: "agent".into(),
                reason: Some("deploy".into()),
                close_after: false,
            });
            cx.notify();
        });
        w.render_frame(cx);
        w.click("approve-once-btn", cx);
        assert!(view.read(cx).pending_approval.is_some());
        assert!(view.read(cx).toast.is_some());
    });
    let prompt = view.read_with(cx, |state, _| state.pending_approval.clone());
    for (button, expected) in [
        ("approve-once-btn", "once"),
        ("approve-15m-btn", "15m"),
        ("approve-cmd-btn", "command"),
        ("approve-session-btn", "session"),
        ("deny-secret-btn", "deny"),
    ] {
        let daemon = serve_once();
        interact(cx, win, |w, cx| {
            view.update(cx, |state, cx| {
                state.pending_approval = prompt.clone();
                cx.notify();
            });
            w.render_frame(cx);
            w.click(button, cx);
            assert!(view.read(cx).pending_approval.is_none());
        });
        assert!(matches!(
            daemon.join().unwrap(),
            IpcRequest::SubmitSecretApproval { request_id, decision } if request_id == "req-1" && decision == expected
        ));
    }
}
