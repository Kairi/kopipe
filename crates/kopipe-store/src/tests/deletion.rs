use super::*;

fn secret(store: &Store, value: &str) -> Result<Ulid> {
    Ok(store
        .record_secret("key".into(), "key".into(), value.into(), None, 1)?
        .id)
}

// Releases up to v1.1.0 append rows like this one.
fn log_old_copy(store: &Store) -> Result<()> {
    store.conn.execute(
        "INSERT INTO sync_records VALUES ('old', 'host', 'history', 0, 'v1', 1, 'old copy', NULL)",
        [],
    )?;
    Ok(())
}

#[test]
fn out_of_range_expiry_does_not_replace_a_valid_secret_expiry() -> Result<()> {
    let store = Store::open_in_memory()?;
    let save = |hours| store.record_secret("key".into(), "manual".into(), "sample".into(), None, hours);
    let original = save(1)?;
    assert!(save(i64::MAX as u64).is_err());
    assert_eq!(store.list_secrets("")?, [original]);
    Ok(())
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
fn permanent_deletion_clears_the_old_log_or_changes_nothing() -> Result<()> {
    let store = Store::open_in_memory()?;
    let clip = store.record_history(make_text_entry("clip", "editor"))?.id;
    store.soft_delete(clip)?;
    let snippet = store.upsert_snippet(None, None, "title".into(), "body".into(), None)?.id;
    assert_eq!(store.sync_record_count()?, 0);

    log_old_copy(&store)?;
    store.conn.execute_batch(
        "CREATE TEMP TRIGGER fail_clear BEFORE DELETE ON sync_records
         BEGIN SELECT RAISE(ABORT, 'write failure'); END;",
    )?;
    assert!(store.purge_history_item(clip).is_err());
    assert!(store.delete_snippet(snippet).is_err());
    assert_eq!(store.list_trashed_history(10)?.len(), 1);
    assert_eq!(store.list_snippets("")?.snippets.len(), 1);
    store.conn.execute_batch("DROP TRIGGER fail_clear")?;

    assert!(store.purge_history_item(clip)?);
    assert!(!store.purge_history_item(clip)?);
    assert_eq!(store.sync_record_count()?, 0);
    log_old_copy(&store)?;
    assert!(store.delete_snippet(snippet)?);
    assert!(!store.delete_snippet(snippet)?);
    assert_eq!(store.sync_record_count()?, 0);
    assert!(store.list_trashed_history(10)?.is_empty());
    assert!(store.list_snippets("")?.snippets.is_empty());
    Ok(())
}

#[test]
fn migration_clears_the_old_log_once_and_keeps_saved_items() -> Result<()> {
    let store = Store::open_in_memory()?;
    let kept = store.record_history(make_text_entry("kept", "editor"))?;
    let trashed = store.record_history(make_text_entry("trashed", "editor"))?.id;
    store.soft_delete(trashed)?;
    store.upsert_snippet(None, None, "kept".into(), "body".into(), None)?;
    let removed = store.upsert_snippet(None, None, "removed".into(), "body".into(), None)?.id;
    store.conn.execute(
        "UPDATE snippets SET deleted_at_ms = 1 WHERE id = ?",
        [removed.to_string()],
    )?;
    for version in 0..=2 {
        log_old_copy(&store)?;
        store.conn.pragma_update(None, "user_version", version)?;
        store.migrate()?;
        assert_eq!(store.sync_record_count()?, 0, "from version {version}");
    }
    assert_eq!(store.get_history_item(kept.id)?, Some(kept));
    assert_eq!(store.list_trashed_history(10)?[0].id, trashed);
    let snippets: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM snippets", [], |r| r.get(0))?;
    assert_eq!(snippets, 1);
    log_old_copy(&store)?;
    store.migrate()?;
    assert_eq!(store.sync_record_count()?, 1);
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
    log_old_copy(&store)?;
    store.conn.execute_batch(
        "UPDATE secrets SET expires_at_ms = 1;
         PRAGMA user_version = 5;
         CREATE TEMP TRIGGER fail_cleanup BEFORE DELETE ON sync_records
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
    assert_eq!(store.sync_record_count()?, 1);
    store.conn.execute_batch("DROP TRIGGER fail_cleanup")?;
    store.migrate()?;
    assert_eq!(count()?, 0);
    assert_eq!(store.sync_record_count()?, 0);
    Ok(())
}

#[test]
fn a_new_copy_clears_the_files_that_apps_got_a_day_ago() -> Result<()> {
    let store = Store::open_in_memory()?;
    let made = Ulid::from_parts(now_ms() as u64 - 86_400_001, 0);
    let files = store
        .ephemeral_dir
        .as_ref()
        .unwrap()
        .join("blobs")
        .join(format!("drag-{made}"));
    std::fs::create_dir(&files)?;
    store.enforce_retention(20, 30)?;
    assert!(!files.exists());
    Ok(())
}
