use super::*;
use kopipe_core::{LinkInfo, PROGRAM_WRITE_TITLE};

fn image_entry(name: &str) -> NewHistoryEntry {
    NewHistoryEntry {
        kind: ContentKind::Image,
        mime_types: vec!["image/png".into()],
        blob_bytes: Some(name.as_bytes().to_vec()),
        content_hash: name.into(),
        ..make_text_entry(&format!("Image 4x4 ({name})"), "camera")
    }
}

#[test]
fn a_page_is_searchable_until_its_link_changes() -> Result<()> {
    let store = Store::open_in_memory()?;
    let url = "https://example.com/a";
    let item = store.record_history(make_text_entry(url, "browser"))?;
    assert_eq!(store.unread_links(10)?.len(), 1);

    let image = store.blobs().put(b"page picture")?;
    let link = LinkInfo {
        title: Some("請求書の書き方".into()),
        description: Some("A guide to invoices".into()),
        image: Some(image.clone()),
    };
    assert!(store.set_link_info(item.id, "https://example.com/b", &link)?.is_none());
    assert_eq!(store.set_link_info(item.id, url, &link)?.unwrap().link, Some(link.clone()));
    assert!(store.unread_links(10)?.is_empty());
    for query in ["請求書", "invoices", "seikyuusho"] {
        let query = HistoryQuery { query: query.into(), ..Default::default() };
        assert_eq!(store.search_history(&query)?[0].link, Some(link.clone()), "{query:?}");
    }
    store.gc_blobs()?;
    assert!(store.blobs().get(&image)?.is_some());

    store.update_history_text(item.id, "https://example.com/c".into())?;
    assert_eq!(store.get_history_item(item.id)?.unwrap().link, None);
    assert_eq!(store.unread_links(10)?.len(), 1);
    store.gc_blobs()?;
    assert!(store.blobs().get(&image)?.is_none());
    Ok(())
}

#[test]
fn a_page_without_details_is_read_only_once() -> Result<()> {
    let store = Store::open_in_memory()?;
    let url = "https://example.com/";
    let item = store.record_history(make_text_entry(url, "browser"))?;
    let saved = store.set_link_info(item.id, url, &LinkInfo::default())?.unwrap();
    assert_eq!(saved.link, Some(LinkInfo::default()));
    assert!(store.unread_links(10)?.is_empty());
    Ok(())
}

#[test]
fn images_are_read_again_only_when_the_languages_change() -> Result<()> {
    let store = Store::open_in_memory()?;
    let older = store.record_history(image_entry("older"))?;
    let newer = store.record_history(image_entry("newer"))?;
    store.record_history(make_text_entry("plain", "editor"))?;
    store.conn.execute("UPDATE history_items SET last_used_at_ms = rowid", [])?;
    let ids = |langs| -> Result<Vec<_>> { Ok(store.unread_images(langs, 10)?.iter().map(|i| i.id).collect()) };
    assert_eq!(ids("eng")?, [newer.id, older.id]);

    store.set_image_text(newer.id, "  Total 12,300\n", "eng")?;
    let blank = store.set_image_text(older.id, "", "eng")?.unwrap();
    assert_eq!(blank.text_content, older.text_content);
    assert!(ids("eng")?.is_empty());
    assert_eq!(ids("jpn+eng")?.len(), 2);
    let query = HistoryQuery { query: "12,300".into(), ..Default::default() };
    assert_eq!(store.search_history(&query)?.iter().map(|i| i.id).collect::<Vec<_>>(), [newer.id]);
    Ok(())
}

#[test]
fn an_older_database_gains_the_columns_once() -> Result<()> {
    let store = Store::open_in_memory()?;
    let item = store.record_history(make_text_entry("https://example.com/", "browser"))?;
    store.conn.execute_batch(
        "ALTER TABLE history_items DROP COLUMN link_title;
         ALTER TABLE history_items DROP COLUMN link_description;
         ALTER TABLE history_items DROP COLUMN link_image;
         ALTER TABLE history_items DROP COLUMN html_content;
         ALTER TABLE history_items DROP COLUMN ocr_langs;",
    )?;
    store.migrate()?;
    store.migrate()?;
    assert_eq!(store.get_history_item(item.id)?.unwrap(), item);
    Ok(())
}

#[test]
fn only_the_newest_links_are_offered() -> Result<()> {
    let store = Store::open_in_memory()?;
    for page in ["old", "recent", "new"] {
        store.record_history(make_text_entry(&format!("https://example.com/{page}"), "browser"))?;
    }
    store.conn.execute("UPDATE history_items SET last_used_at_ms = rowid", [])?;
    let mut read = Vec::new();
    while let Some(link) = store.unread_links(2)?.into_iter().next() {
        let url = link.text_content.unwrap();
        store.set_link_info(link.id, &url, &LinkInfo::default())?;
        read.push(url);
    }
    assert_eq!(read, ["https://example.com/new", "https://example.com/recent"]);
    Ok(())
}

#[test]
fn text_from_a_program_stays_marked_when_the_clipboard_repeats_it() -> Result<()> {
    let store = Store::open_in_memory()?;
    for (app, title) in [("mcp-agent", PROGRAM_WRITE_TITLE), ("claude:response", "claude:response")] {
        let url = format!("https://example.com/{app}");
        let written = store.record_history(NewHistoryEntry::text(app, title, url.clone()))?;
        let seen = store.record_history(NewHistoryEntry::text("browser", "Inbox", url))?;
        assert_eq!(seen.id, written.id);
        assert!(seen.written_by_program(), "{app}");
    }
    assert!(store.unread_links(10)?.iter().all(|item| item.written_by_program()));
    Ok(())
}
