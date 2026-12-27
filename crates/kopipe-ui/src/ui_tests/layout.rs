use super::*;

#[gpui_kit::test]
fn all_enabled_tabs_are_visible_and_stay_put_when_switching(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("all-tabs");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |w, cx| {
        assert!(w.try_find("tabs-more").is_none(), "tabs are still behind More");
        let positions = CategoryTab::ALL.map(|tab| w.find(("cat-tab", tab as usize)).bounds());
        for (index, tab) in CategoryTab::ALL.into_iter().enumerate() {
            let bounds = positions[index];
            assert!(bounds.left() >= px(0.) && bounds.right() <= w.viewport_size().width);
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= w.viewport_size().height);
            assert_eq!(bounds.left(), positions[index % 7].left());
            assert_eq!(bounds.top(), positions[index / 7 * 7].top());
            if index % 7 != 0 {
                assert!(positions[index - 1].right() < bounds.left());
            }
            if index >= 7 {
                assert!(positions[index - 7].bottom() < bounds.top());
            }
            w.click(("cat-tab", tab as usize), cx);
            assert_eq!(view.read(cx).app.category, tab);
            assert_eq!(CategoryTab::ALL.map(|t| w.find(("cat-tab", t as usize)).bounds()), positions);
        }
    });
}

#[gpui_kit::test]
fn tab_hints_stay_inside_their_cells_when_icons_appear(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("tab-hints");
    for width in [850., 880., 1040., 1060.] {
        let (win, view) = open_window_at_size(cx, CategoryTab::All, PopupLayoutDirection::TopToBottom, width, 520.);
        cx.run_until_parked();
        interact(cx, win, |w, cx| {
            for language in ["en", "ja", "zh", "ko"] {
                view.update(cx, |state, cx| {
                    state.app.config.ui.language = language.into();
                    state.set_preview_font_size(16., w, cx);
                });
                w.render_frame(cx);
                for tab in CategoryTab::ALL {
                    let cell = w.find(("cat-tab", tab as usize)).bounds();
                    let hint = w.try_find(("tab-initial", tab as usize));
                    if width >= 880. {
                        let bounds = hint.unwrap().bounds();
                        assert!(bounds.right() <= cell.right(), "{language} {tab:?} {width}: {bounds:?} vs {cell:?}");
                    } else {
                        assert!(hint.is_none());
                    }
                }
            }
        });
    }
}

#[gpui_kit::test]
fn numbers_select_the_matching_column_in_both_rows(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("tab-positions");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |w, cx| {
        for reverse in [false, true] {
            if reverse {
                view.update(cx, |state, cx| {
                    state.app.config.ui.tabs.reverse();
                    cx.notify();
                });
                w.render_frame(cx);
            }
            let tabs = view.read(cx).app.visible_tabs();
            for (i, key) in ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7",
                             "ctrl-shift-1", "ctrl-shift-2", "ctrl-shift-3", "ctrl-shift-4",
                             "ctrl-shift-5", "ctrl-shift-6", "ctrl-shift-7"].into_iter().enumerate() {
                w.press(key, cx);
                assert_eq!(view.read(cx).app.category, tabs[i], "{key}, reverse={reverse}");
            }
        }
    });
}

#[gpui_kit::test]
fn shifted_digit_symbols_select_the_lower_row(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("tab-symbols");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |w, cx| {
        for (i, key) in ["ctrl-!", "ctrl-@", "ctrl-#", "ctrl-$", "ctrl-%", "ctrl-^", "ctrl-&"].into_iter().enumerate() {
            w.press(key, cx);
            assert_eq!(view.read(cx).app.category, CategoryTab::ALL[7 + i], "{key}");
        }
    });
}

#[gpui_kit::test]
fn english_initials_follow_the_tab_across_languages_and_preserve_the_query(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("tab-letters");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |w, cx| w.input("history", cx));
    interact(cx, handle, |w, cx| {
        for lang in ["ja", "en", "zh", "ko"] {
            view.update(cx, |state, cx| {
                state.app.config.ui.language = lang.into();
                state.app.config.ui.tabs.reverse();
                cx.notify();
            });
            w.render_frame(cx);
            let keys = ["alt-h", "alt-f", "alt-s", "alt-a", "alt-l", "alt-e", "alt-b",
                        "alt-t", "alt-i", "alt-u", "alt-r", "alt-c", "alt-p", "alt-k"];
            for (tab, key) in CategoryTab::ALL.into_iter().zip(keys) {
                assert!(tab.english_label().to_ascii_lowercase().starts_with(&key[4..]));
                w.press(key, cx);
                assert_eq!(view.read(cx).app.category, tab, "{lang} {key}");
                assert_eq!(view.read(cx).app.query, "history");
            }
        }
        w.press("alt-h", cx);
        view.update(cx, |state, cx| {
            state.app.config.ui.tabs = vec!["all".into(), "text".into()];
            cx.notify();
        });
        w.press("alt-k", cx);
        w.press("ctrl-shift-7", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        w.press("alt-t", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Text);
    });
}

#[gpui_kit::test]
fn small_editor_keeps_the_draft_and_all_save_actions_in_view(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("editor-layout");
    record_test_clip(&Store::open_default().unwrap(), "Meeting");
    for (language, font_size) in [("ja", 16.), ("en", 16.), ("zh", 22.), ("ko", 22.), ("ja", 22.), ("en", 22.)] {
        let (win, view) = open_window_at_size(cx, CategoryTab::All, PopupLayoutDirection::TopToBottom, 640., 420.);
        cx.run_until_parked();
        interact(cx, win, |w, cx| {
            view.update(cx, |state, cx| {
                state.app.config.ui.language = language.into();
                state.set_preview_font_size(font_size, w, cx);
                cx.notify();
            });
            for (key, actions) in [
                ("ctrl-e", &["edit-save-only", "edit-save-paste", "edit-paste"][..]),
                ("ctrl-shift-a", &["new-hist-cancel", "new-hist-save"][..]),
            ] {
                w.press(key, cx);
                w.input("x", cx);
                for tab in CategoryTab::ALL {
                    let bounds = w.find(("cat-tab", tab as usize)).bounds();
                    assert!(bounds.left() >= px(0.) && bounds.right() <= w.viewport_size().width,
                        "{language} {font_size} {tab:?} clipped: {bounds:?}");
                }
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
        let bounds = w.find(("cat-tab", CategoryTab::Secrets as usize)).bounds();
        let tab_bar = w.find("category-tabs").bounds();
        assert!(tab_bar.contains(&bounds.center()));
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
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
            this.app.items = (0..40)
                .map(|i| {
                    sample_history_item(
                        &format!("https://example.org/organization/qa/invitations/meeting-{i}"),
                        ContentKind::Url,
                    )
                })
                .collect();
            this.app.config.ui.language = "ja".into();
            this.settings_draft.ui.language = "ja".into();
            this.set_preview_font_size(16., w, cx);
            cx.notify();
        });
        w.render_frame(cx);
        let single = view.read(cx).text_preview.as_ref().unwrap().scroll_id.clone();
        let single_preview = w.find(single.clone()).bounds();
        assert!(single_preview.size.width >= px(240.));
        assert!(single_preview.size.height >= px(66.), "preview too short: {single_preview:?}");
        w.press("shift-down", cx);
        let document = view.read(cx);
        let search = w.find("kopipe-search-input").bounds();
        let status = w.find("daemon-status-pill").bounds();
        assert!(w.try_find(single.clone()).is_none());
        let preview = w.find("selection-tray").bounds();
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
        assert!(w.try_find("selection-tray").is_none());
        let focused = view.read(cx).text_preview.as_ref().unwrap().scroll_id.clone();
        assert_ne!(single, focused);
        assert!(w.try_find(focused).is_some());
    });
}

#[gpui_kit::test]
fn command_palette_can_still_search_for_a_tab(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("find-tab");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.press("ctrl-shift-p", cx);
        let state = view.read(cx);
        let choices = state.filtered_palette_commands();
        assert_eq!(choices.iter().filter(|cmd| cmd.category == "Tab").count(), state.app.visible_tabs().len());
        view.update(cx, |state, cx| {
            state.app.config.ui.language = "ja".into();
            cx.notify();
        });
        window.input("tab keyring", cx);
    });
    interact(cx, handle, |window, cx| {
        window.press("enter", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
        assert!(view.read(cx).command_palette.is_none());
        window.press("alt-h", cx);
        window.press("ctrl-shift-p", cx);
        window.input("tab secrets", cx);
    });
    interact(cx, handle, |window, cx| {
        window.press("enter", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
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
