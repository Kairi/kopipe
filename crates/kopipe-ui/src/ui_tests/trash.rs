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
        window.click("trash-restore-btn", cx);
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
