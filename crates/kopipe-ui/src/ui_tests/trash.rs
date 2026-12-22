use super::*;

#[gpui_kit::test]
fn trash_reaches_old_clips_by_keyboard_and_search(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-all");
    let store = Store::open_default().unwrap();
    let old = record_test_clip(&store, "archived-needle");
    assert!(store.soft_delete(old.id).unwrap());
    for i in 0..700 {
        let clip = record_test_clip(&store, &format!("more recent {i}"));
        assert!(store.soft_delete(clip.id).unwrap());
    }
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    interact(cx, handle, |window, cx| {
        assert_eq!(view.read(cx).visible_len(), 701);
        assert_eq!(view.read(cx).history_list.item_count(), 701);
        window.press("up", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).selected_idx, 700);
        let list = &view.read(cx).history_list;
        let row = list.bounds_for_item(700).expect("row 701 rendered");
        assert!(list.viewport_bounds().contains(&row.center()));
        window.input("archived-needle", cx);
    });
    interact(cx, handle, |window, cx| {
        assert_eq!(view.read(cx).visible_len(), 1);
        assert_eq!(view.read(cx).visible_history()[0].id, old.id);
        window.press("ctrl-enter", cx);
        assert!(store.get_history_item(old.id).unwrap().is_some());
        assert_eq!(view.read(cx).visible_len(), 0);
    });
}

#[gpui_kit::test]
fn trash_is_loaded_only_when_opened(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-lazy");
    let store = Store::open_default().unwrap();
    assert!(
        store
            .soft_delete(record_test_clip(&store, "deleted").id)
            .unwrap()
    );
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |window, cx| {
        assert!(view.read(cx).trashed_items.is_empty());
        window.press("shift-tab", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Trash);
    });
    assert_eq!(view.read_with(cx, |state, _| state.visible_len()), 1);
}

#[gpui_kit::test]
fn trash_loading_is_cancelled_on_undo_and_tab_change(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-undo-loading");
    let store = Store::open_default().unwrap();
    let earlier = record_test_clip(&store, "earlier");
    assert!(store.soft_delete(earlier.id).unwrap());
    let recent = record_test_clip(&store, "recent");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |window, cx| {
        window.press("ctrl-d", cx);
        window.press("shift-tab", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Trash);
        assert_eq!(view.read(cx).visible_len(), 0);
        window.press("ctrl-z", cx);
        assert!(store.get_history_item(recent.id).unwrap().is_some());
        window.press("ctrl-1", cx);
    });
    interact(cx, handle, |window, cx| {
        assert!(view.read(cx).trashed_items.is_empty());
        assert_eq!(view.read(cx).visible_history()[0].id, recent.id);
        window.press("shift-tab", cx);
    });
    view.read_with(cx, |state, _| {
        assert_eq!(state.visible_len(), 1);
        assert_eq!(state.visible_history()[0].id, earlier.id);
    });
}

#[gpui_kit::test]
fn trash_undo_keeps_cursor_on_a_different_selected_clip(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-undo-selection");
    let store = Store::open_default().unwrap();
    for text in ["earlier", "another"] {
        let id = record_test_clip(&store, text).id;
        assert!(store.soft_delete(id).unwrap());
    }
    let recent = record_test_clip(&store, "recent");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    interact(cx, handle, |window, cx| {
        window.press("ctrl-1", cx);
        window.press("ctrl-d", cx);
        window.press("shift-tab", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).visible_history()[0].id, recent.id);
        window.press("down", cx);
        let selected = view.read(cx).visible_history()[1].id;
        window.press("ctrl-z", cx);
        assert!(store.get_history_item(recent.id).unwrap().is_some());
        let state = view.read(cx);
        assert_eq!(state.visible_history()[state.selected_idx].id, selected);
    });
}

#[gpui_kit::test]
fn vault_and_snippet_deletion_requires_confirmation_for_the_original_row(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("confirm");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    store
        .record_secret(
            "Second".into(),
            "manual".into(),
            "test-value".into(),
            None,
            24,
        )
        .unwrap();
    store
        .upsert_snippet(None, None, "Second".into(), "test-body".into(), None)
        .unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        for (tab, key) in [
            (CategoryTab::Secrets, "ctrl-="),
            (CategoryTab::Snippets, "ctrl-3"),
        ] {
            window.press(key, cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).category, tab);
            let stored_ids = || -> Vec<Ulid> {
                if tab == CategoryTab::Secrets {
                    store
                        .list_secrets("")
                        .unwrap()
                        .iter()
                        .map(|row| row.id)
                        .collect()
                } else {
                    store
                        .list_snippets("")
                        .unwrap()
                        .snippets
                        .iter()
                        .map(|row| row.id)
                        .collect()
                }
            };
            let before = stored_ids();
            assert_eq!(before.len(), 2);
            let survivor = if tab == CategoryTab::Secrets {
                view.read(cx).visible_secrets()[0].id
            } else {
                view.read(cx).visible_snippets()[0].id
            };
            window.press("down", cx);
            assert_eq!(view.read(cx).selected_idx, 1);
            for key in ["ctrl-d", "ctrl-d", "enter"] {
                window.press(key, cx);
                window.render_frame(cx);
                assert_eq!(stored_ids(), before, "{tab:?} deleted on {key}");
                assert!(window.try_find("trash-confirm-btn").is_some());
            }
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("trash-confirm-btn").is_none());
            assert_eq!(stored_ids(), before);
            window.press("ctrl-d", cx);
            window.render_frame(cx);
            view.update(cx, |state, _| state.selected_idx = 0);
            window.press("ctrl-shift-d", cx);
            window.render_frame(cx);
            assert_eq!(stored_ids(), vec![survivor]);
            assert_eq!(view.read(cx).visible_len(), 1);
        }
    });
}

#[gpui_kit::test]
fn vault_and_snippet_deletion_handles_stale_selection_and_failed_delete(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("conflict");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, handle, |window, cx| {
        for key in ["ctrl-3", "ctrl-="] {
            window.press(key, cx);
            window.render_frame(cx);
            view.update(cx, |state, _| {
                state.config.ui.language = "ja".into();
                state.selected_idx = 1;
            });
            window.press("ctrl-d", cx);
            assert_eq!(view.read(cx).visible_len(), 1);
            assert!(view.read(cx).pending_purge.is_none());
            view.update(cx, |state, _| state.selected_idx = 0);
            window.press("ctrl-d", cx);
            window.render_frame(cx);
            if view.read(cx).category == CategoryTab::Secrets {
                assert!(
                    store
                        .delete_secret(view.read(cx).visible_secrets()[0].id)
                        .unwrap()
                );
            } else {
                assert!(
                    store
                        .delete_snippet(view.read(cx).visible_snippets()[0].id)
                        .unwrap()
                );
            }
            window.click("trash-confirm-btn", cx);
            assert_eq!(view.read(cx).visible_len(), 1);
            assert_eq!(
                view.read(cx).toast.as_deref(),
                Some("完全削除できませんでした")
            );
        }
    });
}

#[gpui_kit::test]
fn palette_reviews_permanent_deletion_and_respects_vault_approval(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("palette-del");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        view.update(cx, |state, _| state.config.ui.language = "en".into());
        window.press("ctrl-shift-p", cx);
        window.render_frame(cx);
        window.input("delete", cx);
    });
    interact(cx, handle, |window, cx| {
        let commands = view.read(cx).filtered_palette_commands();
        assert_eq!(commands[0].title, "Review permanent deletion");
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find("trash-confirm-btn").is_some());
        window.click("trash-cancel-btn", cx);
        view.update(cx, |state, cx| {
            let prompt = SecretApprovalPrompt {
                request_id: "req-del".into(),
                secret_id: state.visible_secrets()[0].id,
                secret_label: "Test key".into(),
                masked_preview: "masked".into(),
                requester: "test".into(),
                reason: None,
                close_after: false,
            };
            state.request_secret_approval(prompt, std::time::Instant::now(), window, cx);
        });
        window.render_frame(cx);
        window.press("ctrl-d", cx);
        window.render_frame(cx);
        assert!(window.try_find("trash-confirm-btn").is_none());
        assert!(view.read(cx).pending_approval.is_some());
        assert_eq!(
            Store::open_default()
                .unwrap()
                .list_secrets("")
                .unwrap()
                .len(),
            1
        );
    });
}
