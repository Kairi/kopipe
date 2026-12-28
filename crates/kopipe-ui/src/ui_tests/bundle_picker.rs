use super::*;

#[gpui_kit::test]
fn review_warns_about_notes_and_numbered_items_before_explicit_override(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-warning");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Task marker", cx);
        w.press("tab", cx);
        w.input("Tried marker", cx);
        w.press("tab", cx);
        w.input("Next marker", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        let mut cfg = view.read(cx).app.config.clone();
        cfg.privacy.secret_patterns = vec!["marker".into(), "github.com".into()];
        cfg.save().unwrap();
        view.update(cx, |state, cx| state.apply_config(cfg, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("bundle-secret-warning").is_some());
        assert!(w.try_find("bundle-confirm").is_none());
        w.press("ctrl-shift-enter", cx);
    });
    assert!(store.find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-share-anyway").is_some());
        w.press("ctrl-alt-enter", cx);
    });
    let id = store.find_bundles("Task marker", false).unwrap()[0].share_id.unwrap();
    let shared = Store::read_shared_bundle(id, 0).unwrap().unwrap();
    assert_eq!(shared.tried, "Tried marker");
    assert_eq!(shared.next, "Next marker");
    assert_eq!(shared.entries.len(), 1);
}

#[gpui_kit::test]
fn publishing_checks_for_changed_privacy_rules_before_writing(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-review-policy");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Private marker", cx);
        w.press("ctrl-enter", cx);
        let mut cfg = view.read(cx).app.config.clone();
        cfg.privacy.secret_patterns = vec!["marker".into()];
        cfg.save().unwrap();
        w.press("ctrl-shift-enter", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        let mut cfg = view.read(cx).app.config.clone();
        cfg.privacy.secret_detection = false;
        cfg.save().unwrap();
        view.update(cx, |state, cx| state.apply_config(cfg, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("bundle-secret-warning").is_none());
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("ctrl-shift-enter", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap()[0].share_id.is_some());
}

#[gpui_kit::test]
fn large_review_waits_for_detection_and_escape_cancels_the_pending_check(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-large-review");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![sample_history_item(&"log entry  ".repeat(3200), ContentKind::Text)];
            cx.notify();
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("sk-demo-1234567890abcdef1234567890", cx);
        w.press("ctrl-enter", cx);
        w.press("ctrl-shift-enter", cx);
        w.press("ctrl-alt-enter", cx);
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_none());
        w.press("ctrl-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        w.press("escape", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap().is_empty());
}

#[gpui_kit::test]
fn bundle_keep_adding_retains_filter_skips_added_rows_and_returns_to_last(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-keep-adding");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.shell_loaded = true;
            state.app.shell_history = ["needle seed", "needle first", "needle last", "needle wrapped", "unrelated"]
                .into_iter().zip([2000, 3000, 1000, 4000, 500])
                .map(|(command, time)| kopipe_platform::ShellHistoryEntry {
                    shell: "bash".into(), command: command.into(), cwd: None,
                    timestamp_ms: Some(time), frequency: 1,
                }).collect();
            cx.notify();
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Collect notes", cx);
        w.press("ctrl-shift-i", cx);
        w.input("needle", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        w.press("shift-enter", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-add-more").is_some());
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| w.press("shift-enter", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some());
        w.press("shift-enter", cx);
        w.press("enter", cx);
        w.press("escape", cx);
        w.press("alt-up", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let rows = store.find_bundles("Collect notes", false).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].share_id.is_none());
    let draft = store.open_bundle(rows[0].id).unwrap().unwrap();
    let texts = draft.entries.iter().map(|e| match &e.content {
        kopipe_core::BundleContent::Text { text, .. } => text.as_str(),
        _ => panic!("unexpected image"),
    }).collect::<Vec<_>>();
    assert_eq!(texts, ["needle seed", "needle first", "needle wrapped", "needle last"]);
}

#[gpui_kit::test]
fn bundle_add_more_allows_another_search_then_enter_returns(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-add-filter");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("More notes", cx);
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| w.click("bundle-add-more", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some());
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, cx| w.press("enter", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("More notes", false).unwrap()[0].entry_count, 3);
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
    assert_eq!(store.find_bundles("検索", false).unwrap().len(), 1);
}

#[gpui_kit::test]
fn bundle_immediate_enter_adds_the_new_match_once(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-picker");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Immediate", cx);
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some(), "Shift+Enter lost the match");
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some(), "Enter did not return to the editor");
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("Immediate", false).unwrap()[0].entry_count, 3);
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
    assert_eq!(store.find_bundles("検索", false).unwrap().len(), 1);
}

#[gpui_kit::test]
fn saved_bundle_keyboard_navigation_respects_the_search(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("bundle-navigation");
    let store = Store::open_default().unwrap();
    for name in ["Work A", "Personal", "Work B", "Work C"] {
        store.save_bundle(&kopipe_core::BundleDraft::new(name.into())).unwrap();
    }
    let expected = store.find_bundles("Work", false).unwrap()[1].id;
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-b", cx);
        w.input("Work", cx);
    });
    interact(cx, window, |w, cx| {
        for key in ["ctrl-n", "ctrl-n", "ctrl-p", "enter"] {
            w.press(key, cx);
        }
    });
    interact(cx, window, |w, cx| {
        w.press("tab", cx);
        w.press("tab", cx);
        w.input("Selected", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(store.open_bundle(expected).unwrap().unwrap().tried, "Selected");
}

#[gpui_kit::test]
fn bundle_immediate_enter_opens_the_matching_saved_bundle(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("bundle-immediate-library");
    let store = Store::open_default().unwrap();
    store.save_bundle(&kopipe_core::BundleDraft::new("Target".into())).unwrap();
    store.save_bundle(&kopipe_core::BundleDraft::new("Another task".into())).unwrap();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, _| w.activate_window());
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-b", cx);
        w.input("Target", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some(), "Enter did not open the matching saved bundle");
        w.press("tab", cx);
        w.press("tab", cx);
        w.input("Opened", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(store.find_bundles("Target", false).unwrap()[0].tried, "Opened");
}

#[gpui_kit::test]
fn bundle_immediate_enter_cancels_on_later_input_or_blur(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-cancel");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Cancel", cx);
        w.press("ctrl-shift-i", cx);
    });
    for (query, change) in [
        ("W", "down"), ("Wi", "tab"), ("Win", "left"),
        ("Windo", "edit"), ("Wind", "click"), ("Window", "blur"),
    ] {
        interact(cx, window, |w, cx| {
            w.press("ctrl-a", cx);
            w.input(query, cx);
            w.press("enter", cx);
            match change {
                "edit" => w.input("ws", cx),
                "blur" => w.blur(cx),
                "click" => w.click("input-state", cx),
                key => w.press(key, cx),
            }
        });
        interact(cx, window, |w, cx| {
            assert!(w.try_find("bundle-choose").is_some(), "stale Enter after {change}");
            w.click("input-state", cx);
        });
    }
    interact(cx, window, |w, cx| {
        w.press("ctrl-a", cx);
        w.input("kensaku", cx);
        w.press("shift-enter", cx);
        w.press("escape", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-s", cx));
    assert_eq!(Store::open_default().unwrap().find_bundles("Cancel", false).unwrap()[0].entry_count, 1);
}

#[gpui_kit::test]
fn bundle_picker_explains_hidden_sources_even_after_search(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-hidden");
    env.seed_sample_store();
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.privacy.secret_patterns.push("検索".into());
    cfg.save().unwrap();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_none());
        assert!(w.try_find("bundle-hidden").is_some(), "missing exclusion hint");
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("bundle-choose").is_some());
        assert!(w.try_find("bundle-hidden").is_some());
    });
}

#[gpui_kit::test]
fn bundle_immediate_enter_waits_for_initial_selection_and_catalog(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-catalog");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, _| w.activate_window());
    interact(cx, window, |w, cx| {
        w.press("ctrl-b", cx);
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-s", cx);
    });
    let rows = Store::open_default().unwrap().find_bundles("検索", false).unwrap();
    assert_eq!(rows.len(), 1, "missing search match after Ctrl+B, Ctrl+Shift+I, query, Enter");
    assert_eq!(rows[0].entry_count, 2);
}

#[gpui_kit::test]
fn bundle_immediate_enter_does_not_queue_a_second_add(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-repeat");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-shift-i", cx));
    // Flush input notifications without letting the background search finish.
    cx.update_window(window.into(), |_, w, cx| w.input("i", cx)).unwrap();
    interact(cx, window, |w, cx| {
        w.press("shift-enter", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-add-more").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(Store::open_default().unwrap().find_bundles("", false).unwrap()[0].entry_count, 2);
}

#[gpui_kit::test]
fn missing_image_keeps_popup_and_selection_for_retry(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    let _env = TempKopipeEnv::new("missing-image");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.app.config.ui.language = "en".into();
            state.app.items = vec![
                sample_history_item("first", ContentKind::Text),
                sample_history_item("private caption", ContentKind::Image),
            ];
            state.app.selected_idx = 1;
        });
        w.press("enter", cx);
        let state = view.read(cx);
        assert_eq!(state.toast.as_deref(), Some("Couldn't copy. Try again."));
        assert_eq!(state.app.selected_idx, 1);
        assert!(state.search_input.focus_handle(cx).is_focused(w));
    });
}

#[gpui_kit::test]
fn failed_copy_keeps_batch_and_inline_draft_focused(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    let _env = TempKopipeEnv::new("copy-failed");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "first");
    record_test_clip(&store, "second");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.config.ui.language = "ja".into());
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        w.press("shift-enter", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert_eq!(view.read(cx).toast.as_deref(), Some("コピーできませんでした。もう一度お試しください"));
        w.press("up", cx);
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing inline editor")
        };
        let editor = editor.clone();
        editor.update(cx, |state, cx| state.set_value("private draft", w, cx));
        view.update(cx, |state, _| state.toast = None);
        w.press("ctrl-enter", cx);
        assert!(view.read(cx).pending_discard.is_some());
        w.render_frame(cx);
        w.press("ctrl-enter", cx);
        assert_eq!(view.read(cx).toast.as_deref(), Some("コピーできませんでした。もう一度お試しください"));
        assert_eq!(editor.read(cx).value().to_string(), "private draft");
        assert!(editor.focus_handle(cx).is_focused(w));
    });
}

#[gpui_kit::test]
fn saved_edit_survives_failed_paste_without_a_discard_prompt(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("saved-edit");
    let store = Store::open_default().unwrap();
    let id = record_test_clip(&store, "original").id;
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.config.ui.language = "en".into());
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing inline editor")
        };
        editor.clone().update(cx, |state, cx| state.set_value("saved edit", w, cx));
        w.press("ctrl-s", cx);
        assert_eq!(store.get_history_item(id).unwrap().unwrap().text_content.as_deref(), Some("saved edit"));
        assert_eq!(view.read(cx).toast.as_deref(), Some("Saved. Couldn't copy. Try again."));
        w.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_none());
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(view.read(cx).app.visible_history()[0].text_content.as_deref(), Some("saved edit"));
    });
}

#[gpui_kit::test]
fn one_key_pins_or_unpins_the_whole_selection(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-pin");
    let store = Store::open_default().unwrap();
    for text in ["first", "second", "third"] {
        store.toggle_pin(record_test_clip(&store, text).id).unwrap();
    }
    let saved = || store.popup_history(10).unwrap().iter().filter(|item| item.pinned).count();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Pinned);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        w.press("ctrl-s", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        assert_eq!(saved(), 1);
        // The unpinned clips left this tab, and one key still reaches both.
        assert_eq!(view.read(cx).selection().len(), 2);
        w.press("ctrl-s", cx);
        assert_eq!(view.read(cx).app.visible_len(), 3);
        assert_eq!(saved(), 3);
    });
}

#[gpui_kit::test]
fn batch_after_cancelled_promotion_does_not_select_unrelated_snippets(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-promote");
    let store = Store::open_default().unwrap();
    for text in ["first", "second"] {
        record_test_clip(&store, text);
        store
            .upsert_snippet(None, None, text.into(), format!("unrelated {text}"), None)
            .unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        let focused = view.read(cx).app.visible_history()[1].id;
        w.press("ctrl-t", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewSnippetForm { .. }));
        w.click("new-snip-cancel", cx);
        let state = view.read(cx);
        assert!(matches!(state.right_mode, RightPaneMode::Preview));
        assert_eq!(state.app.category, CategoryTab::All);
        assert_eq!(state.app.visible_history()[state.app.selected_idx].id, focused);
        assert_eq!(picked_rows(state), [0, 1]);
        w.press("ctrl-t", cx);
        w.press("ctrl-enter", cx);
        let state = view.read(cx);
        assert_eq!(state.app.category, CategoryTab::Snippets);
        assert_eq!(state.app.visible_snippets()[state.app.selected_idx].body, "second\nfirst");
        assert!(state.app.picked.is_empty());
    });
}
