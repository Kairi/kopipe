use super::*;
use gpui_kit::Focusable;

#[gpui_kit::test]
fn vault_masks_the_value_and_preserves_exact_input(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("vault-entry");
    let store = Store::open_default().unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        window.press("ctrl-shift-a", cx);
        window.render_frame(cx);
        let RightPaneMode::NewSecretForm {
            label_input,
            value_input,
        } = &view.read(cx).right_mode
        else {
            panic!("Vault form missing");
        };
        let label = label_input.clone();
        let value = value_input.clone();
        assert!(label.focus_handle(cx).is_focused(window));
        window.input("Test label", cx);
        window.press("ctrl-s", cx);
        assert!(
            view.read(cx).toast.is_some(),
            "explain the missing secret value"
        );
        assert!(value.focus_handle(cx).is_focused(window));
        window.press("shift-tab", cx);
        window.press("tab", cx);
        assert!(
            value.focus_handle(cx).is_focused(window),
            "Tab must enter the hidden field"
        );
        assert!(value.read(cx).presentation().is_masked());
        window.input("  test value  ", cx);
        window.press("shift-tab", cx);
        assert!(label.focus_handle(cx).is_focused(window));
        window.press("ctrl-enter", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        let id = view.read(cx).secrets[0].id;
        let item = store.get_secret_item(id).unwrap().unwrap();
        assert_eq!(item.label, "Test label");
        assert_eq!(item.secret_value, "  test value  ");
        assert_eq!(store.history_count().unwrap(), 0);
    });
}

#[gpui_kit::test]
fn reader_never_keeps_a_temporary_reveal(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("vault-reader");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        let secret = view.read(cx).secrets[0].clone();
        view.update(cx, |state, _| {
            state.revealed_secret = Some((secret.id, "private test value".into()));
        });
        window.press("ctrl-r", cx);
        let state = view.read(cx);
        assert_eq!(
            state.reader_view.as_ref().unwrap().text,
            secret.masked_preview
        );
        assert!(state.revealed_secret.is_none());
    });
}

#[gpui_kit::test]
fn snippets_can_be_composed_with_tab_and_saved_from_the_body(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("snippet-entry");
    let store = Store::open_default().unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, handle, |window, cx| {
        window.press("ctrl-shift-a", cx);
        window.render_frame(cx);
        let RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
            ..
        } = &view.read(cx).right_mode
        else {
            panic!("Snippet form missing");
        };
        let folder = folder_input.clone();
        let title = title_input.clone();
        let body = body_input.clone();
        assert!(title.focus_handle(cx).is_focused(window));
        window.press("ctrl-enter", cx);
        assert!(view.read(cx).toast.is_some(), "explain the missing title");
        window.input("Greeting", cx);
        window.press("shift-tab", cx);
        assert!(folder.focus_handle(cx).is_focused(window));
        window.press("tab", cx);
        window.press("tab", cx);
        assert!(body.focus_handle(cx).is_focused(window));
        window.input("Hello {{name}}", cx);
        window.press("ctrl-s", cx);
        let saved = store.list_snippets("").unwrap().snippets;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title, "Greeting");
        assert_eq!(saved[0].body, "Hello {{name}}");
    });
}
