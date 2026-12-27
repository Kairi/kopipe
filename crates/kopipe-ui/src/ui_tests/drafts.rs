use super::*;

#[gpui_kit::test]
fn popup_close_commands_ask_before_losing_a_new_note(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;

    let _env = TempKopipeEnv::new("close-note");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(win.into(), &view));
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.input("Keep this text", cx);
    });
    for cmd in [UiCommand::Close, UiCommand::Toggle { details: true }, UiCommand::Quit] {
        cx.update(|cx| assert!(dispatch(&mut active, cmd, std::time::Instant::now(), cx).is_none()));
        interact(cx, win, |w, cx| {
            assert!(w.try_find("draft-keep").is_some(), "missing discard prompt");
            w.press("escape", cx);
            let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else { panic!() };
            assert_eq!(body_input.read(cx).value().as_ref(), "Keep this text");
        });
    }
}

#[gpui_kit::test]
fn unsaved_badge_follows_undo_and_save_only_keeps_the_clipboard(cx: &mut TestAppContext) {
    use gpui_kit::{ClipboardItem, Focusable};
    let _env = TempKopipeEnv::new("save-only");
    let store = Store::open_default().unwrap();
    let clip = record_test_clip(&store, "最後の行📌\n");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.activate_window();
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
        w.press("ctrl-e", cx);
        assert!(w.try_find("draft-unsaved").is_none());
        w.input("追記", cx);
        assert!(w.try_find("draft-unsaved").is_some());
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else { panic!() };
        let editor = editor.clone();
        assert_eq!(editor.read(cx).value().as_ref(), "最後の行📌\n追記");
        w.press(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" }, cx);
        assert!(w.try_find("draft-unsaved").is_none());
        w.input("追記", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("draft-paste-once").is_some());
        w.press("ctrl-shift-d", cx);
        assert!(view.read(cx).pending_discard.is_some());
        assert_eq!(store.get_history_item(clip.id).unwrap().unwrap(), clip);
        w.press("escape", cx);
        assert!(editor.focus_handle(cx).is_focused(w));
        w.click("edit-save-only", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("unchanged"));
        assert_eq!(view.read(cx).app.items[0].text_content.as_deref(), Some("最後の行📌\n追記"));
    });
    assert_eq!(store.get_history_item(clip.id).unwrap().unwrap().text_content.as_deref(), Some("最後の行📌\n追記"));
}

#[gpui_kit::test]
fn saving_an_old_search_result_brings_it_back_to_recent_clips(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("edit-old-hit");
    let store = Store::open_default().unwrap();
    let old = record_test_clip(&store, "original");
    for i in 0..crate::backend::HISTORY_PAGE {
        record_test_clip(&store, &format!("copy {i}"));
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        assert!(!view.read(cx).app.items.iter().any(|i| i.id == old.id));
        w.input("original", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-e", cx);
        w.input(" revised", cx);
        w.press("ctrl-alt-s", cx);
    });
    interact(cx, win, |w, cx| w.press("escape", cx));
    interact(cx, win, |_, cx| {
        assert!(view.read(cx).app.query.is_empty());
        let first = view.read(cx).app.visible_history()[0];
        assert_eq!(first.id, old.id);
        assert_eq!(first.text_content.as_deref(), Some("original revised"));
    });
}

#[gpui_kit::test]
fn picker_search_reaches_older_clips_and_pastes_the_whole_match(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("picker-deep");
    let store = Store::open_default().unwrap();
    let text = format!("{}\nfind-here: こんにちは", "previous line\n".repeat(500));
    let old = record_test_clip(&store, &text);
    for i in 0..=crate::backend::HISTORY_PAGE {
        record_test_clip(&store, &format!("other {i}"));
    }
    let first = record_test_clip(&store, "find-here: latest");
    store.toggle_pin(first.id).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.activate_window();
        assert!(!view.read(cx).app.items.iter().any(|i| i.id == old.id));
        w.press("ctrl-shift-a", cx);
        w.press("ctrl-shift-i", cx);
        w.input("find-here", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-n", cx);
        w.press("ctrl-p", cx);
        w.press("down", cx);
        let picker = view.read(cx).insert_picker.as_ref().unwrap();
        assert!(picker.preview(&old).contains("find-here: こんにちは"));
        w.press("enter", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else { panic!() };
        assert_eq!(body_input.read(cx).value().as_ref(), text);
    });
}

#[test]
fn short_matches_do_not_allocate_a_second_title_per_result() {
    let row = sample_history_item(&"Apple pie menu ".repeat(30), ContentKind::Text);
    let hits = kopipe_app::search_hits(&[row], "pie", true, || false);
    assert!(hits.is_empty());
}

#[gpui_kit::test]
fn insert_from_history_replaces_only_the_selection_and_undo_restores_it(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("insert");
    let store = Store::open_default().unwrap();
    let text = "テスト用の本文\n改行もそのまま";
    record_test_clip(&store, text);
    let original = record_test_clip(&store, "議題　未定");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.activate_window();
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep me".into()));
        w.input("議題", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-e", cx);
        w.press("shift-left", cx);
        w.press("shift-left", cx);
        w.press("ctrl-shift-i", cx);
        assert!(w.try_find("insert-search").is_some());
        w.input("tesuto", cx);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(w.try_find("insert-search").is_none());
        let state = view.read(cx);
        assert_eq!(state.app.query, "議題");
        let RightPaneMode::InlineTextEdit { editor, .. } = &state.right_mode else { panic!() };
        let editor = editor.clone();
        assert_eq!(editor.read(cx).value().as_ref(), format!("議題　{text}"));
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("keep me"));
        w.press(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" }, cx);
        assert_eq!(editor.read(cx).value().as_ref(), "議題　未定");
        w.input("決定", cx);
        assert!(editor.read(cx).value().ends_with("決定"));
    });
    assert_eq!(store.get_history_item(original.id).unwrap().unwrap(), original);
}

#[gpui_kit::test]
fn draft_picker_cancels_stale_enter_and_inserts_saved_notes_by_click(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("insert-note");
    let store = Store::open_default().unwrap();
    let note = store.record_manual_text("kopipe-ui", "集合場所".into()).unwrap().0;
    let deleted = record_test_clip(&store, "集合場所は未定");
    store.soft_delete(deleted.id).unwrap();
    record_test_clip(&store, "other");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.activate_window();
        w.press("ctrl-shift-a", cx);
        w.input("📌", cx);
        w.click("insert-history", cx);
        w.input("other", cx);
        w.press("enter", cx);
        w.press("escape", cx);
    });
    interact(cx, win, |w, cx| {
        w.input(" ", cx);
        w.press("ctrl-shift-i", cx);
        w.input("集合", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(w.try_find(("insert-row", 1usize)).is_none());
        let row = w.find(("insert-row", 0usize)).bounds();
        assert!(row.right() > w.viewport_size().width * 0.3, "short results need a full clickable row: {row:?}");
        w.click(("insert-row", 0usize), cx);
        w.input("で", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else { panic!() };
        assert_eq!(body_input.read(cx).value().as_ref(), "📌 集合場所で");
    });
    assert_eq!(store.get_history_item(note.id).unwrap().unwrap(), note);
    assert_eq!(store.history_count().unwrap(), 2);
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn dictation_paste_shortcuts_insert_once_in_the_focused_editor(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("dictation");
    record_test_clip(&Store::open_default().unwrap(), "before");
    for open in ["ctrl-e", "ctrl-shift-a"] {
        let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
        interact(cx, win, |w, cx| {
            w.press(open, cx);
            for paste in ["ctrl-v", "ctrl-shift-v", "shift-insert"] {
                let input = match &view.read(cx).right_mode {
                    RightPaneMode::InlineTextEdit { editor, .. } => editor.clone(),
                    RightPaneMode::NewHistoryForm { body_input, .. } => body_input.clone(),
                    _ => panic!("lost editor before {paste}"),
                };
                input.update(cx, |s, cx| s.select_all(w, cx));
                let spoken = format!("音声で入力\n{paste}");
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(spoken.clone()));
                w.press(paste, cx);
                assert_eq!(input.read(cx).value().as_ref(), spoken, "{open} then {paste}");
            }
        });
    }
}

#[gpui_kit::test]
fn escape_preserves_typed_text_until_explicit_discard(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("history-draft");
    let store = Store::open_default().unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, w, cx| {
        w.render_frame(cx);
        w.press("ctrl-shift-a", cx);
        w.input("作業中", cx);
        assert!(w.try_find("draft-unsaved").is_some());
        assert!(w.try_find("edit-ext-editor").is_some());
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
        w.input("のメモ", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("cancel should return to the editor")
        };
        assert_eq!(body_input.read(cx).value().to_string(), "作業中のメモ");
        w.press("escape", cx);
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
        w.input("private note", cx);
        for action in ["new-hist-cancel", "switch-new-snip", "switch-new-sec"] {
            w.click(action, cx);
            assert_eq!(view.read(cx).app.category, CategoryTab::All);
            w.click("draft-keep", cx);
            let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
                panic!("lost history form after {action}");
            };
            assert_eq!(body_input.read(cx).value().to_string(), "private note");
        }
        w.click("switch-new-snip", cx);
        w.click("draft-discard", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Snippets);
        let RightPaneMode::NewSnippetForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("missing snippet form");
        };
        assert_eq!(body_input.read(cx).value().to_string(), "");
        w.input("タイトル", cx);
        w.press("alt-k", cx);
        assert!(view.read(cx).pending_discard.is_none(), "Alt shortcuts must leave typing alone");
        w.press("ctrl-shift-7", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Snippets);
        assert!(view.read(cx).pending_discard.is_some());
        w.press("ctrl-shift-d", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

#[gpui_kit::test]
fn vault_value_survives_close_attempts_without_persistence(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("vault-draft");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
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
        w.press("escape", cx);
        let RightPaneMode::NewSecretForm { value_input, .. } = &view.read(cx).right_mode else {
            panic!("lost vault form");
        };
        assert_eq!(value_input.read(cx).value().to_string(), "unsaved");
        w.press("escape", cx);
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
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.render_frame(cx);
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing text editor");
        };
        let editor = editor.clone();
        editor.update(cx, |state, cx| state.set_value("", w, cx));
        w.press("escape", cx);
        w.click("draft-keep", cx);
        assert_eq!(editor.read(cx).value().to_string(), "");
        editor.update(cx, |state, cx| state.set_value("original", w, cx));
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
    });
}

#[gpui_kit::test]
fn cancelling_palette_and_discard_restores_the_original_editor_field(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("palette-focus");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-a", cx);
        w.input("draft", cx);
        w.press("ctrl-shift-p", cx);
        assert!(view.read(cx).command_palette.is_some());
        w.press("escape", cx);
        w.input(" 1", cx);
        w.press("ctrl-shift-p", cx);
        view.update(cx, |state, cx| {
            state.execute_palette_command(crate::command_palette::PaletteCommandId::SwitchTab(CategoryTab::Pinned), w, cx);
        });
        w.render_frame(cx);
        w.click("draft-keep", cx);
        w.input(" 2", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else { panic!() };
        assert_eq!(body_input.read(cx).value().as_ref(), "draft 1 2");
        assert_eq!(view.read(cx).app.query, "");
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
