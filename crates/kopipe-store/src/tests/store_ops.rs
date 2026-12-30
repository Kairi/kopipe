use super::*;
use kopipe_core::{SecretSummary, WindowContext};

fn make_text_entry(text: &str, app: &str) -> NewHistoryEntry {
    let payload = ClipboardPayload::text(text);
    NewHistoryEntry {
        source: Some(WindowContext {
            address: None,
            app_class: app.to_string(),
            title: "test window".to_string(),
        }),
        kind: classify_text(text),
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        text_content: Some(text.to_string()),
        html_content: None,
        blob_bytes: None,
        image_width: None,
        image_height: None,
        content_hash: payload.content_hash(),
        byte_size: text.len() as u64,
    }
}

#[test]
fn formatting_follows_the_clip_until_its_text_is_edited() -> Result<()> {
    let store = Store::open_in_memory()?;
    let mut entry = NewHistoryEntry::text("browser", "title", "hello".into());
    let legacy = serde_json::to_value(&entry)?;
    assert!(legacy.get("html_content").is_none());
    let id = store.record_history(serde_json::from_value(legacy)?)?.id;
    for html in ["<b>hello</b>", "<i>hello</i>"] {
        entry.html_content = Some(html.into());
        let item = store.record_history(entry.clone())?;
        assert_eq!(item.id, id);
        let (saved, payload) = store.clip_for_paste(id, false)?;
        assert_eq!(saved.html_content.as_deref(), Some(html));
        assert_eq!(payload, ClipboardPayload::text("hello"));
        assert_eq!(store.popup_history(10)?, std::slice::from_ref(&item));
        let hits = store.search_history(&HistoryQuery { query: "hello".into(), ..Default::default() })?;
        assert_eq!(hits, [item]);
    }
    let plain = NewHistoryEntry::text("browser", "title", "hello".into());
    assert_eq!(store.record_history(plain)?.html_content, entry.html_content);
    assert!(store.update_history_text(id, "edited".into())?.unwrap().html_content.is_none());
    assert!(store.get_history_item(id)?.unwrap().html_content.is_none());
    Ok(())
}

#[test]
fn sensitive_or_oversized_html_stays_out_of_history_and_sync() -> Result<()> {
    let store = Store::open_in_memory()?;
    for html in [
        "<b data-token='ghp_1234567890abcdefghijklmnopqrstuvwxyz'>hello</b>".into(),
        "<a href='/ghp&#95;1234567890abcdefghijklmnopqrstuvwxyz'>hello</a>".into(),
        "x".repeat(kopipe_core::MAX_HTML_CONTENT_BYTES + 1),
    ] {
        let mut entry = NewHistoryEntry::text("browser", "title", "hello".into());
        entry.html_content = Some(html);
        assert!(store.record_history(entry)?.html_content.is_none());
    }
    let saved: bool = store.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_events WHERE payload LIKE '%html_content%')",
        [], |row| row.get(0),
    )?;
    assert!(!saved);
    Ok(())
}

#[test]
fn records_deduplicates_and_searches_with_romaji() {
    let store = Store::open_in_memory().expect("open store");

    let item1 = store
        .record_history(make_text_entry("日本語の検索テスト", "ghostty"))
        .expect("insert 1");
    let item2 = store
        .record_history(make_text_entry("https://atuin.sh/", "firefox"))
        .expect("insert 2");
    // Duplicate copy of item1 should reuse the same ID rather than creating a second row.
    let item1_dup = store
        .record_history(make_text_entry("日本語の検索テスト", "Alacritty"))
        .expect("insert dup");

    assert_eq!(item1.id, item1_dup.id);
    assert_eq!(store.history_count().unwrap(), 2);

    // Romaji query "kensaku" and yomigana query "けんさく" match Kanji "検索"
    for query in ["kensaku", "けんさく"] {
        let hits = store
            .search_history(&HistoryQuery {
                query: query.to_string(),
                ..Default::default()
            })
            .expect("romaji/yomigana search");
        assert_eq!(hits.len(), 1, "expected '{query}' to match item1");
        assert_eq!(hits[0].id, item1.id);
    }

    // Pin item2 and verify pinned filter
    assert_eq!(store.toggle_pin(item2.id).unwrap(), Some(true));
    let pinned = store
        .search_history(&HistoryQuery {
            pinned_only: true,
            ..Default::default()
        })
        .expect("pinned search");
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id, item2.id);

    // Retention max_items=0 keeps pinned item2 and prunes unpinned item1
    let pruned = store.enforce_retention(0, 30).expect("retention");
    assert_eq!(pruned, 1);
    assert_eq!(store.history_count().unwrap(), 1);
    assert!(store.get_history_item(item2.id).unwrap().is_some());
    assert!(store.get_history_item(item1.id).unwrap().is_none());
}

#[test]
fn retention_and_clear_trash_the_oldest_clips_but_never_pins() -> Result<()> {
    let store = Store::open_in_memory()?;
    let mut ids = Vec::new();
    for i in 1..=6 {
        let id = store.record_history(make_text_entry(&format!("clip {i}"), "app"))?.id;
        // Clips 1 and 2 are past the age limit, the rest differ by a few ms.
        let used = if i <= 2 { i } else { now_ms() + i };
        store.conn.execute(
            "UPDATE history_items SET last_used_at_ms = ?1 WHERE id = ?2",
            params![used, id.to_string()],
        )?;
        ids.push(id);
    }
    store.toggle_pin(ids[0])?;
    store.toggle_pin(ids[2])?;
    let active = || -> Result<Vec<Ulid>> {
        let items = store.search_history(&HistoryQuery::default())?;
        Ok(items.into_iter().map(|item| item.id).collect())
    };
    // Clip 2 is too old and clip 4 exceeds the count.
    assert_eq!(store.enforce_retention(2, 30)?, 2);
    assert_eq!(active()?, [ids[2], ids[0], ids[5], ids[4]]);
    assert_eq!(store.enforce_retention(2, 30)?, 0);
    assert_eq!(store.clear_unpinned()?, 2);
    assert_eq!(active()?, [ids[2], ids[0]]);
    assert_eq!(store.list_trashed_history(10)?.len(), 4);
    Ok(())
}

#[test]
fn manages_snippets_inline_edit_and_romaji_snippet_search() {
    let store = Store::open_in_memory().expect("open store");

    let item = store
        .record_history(make_text_entry("original text", "ghostty"))
        .expect("insert");
    let updated = store
        .update_history_text(item.id, "https://kopipe.dev".to_string())
        .expect("edit")
        .expect("exists");
    assert_eq!(updated.kind, ContentKind::Url);
    assert_eq!(updated.text_content.as_deref(), Some("https://kopipe.dev"));

    let s = store
        .upsert_snippet(
            None,
            Some("Work"),
            "お礼メール定型文".to_string(),
            "お疲れ様です、{{name}}です。".to_string(),
            Some("orei".to_string()),
        )
        .expect("upsert snippet");
    let bundle = store.list_snippets("orei").expect("search snippet");
    assert_eq!(bundle.folders.len(), 1);
    assert_eq!(bundle.snippets.len(), 1);
    assert_eq!(bundle.snippets[0].id, s.id);

    assert!(store.delete_snippet(s.id).expect("delete snippet"));
    assert_eq!(store.list_snippets("").expect("list after delete").snippets.len(), 0);
}

#[test]
fn image_snippet_survives_blob_gc_after_history_purge() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("kopipe-img-snip-{}", Ulid::new()));
    let store = Store::open_in_dir(&dir)?;
    let bytes = b"\x89PNG\r\n\x1a\nfake-png-payload".to_vec();
    let hash = store.blobs().put(&bytes)?;
    let saved = store.upsert_snippet_with_image(
        None,
        Some("Brand"),
        "Company Logo".into(),
        String::new(),
        None,
        Some(hash.clone()),
    )?;
    assert!(saved.is_image());
    assert_eq!(saved.image_blob_hash.as_deref(), Some(hash.as_str()));

    let listed = store.list_snippets("logo")?;
    assert_eq!(listed.snippets.len(), 1);
    assert_eq!(listed.snippets[0].image_blob_hash.as_deref(), Some(hash.as_str()));

    assert_eq!(store.gc_blobs()?, 0);
    assert_eq!(store.blobs().get(&hash)?.as_deref(), Some(bytes.as_slice()));

    assert!(store.delete_snippet(saved.id)?);
    assert_eq!(store.gc_blobs()?, 1);
    assert!(store.blobs().get(&hash)?.is_none());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn vault_hash_lookup_survives_reopen_and_observes_expiry_without_purging() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("kopipe-vault-{}", Ulid::new()));
    let store = Store::open_in_dir(&dir)?;
    let value = "winter orchard";
    let hash = kopipe_core::history_text_hash(value);
    let saved = store.record_secret("note".into(), "manual".into(), value.into(), None, 0)?;
    drop(store);

    let store = Store::open_in_dir(&dir)?;
    assert!(store.has_active_secret_hash(&hash, false)?);
    store
        .conn
        .execute("UPDATE secrets SET expires_at_ms = 1", [])?;
    assert!(!store.has_active_secret_hash(&hash, true)?);
    store.conn.execute("UPDATE secrets SET pinned = 1", [])?;
    assert!(store.has_active_secret_hash(&hash, false)?);
    store
        .conn
        .execute("UPDATE secrets SET deleted_at_ms = 1", [])?;
    assert!(!store.has_active_secret_hash(&hash, true)?);
    assert!(store.get_secret_item(saved.id)?.is_none());
    drop(store);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn stores_secrets_separately_with_audit_logs() {
    let store = Store::open_in_memory().expect("open in-memory store");
    let summary = store
        .record_secret(
            "OpenAI Key".to_string(),
            "openai_key".to_string(),
            "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz".to_string(),
            Some("ghostty".to_string()),
            24,
        )
        .expect("record secret");
    assert!(summary.masked_preview.starts_with("sk-proj-"));
    assert!(!summary.masked_preview.contains("1234567890"));

    let list = store.list_secrets("openai").expect("list secrets");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, summary.id);

    let full = store
        .get_secret_item(summary.id)
        .expect("get secret")
        .expect("exists");
    assert_eq!(
        full.secret_value,
        "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz"
    );

    store
        .record_secret_audit(
            summary.id,
            summary.label.clone(),
            "claude-code".to_string(),
            "approved_once".to_string(),
        )
        .expect("audit");
    let audits = store.list_secret_audits(10).expect("list audits");
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].decision, "approved_once");

    assert!(store.delete_secret(summary.id).expect("delete secret"));
    assert!(store.list_secrets("").expect("after delete").is_empty());
}

#[test]
fn secret_search_reaches_values_older_than_the_newest_two_hundred() -> Result<()> {
    let store = Store::open_in_memory()?;
    let oldest = store.record_secret("oldest".into(), "manual".into(), "v".into(), None, 0)?;
    store.conn.execute("UPDATE secrets SET created_at_ms = 1", [])?;
    for i in 0..200 {
        store.record_secret("newer".into(), "manual".into(), format!("v{i}"), None, 0)?;
    }
    assert_eq!(store.list_secrets("oldest")?, [SecretSummary { created_at_ms: 1, ..oldest }]);
    Ok(())
}

#[test]
fn concurrent_connections_record_every_copy() {
    let tmp_dir = std::env::temp_dir().join(format!("kopipe-conc-test-{}", Ulid::new()));
    let _init = Store::open_in_dir(&tmp_dir).expect("init store");

    let dir1 = tmp_dir.clone();
    let dir2 = tmp_dir.clone();
    let t1 = std::thread::spawn(move || {
        let store = Store::open_in_dir(&dir1).expect("open 1");
        for i in 0..20 {
            store
                .record_history(make_text_entry(&format!("worker1-{i}"), "app1"))
                .expect("record 1");
        }
    });
    let t2 = std::thread::spawn(move || {
        let store = Store::open_in_dir(&dir2).expect("open 2");
        for i in 0..20 {
            store
                .record_history(make_text_entry(&format!("worker2-{i}"), "app2"))
                .expect("record 2");
        }
    });
    t1.join().expect("join 1");
    t2.join().expect("join 2");

    let verify = Store::open_in_dir(&tmp_dir).expect("verify");
    assert_eq!(verify.history_count().unwrap(), 40);
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn equal_times_rank_the_same_in_every_search() -> Result<()> {
    let store = Store::open_in_memory()?;
    for i in 1..=2 {
        store.record_history(NewHistoryEntry::text("app", "", format!("example {i}")))?;
    }
    store.conn.execute("UPDATE history_items SET last_used_at_ms = 1", [])?;
    for (query, source_app) in [("", None), ("example", None), ("example", Some("app".to_string()))] {
        let query = HistoryQuery { query: query.into(), source_app, limit: 1, ..Default::default() };
        assert_eq!(store.search_history(&query)?[0].text_content.as_deref(), Some("example 2"));
    }
    Ok(())
}
