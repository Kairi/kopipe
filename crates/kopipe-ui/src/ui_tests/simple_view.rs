use super::*;
use crate::simple_view::centered_start;
use gpui_kit::{Bounds, ElementInputHandler, Focusable, Rgba, rgb, test::TestInput};

fn open_popup(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let (window, view) = open_first_view(cx, CategoryTab::All, 640., 512.);
    cx.run_until_parked();
    (window, view)
}

fn assert_simple(w: &mut gpui_kit::Window, cx: &mut App, simple: bool) {
    w.render_frame(cx);
    assert_eq!(w.try_find("simple-search").is_some(), simple);
    assert_eq!(w.try_find("category-tabs").is_none(), simple);
    let expected = if simple { size(px(640.), px(512.)) } else { size(px(1060.), px(680.)) };
    assert_eq!(w.bounds().size, expected);
}

#[gpui_kit::test]
fn the_popup_opens_small_and_space_switches_to_the_details_and_back(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-toggle");
    let store = Store::open_default().unwrap();
    for text in ["first", "second", "third"] {
        record_test_clip(&store, text);
    }
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, true);
        w.press("down", cx);
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        // Another tab has no small version. Space goes back to all copies, on the same row.
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::Text, w, cx));
        w.press("down", cx);
        w.press("down", cx);
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, true);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.selected_idx, 2);
        w.press("tab", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.selected_idx, 2);
        w.press("tab", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_ne!(view.read(cx).app.category, CategoryTab::All);
        // Passing the first tab again must not shrink the window.
        w.press("shift-tab", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_simple(w, cx, false);
    });
}

#[gpui_kit::test]
fn tab_opens_details_even_while_typing_a_search(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-tab-search");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "alpha note");
    record_test_clip(&store, "beta note");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        w.input("alpha", cx);
        w.press("tab", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.query, "alpha");
        assert_eq!(view.read(cx).app.visible_len(), 1);
    });
}

#[gpui_kit::test]
fn space_belongs_to_the_search_until_a_row_is_chosen(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-space");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "design review");
    record_test_clip(&store, "design draft");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| w.input("design", cx));
    interact(cx, win, |w, cx| {
        // Selecting a result does not end the search either.
        w.press("ctrl-x", cx);
        assert_eq!(view.read(cx).selection().len(), 1);
        w.press("space", cx);
        w.input("re", cx);
    });
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| state.clear_selection(cx));
        assert_simple(w, cx, true);
        assert_eq!(view.read(cx).app.query, "design re");
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("down", cx);
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.query, "design re");
        // More typing is a search again.
        w.input("v", cx);
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.query, "design rev ");
    });
}

#[gpui_kit::test]
fn a_space_typed_by_an_input_method_switches_too(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-ime");
    record_test_clip(&Store::open_default().unwrap(), "会議");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| w.input("\u{3000}", cx));
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).search_input.read(cx).value(), "");
        w.input("会議", cx);
        w.input("\u{3000}", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.query, "会議\u{3000}");
        w.press("down", cx);
        w.input(" ", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, true);
        assert_eq!(view.read(cx).search_input.read(cx).value(), "会議\u{3000}");
    });
}

#[gpui_kit::test]
fn space_converts_while_an_input_method_is_composing(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-composing");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "first");
    record_test_clip(&store, "second");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        // Space would switch now, but the conversion that follows needs it.
        w.press("down", cx);
        let search = ElementInputHandler::new(Bounds::default(), view.read(cx).search_input.clone());
        TestInput::new(search, w).compose_text(None, "かいぎ", None, cx);
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| assert_simple(w, cx, true));
}

#[gpui_kit::test]
fn editing_grows_the_simple_window_only_while_it_lasts(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-edit");
    record_test_clip(&Store::open_default().unwrap(), "draft");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| w.press("ctrl-e", cx));
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        assert_eq!(w.bounds().size, size(px(1060.), px(680.)));
        // Space is text here.
        w.press("space", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.press("backspace", cx);
        w.press("escape", cx);
    });
    interact(cx, win, |w, cx| assert_simple(w, cx, true));
}

#[gpui_kit::test]
fn a_link_offers_the_browser_and_its_page(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-link");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("https://example.org/guide", ContentKind::Url),
                sample_history_item("plain", ContentKind::Text),
            ];
            cx.notify();
        });
        w.render_frame(cx);
        let hint = w.find("hint-open-link").bounds();
        assert!(hint.right() <= w.viewport_size().width, "{hint:?}");
        w.press("down", cx);
        w.render_frame(cx);
        assert!(w.try_find("hint-open-link").is_none());
        w.press("up", cx);
        // The page shows in the details.
        view.update(cx, |state, _| state.loading_pages.push(state.app.items[0].id));
        w.press("ctrl-i", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert!(w.try_find("open-link").is_some());
    });
}

#[gpui_kit::test]
fn a_long_row_stays_inside_the_simple_window_and_can_be_selected(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-rows");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, &"とても長い文章".repeat(40));
    record_test_clip(&store, "short");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        for idx in 0..2usize {
            let row = w.find(("history-row-body", idx)).bounds();
            assert!(row.right() <= w.viewport_size().width, "{row:?}");
            assert!(row.size.height < px(45.), "one line per copy: {row:?}");
        }
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.render_frame(cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert!(w.try_find("key-hints").is_none());
        let bar = w.find("selection-bar").bounds();
        assert!(bar.right() <= w.viewport_size().width && bar.bottom() <= w.viewport_size().height, "{bar:?}");
    });
}

#[gpui_kit::test]
fn the_first_run_guide_fits_the_simple_window(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-empty");
    let (win, _) = open_popup(cx);
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        let guide = w.find("first-paste-guide").bounds();
        assert!(guide.left() >= px(0.) && guide.right() <= w.viewport_size().width, "{guide:?}");
    });
}

#[gpui_kit::test]
fn searching_every_app_keeps_the_simple_window(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-broaden");
    record_test_clip(&Store::open_default().unwrap(), "from the terminal");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.app.target_window =
                Some(WindowContext { address: None, app_class: "another-app".into(), title: String::new() });
        });
        w.press("ctrl-f", cx);
        assert_eq!(view.read(cx).app.visible_len(), 0);
        w.click("broaden-history", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, true);
        assert_eq!(view.read(cx).app.visible_len(), 1);
    });
}

#[test]
fn the_simple_window_opens_centered_if_the_full_size_still_fits_beside_it() {
    assert_eq!(centered_start(1920., 640., 1060.), 640.);
    assert_eq!(centered_start(1440., 640., 1060.), 372.);
    assert_eq!(centered_start(1000., 640., 1060.), 0.);
}

#[test]
fn the_selected_row_stands_out_in_every_theme() {
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let light = |c: Rgba| {
            let [r, g, b] = [c.r, c.g, c.b].map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        (light(a) / light(b)).max(light(b) / light(a))
    }
    for preset in ["default", "tokyo-night", "catppuccin-mocha", "gruvbox-dark", "nord", "light"] {
        let palette = ThemePalette::resolve_with_preset(preset, ThemePalette::default_dark());
        let row = crate::simple_view::selected_row_bg(rgb(palette.selection_bg), &palette);
        let [row_edge, row_fill, text] = [
            contrast(rgb(palette.accent), rgb(palette.background)),
            contrast(row, rgb(palette.background)),
            contrast(rgb(palette.selection_fg), row),
        ];
        assert!(row_edge >= 3. && row_fill >= 1.3 && text >= 4.5, "{preset}: {row_edge} {row_fill} {text}");
    }
}

#[gpui_kit::test]
fn the_details_shortcut_grows_an_open_simple_window_and_then_closes_it(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    let _env = TempKopipeEnv::new("toggle-details");
    record_test_clip(&Store::open_default().unwrap(), "first");
    let (win, view) = open_popup(cx);
    let mut active = Some(ResidentPopup::new(win.into(), &view));
    let mut toggle = |cx: &mut TestAppContext| {
        let cmd = kopipe_ipc::UiCommand::Toggle { details: true };
        cx.update(|cx| assert!(dispatch(&mut active, cmd, std::time::Instant::now(), cx).is_none()));
    };
    interact(cx, win, |w, cx| w.input("fir", cx));
    toggle(cx);
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        assert_eq!(view.read(cx).app.query, "fir");
    });
    toggle(cx);
    cx.update(|cx| assert!(!cx.windows().contains(&win.into())));
}

#[gpui_kit::test]
fn the_details_shortcut_opens_the_detailed_window(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("open-details");
    record_test_clip(&Store::open_default().unwrap(), "first");
    let (first, _) = open_popup(cx);
    cx.update_window(first.into(), |_, w, _| w.remove_window()).unwrap();
    for details in [true, false] {
        let mut active = None;
        let cmd = kopipe_ipc::UiCommand::Toggle { details };
        let opening = cx.update(|cx| crate::popup::dispatch(&mut active, cmd, std::time::Instant::now(), cx));
        cx.run_until_parked();
        drop(opening);
        let window = cx.windows().pop().unwrap();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.try_find("category-tabs").is_some(), details);
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn holding_the_shortcut_steps_through_the_rows_and_releasing_it_pastes(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    use gpui_kit::{Modifiers, ModifiersChangedEvent, PlatformInput};
    let _env = TempKopipeEnv::new("hold-shortcut");
    let store = Store::open_default().unwrap();
    for text in ["third", "second", "first"] {
        record_test_clip(&store, text);
    }
    let held = Modifiers { control: true, platform: true, ..Default::default() };
    let keys = |w: &mut gpui_kit::Window, modifiers, cx: &mut App| {
        w.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock: Default::default() }),
            cx,
        );
    };
    for (release_first, back) in [(false, false), (false, true), (true, false)] {
        let (win, view) = open_popup(cx);
        let mut active = Some(ResidentPopup::new(win.into(), &view));
        let mut toggle = |details, cx: &mut TestAppContext| {
            let cmd = kopipe_ipc::UiCommand::Toggle { details };
            // A press is never this close to the release of the one that opened the popup.
            let pressed = std::time::Instant::now() + std::time::Duration::from_secs(1);
            cx.update(|cx| assert!(dispatch(&mut active, cmd, pressed, cx).is_none()));
        };
        interact(cx, win, |w, cx| {
            w.render_frame(cx);
            keys(w, held, cx);
            if release_first {
                keys(w, Modifiers::default(), cx);
                keys(w, held, cx);
            }
        });
        toggle(false, cx);
        if release_first {
            cx.update(|cx| assert!(!cx.windows().contains(&win.into()), "a new press closes the popup"));
            continue;
        }
        toggle(false, cx);
        toggle(back, cx);
        let row = if back { 1 } else { 0 };
        interact(cx, win, |w, cx| {
            assert_eq!(view.read(cx).app.selected_idx, row, "wraps after the third row, and Shift goes back");
            assert!(view.read(cx).app.one_hand_paste_armed);
            // Letting go of one key is not enough.
            keys(w, Modifiers { control: true, ..Default::default() }, cx);
            assert!(view.read(cx).app.one_hand_paste_armed);
            keys(w, Modifiers::default(), cx);
            assert!(!view.read(cx).app.one_hand_paste_armed);
        });
        cx.update(|cx| cx.windows().into_iter().for_each(|w| drop(w.update(cx, |_, w, _| w.remove_window()))));
    }
}

#[gpui_kit::test]
fn holding_alt_shows_the_row_numbers(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, ModifiersChangedEvent, PlatformInput};
    let env = TempKopipeEnv::new("alt-numbers");
    env.seed_sample_store();
    let (win, _) = open_popup(cx);
    for alt in [false, true, false] {
        interact(cx, win, |w, cx| {
            let modifiers = Modifiers { alt, ..Default::default() };
            w.dispatch_event(
                PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock: Default::default() }),
                cx,
            );
        });
        interact(cx, win, |w, cx| {
            w.render_frame(cx);
            assert_eq!(w.try_find(("row-number", 0usize)).is_some(), alt);
        });
    }
}

#[gpui_kit::test]
fn few_results_show_the_text_that_the_row_cannot(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-preview");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "short");
    record_test_clip(&store, "first line\nsecond line");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        let preview = w.find("simple-preview").bounds();
        assert!(preview.bottom() <= w.find("key-hints").bounds().top(), "{preview:?}");
        w.press("down", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        assert!(w.try_find("simple-preview").is_none(), "the row already shows all of it");
    });
}

#[test]
fn yesterday_starts_at_midnight() {
    use crate::{DateBucket, date_bucket};
    let hour = 3_600_000;
    let one_am = 100 * 24 * hour + hour;
    for (ago, expected) in [
        (0, DateBucket::Today), (1, DateBucket::Today), (2, DateBucket::Yesterday), (25, DateBucket::Yesterday),
        (26, DateBucket::ThisWeek), (145, DateBucket::ThisWeek), (146, DateBucket::Earlier),
    ] {
        assert!(date_bucket(one_am, one_am - ago * hour) == expected, "{ago} hours ago");
    }
}

#[test]
fn names_that_kopipe_records_are_shown_in_plain_words() {
    let ja = crate::i18n::L10n(kopipe_core::UiLanguage::Ja);
    for (app, shown) in [("unknown", ""), ("mcp-agent", "AI エージェント"), ("claude:response", "claude の回答"), ("firefox", "firefox")] {
        assert_eq!(kopipe_app::source_name(app, ja), shown);
    }
    let mut item = crate::ui_tests::sample_history_item("Image 64x40 (image/png)", ContentKind::Image);
    (item.image_width, item.image_height) = (Some(64), Some(40));
    assert_eq!(kopipe_app::row_title(&item, None, ja), "画像 64×40");
    item.text_content = Some("合計 12,300円".into());
    assert_eq!(kopipe_app::row_title(&item, None, ja), "合計 12,300円");
}

#[gpui_kit::test]
fn the_popup_closes_when_another_window_takes_the_focus(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("focus-loss");
    env.seed_sample_store();
    #[derive(Debug, PartialEq)]
    enum Leave { Browsing, ComesBack, Draft, Settings, Drag }
    for case in [Leave::Browsing, Leave::ComesBack, Leave::Draft, Leave::Settings, Leave::Drag] {
        let (win, view) = open_popup(cx);
        let (other, _) = open_popup(cx);
        interact(cx, win, |w, cx| {
            w.activate_window();
            w.render_frame(cx);
        });
        interact(cx, win, |w, cx| {
            assert!(w.is_window_active());
            match case {
                Leave::Draft => w.press("ctrl-shift-a", cx),
                Leave::Settings => w.press("ctrl-,", cx),
                Leave::Drag => view.update(cx, |state, _| state.dragged_out = true),
                _ => {}
            }
        });
        interact(cx, other, |w, _| w.activate_window());
        if case == Leave::ComesBack {
            interact(cx, win, |w, _| w.activate_window());
        }
        cx.executor().advance_clock(std::time::Duration::from_millis(400));
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(cx.windows().contains(&win.into()), case != Leave::Browsing, "{case:?}"));
        cx.update(|cx| cx.windows().into_iter().for_each(|w| drop(w.update(cx, |_, w, _| w.remove_window()))));
        cx.run_until_parked();
    }

    // With Hyprland click-to-focus active, losing focus (via click outside) closes promptly (~50ms).
    let (win, view) = open_popup(cx);
    let (other, _) = open_popup(cx);
    view.update(cx, |state, _| state.hyprland_click_focus = true);
    interact(cx, win, |w, cx| {
        w.activate_window();
        w.render_frame(cx);
    });
    interact(cx, other, |w, _| w.activate_window());
    cx.executor().advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    cx.update(|cx| assert!(!cx.windows().contains(&win.into())));
    cx.update(|cx| cx.windows().into_iter().for_each(|w| drop(w.update(cx, |_, w, _| w.remove_window()))));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn going_past_the_newest_copy_brings_out_later_and_favorites(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("saved-above");
    let store = Store::open_default().unwrap();
    for text in ["old favorite", "copy", "new favorite", "newest"] {
        record_test_clip(&store, text);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    crate::backend::add_history_text("for later".into(), "kopipe-ui").unwrap();
    for item in store.search_history(&Default::default()).unwrap() {
        if item.text_content.as_deref().is_some_and(|text| text.ends_with("favorite")) {
            store.toggle_pin(item.id).unwrap();
        }
    }
    let rows = |view: &KopipeWindow| -> Vec<String> {
        view.app.visible_history().iter().map(|item| item.text_content.clone().unwrap()).collect()
    };
    let selected = |view: &KopipeWindow| rows(view)[view.app.selected_idx].clone();

    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        let recent = ["newest", "new favorite", "copy", "old favorite"];
        assert_eq!(rows(view.read(cx)), recent);
        w.press("up", cx);
        w.render_frame(cx);
        assert_eq!(rows(view.read(cx)), ["old favorite", "new favorite", "for later", "newest", "copy"]);
        assert_eq!(selected(view.read(cx)), "for later");
        assert_eq!(view.read(cx).app.tab_item_count(CategoryTab::All), 5);
        w.press("up", cx);
        assert_eq!(selected(view.read(cx)), "new favorite");
        // The same rows stay when the window grows.
        w.press("space", cx);
        w.render_frame(cx);
        assert_eq!(selected(view.read(cx)), "new favorite");
        w.press("space", cx);
        w.press("down", cx);
        w.press("down", cx);
        assert_eq!(selected(view.read(cx)), "newest");
        // Typing starts over from the newest copy.
        view.update(cx, |state, _| state.app.reset_search_selection());
        assert_eq!(rows(view.read(cx)), recent);
    });
}

#[gpui_kit::test]
fn opening_the_details_keeps_rows_above_the_chosen_one(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("details-keep-place");
    let store = Store::open_default().unwrap();
    for i in 0..60 {
        record_test_clip(&store, &format!("row {i}"));
    }
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        for _ in 0..20 {
            w.press("down", cx);
        }
        w.press("space", cx);
    });
    interact(cx, win, |w, cx| {
        assert_simple(w, cx, false);
        let state = view.read(cx);
        assert_eq!(state.app.selected_idx, 20);
        let list = &state.virtual_list;
        for idx in [17, 20] {
            let row = list.bounds_for_item(idx).expect("row is on the screen");
            assert!(list.viewport_bounds().contains(&row.center()), "row {idx}");
        }
    });
}

#[gpui_kit::test]
fn page_keys_move_ten_rows_and_leave_the_reader_alone(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("page-keys");
    let store = Store::open_default().unwrap();
    for i in 0..40 {
        record_test_clip(&store, &format!("row {i}"));
    }
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        w.press("pagedown", cx);
        assert_eq!(view.read(cx).app.selected_idx, 10);
        w.press("pageup", cx);
        w.press("pageup", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);
        w.press("ctrl-r", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(view.read(cx).reader_view.is_some());
        w.press("pagedown", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);
    });
}

#[gpui_kit::test]
fn simple_window_shows_clickable_edit_hint_that_fits_in_all_languages(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("simple-edit-hint");
    let (win, view) = open_popup(cx);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.app.items = vec![
                sample_history_item("https://example.org/guide", ContentKind::Url),
                sample_history_item("editable note", ContentKind::Text),
            ];
            cx.notify();
        });
        for lang in ["en", "ja", "zh", "ko"] {
            view.update(cx, |state, cx| {
                state.app.config.ui.language = lang.into();
                cx.notify();
            });
            w.render_frame(cx);
            for id in ["hint-paste", "hint-edit", "hint-select", "hint-open-link", "hint-details", "hint-all-keys"] {
                let bounds = w.find(id).bounds();
                assert!(
                    bounds.right() <= w.viewport_size().width,
                    "{lang} {id} overflowed simple window: {bounds:?} vs {:?}",
                    w.viewport_size()
                );
            }
        }
        // Clicking the Edit hint opens the inline editor directly and focuses it.
        w.press("down", cx);
        w.render_frame(cx);
        w.click("hint-edit", cx);
    });
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        assert!(view.read(cx).focused_editor_field(w, cx).is_some());
    });
}

#[gpui_kit::test]
fn async_resize_conceals_interim_layout_until_geometry_settles_or_times_out(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("async-resize-settle");
    record_test_clip(&Store::open_default().unwrap(), "transition sample");
    let (win, view) = open_popup(cx);

    // 1. Simulate a compositor (Wayland/Hyprland) where viewport is still 640x512 after switching to details.
    interact(cx, win, |w, cx| {
        let now = cx.background_executor().now();
        view.update(cx, |state, cx| {
            state.simple = false;
            state.fitted_size = (1060., 680.);
            state.pending_resize = Some(crate::motion::PendingResize {
                target: (1060., 680.),
                requested_at: now,
            });
            state.view_switched_at = None;
            cx.notify();
        });
        w.render_frame(cx);
        let state = view.read(cx);
        assert!(state.pending_resize.is_some(), "must stay pending while viewport is still small");
        assert_eq!(state.view_opacity(w, cx), 0.0, "interim small viewport frame must be concealed");
        assert!(
            state.search_input.focus_handle(cx).is_focused(w),
            "search input focus must survive concealed resize frames"
        );

        // 2. Once compositor delivers the resized geometry, pending_resize clears and fade-in starts.
        w.resize(size(px(1060.), px(680.)));
    });
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(view.read(cx).pending_resize.is_none());
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(120));
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).view_opacity(w, cx), 1.0);
    });

    // 3. If a tiling WM refuses to resize, timeout reveals content cleanly instead of staying hidden.
    interact(cx, win, |w, cx| {
        let now = cx.background_executor().now();
        view.update(cx, |state, cx| {
            state.pending_resize = Some(crate::motion::PendingResize {
                target: (640., 512.),
                requested_at: now,
            });
            cx.notify();
        });
        w.render_frame(cx);
        assert_eq!(view.read(cx).view_opacity(w, cx), 0.0);
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(130));
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(view.read(cx).pending_resize.is_none(), "timeout must clear pending_resize");
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(120));
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).view_opacity(w, cx), 1.0);
    });
}
