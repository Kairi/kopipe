use super::*;
use crate::keybind_help::{CTRL_HOLD_HELP_DELAY, Help};
use gpui_kit::test::TestEventExt;

fn hold_ctrl(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<KopipeWindow>) {
    interact(cx, window, |w, cx| w.change_modifiers(gpui_kit::Modifiers::control(), cx));
    cx.executor().advance_clock(CTRL_HOLD_HELP_DELAY - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    cx.update(|cx| assert!(!view.read(cx).keybind_overlay_open));
    cx.executor().advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).keybind_overlay_open);
        assert!(w.try_find("keybind-help-context").is_some());
    });
}

fn release_ctrl(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<KopipeWindow>) {
    interact(cx, window, |w, cx| {
        w.change_modifiers(Default::default(), cx);
        assert!(!view.read(cx).keybind_overlay_open);
    });
}

#[gpui_kit::test]
fn ctrl_help_reaches_isolated_dialogs_without_activating_them(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-dialogs");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    hold_ctrl(cx, window, &view);
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("ctrl-d", cx);
        assert!(view.read(cx).pending_purge.is_some());
    });
    hold_ctrl(cx, window, &view);
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let state = view.read(cx);
        let prompt = state.pending_purge.as_ref().unwrap();
        assert_eq!(state.last_help_title, Some(prompt.question(state.l10n())));
        check_keys(&state.purge_help(prompt), &["Esc", "Ctrl+Shift+D"], &["Ctrl+D", "Enter"]);
        w.press("escape", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-shift-a", cx);
        w.input("draft", cx);
        w.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_some());
    });
    hold_ctrl(cx, window, &view);
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let state = view.read(cx);
        assert!(state.pending_discard.is_some());
        assert_eq!(state.last_help_title, Some(state.l10n().unsaved_changes()));
        check_keys(&state.discard_help(), &["Esc", "Ctrl+Shift+D"], &["Ctrl+D", "Enter"]);
        w.press("ctrl-shift-d", cx);
        w.press("ctrl-shift-b", cx);
        assert!(view.read(cx).bundle_view.is_some());
    });
    hold_ctrl(cx, window, &view);
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).bundle_view.is_some());
        w.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
    });
}

#[gpui_kit::test]
fn ctrl_help_does_not_rearm_when_shift_is_released_first(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("help-combo");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        let ctrl = gpui_kit::Modifiers::control();
        w.change_modifiers(ctrl, cx);
        w.change_modifiers(gpui_kit::Modifiers { shift: true, ..ctrl }, cx);
        w.change_modifiers(ctrl, cx);
    });
    cx.executor().advance_clock(CTRL_HOLD_HELP_DELAY + std::time::Duration::from_millis(100));
    cx.run_until_parked();
    cx.update(|cx| assert!(!view.read(cx).keybind_overlay_open));
    release_ctrl(cx, window, &view);
    hold_ctrl(cx, window, &view);
    release_ctrl(cx, window, &view);
}

fn guide(state: &KopipeWindow, w: &gpui_kit::Window, cx: &App) -> Help {
    state.keyboard_help(&state.app.visible_rows(), w, cx)
}

fn check_keys(help: &Help, present: &[&str], absent: &[&str]) {
    let keys: Vec<_> = help.rows().map(|(key, _)| key).collect();
    for key in present {
        assert!(keys.contains(key), "{} missing {key} in {keys:?}", help.title());
    }
    for key in absent {
        assert!(!keys.contains(key), "{} leaked {key} in {keys:?}", help.title());
    }
}

fn label(help: &Help, shortcut: &str) -> &'static str {
    help.rows().find(|(key, _)| *key == shortcut).unwrap().1
}

fn fixture(state: &mut KopipeWindow) {
    state.app.config.ui.language = "ja".into();
    state.app.config.ui.tabs = CategoryTab::ALL.map(|tab| tab.as_str().to_owned()).to_vec();
    state.app.config.features.image_editor = true;
    state.app.config.features.recent_files = true;
    state.app.config.features.color_picker = true;
    state.app.config.features.shell_history = true;
    state.app.items = vec![
        sample_history_item("plain", ContentKind::Text),
        sample_history_item("https://example.org", ContentKind::Url),
        sample_history_item("image", ContentKind::Image),
        sample_history_item("prompt", ContentKind::Text),
        sample_history_item("#89B4FA", ContentKind::Color),
        sample_history_item("note", ContentKind::Text),
    ];
    // Equal times keep the order above, even if the clock ticks while the rows are made.
    let now = state.app.items[0].last_used_at_ms;
    state.app.items.iter_mut().for_each(|item| item.last_used_at_ms = now);
    state.app.items[5].paste_later = true;
    state.app.items[1].pinned = true;
    let hash = "a".repeat(64);
    let image = state.blob_path_for(&hash);
    std::fs::create_dir_all(image.parent().unwrap()).unwrap();
    std::fs::write(&image, small_bmp()).unwrap();
    state.app.items[2].blob_hash = Some(hash);
    state.app.items[2].text_content = None;
    state.app.items[3].source_app = Some("agy:prompt".into());
    state.app.trash_load = kopipe_app::Load::Ready;
    state.app.trashed_items = vec![sample_history_item("removed", ContentKind::Text)];
    state.app.shell_loaded = true;
    state.app.shell_history = vec![kopipe_platform::ShellHistoryEntry {
        command: "cargo test".into(),
        shell: "bash".into(),
        timestamp_ms: Some(1),
        cwd: None,
        frequency: 1,
    }];
    state.app.files_loaded = true;
    state.app.recent_files = vec![kopipe_platform::RecentFile {
        path: "file.txt".into(),
        file_name: "file.txt".into(),
        folder_label: "test".into(),
        byte_size: 10,
        modified_ms: 1,
        is_image: false,
        file_uri: "file:///file.txt".into(),
    }];
}

#[gpui_kit::test]
fn ctrl_help_follows_every_tab_and_never_exposes_unavailable_actions(cx: &mut TestAppContext) {
    use CategoryTab::*;
    let env = TempKopipeEnv::new("help-tabs");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, All);
    interact(cx, window, |_, cx| {
        view.update(cx, |state, cx| {
            fixture(state);
            assert_eq!(state.app.visible_tabs(), CategoryTab::ALL);
            cx.notify();
        })
    });
    for tab in CategoryTab::ALL {
        hold_ctrl(cx, window, &view);
        interact(cx, window, |w, cx| {
            let state = view.read(cx);
            assert_eq!(state.app.category, tab);
            assert!(state.app.visible_len() > 0, "{tab:?}");
            let help = guide(state, w, cx);
            assert_eq!(help.title(), state.l10n().tab_label(tab.as_str()));
            assert_eq!(state.last_help_title, Some(help.title()));
            check_keys(&help, &["Enter", "Shift+Enter", "Ctrl+R"], &["Ctrl+Shift+D"]);
            match tab {
                All | Later | Text | Prompts | Colors => {
                    check_keys(&help, &["Ctrl+E", "Ctrl+T", "Ctrl+B", "Ctrl+S", "Ctrl+D"], &["Ctrl+O", "Ctrl+Enter"]);
                }
                Pinned | Links => {
                    check_keys(&help, &["Ctrl+I", "Ctrl+O", "Ctrl+S", "Ctrl+B"], &["Ctrl+Enter"]);
                    assert_eq!(label(&help, "Ctrl+S"), "ピン留めを外す");
                }
                Snippets => {
                    check_keys(&help, &["Ctrl+D", "Ctrl+Shift+S"], &["Ctrl+B", "Ctrl+E", "Ctrl+S", "Ctrl+F"]);
                    assert!(label(&help, "Enter").contains("変数"));
                }
                Timeline => check_keys(&help, &["Ctrl+B", "Ctrl+S", "Ctrl+D", "Ctrl+Shift+S"], &["Ctrl+E", "Ctrl+O"]),
                Images => {
                    check_keys(&help, &["Ctrl+E", "Ctrl+Shift+O", "Ctrl+B"], &["Ctrl+T", "Ctrl+Shift+E", "Ctrl+O"])
                }
                Files => {
                    check_keys(&help, &[], &["Ctrl+E", "Ctrl+B", "Ctrl+S", "Ctrl+D", "Ctrl+Shift+S"]);
                    assert!(label(&help, "Enter").contains("URI"));
                    assert!(label(&help, "Shift+Enter").contains("パス"));
                }
                Shell => check_keys(&help, &["Ctrl+B", "Ctrl+Shift+S"], &["Ctrl+E", "Ctrl+D", "Ctrl+S", "Ctrl+F"]),
                Secrets => {
                    check_keys(&help, &["Ctrl+D", "Ctrl+S"], &["Ctrl+B", "Ctrl+Shift+S", "Ctrl+E", "Ctrl+T"]);
                    assert!(label(&help, "Ctrl+R").contains("伏せ字"));
                }
                Trash => check_keys(&help, &["Ctrl+Enter", "Ctrl+D"], &["Ctrl+B", "Ctrl+S", "Shift+↑ ↓"]),
            }
        });
        release_ctrl(cx, window, &view);
        interact(cx, window, |w, cx| w.press("tab", cx));
    }
}

#[gpui_kit::test]
fn ctrl_help_uses_the_selected_row_batch_and_configured_tab_order(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-rows");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            fixture(state);
            state.app.config.ui.tabs.reverse();
            let help = guide(state, w, cx);
            let tabs = state.app.visible_tabs();
            assert_eq!(label(&help, "Alt+L"), "後で貼る");
            assert_eq!(label(&help, "Ctrl+5"), state.l10n().tab_label(tabs[4].as_str()));
            assert_eq!(label(&help, "Ctrl+Shift+5"), state.l10n().tab_label(tabs[11].as_str()));
            assert_eq!(label(&help, "Ctrl+Shift+7"), label(&help, "Alt+H"));
            // A hidden tab is temporarily appended when it is the current destination.
            state.app.config.ui.tabs.truncate(2);
            let custom = guide(state, w, cx);
            check_keys(&custom, &["Ctrl+1", "Ctrl+2", "Ctrl+3", "Alt+H", "Alt+K"], &["Ctrl+4", "Ctrl+Shift+1", "Alt+L"]);
            assert_eq!(label(&custom, "Ctrl+3"), "履歴");
            state.app.config.ui.tabs = vec!["all".into(), "text".into()];
            let custom = guide(state, w, cx);
            check_keys(&custom, &["Ctrl+1", "Ctrl+2", "Alt+H", "Alt+T"], &["Ctrl+3", "Ctrl+Shift+1", "Alt+K"]);
            assert_eq!(label(&custom, "Ctrl+2"), "テキスト");
            state.app.selected_idx = 1;
            check_keys(&guide(state, w, cx), &["Ctrl+O", "Ctrl+X"], &[]);
            state.toggle_row(0, cx);
            let picked = guide(state, w, cx);
            check_keys(&picked, &["Ctrl+X", "Ctrl+B", "Enter", "Ctrl+D"], &["Alt+V", "Ctrl+O"]);
            assert!(label(&picked, "Esc").contains("解除"));
            state.app.query = "no-match-for-this-query".into();
            check_keys(&guide(state, w, cx), &["Ctrl+B", "Enter", "Shift+Enter"], &["Ctrl+X"]);
            state.app.query.clear();
            state.toggle_row(1, cx);
            let help = guide(state, w, cx);
            check_keys(&help, &["Enter", "Shift+Enter", "Ctrl+B", "Ctrl+O", "Ctrl+D"], &["Ctrl+E"]);
            assert!(label(&help, "Enter").contains("番号順"));
            state.toggle_row(2, cx);
            check_keys(&guide(state, w, cx), &["Enter", "Ctrl+B"], &["Shift+Enter"]);
            state.clear_selection(cx);
            state.app.selected_idx = 2;
            state.app.config.features.image_editor = false;
            check_keys(&guide(state, w, cx), &["Ctrl+R"], &["Ctrl+E", "Ctrl+O"]);
            state.app.category = CategoryTab::Files;
            state.app.selected_idx = 0;
            state.app.recent_files[0].is_image = true;
            state.app.recent_files[0].path = state.image_preview_path(&state.app.items[2]).unwrap();
            state.app.config.features.image_editor = true;
            check_keys(&guide(state, w, cx), &["Ctrl+E"], &["Ctrl+B"]);
            state.app.category = CategoryTab::Shell;
            state.app.active_shell_cwd = Some("test".into());
            check_keys(&guide(state, w, cx), &["Ctrl+F"], &[]);
            for tab in CategoryTab::ALL {
                state.app.category = tab;
                state.app.query = "no-match-for-this-query".into();
                assert_eq!(state.app.visible_len(), 0, "{tab:?}");
                check_keys(
                    &guide(state, w, cx),
                    &["Ctrl+A", "Ctrl+Shift+A"],
                    &["Ctrl+B", "Ctrl+D", "Ctrl+S", "Ctrl+E", "Ctrl+R", "Ctrl+O", "Alt+V", "Enter", "Shift+Enter"],
                );
            }
        })
    });
}

#[gpui_kit::test]
fn ctrl_help_separates_image_preview_and_read_only_secret_text(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-previews");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Images);
    interact(cx, window, |_, cx| {
        view.update(cx, |state, cx| {
            fixture(state);
            cx.notify();
        })
    });
    interact(cx, window, |w, cx| w.press("ctrl-r", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let state = view.read(cx);
        assert!(state.image_lightbox.is_some());
        let help = guide(state, w, cx);
        assert_eq!(help.title(), "画像プレビュー");
        check_keys(&help, &["Esc"], &["Ctrl+E", "Ctrl+D", "Ctrl+R", "Enter", "Ctrl+B"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        w.press("ctrl-shift-7", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
        w.press("ctrl-r", cx);
    });
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let state = view.read(cx);
        let help = guide(state, w, cx);
        check_keys(&help, &["Enter", "y / Shift+Enter"], &["e", "Ctrl+D", "Ctrl+E", "Ctrl+B"]);
        assert_eq!(state.reader_view.as_ref().unwrap().text, state.app.secrets[0].masked_preview);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("e", cx);
        assert!(view.read(cx).reader_view.is_some());
        w.press("escape", cx);
        assert!(view.read(cx).reader_view.is_none());
    });
}

#[gpui_kit::test]
fn ctrl_help_tracks_focus_across_the_reader_find_and_command_palette(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-reader");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Text);
    interact(cx, window, |w, cx| w.press("ctrl-r", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let help = guide(view.read(cx), w, cx);
        assert_eq!(help.title(), view.read(cx).l10n().reader_badge());
        check_keys(&help, &["/", "e", "Enter"], &["Ctrl+D", "Ctrl+B", "n / N"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let count = view.read(cx).app.items.len();
        w.press("ctrl-d", cx);
        assert_eq!(view.read(cx).app.items.len(), count);
        w.press("/", cx);
    });
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        check_keys(&guide(view.read(cx), w, cx), &["Esc", "Enter"], &["/", "e", "Ctrl+D"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let text = view.read(cx).reader_view.as_ref().unwrap().text.clone();
        w.input(text.lines().next().unwrap(), cx);
        w.press("enter", cx);
    });
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        check_keys(&guide(view.read(cx), w, cx), &["/", "n / N"], &["Ctrl+S"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-p", cx);
        w.input("qz987", cx);
    });
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let help = guide(view.read(cx), w, cx);
        assert_eq!(help.title(), view.read(cx).l10n().palette_title());
        check_keys(&help, &["Esc"], &["Enter", "Ctrl+S", "/", "Ctrl+B"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| w.press("escape", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).command_palette.as_ref().unwrap().query.is_empty());
        let help = guide(view.read(cx), w, cx);
        assert_eq!(help.title(), view.read(cx).l10n().palette_title());
        check_keys(&help, &["Enter"], &["Ctrl+S"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(view.read(cx).reader_view.is_some());
    });
}

#[gpui_kit::test]
fn ctrl_help_esc_closes_pinned_help_before_the_search_or_form(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-pinned");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Text);
    interact(cx, window, |w, cx| {
        w.input("main", cx);
        view.update(cx, |state, cx| state.toggle_keybind_overlay(cx));
    });
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(!view.read(cx).keybind_overlay_open);
        assert_eq!(view.read(cx).search_input.read(cx).value().as_ref(), "main");
        w.press("escape", cx);
        w.press("ctrl-shift-a", cx);
        w.input("keep this text", cx);
        view.update(cx, |state, cx| state.toggle_keybind_overlay(cx));
    });
    interact(cx, window, |w, cx| {
        let state = view.read(cx);
        let help = guide(state, w, cx);
        assert_eq!(help.title(), state.l10n().new_text_label(state.app.category));
        check_keys(&help, &["Enter", "Ctrl+Enter / Ctrl+S"], &["Ctrl+D", "Ctrl+E", "Ctrl+B"]);
        w.press("escape", cx);
        let state = view.read(cx);
        assert!(!state.keybind_overlay_open);
        assert!(state.pending_discard.is_none());
        assert!(state.draft_changed(cx));
    });
}

pub(crate) fn small_bmp() -> [u8; 102] {
    let mut bmp = [0u8; 102];
    bmp[..2].copy_from_slice(b"BM");
    for (offset, value) in [(2, 102u32), (10, 54), (14, 40), (18, 4), (22, 4)] {
        bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bmp[26] = 1;
    bmp[28] = 24;
    bmp
}

#[gpui_kit::test]
fn edit_buttons_and_shortcuts_agree_when_auto_paste_is_off(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("edit-copy");
    record_test_clip(&Store::open_default().unwrap(), "copy this");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-e", cx);
        view.update(cx, |state, cx| {
            for auto in [true, false] {
                state.app.config.features.auto_paste = auto;
                let help = guide(state, w, cx);
                let t = state.l10n();
                let save = state.save_edit_label();
                assert_eq!(save == t.save_and_paste_btn(), auto);
                assert_eq!(label(&help, "Ctrl+S"), save);
                assert_eq!(label(&help, "Ctrl+Enter"), state.paste_once_label());
                assert_eq!(label(&help, "Ctrl+Alt+S"), t.save_only());
                assert_eq!(label(&help, "Ctrl+Shift+I"), t.insert_history());
            }
        });
    });
}

#[gpui_kit::test]
fn ctrl_help_in_image_edit_matches_the_actual_tool_keys(cx: &mut TestAppContext) {
    use crate::ImageEditTool;
    let _env = TempKopipeEnv::new("help-edit-image");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Files);
    interact(cx, window, |_, cx| {
        view.update(cx, |state, cx| {
            fixture(state);
            state.app.recent_files[0].is_image = true;
            state.app.recent_files[0].path = state.image_preview_path(&state.app.items[2]).unwrap();
            cx.notify();
        })
    });
    interact(cx, window, |w, cx| w.press("ctrl-e", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        check_keys(
            &guide(view.read(cx), w, cx),
            &["1", "2", "3", "4", "5", "Ctrl+Enter", "Ctrl+S"],
            &["Ctrl+D", "Ctrl+B", "Ctrl+Shift+E"],
        );
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        for (key, tool) in [
            ("2", ImageEditTool::Highlight),
            ("3", ImageEditTool::Mosaic),
            ("4", ImageEditTool::Arrow),
            ("1", ImageEditTool::Crop),
            ("5", ImageEditTool::Text),
        ] {
            w.press(key, cx);
            let RightPaneMode::InlineImageEdit(editor) = &view.read(cx).right_mode else {
                panic!("image editor not open")
            };
            assert_eq!(editor.tool, tool);
            assert!(view.read(cx).app.query.is_empty());
        }
        w.input("OK12", cx);
        let label = view.read_with(cx, |state, cx| {
            let RightPaneMode::InlineImageEdit(editor) = &state.right_mode else {
                panic!("image editor not open")
            };
            assert_eq!(editor.tool, ImageEditTool::Text);
            editor.text_input.as_ref().unwrap().read(cx).value().to_string()
        });
        assert_eq!(label, "OK12");
        view.update(cx, |state, cx| {
            let RightPaneMode::InlineImageEdit(editor) = &mut state.right_mode else {
                panic!("image editor not open")
            };
            editor.add_text(0.5, 0.5, label);
            assert_eq!(editor.ops.len(), 1);
            editor.undo();
            w.focus(&state.image_focus, cx);
            cx.notify();
        });
        check_keys(&guide(view.read(cx), w, cx), &[], &["Ctrl+Z"]);
        view.update(cx, |state, cx| {
            let RightPaneMode::InlineImageEdit(editor) = &mut state.right_mode else { unreachable!() };
            editor.push_op(kopipe_core::ImageEditOp::ResizePercent(50));
            cx.notify();
        });
        check_keys(&guide(view.read(cx), w, cx), &["Ctrl+Z"], &[]);
        w.press("ctrl-z", cx);
        check_keys(&guide(view.read(cx), w, cx), &[], &["Ctrl+Z"]);
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

#[gpui_kit::test]
fn ctrl_help_distinguishes_bundle_fields_picker_review_and_discard(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-bundle");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    let verify = |cx: &mut TestAppContext, present: &[&str], absent: &[&str]| {
        hold_ctrl(cx, window, &view);
        interact(cx, window, |w, cx| {
            let state = view.read(cx);
            let bundle = state.bundle_view.as_ref().unwrap().read(cx);
            let help = bundle.keyboard_help(w, cx);
            assert_eq!(state.last_help_title, Some(help.title()));
            check_keys(&help, present, absent);
            check_keys(&help, &["Esc"], &["Ctrl+B", "Ctrl+O", "Ctrl+D"]);
        });
        release_ctrl(cx, window, &view);
    };
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    verify(cx, &["Ctrl+Shift+I", "Ctrl+S", "Ctrl+Enter"], &["Ctrl+Shift+Enter", "Del / Backspace"]);
    interact(cx, window, |w, cx| {
        w.input("draft", cx);
        w.press("shift-tab", cx);
    });
    verify(cx, &["Del / Backspace", "Ctrl+Shift+I"], &["Ctrl+Shift+Enter"]);
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-i", cx);
        w.input("kensaku", cx);
    });
    verify(cx, &["Enter", "Shift+Enter"], &["Ctrl+S", "Ctrl+Enter"]);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        w.press("ctrl-enter", cx);
    });
    verify(cx, &["Ctrl+Shift+Enter"], &["Ctrl+S", "Ctrl+Shift+I", "Ctrl+Alt+Enter", "I"]);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        w.press("escape", cx);
    });
    verify(cx, &["Ctrl+Shift+Enter"], &["Ctrl+S", "Ctrl+Shift+I"]);
    assert!(store.find_bundles("", true).unwrap().is_empty());
}

#[gpui_kit::test]
fn ctrl_help_follows_settings_locales_and_snippet_field_focus(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-forms");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, window, |w, cx| w.press("ctrl-,", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            for (lang, title) in [("en", "Settings"), ("ja", "設定"), ("zh", "设置"), ("ko", "설정")] {
                state.settings_draft.ui.language = lang.into();
                let help = guide(state, w, cx);
                assert_eq!(help.title(), title);
                check_keys(&help, &["Ctrl+1–7", "Ctrl+S", "Enter"], &["Ctrl+D", "Ctrl+B", "Space", "Ctrl+O"]);
            }
        })
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        view.update(cx, |state, cx| {
            state.app.config.ui.language = "ja".into();
            state.app.snippets.snippets[0].body = "{{name}} {{day|Tue|Fri}}".into();
            cx.notify();
        });
        w.press("shift-enter", cx);
    });
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        let help = guide(view.read(cx), w, cx);
        assert!(label(&help, "Enter").contains("コピー"));
        check_keys(&help, &["Tab / Shift+Tab"], &["← → / ↑ ↓", "Ctrl+D", "Ctrl+B"]);
    });
    release_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| w.press("tab", cx));
    hold_ctrl(cx, window, &view);
    interact(cx, window, |w, cx| {
        check_keys(&guide(view.read(cx), w, cx), &["← → / ↑ ↓", "Enter"], &["Ctrl+D"]);
    });
    release_ctrl(cx, window, &view);
}

#[gpui_kit::test]
fn ctrl_help_honors_copy_only_approval_and_missing_images(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("help-copy");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            fixture(state);
            state.app.config.features.auto_paste = false;
            for tab in CategoryTab::ALL {
                state.app.category = tab;
                let help = guide(state, w, cx);
                let enter = label(&help, "Enter");
                assert!(enter.contains("コピー"), "{tab:?} {enter}");
                assert!(label(&help, "Alt+V").contains("コピー"));
                if tab == CategoryTab::Files {
                    assert!(enter.contains("URI"));
                    assert!(label(&help, "Shift+Enter").contains("パス"));
                }
            }
            state.app.category = CategoryTab::Images;
            state.app.items[2].blob_hash = Some("b".repeat(64));
            check_keys(&guide(state, w, cx), &[], &["Ctrl+R", "Ctrl+E", "Ctrl+Shift+S"]);
            state.pending_approval = Some(SecretApprovalPrompt {
                request_id: "request".into(),
                secret_id: Ulid::new(),
                secret_label: "test".into(),
                masked_preview: "***".into(),
                requester: "local".into(),
                reason: None,
                close_after: false,
            });
            for tab in [CategoryTab::All, CategoryTab::Secrets, CategoryTab::Trash] {
                state.app.category = tab;
                check_keys(&guide(state, w, cx), &[], &["Ctrl+D", "Ctrl+B", "Ctrl+Shift+B", "Ctrl+Enter"]);
            }
        })
    });
}
