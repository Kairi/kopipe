use super::*;

#[gpui_kit::test]
fn small_editor_keeps_the_draft_and_all_save_actions_in_view(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("editor-layout");
    record_test_clip(&Store::open_default().unwrap(), "Meeting");
    for (language, font_size) in [("ja", 16.), ("en", 16.), ("zh", 22.), ("ko", 22.), ("ja", 22.), ("en", 22.)] {
        let (win, view) = open_window_at_size(cx, CategoryTab::All, PopupLayoutDirection::TopToBottom, 640., 420.);
        cx.run_until_parked();
        interact(cx, win, |w, cx| {
            view.update(cx, |state, cx| {
                state.config.ui.language = language.into();
                state.set_preview_font_size(font_size, w, cx);
                cx.notify();
            });
            for (key, actions) in [
                ("ctrl-e", &["edit-save-only", "edit-save-paste", "edit-paste"][..]),
                ("ctrl-shift-a", &["new-hist-cancel", "new-hist-save"][..]),
            ] {
                w.press(key, cx);
                w.input("x", cx);
                let tabs = &view.read(cx).tabs_scroll;
                let later = tabs.bounds_for_item(crate::PRIMARY_TAB_COUNT - 1).unwrap();
                assert!(later.right() + tabs.offset().x <= tabs.bounds().right(),
                    "{language} {font_size} Paste Later clipped by More");
                for element in actions.iter().copied().chain(["draft-unsaved", "insert-history", "edit-ext-editor"]) {
                    let bounds = w.find(element).bounds();
                    assert!(bounds.left() >= px(0.) && bounds.right() <= w.viewport_size().width
                        && bounds.top() >= px(0.) && bounds.bottom() <= w.viewport_size().height,
                        "{language} {font_size} {element} {bounds:?}");
                }
                let first = w.find(actions[0]).bounds();
                let last = w.find(*actions.last().unwrap()).bounds();
                if key == "ctrl-e" {
                    let body = w.find("edit-body").bounds();
                    assert!(body.size.height >= px(2.5 * font_size) && body.bottom() <= first.top(),
                        "{language} {font_size} editor hidden {body:?}");
                }
                assert_eq!(first.top(), last.top(), "{language} {font_size} {key} split the save buttons");
                w.press("escape", cx);
                w.press("ctrl-shift-d", cx);
            }
        });
    }
}

#[gpui_kit::test]
fn narrow_multiline_preview_renders_without_duplicate_tooltips(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("multiline-preview");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "fn main() {\n    println!();\n}");
    let (window, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        PopupLayoutDirection::TopToBottom,
        640.,
        420.,
    );
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.render_frame(cx);
        let preview = view.read(cx).text_preview.as_ref().unwrap();
        assert_eq!(preview.line_count, 3);
    });
}

#[gpui_kit::test]
fn opening_a_late_tab_keeps_the_current_category_visible(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("selected-tab");
    env.seed_sample_store();
    let (window, view) = open_window_at_size(
        cx,
        CategoryTab::Secrets,
        PopupLayoutDirection::TopToBottom,
        640.,
        420.,
    );
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.render_frame(cx);
        let state = view.read(cx);
        let tabs = &state.tabs_scroll;
        let index = state
            .visible_tabs()
            .iter()
            .position(|t| *t == state.category)
            .unwrap();
        let selected = tabs.bounds_for_item(index.min(crate::PRIMARY_TAB_COUNT)).unwrap();
        let center = selected.center() + tabs.offset();
        assert!(
            tabs.bounds().contains(&center),
            "tab at {center:?}, bar {:?}",
            tabs.bounds()
        );
    });
}

#[gpui_kit::test]
fn narrow_popup_keeps_the_query_selection_and_preview_readable(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("narrow-display");
    let (window, view) = open_window_at_size(
        cx,
        CategoryTab::All,
        PopupLayoutDirection::TopToBottom,
        608.,
        360.,
    );
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        view.update(cx, |this, cx| {
            this.items = (0..40)
                .map(|i| {
                    sample_history_item(
                        &format!("https://example.org/organization/qa/invitations/meeting-{i}"),
                        ContentKind::Url,
                    )
                })
                .collect();
            this.config.ui.language = "ja".into();
            this.settings_draft.ui.language = "ja".into();
            this.set_preview_font_size(16., w, cx);
            cx.notify();
        });
        w.render_frame(cx);
        let single = view.read(cx).text_preview.as_ref().unwrap().scroll_id.clone();
        let single_preview = w.find(single.clone()).bounds();
        assert!(single_preview.size.width >= px(240.));
        assert!(single_preview.size.height >= px(66.));
        w.press("shift-down", cx);
        let document = view.read(cx);
        let search = w.find("kopipe-search-input").bounds();
        let status = w.find("daemon-status-pill").bounds();
        assert!(w.try_find(single.clone()).is_none());
        let preview = w.find("batch-text").bounds();
        assert!(
            search.size.width >= px(170.),
            "No room to type a query: {search:?}, status={status:?}"
        );
        assert!(status.right() <= w.viewport_size().width);
        assert!(
            preview.size.width >= px(240.),
            "preview too narrow: {preview:?}"
        );
        assert!(
            preview.size.height >= px(66.),
            "preview too short: {preview:?}"
        );
        let list = document.virtual_list.viewport_bounds();
        for index in 0..2usize {
            let row = w.find(("history-row-body", index)).bounds();
            assert!(
                (row.size.width - list.size.width).abs() <= px(1.),
                "{row:?} vs {list:?}"
            );
            assert!(row.right() < preview.left());
        }
        w.press("escape", cx);
        assert!(w.try_find("batch-text").is_none());
        let focused = view.read(cx).text_preview.as_ref().unwrap().scroll_id.clone();
        assert_ne!(single, focused);
        assert!(w.try_find(focused).is_some());
    });
}

#[gpui_kit::test]
fn more_filters_tabs_and_opens_a_hidden_category(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("more-tabs");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("tabs-more", cx);
        let state = view.read(cx);
        let choices = state.filtered_palette_commands();
        assert_eq!(choices.len(), state.visible_tabs().len());
        assert!(choices.iter().all(|cmd| cmd.category == "Tab"));
        window.input("secrets", cx);
    });
    interact(cx, handle, |window, cx| {
        window.press("enter", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        assert!(view.read(cx).command_palette.is_none());
    });
}

#[gpui_kit::test]
fn expanded_preview_reveals_clip_details(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("preview-details");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "Meeting at 14:00");
    let (handle, _) = open_window_at_size(
        cx, CategoryTab::All, PopupLayoutDirection::TopToBottom, 1060., 680.,
    );
    cx.run_until_parked();
    interact(cx, handle, |window, cx| {
        for (step, expanded) in [false, true, false].into_iter().enumerate() {
            window.render_frame(cx);
            assert_eq!(window.try_find("history-preview-details").is_some(), expanded);
            if step < 2 {
                window.press("ctrl-l", cx);
            }
        }
    });
}
