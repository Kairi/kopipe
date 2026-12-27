use super::*;

#[gpui_kit::test]
fn ctrl_x_selects_rows_that_are_not_next_to_each_other(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;
    let _env = TempKopipeEnv::new("picked-clips");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("date", ContentKind::Text),
                sample_history_item("unrelated memo", ContentKind::Text),
                sample_history_item("url", ContentKind::Url),
            ];
            cx.notify();
        });
        CLIPBOARD_WRITES.set(0);
        w.render_frame(cx);
        w.press("ctrl-x", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        w.press("down", cx);
        w.press("ctrl-x", cx);
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date\nurl");
        w.press("ctrl-x", cx);
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date");
        w.press("alt-enter", cx);
        w.press("alt-2", cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 0);
        w.press("shift-enter", cx);
        assert_eq!(CLIPBOARD_WRITES.get(), 1);
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date\nurl");
        w.press("escape", cx);
        assert!(w.try_find("selection-bar").is_none());
        w.click("history-pick", cx);
        w.press("ctrl-2", cx);
        assert_eq!(view.read(cx).app.visible_len(), 0);
        assert!(w.try_find("selection-tray").is_some());
        w.press("ctrl-3", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Snippets);
        assert!(w.try_find("selection-bar").is_none());
        w.press("ctrl-1", cx);
        assert_eq!(picked_rows(view.read(cx)), [2]);
        w.click(("tray-row", 0usize), cx);
        assert!(view.read(cx).app.picked.is_empty());
    });
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn ctrl_x_still_cuts_highlighted_search_text(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("cut-query");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("kensaku", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-a", cx);
        w.press("ctrl-x", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.query, "");
        assert!(view.read(cx).app.picked.is_empty());
        w.press("ctrl-x", cx);
        assert_eq!(picked_rows(view.read(cx)), [0]);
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
        w.press("ctrl-x", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date");
        w.press("ctrl-a", cx);
        w.input("unrelated", cx);
        w.press("ctrl-x", cx);
        w.input("x", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 0);
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date");
        assert!(w.try_find("selection-tray").is_some());
        // The earlier choice must not be sent without the row that was asked for.
        w.input("y", cx);
        w.press("ctrl-x", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(CLIPBOARD_WRITES.get(), 0);
        w.press("ctrl-a", cx);
        w.input("room", cx);
        w.press("ctrl-x", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, win, |_, cx| {
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "date\nroom");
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
        w.press("ctrl-x", cx);
        w.press("ctrl-a", cx);
        w.input("meet", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-x", cx);
        assert_eq!(
            view.read(cx).app.selected_text().as_deref(),
            Some("Friday at 2\nhttps://meet.example.org/review")
        );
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
        w.input("retry", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 81);
        w.press("enter", cx);
        w.press("escape", cx);
        w.press("escape", cx);
        assert!(view.read(cx).reader_view.is_none());
        assert_eq!(view.read(cx).app.query, "app:ghostty kensaku");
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
            state.app.items = vec![row];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-r", cx);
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
            state.app.visible_history()[0].text_content.as_deref(),
            Some("newest copy")
        );
        w.press("ctrl-2", cx);
        let state = view.read(cx);
        assert_eq!(state.app.category, CategoryTab::Pinned);
        assert_eq!(state.app.visible_len(), 500);
        assert!(state.app.visible_history().iter().all(|item| item.pinned));
    });
}

#[gpui_kit::test]
fn reordering_pins_and_deleting_a_pick_keep_the_other_clip_selected(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("picked-order");
    let store = Store::open_default().unwrap();
    let pin = record_test_clip(&store, "old pin").id;
    store.toggle_pin(pin).unwrap();
    record_test_clip(&store, "latest");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        view.update(cx, |state, cx| {
            state.settings_draft.ui.pins_first = true;
            state.save_settings_draft(w, cx);
            assert!(state.app.config.ui.pins_first);
            assert_eq!(state.app.visible_history()[0].id, pin);
            assert_eq!(state.app.selected_idx, 0);
            assert_eq!(state.app.selected_text().as_deref(), Some("latest\nold pin"));
        });
        w.render_frame(cx);
        // This button belongs to the clip in the preview, not to the selection.
        w.click("history-trash-btn", cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("latest"));
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-z", cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("latest"));
        w.render_frame(cx);
        w.click("selection-clear", cx);
        assert!(view.read(cx).app.picked.is_empty());
    });
    assert!(kopipe_core::KopipeConfig::load().unwrap().ui.pins_first);
}

#[gpui_kit::test]
fn one_delete_moves_the_selection_and_one_undo_brings_it_back(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-delete");
    let store = Store::open_default().unwrap();
    for text in ["e", "d", "c", "b", "a"] {
        record_test_clip(&store, text);
    }
    let texts = |state: &KopipeWindow| -> Vec<String> {
        state.app.visible_history().iter().filter_map(|item| item.text_content.clone()).collect()
    };
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-x", cx);
        w.press("down", cx);
        w.press("ctrl-x", cx);
        // The cursor is on "d" now, below both selected rows.
        w.press("ctrl-d", cx);
        assert_eq!(texts(view.read(cx)), ["b", "d", "e"]);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        assert!(view.read(cx).app.picked.is_empty());
        assert_eq!(store.history_count().unwrap(), 3);
        w.press("ctrl-z", cx);
        assert_eq!(view.read(cx).app.visible_len(), 5);
        assert_eq!(store.history_count().unwrap(), 5);
        assert_eq!(texts(view.read(cx))[view.read(cx).app.selected_idx], "d");

        w.press("ctrl-1", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-d", cx);
        view.update(cx, |state, cx| {
            state.app.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
            state.switch_to_tab(CategoryTab::Trash, w, cx);
        });
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 2);
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-enter", cx);
        assert_eq!(store.history_count().unwrap(), 5);
        assert_eq!(view.read(cx).app.visible_len(), 0);
    });
}

#[gpui_kit::test]
fn deleting_selected_snippets_asks_once_and_keeps_the_others(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-snippets");
    let store = Store::open_default().unwrap();
    for title in ["one", "two", "three"] {
        store.upsert_snippet(None, None, title.into(), title.into(), None).unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        let kept = view.read(cx).app.visible_snippets()[1].title.clone();
        w.press("ctrl-x", cx);
        w.press("down", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-d", cx);
        w.press("escape", cx);
        assert_eq!(view.read(cx).app.visible_len(), 3);
        assert_eq!(view.read(cx).selection().len(), 2);
        w.press("ctrl-d", cx);
        w.press("ctrl-shift-d", cx);
        assert!(view.read(cx).pending_purge.is_none());
        assert_eq!(view.read(cx).app.visible_snippets()[0].title, kept);
        assert_eq!(store.list_snippets("").unwrap().snippets.len(), 1);
        assert!(view.read(cx).app.picked.is_empty());
    });
}

#[gpui_kit::test]
fn ctrl_o_opens_every_selected_link(cx: &mut TestAppContext) {
    use crate::backend::OPENED_URLS;
    let _env = TempKopipeEnv::new("batch-links");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.app.items = vec![
                sample_history_item("https://example.org/a", ContentKind::Url),
                sample_history_item("https://not-an-item.example", ContentKind::Text),
                sample_history_item("https://example.org/b\n", ContentKind::Url),
            ];
        });
        w.press("ctrl-o", cx);
        assert_eq!(OPENED_URLS.take(), ["https://example.org/a"]);
        for _ in 0..3 {
            w.press("ctrl-x", cx);
        }
        w.press("ctrl-o", cx);
        assert_eq!(OPENED_URLS.take(), ["https://example.org/a", "https://example.org/b"]);
        assert_eq!(picked_rows(view.read(cx)), [0, 1, 2]);
    });
}

#[gpui_kit::test]
fn a_selection_with_images_is_pasted_step_by_step_but_never_as_ocr_text(cx: &mut TestAppContext) {
    use kopipe_core::PasteStep;
    let _env = TempKopipeEnv::new("mixed-picked-clips");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let image = sample_history_item("extracted words", ContentKind::Image);
    let id = image.id;
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("message", ContentKind::Text),
                sample_history_item("https://example.org", ContentKind::Url),
                image,
                sample_history_item("file:///a.txt", ContentKind::File),
                sample_history_item("file:///b.txt", ContentKind::File),
                sample_history_item("bye", ContentKind::Text),
            ];
            cx.notify();
        });
        w.render_frame(cx);
        for _ in 0..6 {
            w.press("ctrl-x", cx);
        }
        assert!(view.read(cx).app.selected_text().is_none());
        assert!(w.try_find("selection-paste").is_some());
        assert!(w.try_find("selection-copy").is_none());
        w.press("shift-enter", cx);
        assert_eq!(view.read(cx).toast.as_deref(), view.read(cx).app.selection_problem(true).map(|problem| problem.message(view.read(cx).l10n())));
    });
    let daemon = clicks::serve_once();
    interact(cx, win, |w, cx| w.press("enter", cx));
    let kopipe_ipc::IpcRequest::PasteSteps { steps, .. } = daemon.join().unwrap() else {
        panic!("expected one request for the whole selection")
    };
    assert_eq!(
        steps,
        [
            PasteStep::Text { text: "message\nhttps://example.org".into() },
            PasteStep::Item { id, from_trash: false },
            PasteStep::Files { uris: "file:///a.txt\r\nfile:///b.txt".into() },
            PasteStep::Text { text: "\nbye".into() },
        ]
    );
}

#[gpui_kit::test]
fn the_timeline_acts_on_the_row_it_shows(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("timeline-actions");
    let store = Store::open_default().unwrap();
    let older = record_test_clip(&store, "older").id;
    let newer = record_test_clip(&store, "newer").id;
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.config.ui.export_dir = env.root.to_string_lossy().into_owned();
            state.app.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "date -u".into(),
                shell: "bash".into(),
                cwd: None,
                timestamp_ms: Some(now_ms() + 1000),
                frequency: 1,
            }];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-d", cx);
        assert_eq!(store.history_count().unwrap(), 2, "a command cannot be deleted");
        w.press("down", cx);
        w.press("ctrl-s", cx);
        assert!(store.get_history_item(newer).unwrap().unwrap().pinned);
        w.press("ctrl-d", cx);
        assert!(store.get_history_item(newer).unwrap().is_none());
        assert!(store.get_history_item(older).unwrap().is_some());
        w.press("up", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-shift-s", cx);
    });
    let saved: Vec<_> = std::fs::read_dir(&env.root)
        .unwrap()
        .filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok())
        .collect();
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert!(["date -u", "older"].iter().all(|text| saved.iter().any(|file| file == text)), "{saved:?}");
}

#[gpui_kit::test]
fn a_link_on_the_timeline_has_its_card_too(cx: &mut TestAppContext) {
    use crate::backend::OPENED_URLS;
    let _env = TempKopipeEnv::new("timeline-link");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![sample_history_item("https://example.org/a", ContentKind::Url)];
            state.loading_pages.push(state.app.items[0].id);
            cx.notify();
        });
        w.render_frame(cx);
        w.click("open-link", cx);
        assert_eq!(OPENED_URLS.take(), ["https://example.org/a"]);
        view.update(cx, |state, cx| {
            state.app.items[0].kind = ContentKind::Text;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("link-card").is_none());
    });
}

#[gpui_kit::test]
fn the_same_command_in_two_folders_is_two_rows(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("shell-folders");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let rows = [("cargo build", "/a"), ("cargo test", "/a"), ("cargo test", "/b"), ("git push", "/b")];
            state.app.shell_history = rows
                .map(|(command, cwd)| kopipe_platform::ShellHistoryEntry {
                    command: command.into(),
                    shell: "bash".into(),
                    cwd: Some(cwd.into()),
                    timestamp_ms: None,
                    frequency: 1,
                })
                .to_vec();
            cx.notify();
        });
        w.render_frame(cx);
        for _ in 0..4 {
            w.press("ctrl-x", cx);
        }
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("cargo build\ncargo test\ncargo test\ngit push"));
    });
}

#[gpui_kit::test]
fn the_reader_and_the_link_card_act_on_the_clip_they_show(cx: &mut TestAppContext) {
    use crate::backend::OPENED_URLS;
    let env = TempKopipeEnv::new("shown-clip");
    let store = Store::open_default().unwrap();
    let link = store
        .record_history(kopipe_core::NewHistoryEntry::text("browser", "Page", "https://example.org/shown".into()))
        .unwrap();
    let selected = record_test_clip(&store, "selected");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.config.ui.export_dir = env.root.to_string_lossy().into_owned());
        w.press("ctrl-x", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        w.click("open-link", cx);
        assert_eq!(OPENED_URLS.take(), ["https://example.org/shown"]);
        w.click("quick-save-file", cx);
        // The keys belong to the selection until the reader covers it.
        w.press("ctrl-o", cx);
        assert!(OPENED_URLS.take().is_empty());
        w.press("ctrl-r", cx);
        w.press("ctrl-o", cx);
        assert_eq!(OPENED_URLS.take(), ["https://example.org/shown"]);
        w.press("ctrl-s", cx);
        assert!(store.get_history_item(link.id).unwrap().unwrap().pinned);
        assert!(!store.get_history_item(selected.id).unwrap().unwrap().pinned);
        // Nothing moves behind the reader.
        for key in ["alt-v", "tab", "ctrl-f"] {
            w.press(key, cx);
        }
        w.press("ctrl-s", cx);
        assert!(!store.get_history_item(link.id).unwrap().unwrap().pinned);
        w.press("escape", cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("selected"));
        // An enlarged picture works the same way.
        view.update(cx, |state, _| state.image_lightbox = Some(env.root.join("picture.png")));
        w.press("up", cx);
        assert_eq!(view.read(cx).targets()[0].clip().unwrap().id, link.id);
    });
    let saved = std::fs::read_dir(&env.root).unwrap().filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok());
    assert_eq!(saved.collect::<Vec<_>>(), ["https://example.org/shown"]);
}

#[gpui_kit::test]
fn a_selected_clip_from_an_older_search_shows_up_once_it_is_pinned(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("pin-older");
    let store = Store::open_default().unwrap();
    let old = record_test_clip(&store, "needle").id;
    record_test_clip(&store, "recent");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        // The popup loads only the newest clips.
        view.update(cx, |state, _| state.app.items.retain(|item| item.id != old));
        w.input("needle", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-x", cx);
        w.press("escape", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-s", cx);
        assert!(store.get_history_item(old).unwrap().unwrap().pinned);
        assert!(view.read(cx).app.visible_history().iter().any(|item| item.id == old && item.pinned));
    });
}

#[gpui_kit::test]
fn shift_and_an_arrow_only_take_back_their_own_steps(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("shift-back");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = ["a", "b", "c", "d"].map(|text| sample_history_item(text, ContentKind::Text)).to_vec();
            cx.notify();
        });
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.press("up", cx);
        w.press("shift-up", cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("a\nb"));
        assert_eq!(view.read(cx).app.selected_idx, 0);
        w.press("escape", cx);
        for key in ["shift-down", "shift-down", "shift-up"] {
            w.press(key, cx);
        }
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("a\nb"));
    });
}

#[gpui_kit::test]
fn shift_click_selects_up_to_the_clicked_row(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("shift-click");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = ["a", "b", "c", "d"].map(|text| sample_history_item(text, ContentKind::Text)).to_vec();
            cx.notify();
        });
        w.render_frame(cx);
        w.click(("history-row-body", 3usize), cx);
        w.click_with_modifiers(("history-row-body", 1usize), gpui_kit::Modifiers::shift(), cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("d\nc\nb"));
        w.press("shift-down", cx);
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("d\nc"));
    });
}

#[gpui_kit::test]
fn a_snippet_search_miss_can_be_cleared_without_creating_a_snippet(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("snippet-miss");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| w.input("no-such-snippet", cx));
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 0);
        assert!(
            w.try_find("clear-empty-search").is_some(),
            "missing clear-search action"
        );
        w.click("clear-empty-search", cx);
        assert!(view.read(cx).app.query.is_empty());
        assert_eq!(view.read(cx).app.visible_len(), 1);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.input("another miss", cx);
        w.press("ctrl-a", cx);
        w.input("greet", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.query, "greet");
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-shift-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
    });
}
