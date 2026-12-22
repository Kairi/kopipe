use super::*;

fn secret(store: &Store, value: &str) -> Result<Ulid> {
    Ok(store
        .record_secret("key".into(), "key".into(), value.into(), None, 1)?
        .id)
}

fn has_payload(store: &Store, value: &str) -> Result<bool> {
    Ok(store.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_records WHERE instr(payload, CAST(? AS BLOB)) > 0)",
        [value],
        |r| r.get(0),
    )?)
}

#[test]
fn removes_deleted_and_expired_values_preserving_pins_and_audits() -> Result<()> {
    let store = Store::open_in_memory()?;
    let deleted = secret(&store, "secret-one")?;
    secret(&store, "secret-two")?;
    let pinned = secret(&store, "secret-three")?;
    store.toggle_secret_pin(pinned)?;
    store.record_secret_audit(deleted, "key".into(), "test".into(), "denied".into())?;
    assert!(store.delete_secret(deleted)?);
    assert!(!store.delete_secret(deleted)?);
    store
        .conn
        .execute("UPDATE secrets SET expires_at_ms = 1", [])?;
    assert_eq!(store.purge_expired_secrets()?, 1);
    assert_eq!(store.purge_expired_secrets()?, 0);
    assert!(store.get_secret_item(pinned)?.is_some());
    assert_eq!(store.list_secret_audits(5)?[0].secret_id, deleted);
    let count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM secrets", [], |r| r.get(0))?;
    assert_eq!(count, 1);
    assert_eq!(store.toggle_secret_pin(pinned)?, Some(false));
    assert!(
        !store
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM secrets)", [], |r| r
                .get::<_, bool>(0))?
    );
    Ok(())
}

#[test]
fn snippet_removal_scrubs_every_revision_atomically() -> Result<()> {
    let store = Store::open_in_memory()?;
    let save = |id, body: &str| {
        store.upsert_snippet(id, Some("folder"), "title".into(), body.into(), None)
    };
    let id = save(None, "old snippet")?.id;
    save(Some(id), "latest snippet")?;
    save(None, &format!("mentions {id}"))?;
    store.conn.execute_batch(
        "CREATE TEMP TRIGGER fail_scrub BEFORE UPDATE OF payload ON sync_records
         BEGIN SELECT RAISE(ABORT, 'write failure'); END;",
    )?;
    assert!(store.delete_snippet(id).is_err());
    assert_eq!(store.list_snippets("")?.snippets.len(), 2);
    store.conn.execute_batch("DROP TRIGGER fail_scrub")?;
    assert!(store.delete_snippet(id)?);
    assert!(!store.delete_snippet(id)?);
    let count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM snippets", [], |r| r.get(0))?;
    assert_eq!(count, 1);
    let mut stmt = store
        .conn
        .prepare("SELECT idx, payload FROM sync_records WHERE tag = 'snippet' ORDER BY idx")?;
    let records = stmt
        .query_map([], |r| Ok((r.get::<_, usize>(0)?, r.get::<_, Vec<u8>>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(records.len(), 4);
    for (expected, (idx, payload)) in records.iter().enumerate() {
        assert_eq!(*idx, expected);
        match serde_json::from_slice::<SnippetMutationRecord>(payload)? {
            SnippetMutationRecord::UpsertSnippet { snippet } => {
                assert_eq!(*idx, 2);
                assert_eq!(snippet.body, format!("mentions {id}"));
            }
            SnippetMutationRecord::DeleteSnippet { id: removed, .. } => assert_eq!(removed, id),
            _ => unreachable!(),
        }
    }
    Ok(())
}

#[test]
fn legacy_cleanup_requires_evidence_of_local_deletion() -> Result<()> {
    let store = Store::open_in_memory()?;
    secret(&store, "legacy secret")?;
    store.upsert_snippet(None, None, "title".into(), "legacy snippet".into(), None)?;
    let history = |text| store.record_history(make_text_entry(text, "editor"));
    let removed = history("legacy history")?.id;
    let orphan = history("missing without delete")?.id;
    let trashed = history("recoverable history")?.id;
    let restored = history("restored history")?.id;
    let remote = history("remote deletion")?.id;
    for id in [removed, trashed, restored, remote] {
        store.soft_delete(id)?;
    }
    store.restore_history_item(restored)?;
    store.conn.execute(
        "UPDATE sync_records SET host_id = 'remote'
         WHERE json_extract(CAST(payload AS TEXT), '$.id') = ?",
        [remote.to_string()],
    )?;
    for id in [removed, orphan, remote] {
        store
            .conn
            .execute("DELETE FROM history_items WHERE id = ?", [id.to_string()])?;
    }
    store.conn.execute_batch(
        "UPDATE snippets SET deleted_at_ms = 1;
         UPDATE secrets SET deleted_at_ms = 1;
         PRAGMA user_version = 0;",
    )?;
    // A matching ID alone must never select a future format, corrupt payload,
    // or a newer upsert that appears after the local Delete.
    let payload = |value| {
        format!(r#"{{"op":"upsert","item":{{"id":"{removed}","text_content":"{value}"}}}}"#)
    };
    store.conn.execute(
        "INSERT INTO sync_records VALUES
            ('new',?1,'history',-1,'v2',1,?2,NULL),
            ('bad',?1,'history',-2,'v1',1,X'FF',NULL),
            ('later',?1,'history',100,'v1',1,?3,NULL)",
        params![
            store.host_id(),
            payload("future").as_bytes(),
            payload("later copy").as_bytes()
        ],
    )?;
    let before = store.sync_record_count()?;
    store.migrate()?;
    store.migrate()?;
    assert_eq!(store.sync_record_count()?, before);
    assert_eq!(
        store.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM secrets) + (SELECT COUNT(*) FROM snippets)",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    assert!(!has_payload(&store, "legacy snippet")?);
    assert!(!has_payload(&store, "legacy history")?);
    for kept in [
        "missing without delete",
        "recoverable history",
        "restored history",
        "remote deletion",
        "future",
        "later copy",
    ] {
        assert!(has_payload(&store, kept)?, "{kept}");
    }
    Ok(())
}

#[test]
fn paste_only_reads_the_requested_history_state() -> Result<()> {
    let store = Store::open_in_memory()?;
    let id = store.record_history(make_text_entry("original", "app"))?.id;
    assert!(store.get_item_for_paste(id, true)?.is_none());
    assert!(store.soft_delete(id)?);
    assert!(store.get_history_item(id)?.is_none());
    assert!(store.get_item_for_paste(id, false)?.is_none());
    let item = store.get_item_for_paste(id, true)?.unwrap();
    assert_eq!(item.text_content.as_deref(), Some("original"));
    assert!(item.deleted_at_ms.is_some());
    assert!(store.restore_history_item(id)?);
    assert!(store.get_item_for_paste(id, true)?.is_none());
    assert_eq!(store.get_item_for_paste(id, false)?.unwrap().id, id);
    Ok(())
}

#[test]
fn restore_refreshes_retention_without_incrementing_usage() -> Result<()> {
    let store = Store::open_in_memory()?;
    let item = store.record_history(make_text_entry("once expired", "app"))?;
    store
        .conn
        .execute("UPDATE history_items SET last_used_at_ms = 1", [])?;
    assert_eq!(store.enforce_retention(20, 1)?, 1);
    assert!(store.restore_history_item(item.id)?);
    store.record_history(make_text_entry("next copy", "app"))?;
    assert_eq!(store.enforce_retention(20, 1)?, 0);
    let restored = store.get_history_item(item.id)?.unwrap();
    assert_eq!(restored.use_count, item.use_count);
    assert_eq!(restored.created_at_ms, item.created_at_ms);
    Ok(())
}

#[test]
fn purge_clears_database_pages_and_idle_wal() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("kopipe-pages-{}", Ulid::new()));
    let store = Store::open_in_dir(&dir)?;
    let marker = "unique-marker-to-delete";
    let item = store.record_history(make_text_entry(&marker.repeat(500), "editor"))?;
    store.soft_delete(item.id)?;
    store.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)")?;
    let contains = |name| -> Result<bool> {
        Ok(fs::read(dir.join(name))?
            .windows(marker.len())
            .any(|s| s == marker.as_bytes()))
    };
    assert!(contains("kopipe.db")?);
    assert!(contains("kopipe.db-wal")?);
    assert!(store.purge_history_item(item.id)?);
    assert!(!contains("kopipe.db")?);
    assert!(!contains("kopipe.db-wal")?);
    drop(store);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn deletion_does_not_wait_for_wal_readers_and_expired_values_go_on_reopen() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("kopipe-readers-{}", Ulid::new()));
    let store = Store::open_in_dir(&dir)?;
    let id = secret(&store, "reader-test")?;
    secret(&store, "expiry-test")?;
    let reader = Connection::open(dir.join("kopipe.db"))?;
    reader.execute_batch("BEGIN; SELECT * FROM secrets")?;
    let start = std::time::Instant::now();
    assert!(store.delete_secret(id)?);
    assert!(start.elapsed() < BUSY_TIMEOUT);
    let timeout = store
        .conn
        .pragma_query_value(None, "busy_timeout", |r| r.get::<_, u64>(0))?;
    assert_eq!(Duration::from_millis(timeout), BUSY_TIMEOUT);
    drop(reader);
    store
        .conn
        .execute("UPDATE secrets SET expires_at_ms = 1", [])?;
    drop(store);
    let store = Store::open_in_dir(&dir)?;
    let count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM secrets", [], |r| r.get(0))?;
    assert_eq!(count, 0);
    drop(store);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn migration_masks_old_previews_and_only_identifiable_custom_labels() -> Result<()> {
    let store = Store::open_in_memory()?;
    let custom = "Custom Secret (example)";
    let value = "example\n-----BEGIN PRIVATE KEY-----\nmaterial";
    let auto = store.record_secret(
        custom.into(),
        "custom_pattern".into(),
        value.into(),
        None,
        0,
    )?;
    let manual = store.record_secret(
        custom.into(),
        "manual".into(),
        "password:abcd".into(),
        None,
        0,
    )?;
    let provider = store.record_secret(
        "Project".into(),
        "openai_key".into(),
        "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz".into(),
        None,
        0,
    )?;
    for id in [auto.id, manual.id] {
        store.record_secret_audit(id, custom.into(), "test".into(), "denied".into())?;
    }
    store.conn.execute_batch(
        "PRAGMA user_version = 1;
         UPDATE secrets SET masked_preview = 'example ••••••' WHERE detector = 'custom_pattern';
         UPDATE secrets SET masked_preview = 'pas••••••abcd' WHERE detector = 'manual';",
    )?;
    store.migrate()?;
    let item = store.get_secret_item(auto.id)?.unwrap();
    assert_eq!(item.masked_preview, "••••••••");
    assert_eq!(item.label, "Custom Secret");
    assert_eq!(item.secret_value, value);
    assert_eq!(
        store.get_secret_item(provider.id)?.unwrap().masked_preview,
        "sk-proj-••••••wxyz"
    );
    let list = store.list_secrets("example")?;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, manual.id);
    assert_eq!(list[0].label, custom);
    assert_eq!(list[0].masked_preview, "••••••••");
    let audits = store.list_secret_audits(10)?;
    assert_eq!(audits.len(), 2);
    for audit in audits {
        let expected = if audit.secret_id == auto.id {
            "Custom Secret"
        } else {
            custom
        };
        assert_eq!(audit.secret_label, expected);
    }
    Ok(())
}

#[test]
fn migration_skips_future_schemas_and_retries_failed_cleanup() -> Result<()> {
    let store = Store::open_in_memory()?;
    secret(&store, "legacy secret")?;
    let id = store.record_history(make_text_entry("original", "app"))?.id;
    store.soft_delete(id)?;
    store.conn.execute_batch(
        "DELETE FROM history_items;
         UPDATE secrets SET expires_at_ms = 1;
         PRAGMA user_version = 3;
         CREATE TEMP TRIGGER fail_cleanup BEFORE UPDATE OF payload ON sync_records
         BEGIN SELECT RAISE(ABORT, 'write error'); END;",
    )?;
    let count = || {
        store
            .conn
            .query_row("SELECT COUNT(*) FROM secrets", [], |r| r.get::<_, i64>(0))
    };
    store.migrate()?;
    assert_eq!(count()?, 1);
    store
        .conn
        .execute_batch("PRAGMA user_version = 0; UPDATE secrets SET deleted_at_ms = 1")?;
    assert!(store.migrate().is_err());
    assert_eq!(count()?, 1);
    assert!(has_payload(&store, "original")?);
    store.conn.execute_batch("DROP TRIGGER fail_cleanup")?;
    store.migrate()?;
    assert_eq!(count()?, 0);
    assert!(!has_payload(&store, "original")?);
    Ok(())
}
