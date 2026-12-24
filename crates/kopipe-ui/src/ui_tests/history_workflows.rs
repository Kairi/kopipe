use super::*;

#[gpui_kit::test]
fn picks_survive_cursor_movement_but_clear_on_escape_or_leaving_history(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;
    let _env = TempKopipeEnv::new("picked-clips");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.items = vec![
                sample_history_item("date", ContentKind::Text),
                sample_history_item("unrelated memo", ContentKind::Text),
                sample_history_item("url", ContentKind::Url),
            ];
            cx.notify();
        });
        CLIPBOARD_WRITES.set(0);
        w.render_frame(cx);
        w.press("alt-enter", cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("alt-enter", cx);
        assert_eq!(view.read(cx).selected_text().unwrap(), "date\nurl");
        w.press("alt-enter", cx);
        assert_eq!(view.read(cx).selected_text().unwrap(), "date");
        w.press("alt-enter", cx);
        w.press("alt-2", cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 0);
        w.press("shift-enter", cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 1);
        assert_eq!(view.read(cx).selected_text().unwrap(), "date\nurl");
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("batch-text").is_none());
        w.click("history-pick", cx);
        w.press("ctrl-2", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).visible_len(), 0);
        assert!(w.try_find("batch-text").is_some());
        w.press("ctrl-3", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Snippets);
        assert!(w.try_find("batch-text").is_none());
        w.press("ctrl-1", cx);
        w.render_frame(cx);
        assert!(w.try_find("batch-text").is_none());
    });
}

#[gpui_kit::test]
fn picks_use_the_final_search_and_cancel_if_the_query_changes(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;
    let _env = TempKopipeEnv::new("quick-pick");
    let store = Store::open_default().unwrap();
    for text in ["date", "room", "unrelated"] {
        record_test_clip(&store, text);
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, _| w.activate_window());
    interact(cx, win, |w, cx| {
        CLIPBOARD_WRITES.set(0);
        w.input("date", cx);
        w.press("alt-enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).selected_text().unwrap(), "date");
        w.press("ctrl-a", cx);
        w.input("unrelated", cx);
        w.press("alt-enter", cx);
        w.input("x", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).visible_len(), 0);
        assert_eq!(view.read(cx).selected_text().unwrap(), "date");
        assert!(w.try_find("batch-text").is_some());
        w.press("ctrl-a", cx);
        w.input("room", cx);
        w.press("alt-enter", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, win, |_, cx| {
        assert_eq!(view.read(cx).selected_text().unwrap(), "date\nroom");
        assert_eq!(CLIPBOARD_WRITES.get(), 1);
    });
}

#[gpui_kit::test]
fn selecting_across_searches_keeps_only_the_requested_clips_in_order(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("pick-across-searches");
    let store = Store::open_default().unwrap();
    for clip in [
        "Friday at 2",
        "unrelated memo",
        "https://meet.example.org/review",
    ] {
        record_test_clip(&store, clip);
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("friday", cx));
    interact(cx, win, |w, cx| {
        w.press("alt-enter", cx);
        w.press("ctrl-a", cx);
        w.input("meet", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).visible_len(), 1);
        w.press("alt-enter", cx);
        assert_eq!(
            view.read(cx).selected_text().as_deref(),
            Some("Friday at 2\nhttps://meet.example.org/review")
        );
        w.render_frame(cx);
        assert!(w.try_find("batch-text").is_some());
        w.press("ctrl-b", cx);
    });
    interact(cx, win, |w, cx| w.press("ctrl-s", cx));
    let summary = store.find_bundles("", false).unwrap().pop().unwrap();
    let draft = store.open_bundle(summary.id).unwrap().unwrap();
    let texts: Vec<_> = draft
        .entries
        .iter()
        .map(|e| match &e.content {
            kopipe_core::BundleContent::Text { text, .. } => text.as_str(),
            _ => panic!("expected text"),
        })
        .collect();
    assert_eq!(texts, ["Friday at 2", "https://meet.example.org/review"]);
}

#[gpui_kit::test]
fn reader_opens_at_the_matching_log_line_and_keeps_the_query(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("reader-hit");
    let store = Store::open_default().unwrap();
    let log = format!(
        "{}🔧 検索 failed\r\nretry\r\n検索 again\r\n{}",
        "setup\r\n".repeat(80),
        "cleanup\r\n".repeat(40)
    );
    record_test_clip(&store, &log);
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("app:ghostty kensaku", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-r", cx);
        w.render_frame(cx);
        let reader = view.read(cx).reader_view.as_ref().unwrap();
        assert_eq!(reader.current_line, 80);
        assert_eq!(reader.match_lines, [80, 82]);
        assert_eq!(reader.text, log);
        assert!(reader.scroll.top_item() <= 80 && reader.scroll.bottom_item() >= 82);
        w.press("n", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 82);
        w.press("shift-n", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 80);
        w.press("/", cx);
        w.render_frame(cx);
        w.input("retry", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 81);
        w.press("enter", cx);
        w.press("escape", cx);
        w.press("escape", cx);
        assert!(view.read(cx).reader_view.is_none());
        assert_eq!(view.read(cx).query, "app:ghostty kensaku");
    });
}

#[gpui_kit::test]
fn narrow_reader_keeps_the_close_button_visible_for_long_clip_titles(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("small-reader");
    let (win, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        PopupLayoutDirection::TopToBottom,
        640.,
        420.,
    );
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let mut row = sample_history_item("first line\nnext line", ContentKind::Text);
            row.source_app = Some("TerminalWithAnUnusuallyLongApplicationNameForTheReader".into());
            state.items = vec![row];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-r", cx);
        w.render_frame(cx);
        let button = w.find("reader-close-btn").bounds();
        assert!(button.right() <= w.viewport_size().width, "{button:?}");
        w.click("reader-close-btn", cx);
        assert!(view.read(cx).reader_view.is_none());
    });
}

#[gpui_kit::test]
fn recent_copy_precedes_a_full_page_of_pins_without_hiding_pins(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("recent-with-pins");
    let store = Store::open_default().unwrap();
    for i in 0..500 {
        store
            .toggle_pin(record_test_clip(&store, &format!("pin {i}")).id)
            .unwrap();
    }
    record_test_clip(&store, "newest copy");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        let state = view.read(cx);
        assert_eq!(
            state.visible_history()[0].text_content.as_deref(),
            Some("newest copy")
        );
        w.press("ctrl-2", cx);
        let state = view.read(cx);
        assert_eq!(state.category, CategoryTab::Pinned);
        assert_eq!(state.visible_len(), 500);
        assert!(state.visible_history().iter().all(|item| item.pinned));
    });
}

#[gpui_kit::test]
fn reordering_pins_and_deleting_a_pick_keep_the_other_clip_selected(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("picked-order");
    let store = Store::open_default().unwrap();
    let pin = record_test_clip(&store, "old pin").id;
    store.toggle_pin(pin).unwrap();
    let recent = record_test_clip(&store, "latest").id;
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("alt-enter", cx);
        w.press("down", cx);
        w.press("alt-enter", cx);
        view.update(cx, |state, cx| {
            state.settings_draft.ui.pins_first = true;
            state.save_settings_draft(w, cx);
            assert!(state.config.ui.pins_first);
            assert_eq!(state.visible_history()[0].id, pin);
            assert_eq!(state.selected_idx, 0);
            assert_eq!(state.selected_text().as_deref(), Some("latest\nold pin"));
        });
        w.press("ctrl-d", cx);
        assert_eq!(view.read(cx).picked_history.len(), 1);
        assert_eq!(view.read(cx).picked_history[0].id, recent);
        w.press("ctrl-z", cx);
        assert_eq!(view.read(cx).selected_text().as_deref(), Some("latest"));
        w.render_frame(cx);
        w.click("selection-clear", cx);
        assert!(!view.read(cx).batch_active());
    });
    assert!(kopipe_core::KopipeConfig::load().unwrap().ui.pins_first);
}

#[gpui_kit::test]
fn an_image_pick_never_pastes_its_ocr_or_the_remaining_text(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;
    let _env = TempKopipeEnv::new("mixed-picked-clips");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.items = vec![
                sample_history_item("message", ContentKind::Text),
                sample_history_item("extracted words", ContentKind::Image),
            ];
            cx.notify();
        });
        CLIPBOARD_WRITES.set(0);
        w.render_frame(cx);
        w.press("alt-enter", cx);
        w.press("shift-down", cx);
        w.render_frame(cx);
        assert!(w.try_find("batch-unsupported").is_some());
        assert!(w.try_find("selection-paste").is_none());
        assert!(w.try_find("selection-bundle").is_some());
        assert!(view.read(cx).selected_text().is_none());
        w.press("enter", cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 0);
        w.press("shift-up", cx);
        assert_eq!(view.read(cx).selected_text().as_deref(), Some("message"));
    });
}

#[gpui_kit::test]
fn a_snippet_search_miss_can_be_cleared_without_creating_a_snippet(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("snippet-miss");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| w.input("no-such-snippet", cx));
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).visible_len(), 0);
        assert!(
            w.try_find("clear-empty-search").is_some(),
            "missing clear-search action"
        );
        w.click("clear-empty-search", cx);
        assert!(view.read(cx).query.is_empty());
        assert_eq!(view.read(cx).visible_len(), 1);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.input("another miss", cx);
        w.press("ctrl-a", cx);
        w.input("greet", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).query, "greet");
        assert_eq!(view.read(cx).visible_len(), 1);
        w.press("ctrl-shift-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
    });
}
