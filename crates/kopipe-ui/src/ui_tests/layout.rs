use super::*;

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
        let selected = tabs.bounds_for_item(index).unwrap();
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
        w.render_frame(cx);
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
        w.render_frame(cx);
        assert!(w.try_find("batch-text").is_none());
        let focused = view.read(cx).text_preview.as_ref().unwrap().scroll_id.clone();
        assert_ne!(single, focused);
        assert!(w.try_find(focused).is_some());
    });
}
