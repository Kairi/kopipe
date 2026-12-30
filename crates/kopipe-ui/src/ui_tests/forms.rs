use super::*;
use gpui_kit::Focusable;

#[gpui_kit::test]
fn vault_masks_the_value_and_preserves_exact_input(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("vault-entry");
    let store = Store::open_default().unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        window.press("ctrl-shift-a", cx);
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
        let id = view.read(cx).app.secrets[0].id;
        let item = store.get_secret_item(id).unwrap().unwrap();
        assert_eq!(item.label, "Test label");
        assert_eq!(item.secret_value, "  test value  ");
        assert_eq!(store.history_count().unwrap(), 0);
    });
}

#[gpui_kit::test]
fn saved_secret_is_selected_even_if_an_older_label_was_filtered(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("vault-filter");
    let store = Store::open_default().unwrap();
    store.record_secret("Previous".into(), "manual".into(), "older".into(), None, 0).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, win, |w, cx| w.input("previous", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.input("Today", cx);
        w.press("tab", cx);
        w.input("fresh", cx);
        w.press("ctrl-enter", cx);
    });
    view.read_with(cx, |state, _| {
        let selected = state.app.visible_secrets()[state.app.selected_idx];
        assert_eq!(selected.label, "Today");
        assert_eq!(store.get_secret_item(selected.id).unwrap().unwrap().secret_value, "fresh");
        assert!(state.app.query.is_empty());
        assert!(state.app.picked.is_empty());
    });
}

#[gpui_kit::test]
fn paste_later_ignores_app_scope_and_preserves_it_for_history(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("later-scope");
    let store = Store::open_default().unwrap();
    let note = store.record_manual_text("kopipe-ui", "draft".into()).unwrap().0;
    record_test_clip(&store, "terminal text");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.app.scope = crate::SearchScope::CurrentApp;
            state.app.target_window = Some(WindowContext {
                address: None, app_class: "Mail".into(), title: String::new(),
            });
        });
        assert_eq!(view.read(cx).app.visible_len(), 0);
        w.press("ctrl-shift-l", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-f", cx);
        w.press("ctrl-e", cx);
        w.input(" updated", cx);
        w.press("ctrl-alt-s", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.press("ctrl-1", cx);
        assert_eq!(view.read(cx).app.visible_len(), 0);
        w.press("ctrl-f", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
    });
    let row = store.get_history_item(note.id).unwrap().unwrap();
    assert!(row.paste_later);
    assert_eq!(row.text_content.as_deref(), Some("draft updated"));
}

#[gpui_kit::test]
fn later_is_a_separate_list_with_shared_search_and_no_clipboard_write(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("later");
    let store = Store::open_default().unwrap();
    let clip = record_test_clip(&store, "agenda copied");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("unchanged".into()));
        w.press("ctrl-shift-a", cx);
        w.input("agenda 後で貼る", cx);
        w.press("ctrl-s", cx);
    });
    interact(cx, win, |w, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.category.as_str(), "later");
        assert_eq!(state.app.visible_len(), 1);
        assert_eq!(state.app.visible_history()[0].text_content.as_deref(), Some("agenda 後で貼る"));
        assert_eq!(state.app.builtin_context().clipboard, "agenda copied");
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("unchanged"));
        w.press("ctrl-1", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        assert_eq!(view.read(cx).app.visible_history()[0].id, clip.id);
        w.input("agenda", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_len(), 2);
        w.press("ctrl-shift-l", cx);
        assert_eq!(view.read(cx).app.category.as_str(), "later");
        assert_eq!(view.read(cx).app.visible_len(), 1);
        assert_eq!(view.read(cx).app.query, "agenda");
        w.press("ctrl-6", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Timeline);
        assert_eq!(view.read(cx).app.visible_timeline().len(), 1);
    });
}

#[gpui_kit::test]
fn saved_history_is_selected_through_filters_and_late_ranking(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("history-filter");
    let store = Store::open_default().unwrap();
    let old = record_test_clip(&store, "Previous");
    store.toggle_pin(old.id).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Pinned);
    for (text, query) in [("Fresh sample", ""), ("Previous result", "previous")] {
        interact(cx, win, |w, cx| {
            w.press("ctrl-2", cx);
            w.input("previous", cx);
        });
        interact(cx, win, |w, cx| {
            assert_eq!(view.read(cx).app.visible_history()[0].id, old.id);
            w.press("ctrl-shift-a", cx);
            let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
                panic!("history form missing");
            };
            body_input.clone().update(cx, |input, cx| input.set_value(text, w, cx));
            w.press("ctrl-s", cx);
        });
        view.read_with(cx, |state, _| {
            let selected = state.app.visible_history()[state.app.selected_idx];
            assert_eq!(selected.text_content.as_deref(), Some(text));
            assert_eq!(state.app.query, query);
            assert!(state.app.picked.is_empty());
        });
    }
}

#[gpui_kit::test]
fn saving_before_startup_finishes_keeps_the_new_match_selected(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("save-startup");
    let store = Store::open_default().unwrap();
    let old = record_test_clip(&store, "Agenda");
    store.toggle_pin(old.id).unwrap();
    let (win, view) = open_loading_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            assert!(!state.app.history_loaded);
            state.set_search_query_text("Agenda".into(), w, cx);
            state.open_new_history_form(w, cx);
            let RightPaneMode::NewHistoryForm { body_input, .. } = &state.right_mode else {
                panic!("history form missing");
            };
            body_input.update(cx, |input, cx| input.set_value("Agenda today", w, cx));
            state.save_new_history_form(w, cx);
        });
    });
    view.read_with(cx, |state, _| {
        assert!(state.app.history_loaded);
        assert_eq!(state.app.query, "Agenda");
        let rows = state.app.visible_history();
        assert_eq!(state.app.category, CategoryTab::Later);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[state.app.selected_idx].text_content.as_deref(), Some("Agenda today"));
        assert_eq!(state.app.items.len(), 2);
    });
}

#[gpui_kit::test]
fn temporary_save_destination_keeps_custom_tabs_and_paste_target(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("save-hidden");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.app.config.ui.tabs = vec!["links".into()];
            state.app.scope = crate::SearchScope::CurrentApp;
            state.app.target_window = Some(WindowContext {
                address: None,
                app_class: "editor".into(),
                title: String::new(),
            });
        });
        w.press("ctrl-shift-a", cx);
        w.input("Agenda", cx);
        w.press("ctrl-shift-l", cx);
        assert!(view.read(cx).pending_discard.is_none(), "hidden tabs must leave the draft alone");
        w.press("ctrl-s", cx);
    });
    interact(cx, win, |w, cx| {
        let state = view.read(cx);
        assert_eq!(state.app.visible_tabs(), [CategoryTab::Links, CategoryTab::Later]);
        assert_eq!(state.app.visible_history()[state.app.selected_idx].text_content.as_deref(), Some("Agenda"));
        assert_eq!(state.app.target_window.as_ref().unwrap().app_class, "editor");
        w.press("tab", cx);
        assert_eq!(view.read(cx).app.visible_tabs(), [CategoryTab::Links]);
        assert_eq!(view.read(cx).app.category, CategoryTab::Links);
    });
}

#[gpui_kit::test]
fn reader_never_keeps_a_temporary_reveal(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("vault-reader");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, handle, |window, cx| {
        let secret = view.read(cx).app.secrets[0].clone();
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
    record_test_clip(&store, "Hello");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, handle, |window, cx| {
        window.activate_window();
        window.press("ctrl-shift-a", cx);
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
        window.press("ctrl-shift-i", cx);
        window.input("hello", cx);
        window.press("enter", cx);
    });
    interact(cx, handle, |window, cx| {
        window.input(" {{name}}", cx);
        window.press("ctrl-s", cx);
        let saved = store.list_snippets("").unwrap().snippets;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title, "Greeting");
        assert_eq!(saved[0].body, "Hello {{name}}");
    });
}

#[gpui_kit::test]
fn snippet_keyword_cycles_after_body_filters_and_survives_edit(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("keyword");
    let store = Store::open_default().unwrap();
    store.upsert_snippet(None, None, "Other".into(), ";sig".into(), None).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.input("Signature", cx);
        w.press("tab", cx);
        w.input("Regards {{date:+1d}} {{uuid}}", cx);
        w.press("tab", cx);
        let RightPaneMode::NewSnippetForm { keyword_input, .. } = &view.read(cx).right_mode else { panic!() };
        assert!(keyword_input.focus_handle(cx).is_focused(w));
        w.input(" ;Sig ", cx);
        w.press("ctrl-s", cx);
        w.input(";si", cx);
    });
    interact(cx, win, |w, cx| {
        let rows = view.read(cx).app.visible_snippets();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].shortcut_keyword.as_deref(), Some("Sig"));
        let id = rows[0].id;
        w.press("ctrl-e", cx);
        let RightPaneMode::NewSnippetForm { keyword_input, body_input, .. } = &view.read(cx).right_mode else { panic!() };
        assert_eq!(keyword_input.read(cx).value().as_ref(), "Sig");
        let body = body_input.clone();
        body.update(cx, |input, cx| input.set_value("Updated", w, cx));
        w.press("ctrl-enter", cx);
        let saved = store.list_snippets(";SIG").unwrap().snippets;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, id);
        assert_eq!(saved[0].body, "Updated");
        assert_eq!(store.list_snippets("").unwrap().snippets.len(), 2);
        w.click("snip-edit-btn", cx);
        w.press("shift-tab", cx);
        w.press("shift-tab", cx);
        w.input("x", cx);
        w.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_some());
    });
}

#[gpui_kit::test]
fn enter_after_saving_opens_the_new_snippet_even_under_a_filter(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("snip-save");
    let store = Store::open_default().unwrap();
    let popular = store
        .upsert_snippet(None, None, "Greeting".into(), "Legacy {{old}}".into(), None)
        .unwrap();
    store.mark_snippet_used(popular.id).unwrap();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    for (query, body, remaining) in [
        ("Greeting", "Hello {{name}}", "Greeting"),
        ("Legacy", "Hi {{person}}", ""),
    ] {
        interact(cx, handle, |window, cx| window.input(query, cx));
        interact(cx, handle, |window, cx| {
            assert_eq!(view.read(cx).app.query, query);
            window.press("ctrl-shift-a", cx);
            window.input("Greeting", cx);
            window.press("tab", cx);
            window.input(body, cx);
            window.press("ctrl-s", cx);
        });
        interact(cx, handle, |window, cx| {
            window.press("enter", cx);
            let Some(kopipe_app::Draft { kind: kopipe_app::DraftKind::Fields { snippet, .. }, .. }) = &view.read(cx).app.draft
            else {
                panic!("Enter did not open the saved snippet");
            };
            assert_eq!(snippet.body, body);
            assert_eq!(view.read(cx).app.query, remaining);
        });
        interact(cx, handle, |window, cx| {
            window.press("escape", cx);
            assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
            if !remaining.is_empty() {
                window.press("escape", cx);
            }
        });
    }
}

#[gpui_kit::test]
fn snippet_choices_follow_tab_order_and_keep_text_cursor_keys(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("snip-keys");
    Store::open_default()
        .unwrap()
        .upsert_snippet(
            None,
            None,
            "Deploy".into(),
            "{{env|dev|staging|prod}} {{name}} {{region|east|west}}".into(),
            None,
        )
        .unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, handle, |window, cx| {
        window.press("enter", cx);
        window.press("right", cx);
        assert_eq!(
            view.read(cx).collect_snippet_form_values(cx)["env"],
            "staging"
        );
        window.press("tab", cx);
        window.input("Aa", cx);
        window.press("left", cx);
        window.input("d", cx);
        window.press("tab", cx);
        window.press("down", cx);
        window.press("tab", cx);
        window.press("left", cx);
        window.press("shift-tab", cx);
        window.press("up", cx);
        window.press("left", cx);
        let values = view.read(cx).collect_snippet_form_values(cx);
        assert_eq!(values["env"], "dev");
        assert_eq!(values["name"], "Ada");
        assert_eq!(values["region"], "west");
    });
}

#[gpui_kit::test]
fn choice_only_snippet_can_resume_submit_and_discard_by_keyboard(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("snip-esc");
    Store::open_default()
        .unwrap()
        .upsert_snippet(None, None, "Size".into(), "{{size|S|M|L}}".into(), None)
        .unwrap();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, handle, |window, cx| {
        view.update(cx, |state, _| state.app.config.ui.language = "en".into());
        window.press("enter", cx);
        window.press("left", cx);
        assert_eq!(view.read(cx).collect_snippet_form_values(cx)["size"], "L");
        window.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_some());
        window.press("escape", cx);
        window.press("up", cx);
        assert_eq!(view.read(cx).collect_snippet_form_values(cx)["size"], "M");
        window.press("enter", cx);
        // Headless tests lock the clipboard. Enter should attempt the paste and allow retry.
        assert_eq!(
            view.read(cx).toast.as_deref(),
            Some("Couldn't copy. Try again.")
        );
        window.press("escape", cx);
        window.press("ctrl-shift-d", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert!(
            view.read(cx)
                .search_input
                .focus_handle(cx)
                .is_focused(window)
        );
    });
}

#[gpui_kit::test]
fn tab_keeps_the_active_snippet_field_visible(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("snip-scroll");
    Store::open_default()
        .unwrap()
        .upsert_snippet(
            None,
            None,
            "Travel".into(),
            "{{day|Mon|Tue}} {{a}} {{b}} {{c}} {{d}} {{e}} {{f}} {{g}} {{h}} {{trip|air|rail}}"
                .into(),
            None,
        )
        .unwrap();
    let (handle, _) = open_window_at_size(
        cx,
        CategoryTab::Snippets,
        640.,
        420.,
    );
    cx.run_until_parked();
    interact(cx, handle, |window, cx| {
        window.press("enter", cx);
        for (key, field) in [("shift-tab", 9usize), ("tab", 0)] {
            window.press(key, cx);
            let bounds = window.find(("snippet-choice", field)).bounds();
            let pane = window.find("snippet-fields").bounds();
            assert!(
                bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom(),
                "{bounds:?} outside {pane:?}"
            );
            assert!(pane.bottom() < window.viewport_size().height);
        }
    });
}

#[gpui_kit::test]
fn sample_is_an_editable_draft_until_confirmed(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("sample-draft");
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, handle, |window, cx| {
        window.click("first-sample", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("sample draft missing");
        };
        let sample = body_input.read(cx).value().to_string();
        assert!(!sample.is_empty());
        window.press("escape", cx);
        assert!(view.read(cx).app.visible_history().is_empty());
        window.click("first-sample", cx);
        window.press("ctrl-enter", cx);
        let rows = view.read(cx).app.visible_history();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text_content.as_deref(), Some(sample.as_str()));
    });
}
