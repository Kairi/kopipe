use super::*;
use crate::ImageEditorState;
use gpui_kit::{ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, PlatformInput, point};
use kopipe_core::{ImageEditOp, ImageExportFormat, NewHistoryEntry, NormalizedRect};
use kopipe_platform::RecentFile;

/// Drags `id` out of the window. Returns the files that the other app gets, in order.
fn drag_out(cx: &mut TestAppContext, win: WindowHandle<Root>, id: impl Into<ElementId>) -> Vec<PathBuf> {
    let id = id.into();
    let before = copies();
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        let start = w.find(id).bounds().center();
        let press = MouseDownEvent { position: start, button: MouseButton::Left, click_count: 1, ..Default::default() };
        w.dispatch_event(PlatformInput::MouseDown(press), cx);
        w.render_frame(cx);
        for position in [start + point(px(9.), px(0.)), point(px(-5.), start.y)] {
            let moved = MouseMoveEvent { position, pressed_button: Some(MouseButton::Left), ..Default::default() };
            w.dispatch_event(PlatformInput::MouseMove(moved), cx);
            w.render_frame(cx);
        }
        cx.stop_active_drag(w);
    });
    copies().into_iter().filter(|path| !before.contains(path)).collect()
}

fn copies() -> Vec<PathBuf> {
    let folders = std::fs::read_dir(kopipe_core::default_data_dir().join("blobs")).unwrap().map(Result::unwrap);
    let mut files: Vec<_> = folders
        .filter(|folder| folder.file_name().to_string_lossy().starts_with("drag-"))
        .flat_map(|folder| std::fs::read_dir(folder.path()).unwrap())
        .map(|file| file.unwrap().path())
        .collect();
    // A second file of the same time gets a longer name.
    files.sort_by_key(|path| (path.as_os_str().len(), path.clone()));
    files
}

fn contents(files: &[PathBuf]) -> Vec<Vec<u8>> {
    files.iter().map(|path| std::fs::read(path).unwrap()).collect()
}

fn picture(shade: u8) -> Vec<u8> {
    let mut bmp = keybind_help::small_bmp();
    bmp[60] = shade;
    bmp.to_vec()
}

fn record_picture(store: &Store, shade: u8) -> HistoryItem {
    let entry = NewHistoryEntry {
        kind: ContentKind::Image,
        mime_types: vec!["image/png".into()],
        blob_bytes: Some(picture(shade)),
        ..NewHistoryEntry::text("app", "picture", format!("picture {shade}"))
    };
    store.record_history(entry).unwrap()
}

#[gpui_kit::test]
fn a_dragged_row_hands_over_copies_of_its_pictures(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("drag-rows");
    let store = Store::open_default().unwrap();
    let oldest = record_picture(&store, 1);
    record_picture(&store, 2);
    record_test_clip(&store, "text");
    record_picture(&store, 3);
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let row = |idx: usize| ("history-row-body", idx);

    let files = drag_out(cx, win, row(0));
    assert_eq!(contents(&files), [picture(3)]);
    assert!(files[0].extension().is_some_and(|ext| ext == "png"), "{files:?}");
    assert!(drag_out(cx, win, row(1)).is_empty(), "text stays inside");
    assert_eq!(contents(&drag_out(cx, win, "img-preview-zoom")), [picture(3)]);

    interact(cx, win, |w, cx| {
        for idx in [3, 1, 0] {
            view.update(cx, |state, _| state.app.selected_idx = idx);
            w.press("ctrl-x", cx);
        }
    });
    assert_eq!(contents(&drag_out(cx, win, row(0))), [picture(1), picture(3)], "in numbered order");
    assert_eq!(contents(&drag_out(cx, win, row(2))), [picture(2)], "a row outside the selection goes alone");
    let blob = store.blobs().blob_path(oldest.blob_hash.as_deref().unwrap());
    assert_eq!(std::fs::read(blob).unwrap(), picture(1));
}

#[gpui_kit::test]
fn dragged_files_keep_their_names_and_stay_where_they_are(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("drag-files");
    let file = |folder: &str, file_name: &str, shade: u8| {
        let path = env.root.join(folder).join(file_name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, picture(shade)).unwrap();
        RecentFile {
            file_name: file_name.into(),
            folder_label: folder.into(),
            byte_size: 102,
            modified_ms: 1,
            is_image: file_name.ends_with(".bmp"),
            file_uri: String::new(),
            path,
        }
    };
    let files = vec![file("a", "shot.bmp", 1), file("b", "shot.bmp", 2), file("a", "notes.txt", 3)];
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Files);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.app.recent_files = files.clone());
        w.render_frame(cx);
        for open in ["ctrl-r", "click"] {
            if open == "click" { w.click("file-preview", cx) } else { w.press(open, cx) }
            assert_eq!(view.read(cx).image_lightbox.as_ref(), Some(&files[0].path), "{open}");
            assert!(view.read(cx).reader_view.is_none());
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(view.read(cx).image_lightbox.is_none());
        }
        view.update(cx, |state, _| state.app.selected_idx = 2);
        w.press("ctrl-r", cx);
        assert!(view.read(cx).reader_view.is_some(), "other files still show their path");
        w.press("escape", cx);
        view.update(cx, |state, _| state.app.selected_idx = 0);
        w.render_frame(cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
    });
    let copies = drag_out(cx, win, ("file-row", 0usize));
    assert!(copies.iter().all(|path| path.file_name().unwrap() == "shot.bmp"), "{copies:?}");
    let mut dragged = contents(&copies);
    dragged.sort();
    assert_eq!(dragged, [picture(1), picture(2)]);
    assert!(drag_out(cx, win, ("file-row", 2usize)).is_empty(), "only pictures can be dragged");
    assert!(files.iter().all(|file| file.path.is_file()));
}

#[gpui_kit::test]
fn the_editor_hands_over_the_edited_picture(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("drag-edited");
    record_picture(&Store::open_default().unwrap(), 1);
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("ctrl-e", cx);
        view.update(cx, |state, _| {
            let RightPaneMode::InlineImageEdit(editor) = &mut state.right_mode else { panic!("no editor") };
            editor.push_op(ImageEditOp::ResizePercent(50));
            editor.set_export_format(ImageExportFormat::Jpeg);
            editor.push_op(ImageEditOp::Crop(NormalizedRect::from_points(0., 0., 0.5, 1.)));
        });
    });
    let files = drag_out(cx, win, "img-drag-out");
    assert_eq!(files.len(), 1);
    assert!(files[0].extension().is_some_and(|ext| ext == "jpg"), "{files:?}");
    let handed_over = std::fs::read(&files[0]).unwrap();
    assert!(handed_over.starts_with(&[0xFF, 0xD8]), "a JPEG file");
    let edited = ImageEditorState::from_bytes(handed_over).unwrap();
    assert_eq!((edited.width, edited.height), (1, 2));
    interact(cx, win, |_, cx| {
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineImageEdit(_)), "the editor stays open");
    });
}

#[gpui_kit::test]
fn the_editor_shows_the_whole_picture(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("editor-fit");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Images);
    for (width, height) in [(400, 1200), (960, 430), (1600, 300)] {
        interact(cx, win, |_, cx| {
            view.update(cx, |state, cx| {
                let editor = ImageEditorState::from_bytes(blank_bmp(width, height)).unwrap();
                state.right_mode = RightPaneMode::InlineImageEdit(editor);
                cx.notify();
            });
        });
        interact(cx, win, |w, cx| {
            let area = w.find("img-edit-area").bounds();
            let element = w.find("img-edit-picture").bounds();
            assert_eq!(area.intersect(&element), element, "{width}x{height} leaves the editor");
            let RightPaneMode::InlineImageEdit(editor) = &view.read(cx).right_mode else { panic!("no editor") };
            let shown = ObjectFit::Contain.get_bounds(element, size(width.into(), height.into()));
            assert_eq!(editor.canvas_bounds.get(), shown, "a crop of {width}x{height} would miss what the user marks");
        });
    }
}

#[gpui_kit::test]
fn image_snippet_previews_and_drags_out(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("drag-image-snippet");
    let store = Store::open_default().unwrap();
    let bytes = keybind_help::small_bmp().to_vec();
    let hash = store.blobs().put(&bytes).unwrap();
    store
        .upsert_snippet_with_image(None, Some("Assets"), "Logo".into(), String::new(), None, Some(hash))
        .unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).app.visible_snippets().len(), 1);
        assert!(view.read(cx).app.visible_snippets()[0].is_image());
        w.find("snip-img-preview");
    });
    let files = drag_out(cx, win, "snip-img-preview");
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(&files[0]).unwrap(), bytes);
}

fn blank_bmp(width: u32, height: u32) -> Vec<u8> {
    let pixels = height * (width * 3).next_multiple_of(4);
    let mut bmp = keybind_help::small_bmp()[..54].to_vec();
    for (offset, value) in [(2, 54 + pixels), (18, width), (22, height)] {
        bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bmp.resize((54 + pixels) as usize, 0);
    bmp
}
