use super::*;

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
    let store = Store::open_in_memory()?;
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
    let all = store.search_history(&HistoryQuery {
        limit: usize::MAX,
        ..Default::default()
    })?;
    assert_eq!(all.len(), 209);
    for (query, romaji) in [
        ("Meeting", true),
        ("app:editor", false),
        ("kensaku Meeting", true),
        ("kensaku Meeting", false),
    ] {
        let matcher = KopipeMatcher::with_romaji(query, romaji);
        let mut expected: Vec<_> = all
            .iter()
            .filter(|item| matcher.matches_item(item))
            .cloned()
            .collect();
        expected.sort_by_cached_key(|item| std::cmp::Reverse(matcher.score_item(item)));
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
