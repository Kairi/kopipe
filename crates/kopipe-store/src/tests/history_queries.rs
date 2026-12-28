use super::*;

#[test]
fn recording_checks_the_hash_instead_of_scanning_the_collection() -> Result<()> {
    let store = Store::open_in_memory()?;
    let plan: String = store.conn.query_row(
        &format!("EXPLAIN QUERY PLAN SELECT {HISTORY_COLUMNS} FROM history_items
                  WHERE content_hash = ?1 AND deleted_at_ms IS NULL AND paste_later = ?2 LIMIT 1"),
        params!["sample", false],
        |row| row.get(3),
    )?;
    assert!(plan.contains("content_hash=?"), "{plan}");
    Ok(())
}

#[test]
fn later_migrates_only_manual_entries_and_keeps_its_own_page() -> Result<()> {
    let store = Store::open_in_memory()?;
    let note = store.record_history(NewHistoryEntry::text("kopipe-ui", "Manual Entry", "memo".into()))?;
    let prompt = store.record_history(NewHistoryEntry::text("agent:prompt", "Manual Entry", "prompt".into()))?;
    let clip = store.record_history(make_text_entry("latest", "editor"))?;
    store.conn.execute_batch(
        "DROP INDEX idx_history_browse;
         DROP INDEX idx_history_retention;
         DROP INDEX idx_history_active_hash;
         ALTER TABLE history_items DROP COLUMN paste_later;
         CREATE INDEX idx_history_content_hash ON history_items(content_hash, deleted_at_ms);
         UPDATE history_items SET last_used_at_ms = rowid;",
    )?;
    store.migrate()?;
    store.migrate()?;
    assert!(!store.get_history_item(prompt.id)?.unwrap().paste_later);
    assert!(store.get_history_item(note.id)?.unwrap().paste_later);
    let page = store.popup_history(1)?;
    assert_eq!(page.iter().map(|i| i.id).collect::<Vec<_>>(), [clip.id, note.id]);
    assert!(store.soft_delete(note.id)?);
    assert!(store.restore_history_item(note.id)?);
    assert!(store.get_history_item(note.id)?.unwrap().paste_later);
    Ok(())
}

#[test]
fn popup_merges_recent_clips_and_pins_once_with_stable_ties() -> Result<()> {
    let store = Store::open_in_memory()?;
    for name in [
        "old",
        "old pin",
        "middle",
        "recent pin",
        "recent",
        "deleted pin",
    ] {
        store.record_history(make_text_entry(name, "editor"))?;
    }
    store.conn.execute_batch(
        "UPDATE history_items SET last_used_at_ms = 42, pinned = rowid % 2 = 0,
         deleted_at_ms = CASE WHEN rowid = 6 THEN 999 END;",
    )?;
    let rows = store.popup_history(2)?;
    let texts: Vec<_> = rows
        .iter()
        .map(|row| row.text_content.as_deref().unwrap())
        .collect();
    assert_eq!(texts, ["recent", "recent pin", "old pin"]);
    assert!(store.popup_history(0)?.is_empty());
    Ok(())
}

#[test]
fn retention_accepts_large_limits_and_keeps_the_newest_tied_clip() -> Result<()> {
    let store = Store::open_in_memory()?;
    store.record_history(make_text_entry("first", "editor"))?;
    let second = store.record_history(make_text_entry("second", "editor"))?;
    store.conn.execute("UPDATE history_items SET last_used_at_ms = ?1", [now_ms()])?;
    assert_eq!(store.enforce_retention(usize::MAX, 30)?, 0);
    assert_eq!(store.enforce_retention(2, i64::MAX as u64)?, 0);
    assert_eq!(store.enforce_retention(1, 30)?, 1);
    assert_eq!(store.popup_history(2)?[0].id, second.id);
    Ok(())
}

#[test]
fn editing_a_snippet_keeps_its_usage_and_new_snippets_get_their_own_ids() -> Result<()> {
    let store = Store::open_in_memory()?;
    let save = |id, text: &str| store.upsert_snippet(id, None, text.into(), text.into(), None);
    let first = save(None, "first")?;
    let second = save(None, "second")?;
    assert_ne!(first.id, second.id);
    assert_ne!(first.id, Ulid::nil());
    store.mark_snippet_used(first.id)?;
    let edited = save(Some(first.id), "changed")?;
    assert_eq!(edited.use_count, 1);
    assert_eq!(store.list_snippets("")?.snippets, [edited, second]);
    Ok(())
}

#[test]
fn small_search_does_not_keep_a_buffer_for_the_entire_history() -> Result<()> {
    let store = Store::open_in_memory()?;
    for i in 0..128 {
        store.record_history(make_text_entry(&format!("Meeting {i}"), "editor"))?;
    }
    for query in ["Meeting", "no-such-phrase"] {
        let results = store.search_history(&HistoryQuery {
            query: query.into(),
            limit: 3,
            ..Default::default()
        })?;
        assert!(
            results.capacity() < 128,
            "{query} retained {} slots for {} results",
            results.capacity(),
            results.len()
        );
    }
    Ok(())
}

#[test]
fn limited_search_matches_stable_full_ranking() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_dir(dir.path())?;
    for i in 0..210 {
        let text = if i % 3 == 0 {
            format!("検索 Meeting {i}")
        } else {
            format!("Meeting {i}")
        };
        store.record_history(make_text_entry(
            &text,
            if i % 2 == 0 { "editor" } else { "web" },
        ))?;
    }
    // Within one second, distinct SQL timestamps produce tied recency scores.
    store.conn.execute_batch(
        "UPDATE history_items SET last_used_at_ms = rowid, use_count = rowid % 5,
         pinned = rowid % 31 = 0, deleted_at_ms = CASE WHEN rowid = 209 THEN 999 END;",
    )?;
    store.record_manual_text("kopipe-ui", "Meeting 検索".into())?;
    let mut stmt = store.conn.prepare(&format!(
        "SELECT {HISTORY_COLUMNS} FROM history_items WHERE deleted_at_ms IS NULL
         ORDER BY pinned DESC, last_used_at_ms DESC"
    ))?;
    let all = stmt.query_map([], row_to_history_item)?.collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(all.len(), 210);
    for (query, romaji) in [
        ("Meeting", true),
        ("app:editor", false),
        ("kensaku Meeting", true),
        ("kensaku Meeting", false),
        ("len:>10 uses:>1 app:web", false),
        ("kind:text Meeting", true),
        ("kopipe-ui", false),
        ("no-matches", true),
    ] {
        let matcher = KopipeMatcher::with_romaji(query, romaji);
        let mut expected: Vec<_> = all
            .iter()
            .filter(|item| matcher.matches_item(item))
            .cloned()
            .collect();
        expected.sort_by_cached_key(|item| std::cmp::Reverse(matcher.score_item(item)));
        assert_eq!(search_active_history(dir.path(), query, romaji, || false)?, expected);
        for limit in [1, 3, 20, 0, usize::MAX] {
            let results = store.search_history_with_romaji(
                &HistoryQuery {
                    query: query.into(),
                    limit,
                    ..Default::default()
                },
                romaji,
            )?;
            let count = if limit == 0 { 200 } else { limit };
            assert_eq!(
                results,
                expected[..count.min(expected.len())],
                "{query} limit {limit}"
            );
        }
    }
    Ok(())
}

#[test]
fn only_empty_search_can_skip_bad_rows_past_the_limit() -> Result<()> {
    let store = Store::open_in_memory()?;
    store.record_history(make_text_entry("Meeting", "editor"))?;
    store.record_history(make_text_entry("other", "web"))?;
    store.conn.execute(
        "UPDATE history_items SET id = 'bad', last_used_at_ms = 0 WHERE source_app = 'web'",
        [],
    )?;
    let mut query = HistoryQuery {
        limit: 1,
        ..Default::default()
    };
    assert_eq!(store.search_history(&query)?.len(), 1);
    query.query = "Meeting".into();
    assert!(store.search_history(&query).is_err());
    query.source_app = Some("EDITOR".into());
    assert_eq!(store.search_history(&query)?.len(), 1);
    Ok(())
}

#[test]
fn snapshot_cache_invalidates_across_all_mutations_and_db_recreation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_dir(dir.path())?;
    let first = store.record_history(make_text_entry("alpha unique token", "editor"))?;

    // Warm snapshot cache via popup search.
    let hits = search_active_history(dir.path(), "alpha", true, || false)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, first.id);

    // Insert must invalidate snapshot.
    let second = store.record_history(make_text_entry("alpha beta token", "editor"))?;
    let hits = search_active_history(dir.path(), "alpha", true, || false)?;
    assert_eq!(hits.len(), 2);

    // Update text must invalidate snapshot.
    store.update_history_text(first.id, "gamma replaced".into())?;
    assert_eq!(search_active_history(dir.path(), "alpha", true, || false)?.len(), 1);
    assert_eq!(search_active_history(dir.path(), "gamma", true, || false)?.len(), 1);

    // Pin toggle must invalidate snapshot and promote pinned row.
    store.toggle_pin(second.id)?;
    let pinned = search_active_history(dir.path(), "token", true, || false)?;
    assert_eq!(pinned.len(), 1);
    assert!(pinned[0].pinned);

    // Soft-delete & restore must invalidate snapshot.
    store.soft_delete(second.id)?;
    assert!(search_active_history(dir.path(), "beta", true, || false)?.is_empty());
    store.restore_history_item(second.id)?;
    assert_eq!(search_active_history(dir.path(), "beta", true, || false)?.len(), 1);

    // Direct SQL mutation (e.g., sync/maintenance) must trigger invalidation.
    store.conn.execute(
        "UPDATE history_items SET text_content = 'delta sql direct' WHERE id = ?1",
        [second.id.to_string()],
    )?;
    assert_eq!(search_active_history(dir.path(), "delta", true, || false)?.len(), 1);
    assert!(search_active_history(dir.path(), "beta", true, || false)?.is_empty());

    // Cancellation mid-search returns empty cleanly.
    assert!(search_active_history(dir.path(), "delta", true, || true)?.is_empty());

    // Recreating the database at the same path must not serve stale snapshot rows.
    drop(store);
    for suffix in ["kopipe.db", "kopipe.db-wal", "kopipe.db-shm"] {
        let p = dir.path().join(suffix);
        if p.exists() {
            std::fs::remove_file(p)?;
        }
    }
    let recreated = Store::open_in_dir(dir.path())?;
    recreated.record_history(make_text_entry("epsilon fresh db", "editor"))?;
    assert!(search_active_history(dir.path(), "delta", true, || false)?.is_empty());
    assert_eq!(search_active_history(dir.path(), "epsilon", true, || false)?.len(), 1);
    Ok(())
}

#[test]
fn search_falls_back_cleanly_without_history_meta_table() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_dir(dir.path())?;
    store.record_history(make_text_entry("legacy database item", "editor"))?;
    store.conn.execute_batch(
        "DROP TRIGGER IF EXISTS trg_history_items_rev_ins;
         DROP TRIGGER IF EXISTS trg_history_items_rev_upd;
         DROP TRIGGER IF EXISTS trg_history_items_rev_del;
         DROP TABLE IF EXISTS history_meta;",
    )?;
    let hits = search_active_history(dir.path(), "legacy", true, || false)?;
    assert_eq!(hits.len(), 1);
    let cli = store.search_history(&HistoryQuery {
        query: "legacy".into(),
        ..Default::default()
    })?;
    assert_eq!(cli.len(), 1);
    Ok(())
}
