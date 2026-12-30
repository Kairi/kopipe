use super::*;

#[gpui_kit::test]
fn finds_the_501st_clip_when_typing_immediately(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("full-history");
    let store = Store::open_default().unwrap();
    let record = |text: String| {
        store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Text,
                mime_types: vec!["text/plain".into()],
                content_hash: text.clone(),
                byte_size: text.len() as u64,
                text_content: Some(text),
                html_content: None,
                blob_bytes: None,
                image_width: None,
                image_height: None,
            })
            .unwrap()
            .id
    };
    let old_id = record("検索 hello".into());
    for n in 0..500 {
        store.toggle_pin(record(format!("entry {n}"))).unwrap();
    }

    let (win, view) = open_loading_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        window.input("kensaku", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.query, "kensaku");
        assert_eq!(state.app.visible_len(), 1);
        assert_eq!(state.app.visible_history()[0].id, old_id);
        assert_eq!(state.app.tab_item_count(CategoryTab::All), 1);
        assert_eq!(state.app.tab_item_count(CategoryTab::Text), 1);
        assert_eq!(state.app.tab_item_count(CategoryTab::Pinned), 0);
        window.press("escape", cx);
        window.input("へっぉ", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.query, "へっぉ");
        assert_eq!(state.app.visible_history()[0].id, old_id);
        window.press("ctrl-r", cx);
        assert!(view.read(cx).reader_view.is_some());
        window.press("escape", cx);
        window.press("ctrl-d", cx);
        assert!(
            view.read(cx)
                .app.trashed_items
                .iter()
                .any(|item| item.id == old_id)
        );
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |_, _, cx| {
        assert!(view.read(cx).app.visible_history().is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn renders_the_keyboard_selection_beyond_120(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("long-list");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            state.app.items = (0..150)
                .map(|i| sample_history_item(&format!("row {i}"), ContentKind::Text))
                .collect();
            cx.notify();
        });
        window.render_frame(cx);
        window.press("up", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).app.selected_idx, 149);
        let list = &view.read(cx).virtual_list;
        let row = list.bounds_for_item(149).unwrap_or_else(|| {
            panic!(
                "row 149 missing in {:?}, top {:?}",
                list.viewport_bounds(),
                list.logical_scroll_top()
            )
        });
        assert!(list.viewport_bounds().contains(&row.center()));
        view.update(cx, |state, cx| {
            state.app.selected_idx = 119;
            state.scroll_list_to_selected();
            cx.notify();
        });
        window.render_frame(cx);
        window.press("down", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).app.selected_idx, 120);
        let list = &view.read(cx).virtual_list;
        let row = list.bounds_for_item(120).expect("row 121 rendered");
        assert!(list.viewport_bounds().contains(&row.center()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn secondary_lists_reveal_rows_beyond_120(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("long-tabs");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, _| {
            state.app.items.clear();
            state.app.shell_loaded = true;
            state.app.shell_history = (0..260).map(|i| kopipe_platform::ShellHistoryEntry {
                command: if i % 2 == 0 { format!("command-{i}") } else { format!("skip-{i}") },
                shell: "bash".into(), timestamp_ms: Some(260 - i), cwd: None, frequency: 1,
            }).collect();
            state.app.snippets.snippets = vec![state.app.snippets.snippets[0].clone(); 130];
            state.app.secrets = vec![state.app.secrets[0].clone(); 130];
            state.app.recent_files = (0..130).map(|i| kopipe_platform::RecentFile {
                path: env.root.join(format!("file-{i}")), file_name: format!("file-{i}"),
                folder_label: "test".into(), byte_size: 10, modified_ms: 1,
                is_image: false, file_uri: format!("file:///file-{i}"),
            }).collect();
        });
        for (tab, row_id) in [
            (CategoryTab::Shell, "shell-row"),
            (CategoryTab::Timeline, "timeline-row-body"),
            (CategoryTab::Snippets, "snip-row"),
            (CategoryTab::Secrets, "secret-row"),
            (CategoryTab::Files, "file-row"),
        ] {
            view.update(cx, |state, cx| {
                state.app.category = tab;
                let query = match tab {
                    CategoryTab::Shell | CategoryTab::Timeline => "command",
                    _ => "",
                };
                state.set_search_query_text(query.into(), window, cx);
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).app.visible_len(), 130, "{tab:?}");
            window.press("up", cx);
            assert_eq!(view.read(cx).app.selected_idx, 129, "{tab:?}");
            let row = window.find((row_id, 129usize)).bounds();
            assert!(view.read(cx).virtual_list.viewport_bounds().contains(&row.center()));
            assert!(window.try_find((row_id, 0usize)).is_none());
            window.click((row_id, 128usize), cx);
            assert_eq!(view.read(cx).app.selected_idx, 128, "{tab:?}");
            if matches!(tab, CategoryTab::Shell | CategoryTab::Timeline) {
                window.press("ctrl-r", cx);
                assert_eq!(view.read(cx).reader_view.as_ref().unwrap().text, "command-256");
                window.press("escape", cx);
            }
        }
    });
}

#[gpui_kit::test]
fn search_follows_the_best_match_until_the_user_moves_the_cursor(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("choose-top");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            let log = sample_history_item(&format!("needle {}", "log ".repeat(1300)), ContentKind::Text);
            let a = sample_history_item("needle one", ContentKind::Text);
            let b = sample_history_item("needle two", ContentKind::Text);
            state.app.items = vec![log.clone(), a.clone(), b.clone()];
            state.set_search_query_text("needle".into(), window, cx);
            assert_eq!(state.app.visible_history()[0].id, a.id);
            let token = state.app.current_search().unwrap().request();
            let rows = vec![log.clone(), a.clone(), b.clone()];
            state.app.finish_search(&token, Ok((rows.clone(), Default::default()))).unwrap();
            state.run_work(cx);
            assert_eq!(state.app.visible_history()[state.app.selected_idx].id, log.id);

            state.set_search_query_text("need".into(), window, cx);
            state.select_next(&crate::SelectNext, window, cx);
            state.select_prev(&crate::SelectPrev, window, cx);
            let token = state.app.current_search().unwrap().request();
            state.app.finish_search(&token, Ok((rows, Default::default()))).unwrap();
            state.run_work(cx);
            assert_eq!(state.app.visible_history()[state.app.selected_idx].id, a.id);
        });
    });
}

#[gpui_kit::test]
fn search_enter_does_not_retry_a_failed_clipboard_write(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;

    let _env = TempKopipeEnv::new("failed-write");
    record_test_clip(&Store::open_default().unwrap(), "needle");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("needle", cx));

    for key in ["enter", "shift-enter", "secondary-enter"] {
        CLIPBOARD_WRITES.set(0);
        interact(cx, win, |w, cx| w.press(key, cx));
        assert_eq!(CLIPBOARD_WRITES.get(), 1, "{key}");
        view.read_with(cx, |state, _| {
            let error = state.l10n().clipboard_error(kopipe_ipc::ClipboardWriteError::Failed);
            assert_eq!(state.toast.as_deref(), Some(error));
            assert!(state.app.pending_paste.is_none());
        });
    }
}

#[gpui_kit::test]
fn snippet_enter_does_not_retry_a_failed_clipboard_write(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;

    let env = TempKopipeEnv::new("snippet-write");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| w.press("enter", cx));
    interact(cx, win, |w, cx| w.input("Alice", cx));
    for key in ["enter", "ctrl-enter"] {
        CLIPBOARD_WRITES.set(0);
        interact(cx, win, |w, cx| w.press(key, cx));
        assert_eq!(CLIPBOARD_WRITES.get(), 1, "{key}");
        view.read_with(cx, |state, cx| {
            assert_eq!(state.collect_snippet_form_values(cx)["name"], "Alice");
        });
    }
}

#[gpui_kit::test]
fn ctrl_enter_restores_only_one_clip_without_pasting_the_next(cx: &mut TestAppContext) {
    use crate::backend::CLIPBOARD_WRITES;

    let _env = TempKopipeEnv::new("trash-restore");
    let store = Store::open_default().unwrap();
    for text in ["first", "second"] {
        assert!(store.soft_delete(record_test_clip(&store, text).id).unwrap());
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    let selected = view.read_with(cx, |state, _| state.app.visible_history()[0].id);
    CLIPBOARD_WRITES.set(0);
    interact(cx, win, |w, cx| w.press("ctrl-enter", cx));
    assert!(store.get_history_item(selected).unwrap().is_some());
    assert_eq!(store.list_trashed_history(10).unwrap().len(), 1);
    assert_eq!(CLIPBOARD_WRITES.get(), 0);
}

#[gpui_kit::test]
fn typing_and_enter_in_one_frame_wait_for_the_typed_query(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("startup-enter-query");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.history_loaded = false);
        w.input("kensaku", cx);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.query, "kensaku");
        assert!(state.app.pending_paste.is_some());
        w.input("x", cx);
    });
    view.read_with(cx, |state, _| assert!(state.app.pending_paste.is_none()));
}

#[gpui_kit::test]
fn enter_at_startup_waits_for_the_initial_list_and_cancels_on_typing(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("startup-enter");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.history_loaded = false);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(view.read(cx).app.pending_paste.is_some());
        w.input("other", cx);
    });
    view.read_with(cx, |state, _| assert!(state.app.pending_paste.is_none()));
}

#[gpui_kit::test]
fn snippets_with_user_fields_never_paste_blanks_in_a_batch(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("snippet-batch");
    env.seed_sample_store();
    Store::open_default().unwrap().upsert_snippet(None, None, "Closing".into(), "Regards, {{sender}}".into(), None).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert!(w.try_find("selection-hint").is_some());
        assert!(w.try_find("selection-paste").is_none());
        assert!(view.read(cx).app.selected_text().is_none());
        w.press("enter", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert!(view.read(cx).toast.is_some());
    });
}

#[gpui_kit::test]
fn shell_and_timeline_navigation_never_select_unrendered_commands(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("visible-command");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            state.app.shell_loaded = true;
            state.app.shell_history = (0..200).map(|i| kopipe_platform::ShellHistoryEntry {
                command: format!("command-{i}"), shell: "bash".into(),
                timestamp_ms: Some(i), cwd: None, frequency: 1,
            }).collect();
            for tab in [CategoryTab::Shell, CategoryTab::Timeline] {
                state.app.category = tab;
                state.app.selected_idx = 0;
                state.select_prev(&crate::SelectPrev, window, cx);
                assert_eq!(state.app.selected_idx + 1, state.app.visible_len());
                state.extend_select_next(&crate::ExtendSelectNext, window, cx);
                assert!(state.app.picked.is_empty());
                state.one_hand_cycle(&crate::OneHandCycle, window, cx);
                assert_eq!(state.app.selected_idx, 0);
            }
        });
    });
}

#[gpui_kit::test]
fn entering_a_query_then_changing_course_cancels_the_early_paste(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-cancel");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.history_loaded = false);
        w.input("kensaku", cx);
    });
    for (key, change) in [("enter", "more"), ("shift-enter", "escape"), ("enter", "tab")] {
        interact(cx, win, |w, cx| w.press(key, cx));
        interact(cx, win, |w, cx| {
            assert!(view.read(cx).app.pending_paste.is_some(), "{key} with query {}", view.read(cx).app.query);
            match change {
                "more" => w.input(change, cx),
                _ => w.press(change, cx),
            }
        });
        interact(cx, win, |w, cx| {
            assert!(view.read(cx).app.pending_paste.is_none());
            if change == "escape" { w.input("kensaku", cx); }
        });
    }
    cx.update(|cx| {
        assert!(view.read(cx).app.pending_paste.is_none());
    });
}

#[gpui_kit::test]
fn changing_romaji_search_cancels_a_queued_paste(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-romaji");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
            state.activate_selected(crate::PasteStrategy::Auto, window, cx);
            let mut config = state.app.config.clone();
            state.apply_config(config.clone(), window, cx);
            assert!(state.app.pending_paste.is_some());

            config.features.romaji_search = !config.features.romaji_search;
            state.apply_config(config, window, cx);
            assert!(state.app.pending_paste.is_none());
        });
    });
}

#[gpui_kit::test]
fn changing_scope_or_tab_waits_for_the_best_match_of_the_same_scan(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-filters");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match A", ContentKind::Text);
            let b = sample_history_item("match B", ContentKind::Text);
            state.app.items = vec![a.clone(), b.clone()];
            state.set_search_query_text("match".into(), window, cx);
            let token = state.app.current_search().unwrap().request();

            state.select_next(&crate::SelectNext, window, cx);
            state.cycle_scope(&crate::CycleScope, window, cx);
            assert!(state.app.waiting_for_best_match());
            state.activate_selected(crate::PasteStrategy::Auto, window, cx);
            assert!(state.app.pending_paste.is_some());
            state.next_category(&crate::NextCategory, window, cx);
            state.prev_category(&crate::PrevCategory, window, cx);
            assert!(state.app.pending_paste.is_none());

            state.select_next(&crate::SelectNext, window, cx);
            state.switch_to_tab(CategoryTab::Text, window, cx);
            assert!(state.app.waiting_for_best_match());
            let best = sample_history_item("match", ContentKind::Text);
            state.app.finish_search(&token, Ok((vec![best.clone(), a, b], Default::default()))).unwrap();
            state.run_work(cx);
            assert_eq!(state.app.visible_history()[state.app.selected_idx].id, best.id);
            state.cycle_scope(&crate::CycleScope, window, cx);
            assert!(!state.app.history_pending());
        });
    });
}

#[gpui_kit::test]
fn replace_the_current_query_without_creating_a_record(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("replace-query");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("kaigi", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-a", cx);
        w.input("kensaku", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(view.read(cx).app.query, "kensaku");
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-shift-a", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
    });
}

#[gpui_kit::test]
fn timeline_pastes_all_selected_text_and_never_substitutes_ocr(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("timeline-batch");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let item = sample_history_item("schedule", ContentKind::Text);
            state.app.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "date -u".into(), shell: "bash".into(), cwd: None,
                timestamp_ms: Some(item.last_used_at_ms - 1000), frequency: 1,
            }];
            state.app.items = vec![item];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("shift-down", cx);
        assert!(w.try_find("selection-tray").is_some());
        assert_eq!(view.read(cx).app.selected_text().as_deref(), Some("schedule\ndate -u"));
        w.press("shift-up", cx);
        view.update(cx, |state, cx| {
            state.app.items[0].kind = ContentKind::Image;
            cx.notify();
        });
        w.press("shift-down", cx);
        assert!(view.read(cx).app.selected_text().is_none());
        w.press("shift-enter", cx);
        assert!(view.read(cx).toast.is_some());
    });
}

#[gpui_kit::test]
fn timeline_keeps_the_newest_150_and_source_order_on_ties(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("timeline-order");
    let (_, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    view.update(cx, |state, _| {
        state.app.items = (0..100)
            .map(|i| {
                let mut item = sample_history_item(&format!("clip {i}"), ContentKind::Text);
                item.last_used_at_ms = 1_000 - i / 2;
                item
            })
            .collect();
        state.app.shell_history = (0..100)
            .map(|i| kopipe_platform::ShellHistoryEntry {
                command: format!("command {i}"), shell: "bash".into(), cwd: None,
                timestamp_ms: Some(1_000 - i / 2), frequency: 1,
            })
            .collect();
        let texts: Vec<_> = state.app.visible_timeline().into_iter().map(|entry| entry.text).collect();
        let expected: Vec<_> = (0..50)
            .flat_map(|t| ["clip", "command"].map(|kind| [2 * t, 2 * t + 1].map(|i| format!("{kind} {i}"))))
            .flatten()
            .take(150)
            .collect();
        assert_eq!(texts, expected);
        state.app.query = "command 9".into();
        assert_eq!(state.app.visible_timeline().len(), 19);
    });
}

#[gpui_kit::test]
fn selection_follows_the_order_of_the_meeting_invitation(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("meeting-order");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("Exclude me", ContentKind::Text),
                sample_history_item("https://example.org/room/34", ContentKind::Url),
                sample_history_item("Thursday at 2", ContentKind::Text),
            ];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("shift-up", cx);
        w.press("shift-up", cx);
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [2, 1]);
        assert_eq!(view.read(cx).app.selected_text().unwrap(), "Thursday at 2\nhttps://example.org/room/34");
        w.press("ctrl-b", cx);
    });
    interact(cx, win, |w, cx| w.press("ctrl-s", cx));
    let store = Store::open_default().unwrap();
    let summary = store.find_bundles("", false).unwrap().pop().unwrap();
    let draft = store.open_bundle(summary.id).unwrap().unwrap();
    let texts: Vec<_> = draft.entries.iter().map(|entry| match &entry.content {
        kopipe_core::BundleContent::Text { text, .. } => text.as_str(),
        _ => panic!("unexpected image"),
    }).collect();
    assert_eq!(texts, ["Thursday at 2", "https://example.org/room/34"]);
}

#[gpui_kit::test]
fn a_selection_outlives_another_search_and_a_visit_to_another_tab(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("batch-selection");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        w.input("kensaku", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).selection().len(), 2);
        w.press("escape", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::Snippets, w, cx));
        assert!(view.read(cx).selection().is_empty());
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::All, w, cx));
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);

        // Choosing where the clips cannot be shown starts a new selection.
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::Snippets, w, cx));
        w.press("ctrl-x", cx);
        assert_eq!(picked_rows(view.read(cx)), [0]);
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::All, w, cx));
        assert!(view.read(cx).selection().is_empty());
    });
}

#[gpui_kit::test]
fn late_results_preserve_selected_ids_and_ignore_superseded_queries(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("late-search");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match one", ContentKind::Text);
            let b = sample_history_item("match two", ContentKind::Text);
            let extra = sample_history_item("match three", ContentKind::Text);
            state.app.items = vec![a.clone(), b.clone()];
            state.set_search_query_text("match".into(), window, cx);
            let stale = state.app.current_search().unwrap().request();
            state.set_search_query_text("different".into(), window, cx);
            state.set_search_query_text("match".into(), window, cx);
            let latest = state.app.current_search().unwrap().request();
            state.toggle_row(0, cx);
            state.toggle_row(1, cx);
            state.app.finish_search(&latest, Ok((vec![extra, a, b.clone()], Default::default()))).unwrap();
            state.run_work(cx);
            state.app.finish_search(&stale, Ok((vec![], Default::default()))).unwrap();
            state.run_work(cx);
            let rows = state.app.visible_history();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[state.app.selected_idx].id, b.id);
            assert_eq!(picked_rows(state), [1, 2]);
        });
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn distinguishes_links_locally_without_fetching_them(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("url-preview");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let mut link = sample_history_item(
                "https://meet.example.org/a/very/long/common/path/room-42",
                ContentKind::Url,
            );
            link.source_title = Some("Weekly meeting".into());
            let title = kopipe_app::compact_preview(&link);
            assert!(title.starts_with("meet.example.org"));
            assert!(title.ends_with("room-42"));
            assert!(kopipe_app::row_metadata(&link, state.l10n()).contains("Weekly meeting"));
            state.app.items = vec![link];
            cx.notify();
        });
        window.render_frame(cx);
        assert!(view.read(cx).loading_pages.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_i_requests_only_the_selected_link_and_shows_the_page(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("link-page");
    // Nothing listens on port 1, so the request fails without leaving this machine.
    let url = "http://127.0.0.1:1/room";
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item(url, ContentKind::Url),
                sample_history_item("plain", ContentKind::Text),
            ];
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("link-card").is_some());
        window.press("ctrl-i", cx);
        let link = view.read(cx).app.items[0].id;
        assert_eq!(view.read(cx).loading_pages, [link]);
        window.press("down", cx);
        window.press("ctrl-i", cx);
        assert_eq!(view.read(cx).loading_pages, [link]);
        window.render_frame(cx);
        assert!(window.try_find("link-card").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinning_a_deep_search_result_preserves_the_selection_during_refresh(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("deep-pin");
    let store = Store::open_default().unwrap();
    for n in 0..531 {
        let text = if n < 31 {
            format!("rare {n}")
        } else {
            format!("filler {n}")
        };
        let row = store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Text,
                mime_types: vec!["text/plain".into()],
                text_content: Some(text.clone()),
                html_content: None,
                content_hash: text.clone(),
                byte_size: text.len() as u64,
                blob_bytes: None,
                image_width: None,
                image_height: None,
            })
            .unwrap();
        if n >= 31 {
            store.toggle_pin(row.id).unwrap();
        }
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| window.input("rare", cx))
        .unwrap();
    cx.run_until_parked();
    let selected = cx
        .update_window(win.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("up", cx);
            let state = view.read(cx);
            assert_eq!(state.app.selected_idx, 30);
            let id = state.app.visible_history()[30].id;
            assert!(!state.app.items.iter().any(|row| row.id == id));
            window.press("ctrl-s", cx);
            let state = view.read(cx);
            let row = state.app.visible_history()[state.app.selected_idx];
            assert_eq!(row.id, id);
            assert!(row.pinned);
            id
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.visible_history()[state.app.selected_idx].id, selected);
        window.press("escape", cx);
        window.press("ctrl-2", cx);
        assert!(
            view.read(cx)
                .app.visible_history()
                .iter()
                .any(|item| item.id == selected)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn returning_to_a_query_edited_on_another_tab_restarts_the_search(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("interrupted-search");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    win.update(cx, |_, window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
            state.app.category = CategoryTab::Snippets;
            state.set_search_query_text("other".into(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
        });
        window.render_frame(cx);
        window.press("ctrl-1", cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |_, _, cx| {
        assert!(!view.read(cx).app.current_search().unwrap().pending());
        assert_eq!(view.read(cx).app.visible_len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_late_ocr_update_keeps_batch_selection_and_changing_filters_disarms_paste(
    cx: &mut TestAppContext,
) {
    let env = TempKopipeEnv::new("late-ocr");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match A", ContentKind::Text);
            let b = sample_history_item("match B", ContentKind::Text);
            let mut image = sample_history_item("match image", ContentKind::Image);
            state.app.items = vec![a.clone(), b.clone(), image.clone()];
            state.set_search_query_text("match".into(), window, cx);
            state.toggle_row(0, cx);
            state.toggle_row(1, cx);
            image.text_content = Some("match from OCR".into());
            state.app.patch_history_item(image.id, |row| row.text_content = image.text_content.clone());
            state.run_work(cx);
            assert!(state.app.history_pending());
            assert_eq!(state.app.visible_history()[1].id, b.id);
            assert_eq!(picked_rows(state), [0, 1]);
            let latest = state.app.current_search().unwrap().request();
            state.app.finish_search(&latest, Ok((vec![image, a, b.clone()], Default::default()))).unwrap();
            state.run_work(cx);
            assert_eq!(state.app.visible_history()[state.app.selected_idx].id, b.id);
            assert_eq!(picked_rows(state), [1, 2]);
            state.app.one_hand_paste_armed = true;
            state.set_search_query_text("other".into(), window, cx);
            assert!(!state.app.one_hand_paste_armed);
            assert_eq!(state.selection().len(), 2);
        });
    })
    .unwrap();
    cx.run_until_parked();
}
