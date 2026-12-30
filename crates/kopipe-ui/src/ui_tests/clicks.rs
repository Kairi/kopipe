use super::*;
use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
use kopipe_app::backend::CLIPBOARD_WRITES;
use kopipe_ipc::{IpcRequest, IpcResponse, bind_listener, default_socket_path, handle_connection};

/// Answers one request like a running daemon. Join the thread to read the request.
pub(super) fn serve_once() -> std::thread::JoinHandle<IpcRequest> {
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
fn clicking_a_settings_card_does_the_same_as_enter(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("settings-cards");
    let (win, view) = open_window_at_size(cx, CategoryTab::All, 1200., 1400.);
    cx.run_until_parked();
    let sections: [(SettingsSection, &[&'static str]); 6] = [
        (SettingsSection::TabsAndLayout, &["layout-position", "layout-compact", "layout-pins-first"]),
        (
            SettingsSection::Features,
            &[
                "feat-romaji", "feat-autopaste", "feat-shell", "feat-files",
                "feat-color", "feat-imgedit", "feat-links", "feat-rich-text",
            ],
        ),
        (
            SettingsSection::PrivacyAndSecrets,
            &[
                "priv-secret-detect",
                "priv-pw-mgr",
                "priv-secret-ttl",
                "priv-vault-key-storage",
            ],
        ),
        (
            SettingsSection::AgentAndMcp,
            &[
                "mcp-secret-policy",
                "mcp-readonly",
                "agent-cap-enabled",
                "agent-cap-copy-resp",
                "agent-cap-copy-prompt",
                "mcp-ts-enabled",
                "mcp-ts-readonly",
                "mcp-ts-bundle-only",
            ],
        ),
        (
            SettingsSection::HistoryAndPaste,
            &["paste-default-action", "hist-max-items", "hist-retention", "hist-export-dir"],
        ),
        (
            SettingsSection::Sync,
            &[
                "sync-enabled",
                "sync-role",
                "sync-relay-only",
                "sync-interval",
                "sync-history",
                "sync-snippets",
                "sync-bundles",
                "sync-shell",
                "sync-auto-copy",
                "sync-retention",
                "sync-max-events",
                "sync-relay-max",
            ],
        ),
    ];
    for (section, cards) in sections {
        for (idx, &card) in cards.iter().enumerate() {
            interact(cx, win, |w, cx| {
                let reset = |cx: &mut App| {
                    view.update(cx, |state, cx| {
                        state.settings_open = true;
                        state.settings_section = section;
                        state.settings_focus_idx = 0;
                        state.settings_draft = state.app.config.clone();
                        state.settings_status = Some("old".into());
                        cx.notify();
                    })
                };
                reset(cx);
                w.render_frame(cx);
                w.click(card, cx);
                let clicked = view.read(cx).settings_draft.clone();
                assert!(clicked != view.read(cx).app.config, "{card}");
                assert!(view.read(cx).settings_status.is_none(), "{card}");
                assert_eq!(view.read(cx).settings_focus_idx, idx, "{card}");

                reset(cx);
                view.update(cx, |state, cx| {
                    state.settings_focus_idx = idx;
                    state.settings_activate_focused_item(w, cx);
                });
                assert!(clicked == view.read(cx).settings_draft, "{card}");
            });
        }
    }
}

#[gpui_kit::test]
fn the_arrow_keys_scroll_the_settings_to_the_selected_card(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("settings-scroll");
    let (win, view) = open_window_at_size(cx, CategoryTab::All, 920., 600.);
    interact(cx, win, |w, cx| w.press("ctrl-,", cx));
    interact(cx, win, |w, cx| w.press("ctrl-3", cx));
    let shown = |cx: &mut TestAppContext, card: &'static str| {
        cx.update_window(win.into(), |_, w, cx| {
            w.render_frame(cx);
            let (cards, card) = (w.find("settings-cards").bounds(), w.find(card).bounds());
            card.top() >= cards.top() && card.bottom() <= cards.bottom()
        })
        .unwrap()
    };
    assert!(shown(cx, "feat-romaji"));
    assert!(!shown(cx, "feat-rich-text"));

    interact(cx, win, |w, cx| w.press("up", cx));
    assert_eq!(view.read_with(cx, |view, _| view.settings_focus_idx), 7);
    assert!(shown(cx, "feat-rich-text"));

    interact(cx, win, |w, cx| w.press("down", cx));
    assert!(shown(cx, "feat-romaji"));
}

#[gpui_kit::test]
fn rich_text_paste_actions_are_only_available_for_html_clips(cx: &mut TestAppContext) {
    use crate::command_palette::PaletteCommandId::{PasteAsMarkdown, PasteRichHtml};
    use kopipe_core::{PasteStep, PasteStrategy};

    let _env = TempKopipeEnv::new("rich-text");
    let store = Store::open_default().unwrap();
    let mut entry = NewHistoryEntry::text("browser", "Notes", "本文".into());
    entry.html_content = Some("<b>本文</b>".into());
    let id = store.record_history(entry).unwrap().id;

    for action in ["paste-rich-html", "paste-markdown", "enter", "palette-rich", "palette-md", "empty-md"] {
        if action == "empty-md" {
            let mut image = NewHistoryEntry::text("browser", "Notes", "本文".into());
            image.html_content = Some("<img src='icon.png'>".into());
            store.record_history(image).unwrap();
        }
        let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
        interact(cx, win, |w, cx| {
            let commands = view.read(cx).build_palette_commands();
            for id in [PasteRichHtml, PasteAsMarkdown] {
                assert!(commands.iter().any(|cmd| cmd.id == id));
            }
            w.render_frame(cx);
            for element in ["history-html", "paste-rich-html", "paste-markdown"] {
                assert!(w.try_find(element).is_some(), "{element}");
            }
        });
        let daemon = serve_once();
        interact(cx, win, |w, cx| match action {
            "enter" => w.press("enter", cx),
            "palette-rich" | "palette-md" => view.update(cx, |state, cx| {
                let cmd = if action == "palette-rich" { PasteRichHtml } else { PasteAsMarkdown };
                state.execute_palette_command(cmd, w, cx);
            }),
            "empty-md" => w.click("paste-markdown", cx),
            button => w.click(button, cx),
        });
        let request = daemon.join().unwrap();
        let strategy = PasteStrategy::Auto;
        let expected = match action {
            "enter" => IpcRequest::PasteItem { id, from_trash: false, strategy, target: None },
            "paste-rich-html" | "palette-rich" => IpcRequest::PasteSteps {
                steps: vec![PasteStep::RichText { plain: "本文".into(), html: "<b>本文</b>".into() }],
                strategy,
                target: None,
            },
            "empty-md" => IpcRequest::PasteText { text: "本文".into(), strategy, target: None },
            _ => IpcRequest::PasteText { text: "**本文**".into(), strategy, target: None },
        };
        assert_eq!(request, expected, "{action}");
    }

    store.update_history_text(id, "edited".into()).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        for element in ["history-html", "paste-rich-html", "paste-markdown"] {
            assert!(w.try_find(element).is_none(), "{element}");
        }
        assert!(!view.read(cx).build_palette_commands().iter()
            .any(|cmd| matches!(cmd.id, PasteRichHtml | PasteAsMarkdown)));
    });
}

#[gpui_kit::test]
fn clicking_a_row_adds_it_to_the_selection_and_drops_the_colour_adjustment(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("row-click");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    for title in ["Second", "Third"] {
        store.upsert_snippet(None, Some("Work"), title.into(), title.into(), None).unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
            state.app.shell_history = ["one", "two", "three"].map(|command| kopipe_platform::ShellHistoryEntry {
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
                assert_eq!(picked_rows(state), [0, 1], "{row}");
                state.app.color_adjust = (15.0, 0.0, 0.0);
                cx.notify();
            });
            w.render_frame(cx);
            w.click((row, 2usize), cx);
            let state = view.read(cx);
            assert_eq!(state.app.selected_idx, 2, "{row}");
            assert_eq!(picked_rows(state), [0, 1, 2], "{row}");
            assert_eq!(state.app.color_adjust, (0.0, 0.0, 0.0), "{row}");
            w.press("escape", cx);
            assert!(view.read(cx).app.picked.is_empty(), "{row}");
        }

        view.update(cx, |state, cx| {
            state.app.color_adjust = (15.0, 0.0, 0.0);
            state.switch_to_tab(CategoryTab::Colors, w, cx);
            assert_eq!(state.app.color_adjust, (0.0, 0.0, 0.0));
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
                state.app.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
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
fn ctrl_click_and_ordinary_click_send_only_the_numbered_clips(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ctrl-click");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = ["room", "unrelated", "date"].map(|text| sample_history_item(text, ContentKind::Text)).to_vec();
            cx.notify();
        });
        w.render_frame(cx);
        w.click_with_modifiers(("history-row-body", 2usize), gpui_kit::Modifiers::control(), cx);
        w.click(("history-row-body", 0usize), cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("date\nroom"));
        w.click(("history-row-body", 0usize), cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("date"));
        w.click(("history-row-body", 0usize), cx);
    });
    let daemon = serve_once();
    interact(cx, win, |w, cx| w.click("selection-paste", cx));
    match daemon.join().unwrap() {
        IpcRequest::PasteText { text, strategy, .. } => {
            assert_eq!(text, "date\nroom");
            assert_eq!(strategy, kopipe_core::PasteStrategy::Auto);
        }
        other => panic!("unexpected paste request {other:?}"),
    }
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
                state.app.items = vec![image.clone()];
                state.app.shell_history.clear();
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

#[gpui_kit::test]
fn a_click_on_what_covers_the_list_never_reaches_a_row(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("covered-click");
    let files: Vec<_> = (0..3)
        .map(|i| kopipe_platform::RecentFile {
            file_name: format!("{i}.txt"),
            folder_label: "a".into(),
            byte_size: 1,
            modified_ms: 1,
            is_image: false,
            file_uri: String::new(),
            path: env.root.join(format!("{i}.txt")),
        })
        .collect();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Files);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.recent_files = files);
        w.render_frame(cx);
        let row = w.find(("file-row", 2usize)).bounds().center();
        let click = |w: &mut gpui_kit::Window, cx: &mut App| {
            let button = MouseButton::Left;
            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position: row, button, click_count: 1, ..Default::default() }), cx);
            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position: row, button, click_count: 1, ..Default::default() }), cx);
            w.render_frame(cx);
        };
        view.update(cx, |state, _| state.image_lightbox = Some(env.root.join("none.png")));
        w.render_frame(cx);
        click(w, cx);
        assert!(view.read(cx).image_lightbox.is_none());
        assert_eq!(view.read(cx).app.selected_idx, 0, "picture");
        for open in ["ctrl-shift-p", "ctrl-r"] {
            w.press(open, cx);
            w.render_frame(cx);
            assert!(view.read(cx).is_covered(), "{open}");
            click(w, cx);
            assert_eq!(view.read(cx).app.selected_idx, 0, "{open}");
            view.update(cx, |state, _| {
                state.reader_view = None;
                state.command_palette = None;
            });
            w.render_frame(cx);
        }
        click(w, cx);
        assert_eq!(view.read(cx).app.selected_idx, 2, "the list itself");
    });
}

#[gpui_kit::test]
fn settings_keep_the_list_and_the_unsaved_changes_safe(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("settings-safe");
    record_test_clip(&Store::open_default().unwrap(), "hidden row");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let written = CLIPBOARD_WRITES.get();
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            assert_eq!(state.app.visible_len(), 1);
            state.settings_open = true;
            state.settings_draft = state.app.config.clone();
            state.quick_paste(0, w, cx);
            state.edit_selected(&crate::EditSelected, w, cx);
            state.new_snippet_action(&crate::NewSnippet, w, cx);
            assert!(matches!(state.right_mode, RightPaneMode::Preview));
            assert_eq!(CLIPBOARD_WRITES.get(), written);

            // The daemon repeats what was just saved.
            state.settings_draft.ui.compact_mode ^= true;
            let draft = state.settings_draft.clone();
            state.apply_config(state.app.config.clone(), w, cx);
            assert!(state.settings_draft == draft && state.settings_status.is_none());

            // Someone edited the file.
            let mut file = state.app.config.clone();
            file.history.max_history_items += 1;
            file.save().unwrap();
            state.save_settings_draft(w, cx);
            assert!(state.settings_status.take().is_some());
            assert!(kopipe_core::KopipeConfig::load().unwrap() == file);
            state.apply_config(file.clone(), w, cx);
            assert!(state.settings_draft == file && state.settings_status.is_some());
        });
    });
}

#[gpui_kit::test]
fn transform_actions_follow_the_clip_and_paste_the_entire_text(cx: &mut TestAppContext) {
    use crate::command_palette::PaletteCommandId::TransformSelected;
    use kopipe_core::TextTransform::*;

    let _env = TempKopipeEnv::new("transform-actions");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let value = "a".repeat(4500);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("hello", ContentKind::Text),
                sample_history_item("#ffffff", ContentKind::Color),
                sample_history_item("https://example.com/?utm_medium=x", ContentKind::Url),
                sample_history_item(&format!(r#"{{"x":"{value}"}}"#), ContentKind::Code),
            ];
            cx.notify();
        });
        w.render_frame(cx);
        let has = |cx: &App, mode| view.read(cx).build_palette_commands().iter().any(|c| c.id == TransformSelected(mode));
        assert!(has(cx, QuoteLines));
        assert!(!has(cx, JsonPretty));
        assert!(!has(cx, Base64Decode));
        assert!(w.try_find("quick-clean-url").is_none());
        assert!(w.try_find("quick-pretty-json").is_none());
        w.press("down", cx);
        assert!(!has(cx, QuoteLines));
        w.press("down", cx);
        assert!(has(cx, StripUrlTracking));
        assert!(w.try_find("quick-clean-url").is_some());
        w.press("down", cx);
        assert!(w.try_find("quick-clean-url").is_none());
        assert!(w.try_find("quick-pretty-json").is_some());
        assert!(has(cx, JsonMinify));
    });
    let daemon = serve_once();
    interact(cx, win, |w, cx| w.click("quick-pretty-json", cx));
    let IpcRequest::PasteText { text, strategy, .. } = daemon.join().unwrap() else { panic!() };
    assert_eq!(text, format!("{{\n  \"x\": \"{value}\"\n}}"));
    assert_eq!(strategy, kopipe_core::PasteStrategy::Auto);
}

#[gpui_kit::test]
fn transform_palette_pastes_the_clean_url_without_editing_history(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("palette-transform");
    let url = "https://example.com/p?a=1&utm_source=mail#more";
    let store = Store::open_default().unwrap();
    let item = record_test_clip(&store, url);
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-p", cx);
        w.input("utm", cx);
    });
    let daemon = serve_once();
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).filtered_palette_commands()[0].id,
            crate::command_palette::PaletteCommandId::TransformSelected(kopipe_core::TextTransform::StripUrlTracking));
        w.press("enter", cx);
    });
    let IpcRequest::PasteText { text, strategy, .. } = daemon.join().unwrap() else { panic!() };
    assert_eq!(text, "https://example.com/p?a=1#more");
    assert_eq!(strategy, kopipe_core::PasteStrategy::Auto);
    assert_eq!(store.get_history_item(item.id).unwrap().unwrap().text_content.as_deref(), Some(url));
}

#[gpui_kit::test]
fn selection_join_chip_cycles_and_applies_to_paste_and_copy(cx: &mut TestAppContext) {
    use kopipe_core::PasteStrategy;
    let _env = TempKopipeEnv::new("selection-join");
    for (key, strategy) in [("enter", PasteStrategy::Auto), ("shift-enter", PasteStrategy::CopyOnly)] {
        let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
        interact(cx, win, |w, cx| {
            view.update(cx, |state, cx| {
                state.app.items = ["b", "a"].map(|s| sample_history_item(s, ContentKind::Text)).to_vec();
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("selection-join").is_none());
            w.press("shift-down", cx);
            for expected in ["b, a", "b a", "- b\n- a", "```\nb\na\n```", "b\na", "b, a"] {
                w.click("selection-join", cx);
                assert_eq!(view.read(cx).app.selected_text().as_deref(), Some(expected));
            }
            w.press("escape", cx);
            assert!(w.try_find("selection-join").is_none());
            w.press("shift-up", cx);
            assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("a\nb"));
            w.click("selection-join", cx);
        });
        let daemon = serve_once();
        interact(cx, win, |w, cx| w.press(key, cx));
        let IpcRequest::PasteText { text, strategy: used, .. } = daemon.join().unwrap() else { panic!() };
        assert_eq!(text, "a, b");
        assert_eq!(used, strategy);
    }
}
