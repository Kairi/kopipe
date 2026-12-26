use super::*;
use crate::ImageEditorState;
use kopipe_core::KopipeConfig;

fn export_dir_files() -> usize {
    std::fs::read_dir(KopipeConfig::default().ui.resolved_export_dir()).map_or(0, |dir| dir.count())
}

#[gpui_kit::test]
fn a_config_with_a_typo_is_never_replaced_by_defaults(cx: &mut TestAppContext) {
    use crate::command_palette::PaletteCommandId;

    let _env = TempKopipeEnv::new("broken-config");
    let path = kopipe_core::default_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let broken = "[privacy]\nexcluded_apps = [\"bank\"\n";
    std::fs::write(&path, broken).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let failed = state.l10n().pick("Settings not saved", "設定を保存できません", "设置未保存", "설정을 저장하지 못했습니다");
            for command in [
                PaletteCommandId::AdjustFontSize(1),
                PaletteCommandId::ResetFontSize,
                PaletteCommandId::SetWindowSize(820, 540),
                PaletteCommandId::SetLanguage("en"),
            ] {
                state.toast = None;
                state.execute_palette_command(command, w, cx);
                assert!(state.toast.as_deref().is_some_and(|toast| toast.starts_with(failed)
                    || toast.starts_with("Settings not saved")), "{:?}", state.toast);
            }
            state.save_settings_draft(w, cx);
            assert!(state.settings_status.is_some());
        });
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);

    std::fs::remove_file(&path).unwrap();
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| state.execute_palette_command(PaletteCommandId::AdjustFontSize(1), w, cx));
    });
    assert!(KopipeConfig::load().unwrap().ui.font_size > KopipeConfig::default().ui.font_size);
}

#[gpui_kit::test]
fn image_exports_never_overwrite_and_escape_asks_before_dropping_edits(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("image-edits");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let mut editor = ImageEditorState::from_bytes(keybind_help::small_bmp().to_vec()).unwrap();
            editor.set_export_format(kopipe_core::ImageExportFormat::Jpeg);
            state.right_mode = RightPaneMode::InlineImageEdit(editor);
            w.focus(&state.image_focus, cx);
            state.save_current_to_file(cx);
            let RightPaneMode::InlineImageEdit(editor) = &mut state.right_mode else { unreachable!() };
            editor.push_op(kopipe_core::ImageEditOp::ResizePercent(50));
            state.save_current_to_file(cx);
            assert!(state.toast.as_deref().unwrap().ends_with(".jpg"), "{:?}", state.toast);
            cx.notify();
        });
        assert_eq!(export_dir_files(), 2);
        w.render_frame(cx);
        w.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_some());
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineImageEdit(_)));
        w.render_frame(cx);
        w.press("ctrl-shift-d", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

/// Runs `script` as the external editor on a clip with an unsaved inline edit,
/// then waits for the request to reopen the popup.
#[cfg(unix)]
fn edit_externally(cx: &mut TestAppContext, env: &TempKopipeEnv, script: &str, resident: bool) -> HistoryItem {
    use kopipe_ipc::{UiResponse, bind_ui_listener, default_ui_socket_path, handle_ui_connection};

    let store = Store::open_default().unwrap();
    let item = record_test_clip(&store, "before");
    let editor = env.root.join("editor.sh");
    std::fs::write(&editor, script).unwrap();
    // SAFETY: TempKopipeEnv holds ENV_LOCK and restores VISUAL.
    unsafe { std::env::set_var("VISUAL", format!("sh {}", editor.display())) };

    let ui = bind_ui_listener(&default_ui_socket_path()).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.resident = resident);
        w.press("ctrl-e", cx);
        w.input(" and after", cx);
    });
    cx.update_window(win.into(), |_, w, cx| w.press("ctrl-shift-e", cx)).unwrap();
    assert!(!cx.update(|cx| cx.windows().contains(&win.into())), "the editor did not open");
    handle_ui_connection(ui.accept().unwrap(), |_| UiResponse::Ok).unwrap();
    cx.run_until_parked();
    store.get_history_item(item.id).unwrap().unwrap()
}

#[cfg(unix)]
#[gpui_kit::test]
fn external_editor_imports_each_save_before_exit_and_keeps_the_same_clip(cx: &mut TestAppContext) {
    use kopipe_ipc::{UiResponse, bind_ui_listener, default_ui_socket_path, handle_ui_connection};
    let env = TempKopipeEnv::new("external-live");
    let store = Store::open_default().unwrap();
    let id = record_test_clip(&store, "before").id;
    let script = env.root.join("test editor.sh");
    std::fs::write(&script, r#"
        test -z "$1" || exit 1
        printf 'first save' > "$2.new" && mv "$2.new" "$2"
        i=0
        while test "$i" -lt 300; do
            test -f "$HOME/seen" && break
            i=$((i + 1))
            sleep 0.01
        done
        printf 'second save' > "$2"
    "#).unwrap();
    // SAFETY: TempKopipeEnv serializes and restores VISUAL.
    unsafe { std::env::set_var("VISUAL", format!("sh '{}' ''", script.display())) };
    let ui = bind_ui_listener(&default_ui_socket_path()).unwrap();
    let (win, _) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, w, cx| {
        w.render_frame(cx);
        w.press("ctrl-shift-e", cx);
    }).unwrap();
    assert!(!cx.update(|cx| cx.windows().contains(&win.into())), "the editor did not open");
    let reopened = std::thread::spawn(move || {
        handle_ui_connection(ui.accept().unwrap(), |_| UiResponse::Ok).unwrap();
    });
    let read = || store.get_history_item(id).unwrap().unwrap().text_content.unwrap();
    let start = std::time::Instant::now();
    while read() == "before" && start.elapsed().as_secs() < 2 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let first = read();
    std::fs::write(env.root.join("seen"), "").unwrap();
    reopened.join().unwrap();
    assert_eq!(first, "first save");
    assert_eq!(read(), "second save");
    assert_eq!(store.history_count().unwrap(), 1);
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_the_external_editor_unchanged_keeps_inline_edits(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("external-unchanged");
    for resident in [true, false] {
        let item = edit_externally(cx, &env, "exit 0", resident);
        assert_eq!(item.text_content.as_deref(), Some("before and after"));
        let _ = std::fs::remove_file(kopipe_ipc::default_ui_socket_path());
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_external_edit_that_cannot_be_saved_stays_in_its_file(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("external-refused");
    for (script, kept, resident) in [
        ("printf 'sk-test-1234567890abcdef1234567890' > \"$1\"", "sk-test-1234567890abcdef1234567890", true),
        ("exit 1", "before and after", false),
    ] {
        let item = edit_externally(cx, &env, script, resident);
        assert_eq!(item.text_content.as_deref(), Some("before"));
        let _ = std::fs::remove_file(kopipe_ipc::default_ui_socket_path());

        let notice = kopipe_core::default_data_dir().join("unsaved-edit");
        let message = std::fs::read_to_string(&notice).expect("recover even if the previous process exited");
        assert!(!message.contains(kept));
        let (_, view) = open_test_kopipe_window(cx, CategoryTab::All);
        let toast = view.read_with(cx, |state, _| state.toast.clone()).expect("the next popup reports the file");
        assert_eq!(message, toast);
        assert!(!notice.exists());
        let path = PathBuf::from(&toast[toast.find(std::env::temp_dir().to_str().unwrap()).unwrap()..]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), kept);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }
}
