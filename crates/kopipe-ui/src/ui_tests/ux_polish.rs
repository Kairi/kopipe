use super::*;
use crate::command_palette::PaletteCommandId;
use crate::folders::{FolderPrompt, FolderStep};
use crate::image_editor::{ANNOTATION_COLORS, ImageEditTool};
use crate::reader_view::ReaderSource;
use gpui_kit::Focusable;

fn tiny_image_item() -> HistoryItem {
    let hash = "aa11ux_test_img";
    let blob_path =
        kopipe_store::BlobStore::blob_path_in(&kopipe_core::default_data_dir().join("blobs"), hash);
    std::fs::create_dir_all(blob_path.parent().unwrap()).unwrap();
    std::fs::write(&blob_path, keybind_help::small_bmp()).unwrap();
    let mut item = sample_history_item("ux test image", ContentKind::Image);
    item.blob_hash = Some(hash.to_string());
    item
}

#[gpui_kit::test]
fn simple_view_saved_peek_and_clickable_help_controls(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ux-simple-peek");
    env.seed_sample_store();
    crate::backend::add_history_text("saved note above".into(), "kopipe-ui").unwrap();

    let (win, view) =
        open_first_view(cx, CategoryTab::All, 520., 460.);
    cx.run_until_parked();

    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        assert!(
            w.try_find("saved-above-peek").is_some(),
            "expected ↑ Saved peek chip in Simple view"
        );
        assert!(!view.read(cx).app.saved_above);

        w.click("saved-above-peek", cx);
        assert!(
            view.read(cx).app.saved_above,
            "clicking ↑ Saved should reveal saved items"
        );

        assert!(!view.read(cx).keybind_overlay_open);
        w.click("hint-all-keys", cx);
        assert!(
            view.read(cx).keybind_overlay_open,
            "clicking footer key hint should open Keyboard Guide"
        );
        w.press("escape", cx);
        assert!(!view.read(cx).keybind_overlay_open);

        w.press("tab", cx);
        w.render_frame(cx);
        w.click("open-keybind-help-btn", cx);
        assert!(view.read(cx).keybind_overlay_open);
    });
}

#[gpui_kit::test]
fn image_editor_text_focus_escape_redo_and_color_swatch(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-image-editor");
    let item = tiny_image_item();

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.app.config.features.image_editor = true;
            this.app.items.insert(0, item);
            this.app.selected_idx = 0;
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-e", cx);
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineImageEdit(_)));

        w.press("5", cx);
        w.render_frame(cx);
        let in_text_before = match &view.read(cx).right_mode {
            RightPaneMode::InlineImageEdit(st) => {
                assert_eq!(st.tool, ImageEditTool::Text);
                st.text_input_focused(w, cx)
            }
            _ => panic!("expected image editor"),
        };
        assert!(in_text_before, "pressing 5 should focus text input");

        w.input("Hello", cx);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(
            matches!(view.read(cx).right_mode, RightPaneMode::InlineImageEdit(_)),
            "Esc from text input must stay in image editor"
        );
        assert!(view.read(cx).pending_discard.is_none());
        let in_text_after = match &view.read(cx).right_mode {
            RightPaneMode::InlineImageEdit(st) => st.text_input_focused(w, cx),
            _ => panic!("expected image editor"),
        };
        assert!(!in_text_after, "Esc should return focus to image tool shortcuts");

        w.click(("img-color", 2usize), cx);
        let chosen_color = match &view.read(cx).right_mode {
            RightPaneMode::InlineImageEdit(st) => st.color_rgb,
            _ => panic!("expected image editor"),
        };
        assert_eq!(chosen_color, ANNOTATION_COLORS[2].1);

        view.update(cx, |this, cx| {
            if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                st.set_resize_percent(50);
            }
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-z", cx);
        if let RightPaneMode::InlineImageEdit(st) = &view.read(cx).right_mode {
            assert_eq!(st.ops.len(), 0);
            assert_eq!(st.resize_percent, 100);
        }
        w.press("ctrl-shift-z", cx);
        if let RightPaneMode::InlineImageEdit(st) = &view.read(cx).right_mode {
            assert_eq!(st.ops.len(), 1);
            assert_eq!(st.resize_percent, 50);
        }
    });
}

#[gpui_kit::test]
fn command_palette_context_filter_ctrl_space_and_unfiled_folder(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ux-palette-folder");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    store
        .upsert_snippet(None, Some("Work"), "Deploy".into(), "cargo deploy".into(), None)
        .unwrap();

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |this, cx| {
            this.app
                .items
                .insert(0, sample_history_item("plain text without url", ContentKind::Text));
            this.app.selected_idx = 0;
            cx.notify();
        });
        w.render_frame(cx);

        w.press("ctrl-space", cx);
        assert!(view.read(cx).command_palette.is_some());

        let cmds = view.read(cx).filtered_palette_commands();
        assert!(
            !cmds.iter().any(|c| matches!(
                c.id,
                PaletteCommandId::OpenSelectedUrl | PaletteCommandId::PreviewLink
            )),
            "URL commands should not appear for plain text rows"
        );

        w.press("ctrl-space", cx);
        assert!(view.read(cx).command_palette.is_none());

        w.press("ctrl-3", cx);
        w.render_frame(cx);
        w.press("ctrl-m", cx);
        w.render_frame(cx);
        w.input("Unfiled", cx);
        let folder_cmds = view.read(cx).filtered_palette_commands();
        assert!(
            folder_cmds
                .iter()
                .any(|c| matches!(c.id, PaletteCommandId::Folder(FolderStep::MoveTo(None)))),
            "typing Unfiled must match MoveTo(None)"
        );
        assert!(
            !folder_cmds.iter().any(|c| matches!(
                c.id,
                PaletteCommandId::Folder(FolderStep::Name(FolderPrompt::Move))
            )),
            "typing Unfiled must not offer creating a literal 'Unfiled' folder"
        );
    });
}

#[gpui_kit::test]
fn reader_masked_secret_toast_and_clickable_controls(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-reader-controls");
    let store = Store::open_default().unwrap();
    store
        .record_secret(
            "Prod API Key".into(),
            "manual".into(),
            "sk-live-secret-99999999".into(),
            None,
            0,
        )
        .unwrap();

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Secrets);
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        w.press("ctrl-r", cx);
        w.render_frame(cx);
        let reader = view
            .read(cx)
            .reader_view
            .as_ref()
            .expect("reader should open for secret");
        assert!(matches!(reader.source, ReaderSource::MaskedSecret));

        let initial_wrap = reader.wrap;
        let initial_lines = reader.show_line_numbers;
        let initial_font = reader.font_size_px;

        w.click("reader-toggle-wrap", cx);
        w.click("reader-toggle-lines", cx);
        w.click("reader-font-inc", cx);

        let reader = view.read(cx).reader_view.as_ref().unwrap();
        assert_ne!(reader.wrap, initial_wrap);
        assert_ne!(reader.show_line_numbers, initial_lines);
        assert!(reader.font_size_px > initial_font);

        let server = clicks::serve_once();
        w.press("y", cx);
        let req = server.join().unwrap();
        let kopipe_ipc::IpcRequest::PasteText { text: copied, .. } = req else {
            panic!("expected PasteText request, got {req:?}");
        };
        assert!(
            !copied.contains("99999999"),
            "masked secret copy must never leak raw secret value: {copied:?}"
        );
        let toast = view.read(cx).toast.clone().unwrap_or_default();
        assert!(
            toast.to_lowercase().contains("masked") || toast.contains("伏せ字"),
            "unexpected toast for masked secret copy: {toast:?}"
        );
    });
}

#[gpui_kit::test]
fn bundles_library_new_and_shared_enter_copies_mcp(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ux-bundles");
    env.seed_sample_store();
    let (win, _) = open_test_kopipe_window(cx, CategoryTab::All);

    interact(cx, win, |w, cx| {
        w.activate_window();
        w.press("ctrl-shift-b", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(
            w.try_find("bundle-new-from-library").is_some(),
            "expected New bundle button in Library"
        );
        w.click("bundle-new-from-library", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(
            w.try_find("bundle-save").is_some(),
            "clicking New bundle should enter Edit screen"
        );
        w.input("Quick UX Bundle", cx);
        w.press("ctrl-shift-i", cx);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-enter", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-shift-enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(
            w.try_find("bundle-copy-mcp").is_some(),
            "expected Shared screen after publishing"
        );
        w.press("enter", cx);
        let clip = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(
            clip.contains("clipboard_get_bundle"),
            "Enter on Shared screen should copy MCP request, got: {clip:?}"
        );
    });
}

#[gpui_kit::test]
fn settings_isolation_search_stepping_and_segmented_pick(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ux-settings");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);

    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        w.press("ctrl-,", cx);
        w.render_frame(cx);
        assert!(view.read(cx).settings_open);

        assert!(w.try_find("kopipe-search-input").is_none());
        assert!(view.read(cx).app.query.is_empty());

        w.press("/", cx);
        w.input("romaji", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(w.try_find("settings-search-results").is_some());
        w.press("enter", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Features);
        assert_eq!(view.read(cx).settings_focus_idx, 0);
        assert!(view.read(cx).settings_query.is_empty());
        assert!(
            view.read(cx).app.query.is_empty(),
            "Settings search must never mutate clipboard query"
        );

        let before = view.read(cx).settings_draft.features.romaji_search;
        w.press("space", cx);
        assert_ne!(view.read(cx).settings_draft.features.romaji_search, before);

        w.press("ctrl-2", cx);
        w.render_frame(cx);
        w.click(("layout-position", 2usize), cx);
        assert_eq!(view.read(cx).settings_draft.ui.position, "center");

        w.press("left", cx);
        assert_eq!(view.read(cx).settings_draft.ui.position, "mouse");

        w.press("right", cx);
        assert_eq!(view.read(cx).settings_draft.ui.position, "center");

        w.press("escape", cx);
        w.render_frame(cx);
        assert!(!view.read(cx).settings_open);
        assert!(view.read(cx).search_input.focus_handle(cx).is_focused(w));
    });
}

#[gpui_kit::test]
fn selection_tray_reorders_picked_items(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-tray-reorder");
    let store = Store::open_default().unwrap();
    let first = record_test_clip(&store, "alpha");
    let second = record_test_clip(&store, "beta");

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.render_frame(cx);

        let before: Vec<_> = view
            .read(cx)
            .app
            .picked
            .iter()
            .filter_map(|p| p.clip().map(|c| c.id))
            .collect();
        assert_eq!(before.len(), 2);
        assert!(before.contains(&first.id) && before.contains(&second.id));
        let [a, b] = [before[0], before[1]];

        w.click(("tray-down", 0usize), cx);
        let after_down: Vec<_> = view
            .read(cx)
            .app
            .picked
            .iter()
            .filter_map(|p| p.clip().map(|c| c.id))
            .collect();
        assert_eq!(after_down, vec![b, a]);

        w.click(("tray-up", 1usize), cx);
        let after_up: Vec<_> = view
            .read(cx)
            .app
            .picked
            .iter()
            .filter_map(|p| p.clip().map(|c| c.id))
            .collect();
        assert_eq!(after_up, vec![a, b]);
    });
}

#[gpui_kit::test]
fn emacs_cursor_keys_move_caret_in_editors_without_breaking_search_shortcuts(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-emacs-cursor");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "alpha beta\ngamma delta");

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-e", cx);
        w.render_frame(cx);
        let editor = match &view.read(cx).right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => editor.clone(),
            _ => panic!("expected InlineTextEdit"),
        };

        // Move to start of buffer (Alt+<), then line end (Ctrl+E), then insert '!'
        w.press("alt-shift-,", cx);
        w.press("ctrl-e", cx);
        w.input("!", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "alpha beta!\ngamma delta");

        // Ctrl+A moves to start of current line (NOT SelectAll); typing prepends to line 1.
        w.press("ctrl-a", cx);
        w.input(">", cx);
        assert_eq!(editor.read(cx).value().as_ref(), ">alpha beta!\ngamma delta");

        // Ctrl+F moves right 1 char, Ctrl+B moves back 1 char, Alt+F moves word right.
        w.press("ctrl-f", cx);
        w.press("ctrl-b", cx);
        w.press("alt-f", cx);
        w.input("_", cx);
        assert_eq!(editor.read(cx).value().as_ref(), ">alpha_ beta!\ngamma delta");

        // Ctrl+N moves down to line 2, Ctrl+A moves to line 2 start, Alt+F then Alt+B returns to word start.
        w.press("ctrl-n", cx);
        w.press("ctrl-a", cx);
        w.press("alt-f", cx);
        w.press("alt-b", cx);
        w.input("#", cx);
        assert_eq!(editor.read(cx).value().as_ref(), ">alpha_ beta!\n#gamma delta");

        // Ctrl+P moves back up to line 1, Alt+> moves to end of buffer.
        w.press("ctrl-p", cx);
        w.press("alt-shift-.", cx);
        w.input(".", cx);
        assert_eq!(editor.read(cx).value().as_ref(), ">alpha_ beta!\n#gamma delta.");

        // Pressing Ctrl+F at end of text or Ctrl+B at start must not trigger browse shortcuts.
        let scope_before = view.read(cx).app.scope;
        w.press("ctrl-f", cx);
        assert_eq!(view.read(cx).app.scope, scope_before);
        w.press("alt-shift-,", cx);
        w.press("ctrl-b", cx);
        assert!(view.read(cx).bundle_view.is_none());
        assert!(view.read(cx).toast.is_none());
    });

    // Discard editor, test NewSnippetForm (where Ctrl+B at cursor 0 previously triggered empty-bundle toast),
    // and verify main search bar keeps Ctrl+A (SelectQuery) and Alt+F (Favorites).
    interact(cx, win, |w, cx| {
        w.press("escape", cx);
        w.press("ctrl-shift-d", cx);
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        w.press("alt-s", cx);
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        let title = match &view.read(cx).right_mode {
            RightPaneMode::NewSnippetForm { title_input, .. } => title_input.clone(),
            _ => panic!("expected NewSnippetForm"),
        };
        // Ctrl+B at start of empty snippet title must not bubble into CreateBundle toast.
        w.press("ctrl-b", cx);
        assert!(view.read(cx).toast.is_none());
        w.input("bar", cx);
        w.press("ctrl-a", cx);
        w.input("foo ", cx);
        assert_eq!(title.read(cx).value().as_ref(), "foo bar");
        w.press("escape", cx);
        w.press("ctrl-shift-d", cx);
        w.press("alt-h", cx);
        w.render_frame(cx);
        w.input("alpha", cx);
    });
    interact(cx, win, |w, cx| {
        w.press("ctrl-a", cx);
        w.input("beta", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.query, "beta", "Ctrl+A in search bar must still replace query");
        w.press("alt-f", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Pinned, "Alt+F in search bar must still switch to Favorites");
    });
}

#[gpui_kit::test]
fn emacs_edit_kill_yank_and_conflict_reorganization_in_editors(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-emacs-edit");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "one two three\nfour five");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("FROM_OS".to_string()));

    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-e", cx);
        w.render_frame(cx);
        let editor = match &view.read(cx).right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => editor.clone(),
            _ => panic!("expected InlineTextEdit"),
        };

        // Ctrl+Y falls back to OS clipboard paste when the in-memory kill buffer is empty.
        w.press("alt-shift-,", cx);
        w.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "FROM_OSone two three\nfour five");

        // Ctrl+/ undoes and Ctrl+Shift+Z redoes; Ctrl+/ on empty undo stack must not toggle compact mode.
        w.press("ctrl-/", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "one two three\nfour five");
        w.press("ctrl-/", cx);
        assert!(!view.read(cx).compact_mode, "Ctrl+/ in editor must not toggle compact mode");
        w.press("ctrl-shift-z", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "FROM_OSone two three\nfour five");
        w.press("ctrl-_", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "one two three\nfour five");

        // Ctrl+Space must not open command palette in editor, while Ctrl+Shift+P still opens it.
        w.press("ctrl-space", cx);
        assert!(view.read(cx).command_palette.is_none());
        w.press("ctrl-l", cx);
        assert!(!view.read(cx).expanded_preview);
        w.press("ctrl-shift-p", cx);
        assert!(view.read(cx).command_palette.is_some());
        w.press("escape", cx);
        assert!(view.read(cx).command_palette.is_none());

        // Ctrl+D deletes forward char and Ctrl+H backspaces.
        w.press("alt-shift-,", cx);
        w.press("ctrl-f", cx);
        w.press("ctrl-d", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "oe two three\nfour five");
        w.press("ctrl-h", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "e two three\nfour five");
        w.press("ctrl-/", cx);
        w.press("ctrl-/", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "one two three\nfour five");

        // Consecutive Ctrl+K kills line + newline into in-memory kill buffer without touching OS clipboard.
        w.press("alt-shift-,", cx);
        w.press("ctrl-k", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "\nfour five");
        w.press("ctrl-k", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "four five");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()),
            Some("FROM_OS".to_string()),
            "Emacs kill must not pollute OS clipboard"
        );
        w.press("alt-shift-.", cx);
        w.input("\n", cx);
        w.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "four five\none two three\n");

        // Ctrl+U kills to start of line, Alt+D kills next word, consecutive Ctrl+W prepends words.
        w.press("alt-shift-,", cx);
        w.press("alt-d", cx);
        assert_eq!(editor.read(cx).value().as_ref(), " five\none two three\n");
        w.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "four five\none two three\n");

        w.press("ctrl-e", cx);
        w.press("ctrl-w", cx);
        w.press("ctrl-w", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "\none two three\n");
        w.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "four five\none two three\n");

        w.press("ctrl-e", cx);
        w.press("ctrl-u", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "\none two three\n");
        w.press("ctrl-y", cx);
        assert_eq!(editor.read(cx).value().as_ref(), "four five\none two three\n");

        // Ctrl+Shift+I opens and toggles the InsertFromHistory picker.
        w.press("ctrl-shift-i", cx);
        assert!(view.read(cx).insert_picker.is_some());
        w.press("ctrl-shift-i", cx);
        assert!(view.read(cx).insert_picker.is_none());

        // Discard editor cleanly.
        w.press("escape", cx);
        w.press("ctrl-shift-d", cx);
    });

    // Secret field deletion must never overwrite the shared kill buffer with secret text.
    interact(cx, win, |w, cx| {
        w.press("alt-k", cx);
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        w.input("db-pass", cx);
        w.press("tab", cx);
        w.input("super-secret-value", cx);
        w.press("ctrl-u", cx);
        w.press("escape", cx);
        w.press("ctrl-shift-d", cx);

        // Open a new note and yank: must still yank previous non-secret text ("four five"), never the secret.
        w.press("alt-h", cx);
        w.press("ctrl-shift-a", cx);
        w.render_frame(cx);
        let body = match &view.read(cx).right_mode {
            RightPaneMode::NewHistoryForm { body_input } => body_input.clone(),
            _ => panic!("expected NewHistoryForm"),
        };
        w.press("ctrl-y", cx);
        assert_eq!(body.read(cx).value().as_ref(), "four five");
        w.press("escape", cx);
        w.press("ctrl-shift-d", cx);
    });

    // Bundle fields support Ctrl+K / Ctrl+Y, suppress Ctrl+G / Ctrl+Space, and open picker on Ctrl+Shift+I.
    interact(cx, win, |w, cx| {
        w.press("ctrl-b", cx);
        w.render_frame(cx);
        w.input("alpha beta", cx);
        w.press("ctrl-a", cx);
        w.press("alt-f", cx);
        w.press("ctrl-k", cx);
        w.press("ctrl-g", cx);
        w.press("ctrl-space", cx);
        let name = view.read(cx).bundle_view.as_ref().unwrap().read(cx).name_value(cx);
        assert_eq!(name.as_ref(), "alpha");
        w.press("ctrl-y", cx);
        let name = view.read(cx).bundle_view.as_ref().unwrap().read(cx).name_value(cx);
        assert_eq!(name.as_ref(), "alpha beta");
        w.press("ctrl-shift-i", cx);
        w.render_frame(cx);
        let search_focused = view
            .read(cx)
            .bundle_view
            .as_ref()
            .unwrap()
            .read(cx)
            .search
            .focus_handle(cx)
            .is_focused(w);
        assert!(search_focused, "Ctrl+Shift+I in bundle editor must open picker and focus search");
    });
}

#[gpui_kit::test]
fn history_limit_presets_and_custom_values_render_and_step_cleanly(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("history-limit-presets");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);

    interact(cx, win, |w, cx| {
        assert_eq!(
            view.read(cx).app.config.history.max_history_items,
            kopipe_core::HistoryConfig::DEFAULT_MAX_HISTORY_ITEMS
        );
        w.press("ctrl-,", cx);
        w.press("ctrl-6", cx);
        w.render_frame(cx);

        // Default 10k shows the 4 segmented presets (5k / 10k / 25k / 50k).
        for oi in 0..4usize {
            let bounds = w.find(("hist-max-items", oi)).bounds();
            assert!(bounds.right() <= w.viewport_size().width, "preset {oi} overflowed: {bounds:?}");
        }

        // Clicking 50k preset selects 50_000.
        w.click(("hist-max-items", 3usize), cx);
        assert_eq!(view.read(cx).settings_draft.history.max_history_items, 50_000);

        // Legacy or custom values (e.g. 1000 or 120000) render gracefully as a Choice pill
        // without overflow, and stepping moves predictably into the preset range.
        for (custom, expected_next) in [(1_000usize, 5_000usize), (120_000, 5_000)] {
            view.update(cx, |this, cx| {
                this.settings_draft.history.max_history_items = custom;
                this.settings_focus_idx = 1;
                cx.notify();
            });
            w.render_frame(cx);
            let card = w.find("hist-max-items").bounds();
            assert!(card.right() <= w.viewport_size().width, "{custom} overflowed: {card:?}");
            assert!(w.try_find(("hist-max-items", 0usize)).is_none());
            view.update(cx, |this, cx| {
                this.settings_step_focused_item(1, w, cx);
            });
            assert_eq!(
                view.read(cx).settings_draft.history.max_history_items,
                expected_next
            );
        }
    });
}

#[gpui_kit::test]
fn modal_conflicts_guard_background_actions_and_restore_focus(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ux-modal-conflicts");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);

    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        let first_pinned_before = view.read(cx).app.visible_history()[0].pinned;

        // Open Command Palette: Ctrl+S must not pin the hidden background item.
        w.press("ctrl-space", cx);
        w.render_frame(cx);
        assert!(view.read(cx).command_palette.is_some());
        w.press("ctrl-s", cx);
        assert_eq!(
            view.read(cx).app.visible_history()[0].pinned,
            first_pinned_before,
            "Ctrl+S inside Command Palette must not mutate background history pin state"
        );
        w.press("escape", cx);
        w.render_frame(cx);

        // Opening Settings while Reader is open must close Reader cleanly (never stack behind it).
        w.press("ctrl-r", cx);
        w.render_frame(cx);
        assert!(view.read(cx).reader_view.is_some());
        w.press("ctrl-,", cx);
        w.render_frame(cx);
        assert!(view.read(cx).settings_open);
        assert!(
            view.read(cx).reader_view.is_none(),
            "Opening Settings must dismiss Reader instead of stacking behind it"
        );
        assert!(view.read(cx).settings_focus.is_focused(w));

        // Closing Settings via Esc restores focus to search input.
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(!view.read(cx).settings_open);
        assert!(view.read(cx).search_input.focus_handle(cx).is_focused(w));

        // Opening Settings while editing inline text must not clobber the active editor.
        w.press("ctrl-e", cx);
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.press("ctrl-,", cx);
        w.render_frame(cx);
        assert!(
            !view.read(cx).settings_open,
            "Ctrl+, must not open Settings over an active inline editor"
        );
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        // Closing Image Lightbox via Esc must restore focus to search input.
        let dummy_path = std::env::temp_dir().join("kopipe-lightbox-focus-test.png");
        view.update(cx, |this, cx| {
            this.image_lightbox = Some(dummy_path);
            cx.notify();
        });
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(view.read(cx).image_lightbox.is_none());
        assert!(
            view.read(cx).search_input.focus_handle(cx).is_focused(w),
            "Closing lightbox must restore focus to search input"
        );
    });
}

#[gpui_kit::test]
fn startup_first_char_input_triggers_search_once_history_loads(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("ux-startup-first-char");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "alpha common item");
    record_test_clip(&store, "%zebra unique match");

    // Open window and type immediately before initial background load settles.
    // Use a non-hostname character so CI runner hostnames (e.g. `fv-az...`) never match the other row.
    let (win, view) = open_first_view(cx, CategoryTab::All, 560., 460.);
    interact(cx, win, |w, cx| {
        w.input("%", cx);
    });
    cx.run_until_parked();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        let state = view.read(cx);
        assert_eq!(state.app.query, "%");
        let visible = state.app.visible_history();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].text_content.as_deref(), Some("%zebra unique match"));
    });
}
