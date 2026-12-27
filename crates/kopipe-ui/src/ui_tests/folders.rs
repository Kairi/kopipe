use super::*;

fn open_snippets(
    cx: &mut TestAppContext,
    rows: &[(Option<&str>, &str)],
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let store = Store::open_default().unwrap();
    for (folder, title) in rows {
        store.upsert_snippet(None, *folder, (*title).into(), format!("body of {title}"), None).unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    cx.run_until_parked();
    (win, view)
}

fn listed(view: &Entity<KopipeWindow>, cx: &App) -> Vec<String> {
    let mut titles: Vec<_> = view.read(cx).app.visible_snippets().iter().map(|s| s.title.clone()).collect();
    titles.sort();
    titles
}

/// The titles of each stored folder. Snippets without one come last, under an empty name.
fn stored() -> Vec<(String, Vec<String>)> {
    let bundle = Store::open_default().unwrap().list_snippets("").unwrap();
    let inside = |id| {
        let mut titles: Vec<_> =
            bundle.snippets.iter().filter(|s| s.folder_id == id).map(|s| s.title.clone()).collect();
        titles.sort();
        titles
    };
    let folders = bundle.folders.iter().map(|folder| (folder.name.clone(), inside(Some(folder.id))));
    folders.chain([(String::new(), inside(None))]).collect()
}

fn group(name: &str, titles: &[&str]) -> (String, Vec<String>) {
    (name.into(), titles.iter().map(|title| (*title).into()).collect())
}

#[gpui_kit::test]
fn chips_and_arrow_keys_show_one_folder_at_a_time(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-filter");
    let (win, view) =
        open_snippets(cx, &[(Some("Work"), "a"), (Some("Work"), "b"), (Some("Hello"), "c"), (None, "d")]);
    interact(cx, win, |w, cx| {
        assert_eq!(listed(&view, cx), ["a", "b", "c", "d"]);
        for expected in [&["a", "b"][..], &["c"], &["d"], &["a", "b", "c", "d"]] {
            w.press("right", cx);
            assert_eq!(listed(&view, cx), expected);
        }
        w.press("left", cx);
        assert_eq!(listed(&view, cx), ["d"]);
        w.render_frame(cx);
        w.click(("folder-chip", 1usize), cx);
        assert_eq!(listed(&view, cx), ["a", "b"]);
        w.input("yz", cx);
    });
    // With text in the search, the arrows edit it.
    interact(cx, win, |w, cx| {
        w.press("left", cx);
        w.input("x", cx);
    });
    interact(cx, win, |_, cx| assert_eq!(view.read(cx).app.query, "yxz"));
}

#[gpui_kit::test]
fn selected_snippets_move_together_to_a_typed_or_listed_folder(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-move");
    let (win, view) = open_snippets(cx, &[(None, "a"), (None, "b"), (None, "c")]);
    interact(cx, win, |w, cx| {
        w.press("ctrl-x", cx);
        w.press("ctrl-x", cx);
        w.press("ctrl-m", cx);
        w.input("  Work ", cx);
        w.press("enter", cx);
    });
    let moved: Vec<_> = stored().remove(0).1;
    assert_eq!((stored().len(), moved.len()), (2, 2));
    interact(cx, win, |w, cx| {
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).selection().is_empty());
        // The last chip lists the one that is left. Its folder is the first choice now.
        w.press("left", cx);
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.press("ctrl-m", cx);
        w.press("enter", cx);
    });
    assert_eq!(stored(), [group("Work", &["a", "b", "c"]), group("", &[])]);
    interact(cx, win, |w, cx| {
        // Nothing is unfiled any more, so everything shows again.
        assert_eq!(listed(&view, cx), ["a", "b", "c"]);
        w.press("ctrl-m", cx);
        w.press("down", cx);
        w.press("enter", cx);
    });
    assert_eq!(stored()[1].1.len(), 1);
}

#[gpui_kit::test]
fn the_move_prompt_keeps_the_snippet_it_was_opened_for(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-prompt");
    let (win, view) = open_snippets(cx, &[(Some("Work"), "a"), (None, "b"), (None, "c"), (None, "d")]);
    let mut chosen = String::new();
    interact(cx, win, |w, cx| {
        let rows = view.read(cx).app.visible_snippets();
        let row = rows.iter().position(|snippet| snippet.folder_id.is_none()).unwrap();
        chosen = rows[row].title.clone();
        for _ in 0..row {
            w.press("down", cx);
        }
        w.press("ctrl-m", cx);
        for key in ["alt-v", "ctrl-f", "alt-v", "tab"] {
            w.press(key, cx);
        }
        w.press("enter", cx);
    });
    let mut expected = ["a", chosen.as_str()];
    expected.sort();
    assert_eq!(stored()[0], group("Work", &expected));
}

#[gpui_kit::test]
fn a_folder_can_be_renamed_and_its_deletion_undone(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-edit");
    let (win, view) = open_snippets(cx, &[(Some("Work"), "a"), (Some("Hello"), "b")]);
    interact(cx, win, |w, cx| {
        w.press("right", cx);
        w.render_frame(cx);
        w.click("rename-folder", cx);
        w.input("hello", cx);
        w.press("enter", cx);
    });
    // Another folder has that name.
    interact(cx, win, |w, cx| {
        assert!(view.read(cx).command_palette.is_some());
        w.press("secondary-a", cx);
        w.input("Office", cx);
        w.press("enter", cx);
    });
    assert_eq!(stored(), [group("Office", &["a"]), group("Hello", &["b"]), group("", &[])]);
    interact(cx, win, |w, cx| {
        assert_eq!(listed(&view, cx), ["a"]);
        w.render_frame(cx);
        w.click("delete-folder", cx);
    });
    assert_eq!(stored(), [group("Hello", &["b"]), group("", &["a"])]);
    interact(cx, win, |w, cx| {
        assert_eq!(listed(&view, cx), ["a", "b"]);
        w.press("ctrl-z", cx);
    });
    assert_eq!(stored(), [group("Office", &["a"]), group("Hello", &["b"]), group("", &[])]);
}

#[gpui_kit::test]
fn a_new_snippet_starts_in_the_open_folder_or_in_none(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-new");
    let (win, view) = open_snippets(cx, &[(Some("Work"), "a")]);
    let write = |cx: &mut TestAppContext, title: &str| {
        interact(cx, win, |w, cx| {
            w.press("ctrl-shift-a", cx);
            let RightPaneMode::NewSnippetForm { title_input, body_input, .. } = &view.read(cx).right_mode else {
                panic!("no form");
            };
            let (title_input, body_input) = (title_input.clone(), body_input.clone());
            title_input.update(cx, |input, cx| input.set_value(title.to_owned(), w, cx));
            body_input.update(cx, |input, cx| input.set_value("text", w, cx));
        });
    };
    write(cx, "b");
    interact(cx, win, |w, cx| w.press("ctrl-s", cx));
    assert_eq!(stored(), [group("Work", &["a"]), group("", &["b"])]);
    interact(cx, win, |w, cx| w.press("right", cx));
    write(cx, "c");
    interact(cx, win, |w, cx| w.press("ctrl-s", cx));
    assert_eq!(stored(), [group("Work", &["a", "c"]), group("", &["b"])]);
    // A suggestion picks another folder, and the list follows the saved snippet.
    write(cx, "d");
    interact(cx, win, |w, cx| {
        w.render_frame(cx);
        w.click(("folder-suggestion", 0usize), cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(stored(), [group("Work", &["a", "c"]), group("", &["b", "d"])]);
    interact(cx, win, |_, cx| assert_eq!(listed(&view, cx), ["a", "b", "c", "d"]));
}

#[gpui_kit::test]
fn many_long_folder_names_stay_on_one_line(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("folder-many");
    let names: Vec<String> = (0..30).map(|i| format!("{i} とても長いフォルダーの名前です。とても長い名前")).collect();
    let rows: Vec<_> = names.iter().map(|name| (Some(name.as_str()), "a")).collect();
    let (win, view) = open_snippets(cx, &rows);
    interact(cx, win, |w, cx| {
        for _ in 0..30 {
            w.press("right", cx);
            w.render_frame(cx);
        }
        assert_eq!(view.read(cx).app.visible_len(), 1);
        w.render_frame(cx);
        let bar = w.find("folder-bar").bounds();
        let chip = w.find(("folder-chip", 30usize)).bounds();
        let add = w.find("new-folder").bounds();
        assert!(bar.size.height < px(48.), "{bar:?}");
        assert!(chip.left() >= bar.left() && chip.right() <= add.left(), "{chip:?} {add:?}");
        assert!(add.right() <= w.viewport_size().width, "{add:?}");
    });
}
