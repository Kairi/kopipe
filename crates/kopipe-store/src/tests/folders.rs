use super::*;
use kopipe_core::SnippetBundle;
use kopipe_core::FolderEdit;

fn names(bundle: &SnippetBundle) -> Vec<&str> {
    bundle.folders.iter().map(|folder| folder.name.as_str()).collect()
}

#[test]
fn folders_hold_snippets_and_give_them_back() -> Result<()> {
    let store = Store::open_in_memory()?;
    let add = |title: &str| store.upsert_snippet(None, None, title.into(), "body".into(), None);
    let (first, second) = (add("first")?, add("second")?);
    let ids = vec![first.id, second.id];

    store.edit_snippet_folders(&FolderEdit::Create { name: " Work ".into() })?;
    store.edit_snippet_folders(&FolderEdit::Create { name: "work".into() })?;
    let bundle = store.edit_snippet_folders(&FolderEdit::Move {
        snippets: ids.clone(),
        folder: Some("Greetings".into()),
    })?;
    assert_eq!(names(&bundle), ["Work", "Greetings"]);
    let (work, greetings) = (bundle.folders[0].id, bundle.folders[1].id);
    assert!(bundle.snippets.iter().all(|snippet| snippet.folder_id == Some(greetings)));

    let rename = |id, name: &str| store.edit_snippet_folders(&FolderEdit::Rename { id, name: name.into() });
    assert!(rename(greetings, "WORK").is_err());
    assert!(rename(greetings, " ").is_err());
    assert_eq!(names(&rename(work, "Office")?), ["Office", "Greetings"]);

    let bundle = store.edit_snippet_folders(&FolderEdit::Move { snippets: vec![first.id], folder: None })?;
    assert_eq!(bundle.snippets.iter().filter(|snippet| snippet.folder_id.is_none()).count(), 1);
    let bundle = store.edit_snippet_folders(&FolderEdit::Delete { id: greetings })?;
    assert_eq!(names(&bundle), ["Office"]);
    assert_eq!(bundle.snippets.len(), 2);
    assert!(bundle.snippets.iter().all(|snippet| snippet.folder_id.is_none()));

    let restore = || store.edit_snippet_folders(&FolderEdit::Restore { id: greetings });
    let bundle = restore()?;
    assert_eq!(names(&bundle), ["Office", "Greetings"]);
    assert_eq!(bundle.snippets.iter().filter(|snippet| snippet.folder_id == Some(greetings)).count(), 1);
    // A new folder took the name in the meantime.
    store.edit_snippet_folders(&FolderEdit::Delete { id: greetings })?;
    store.edit_snippet_folders(&FolderEdit::Create { name: "greetings".into() })?;
    assert!(restore().is_err());
    Ok(())
}
