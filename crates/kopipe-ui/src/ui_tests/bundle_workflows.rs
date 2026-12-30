use super::*;

#[gpui_kit::test]
fn opening_or_canceling_a_bundle_never_shares_the_selection(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("cancel-bundle");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("kopipe-search-input", cx);
        window.press("shift-down", cx);
        window.press("ctrl-b", cx);
        window.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
        assert_eq!(view.read(cx).app.visible_len(), 5);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
    })
    .expect("cancel bundle");
    cx.run_until_parked();
    let store = Store::open_default().unwrap();
    assert!(store.find_bundles("", true).unwrap().is_empty());
}

#[gpui_kit::test]
fn bundle_review_cancel_reopen_and_revoke_with_only_the_keyboard(cx: &mut TestAppContext) {
    use kopipe_core::{BundleContent, HistoryQuery};
    let env = TempKopipeEnv::new("bundle-review");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let original = store.search_history(&HistoryQuery::default()).unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep me".into()));
        w.click("kopipe-search-input", cx);
        w.press("shift-down", cx);
        w.press("shift-down", cx);
        w.press("ctrl-b", cx);
    });
    let selected = view.read_with(cx, |view, _| {
        view.app.visible_history().iter().take(3).map(|i| i.id).collect::<Vec<_>>()
    });
    interact(cx, window, |w, cx| {
        w.input("Search task", cx);
        w.press("tab", cx);
        w.input("English works", cx);
        w.press("tab", cx);
        w.input("Test Japanese", cx);
        w.press("tab", cx);
        w.press("alt-down", cx);
        w.press("down", cx);
        w.press("delete", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("ctrl-enter", cx);
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep me");
    });
    assert!(store.find_bundles("", true).unwrap().is_empty());
    interact(cx, window, |w, cx| w.press("ctrl-s", cx));
    let results = store.find_bundles("Japanese", true).unwrap();
    assert_eq!(results.len(), 1);
    let first = store.open_bundle(results[0].id).unwrap().unwrap();
    assert_eq!(first.name, "Search task");
    assert_eq!(first.tried, "English works");
    assert_eq!(first.next, "Test Japanese");
    assert_eq!(
        first.entries.iter().map(|e| e.history_id.unwrap()).collect::<Vec<_>>(),
        [selected[1], selected[0]]
    );
    assert!(first.share_id.is_none());
    assert!(store.get_shared_bundle(first.id).unwrap().is_none());
    assert_eq!(original, store.search_history(&HistoryQuery::default()).unwrap());

    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
    });
    store.save_bundle(&kopipe_core::BundleDraft::new("Other task".to_string())).unwrap();

    let (reopened, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, reopened, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-shift-b", cx);
        w.input("English", cx);
    });
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-enter", cx);
        w.press("ctrl-shift-enter", cx);
    });
    let id = store.open_bundle(first.id).unwrap().unwrap().share_id.unwrap();
    assert_ne!(id, first.id);
    let shared = Store::read_shared_bundle(id, 0).unwrap().unwrap();
    assert_eq!(shared.name, first.name);
    assert_eq!(shared.tried, first.tried);
    assert_eq!(shared.next, first.next);
    assert_eq!(
        shared.entries,
        first.entries.iter().map(|e| e.content.clone()).collect::<Vec<BundleContent>>()
    );
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-copy").is_some());
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep me");
        w.press("ctrl-c", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), format!("kopipe bundle get {id} --json"));
        w.press("ctrl-shift-c", cx);
        let prompt = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(prompt.contains(&format!(r#"clipboard_get_bundle {{"id":"{id}"}}"#)));
        assert!(!prompt.contains(&first.name));
        assert!(!prompt.contains(&first.tried));
        assert!(!prompt.contains(&first.next));
        assert!(kopipe_core::contains_bundle_reference(&prompt));
        w.click("bundle-copy", cx);
        assert_ne!(cx.read_from_clipboard().unwrap().text().unwrap(), prompt);
        w.click("bundle-copy-mcp", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), prompt);

        w.press("ctrl-m", cx);
        let markdown = cx.read_from_clipboard().unwrap().text().unwrap();
        assert_eq!(markdown, shared.to_markdown(None));
        assert!(markdown.starts_with("# Search task\n\n## Tried\n\nEnglish works\n\n## Next\n\nTest Japanese\n\n## 1. "));
        assert!(!markdown.contains(&id.to_string()));
        w.press("ctrl-c", cx);
        w.click("bundle-copy-markdown", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), markdown);
        assert!(w.try_find("bundle-message").is_some());
        let help = view.read(cx).bundle_view.as_ref().unwrap().read(cx).keyboard_help(w, cx);
        assert!(help.rows().any(|(key, _)| key == "Ctrl+M"));
        w.press("ctrl-r", cx);
        w.press("escape", cx);
        w.press("ctrl-g", cx);
    });
    assert!(store.get_shared_bundle(id).unwrap().is_some());
    interact(cx, reopened, |w, cx| {
        w.press("ctrl-r", cx);
        w.press("ctrl-shift-enter", cx);
    });
    assert!(store.get_shared_bundle(id).unwrap().is_none());
    assert!(store.open_bundle(first.id).unwrap().unwrap().share_id.is_none());
}

#[gpui_kit::test]
fn shared_copy_buttons_fit_the_narrowest_window_in_every_language(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-narrow");
    env.seed_sample_store();
    let width = kopipe_core::UiConfig::MIN_WIDTH;
    for language in ["en", "ja", "zh", "ko"] {
        let (window, view) = open_window_at_size(cx, CategoryTab::All, width, 480.);
        cx.run_until_parked();
        view.update(cx, |state, _| state.app.config.ui.language = language.into());
        for key in ["ctrl-b", "ctrl-enter", "ctrl-shift-enter"] {
            interact(cx, window, |w, cx| w.press(key, cx));
        }
        interact(cx, window, |w, _| {
            let mut left = w.find("bundle-revoke").bounds().right();
            for id in ["bundle-copy-markdown", "bundle-copy-mcp"] {
                let bounds = w.find(id).bounds();
                assert!(bounds.left() >= left, "{language}: {id} overlaps its neighbour");
                left = bounds.right();
            }
            assert!(left <= px(width), "{language}: buttons end at {left:?}");
        });
    }
}

#[gpui_kit::test]
fn bundle_add_by_search_then_cancel_discard_or_delete_privately(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-picker");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Notes", cx);
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let rows = store.find_bundles("検索", true).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry_count, 2);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
        assert_eq!(view.read(cx).app.category, CategoryTab::Links);
        w.click("saved-bundles-btn", cx);
    });
    interact(cx, window, |w, cx| {
        w.click("bundle-delete", cx);
        w.click("bundle-confirm", cx);
    });
    assert!(store.find_bundles("", true).unwrap().is_empty());
    assert_eq!(store.search_history(&Default::default()).unwrap().len(), 5);
}

#[gpui_kit::test]
fn saving_a_bundle_does_not_interrupt_the_next_sentence(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-focus");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Notes", cx);
        w.press("tab", cx);
        w.input("first", cx);
        w.press("ctrl-s", cx);
        w.input(" second", cx);
    });
    let store = Store::open_default().unwrap();
    let id = store.find_bundles("Notes", true).unwrap()[0].id;
    assert_eq!(store.open_bundle(id).unwrap().unwrap().tried, "first");
    interact(cx, window, |w, cx| {
        w.input(" third", cx);
        w.press("ctrl-s", cx);
    });
    let saved = store.open_bundle(id).unwrap().unwrap();
    assert_eq!(saved.tried, "first second third");
    assert_eq!(saved.entries.len(), 1);
    assert!(saved.share_id.is_none());
}

#[gpui_kit::test]
fn supports_one_hand_cycle_agent_bundle_and_prompt_promotion(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("agent-features");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // One-hand Alt+V arms one-hand paste and advances selection.
        assert!(!view.read(cx).app.one_hand_paste_armed);
        assert_eq!(view.read(cx).app.selected_idx, 0);
        window.click("kopipe-search-input", cx);
        window.press("alt-v", cx);
        assert!(view.read(cx).app.one_hand_paste_armed);
        assert_eq!(view.read(cx).app.selected_idx, 1);

        window.press("alt-l", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Later);
        assert!(!view.read(cx).app.one_hand_paste_armed, "releasing Alt must not paste after switching tabs");
        window.press("alt-h", cx);
        window.press("ctrl-b", cx);
        assert!(view.read(cx).bundle_view.is_some());
        window.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());

        // Ctrl+T promotes selected text with URL/file path into a templated NewSnippetForm.
        view.update(cx, |this, cx| {
            this.app.items.insert(
                0,
                sample_history_item(
                    "Review crates/kopipe-ui/src/lib.rs and https://github.com/Kairi/kopipe",
                    ContentKind::Text,
                ),
            );
            this.app.selected_idx = 0;
            cx.notify();
        });
        window.render_frame(cx);
        window.press("ctrl-t", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
    })
    .expect("agent features UI test succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn inspect_bundle_png_without_confirming_or_leaking_ocr(cx: &mut TestAppContext) {
    use kopipe_core::BundleContent;
    let _env = TempKopipeEnv::new("inspect-bundle-images");
    // This fixture pins the large image so it can exercise zoom and pan first.
    let mut config = kopipe_core::KopipeConfig::default();
    config.ui.pins_first = true;
    config.save().unwrap();
    let store = Store::open_default().unwrap();
    let mut expected = Vec::new();
    for (width, height) in [(560u32, 320u32), (60, 40)] {
        // Uncompressed RGB BMP with rows already aligned to four bytes.
        let size = 54 + width * height * 3;
        let mut bmp = vec![0; size as usize];
        bmp[..2].copy_from_slice(b"BM");
        for (offset, value) in [(2, size), (10, 54), (14, 40), (18, width), (22, height)] {
            bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bmp[26] = 1;
        bmp[28] = 24;
        expected.push(BundleContent::from_image(&bmp).unwrap());
        let item = store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Image,
                mime_types: vec!["image/bmp".into()],
                content_hash: format!("image-{width}"),
                byte_size: size as u64,
                text_content: Some("Private OCR label".into()),
                html_content: None,
                blob_bytes: Some(bmp),
                image_width: Some(width),
                image_height: Some(height),
            })
            .unwrap();
        if expected.len() == 1 {
            store.toggle_pin(item.id).unwrap();
        }
    }
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Images);
    interact(cx, window, |w, cx| {
        w.press("shift-down", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Screens", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-inspect").is_some());
        w.press("i", cx);
        let native = w.find("bundle-image-pixels").bounds();
        assert_eq!(native.size, size(px(560.), px(320.)));
        assert!(w.try_find("bundle-confirm").is_none());
        w.press("space", cx);
        let enlarged = w.find("bundle-image-pixels").bounds();
        assert_eq!(enlarged.size, size(px(1120.), px(640.)));
        w.press("right", cx);
        w.press("down", cx);
        let panned = w.find("bundle-image-pixels").bounds();
        assert!(panned.origin.x < enlarged.origin.x && panned.origin.y < enlarged.origin.y);
        w.press("tab", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(60.), px(40.))
        );
        w.press("shift-tab", cx);
        assert_eq!(w.find("bundle-image-pixels").bounds().size, native.size);
        w.press("enter", cx);
        w.press("ctrl-shift-enter", cx);
        assert!(w.try_find("bundle-image-back").is_some());
        w.press("escape", cx);
        assert!(w.try_find("bundle-confirm").is_some());
    });
    assert!(store.find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| w.press("ctrl-shift-enter", cx));
    let id = store.find_bundles("", false).unwrap()[0].share_id.unwrap();
    let shared = Store::read_shared_bundle(id, 1_000_000).unwrap().unwrap();
    assert_eq!(shared.entries, expected);
    interact(cx, window, |w, cx| {
        w.press("i", cx);
        w.press("ctrl-r", cx);
        w.press("ctrl-shift-enter", cx);
        assert!(w.try_find("bundle-image-back").is_some());
        w.press("escape", cx);
        assert!(w.try_find("bundle-copy").is_some());
        w.click(("bundle-png", 0usize), cx);
        w.click("bundle-image-zoom", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(1120.), px(640.))
        );
        w.click("bundle-image-back", cx);
        w.click("bundle-inspect", cx);
        w.click("bundle-image-next", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(60.), px(40.))
        );
        w.click("bundle-image-back", cx);
        assert!(w.try_find("bundle-copy").is_some());
    });
    assert!(store.get_shared_bundle(id).unwrap().is_some());
}

#[gpui_kit::test]
fn resident_commands_keep_edits_review_and_inflight_publication(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::Instant;

    let env = TempKopipeEnv::new("popup-commands");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut send = |cmd, cx: &mut App| {
        assert!(dispatch(&mut active, cmd, Instant::now(), cx).is_none());
    };

    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| w.input("Keep my work", cx));
    cx.update(|cx| send(UiCommand::Toggle { details: false }, cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("escape", cx);
        w.press("ctrl-enter", cx);
    });
    cx.update(|cx| {
        send(UiCommand::Open { tab: "images".into() }, cx);
        send(UiCommand::Close, cx);
        send(UiCommand::Toggle { details: false }, cx);
    });
    interact(cx, window, |w, _| assert!(w.try_find("bundle-confirm").is_some()));
    cx.update_window(window.into(), |_, w, cx| {
        w.press("ctrl-shift-enter", cx);
    }).unwrap();
    cx.update(|cx| send(UiCommand::Close, cx));
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-copy").is_some());
        w.press("escape", cx);
    });
    let store = Store::open_default().unwrap();
    let saved = store.find_bundles("Keep my work", false).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].share_id.is_some());
    cx.update(|cx| {
        send(UiCommand::Toggle { details: false }, cx);
        assert!(!cx.windows().contains(&window.into()));
    });
}

#[gpui_kit::test]
fn resident_commands_target_content_and_expire_approvals(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::{Duration, Instant};

    let env = TempKopipeEnv::new("popup-approval");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut send = |cmd, cx: &mut App| {
        assert!(dispatch(&mut active, cmd, Instant::now(), cx).is_none());
    };
    let prompt = || UiCommand::PromptSecretApproval {
        request_id: Ulid::new().to_string(),
        secret_id: Ulid::new(),
        secret_label: "test".into(),
        masked_preview: "masked".into(),
        requester: "test".into(),
        reason: None,
    };
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.features.romaji_search = false;
    cfg.save().unwrap();
    cx.update(|cx| {
        send(UiCommand::ReloadConfig, cx);
        assert!(!view.read(cx).app.config.features.romaji_search);
    });
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    cx.update(|cx| send(prompt(), cx));
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).pending_approval.is_none());
        assert!(w.try_find("bundle-message").is_some());
        assert!(w.try_find("bundle-save").is_some());
        w.press("escape", cx);
    });
    cx.update(|cx| {
        assert!(view.read(cx).pending_approval.is_none());
        send(prompt(), cx);
        assert!(view.read(cx).pending_approval.is_some());
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(view.read(cx).pending_approval.is_none());
        send(UiCommand::Close, cx);
        assert!(!cx.windows().contains(&window.into()));
    });
}

#[gpui_kit::test]
fn shows_the_matching_log_context_and_keeps_the_full_reader_text(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("long-log");
    let log = format!(
        "{}🔧 exit code 7 検索 failed\n{}",
        "🗂 before\n".repeat(800),
        "after\n".repeat(900)
    );
    let store = Store::open_default().unwrap();
    let row = store
        .record_history(NewHistoryEntry {
            source: None,
            kind: ContentKind::Text,
            mime_types: vec!["text/plain".into()],
            text_content: Some(log.clone()),
            html_content: None,
            content_hash: "long-log".into(),
            byte_size: log.len() as u64,
            blob_bytes: None,
            image_width: None,
            image_height: None,
        })
        .unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| window.input("kensaku", cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx);
        let item = state.app.visible_history()[0];
        assert_eq!(item.id, row.id);
        assert!(state.history_row_title(item).contains("検索 failed"));
        let preview = state.text_preview.as_ref().unwrap();
        assert!(preview.text.starts_with("…🔧 exit code 7 検索 failed"));
        assert!(preview.clipped);
        assert_eq!(&preview.text[preview.ranges[0].clone()], "検索");
        assert!(preview.text.chars().count() <= 4002);
        assert_eq!(preview.line_count, log.lines().count());
        assert_eq!(preview.char_count, log.chars().count());
        assert_eq!(state.app.history_action_text(item.id).unwrap(), log.as_str());
        assert_eq!(item.text_content.as_deref(), Some(log.as_str()));
        window.press("ctrl-r", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().text, log);
    })
    .unwrap();
}

#[gpui_kit::test]
fn bundle_reload_disarms_removed_command_until_the_user_selects_a_row(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    let env = TempKopipeEnv::new("bundle-reload-shell");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    interact(cx, window, |w, cx| {
        view.update(cx, |this, _| {
            this.app.shell_loaded = true;
            this.app.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "echo Windows".into(),
                cwd: None,
                shell: "bash".into(),
                timestamp_ms: None,
                frequency: 1,
            }];
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Keep the draft", cx);
        w.press("tab", cx);
        w.input("Keep the notes", cx);
        w.press("ctrl-shift-i", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("down", cx);
    });

    let mut config = kopipe_core::KopipeConfig::default();
    config.features.shell_history = false;
    config.save().unwrap();
    cx.update(|cx| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    });
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("enter", cx);
        assert!(w.try_find("bundle-choose").is_none());
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-enter", cx));
    config.privacy.secret_patterns.push("Windows".into());
    config.save().unwrap();
    cx.update(|cx| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    });
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        assert!(w.try_find("bundle-share-anyway").is_some());
        w.press("ctrl-shift-enter", cx);
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let rows = store.find_bundles("Keep the draft", false).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].share_id.is_none());
    assert_eq!(rows[0].tried, "Keep the notes");
    assert_eq!(rows[0].entry_count, 2);
    assert!(store.find_bundles("echo Windows", false).unwrap().is_empty());
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
}

#[gpui_kit::test]
fn bundle_reload_refilters_open_query_and_cancels_a_pending_add(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    let env = TempKopipeEnv::new("bundle-reload-privacy");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut reload = |cx: &mut App| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    };
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Privacy", cx);
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
    });
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    }).unwrap();
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.privacy.secret_patterns.push("検索".into());
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_none());
        assert!(w.try_find("bundle-choose").is_none());
        w.press("enter", cx);
    });
    std::fs::write(kopipe_core::default_config_path(), "broken = [").unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, _| assert!(w.try_find("bundle-choose").is_none()));

    cfg.privacy.secret_patterns.clear();
    cfg.privacy.excluded_apps.push("ghostty".into());
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_none());
    });
    cfg.privacy.excluded_apps.pop();
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("Privacy", false).unwrap()[0].entry_count, 1);
}

#[gpui_kit::test]
fn mixed_bundle_selection_keeps_safe_items_in_selection_order(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-skipped");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let first = sample_history_item("first safe", ContentKind::Text);
    let second = sample_history_item("second safe", ContentKind::Text);
    let mut excluded = sample_history_item("excluded", ContentKind::Text);
    excluded.source_app = Some("hiddenapp".into());
    let expected = [second.id, first.id];
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.config.privacy.secret_patterns.push("private-marker".into());
            state.app.config.privacy.excluded_apps.push("hiddenapp".into());
            state.app.items = vec![
                first, sample_history_item("private-marker", ContentKind::Text),
                second, excluded, sample_history_item("", ContentKind::Image),
            ];
            for row in [2, 1, 4, 0, 3] {
                state.toggle_row(row, cx);
            }
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-skipped").is_some());
        w.input("Mixed selection", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let id = store.find_bundles("Mixed selection", false).unwrap()[0].id;
    let draft = store.open_bundle(id).unwrap().unwrap();
    assert_eq!(draft.entries.iter().map(|e| e.history_id.unwrap()).collect::<Vec<_>>(), expected);
}
