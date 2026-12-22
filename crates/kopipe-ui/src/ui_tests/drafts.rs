use super::*;

#[gpui_kit::test]
fn escape_preserves_typed_text_until_explicit_discard(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("history-draft");
    let store = Store::open_default().unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, w, cx| {
        w.render_frame(cx);
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        w.input("作業中", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("missing new history form")
        };
        assert_eq!(body_input.read(cx).value().to_string(), "作業中");
        w.press("escape", cx);
        assert!(
            matches!(
                view.read(cx).right_mode,
                RightPaneMode::NewHistoryForm { .. }
            ),
            "Esc discarded the typed history draft"
        );
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        w.input("のメモ", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("cancel should return to the editor")
        };
        assert_eq!(body_input.read(cx).value().to_string(), "作業中のメモ");
        w.press("escape", cx);
        w.render_frame(cx);
        w.press("ctrl-shift-d", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(store.history_count().unwrap(), 0);
    })
    .unwrap();
}

#[gpui_kit::test]
fn changing_forms_or_tabs_only_continues_after_discard(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("switch-draft");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        w.input("private note", cx);
        for action in ["new-hist-cancel", "switch-new-snip", "switch-new-sec"] {
            w.click(action, cx);
            w.render_frame(cx);
            assert_eq!(view.read(cx).category, CategoryTab::All);
            w.click("draft-keep", cx);
            w.render_frame(cx);
            let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
                panic!("lost history form after {action}");
            };
            assert_eq!(body_input.read(cx).value().to_string(), "private note");
        }
        w.click("switch-new-snip", cx);
        w.render_frame(cx);
        w.click("draft-discard", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Snippets);
        let RightPaneMode::NewSnippetForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("missing snippet form");
        };
        assert_eq!(body_input.read(cx).value().to_string(), "");
        w.input("タイトル", cx);
        w.press("ctrl-=", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Snippets);
        w.press("ctrl-shift-d", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

#[gpui_kit::test]
fn vault_value_survives_close_attempts_without_persistence(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("vault-draft");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        let RightPaneMode::NewSecretForm { value_input, .. } = &view.read(cx).right_mode else {
            panic!("missing vault form");
        };
        value_input
            .clone()
            .update(cx, |state, cx| state.set_value("unsaved", w, cx));
        view.update(cx, |state, cx| {
            assert!(!state.allow_popup_close(w, cx));
            assert!(!state.allow_popup_close(w, cx));
        });
        w.render_frame(cx);
        w.press("enter", cx);
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        let RightPaneMode::NewSecretForm { value_input, .. } = &view.read(cx).right_mode else {
            panic!("lost vault form");
        };
        assert_eq!(value_input.read(cx).value().to_string(), "unsaved");
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("draft-discard", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
    assert!(
        Store::open_default()
            .unwrap()
            .list_secrets("")
            .unwrap()
            .is_empty()
    );
}

#[gpui_kit::test]
fn only_real_edits_prompt_on_prefilled_text(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("prefilled-draft");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "original");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("original", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.render_frame(cx);
        w.press("ctrl-e", cx);
        w.render_frame(cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing text editor");
        };
        let editor = editor.clone();
        editor.update(cx, |state, cx| state.set_value("", w, cx));
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("draft-keep", cx);
        w.render_frame(cx);
        assert_eq!(editor.read(cx).value().to_string(), "");
        editor.update(cx, |state, cx| state.set_value("original", w, cx));
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

#[gpui_kit::test]
fn snippet_variables_survive_palette_changes_and_row_activation(cx: &mut TestAppContext) {
    use crate::command_palette::PaletteCommandId;
    let env = TempKopipeEnv::new("variables-draft");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        w.press("enter", cx);
        w.render_frame(cx);
        w.input("Ada", cx);
        view.update(cx, |state, cx| {
            assert_eq!(state.collect_snippet_form_values(cx)["name"], "Ada");
            state.activate_index(0, kopipe_core::PasteStrategy::Auto, w, cx);
            assert_eq!(state.collect_snippet_form_values(cx)["name"], "Ada");
            state.execute_palette_command(PaletteCommandId::NewHistoryRecord, w, cx);
        });
        w.render_frame(cx);
        w.click("draft-keep", cx);
        assert_eq!(view.read(cx).collect_snippet_form_values(cx)["name"], "Ada");
    });
}
