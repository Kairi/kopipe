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
        open_first_view(cx, CategoryTab::All, PopupLayoutDirection::TopToBottom, 520., 460.);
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
        w.press("ctrl-k", cx);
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
