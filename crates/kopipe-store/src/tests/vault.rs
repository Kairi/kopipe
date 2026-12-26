use super::*;

#[test]
fn encrypts_legacy_text_and_rejects_tampering_or_key_loss() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Store::open_in_dir(dir.path());
    let store = open()?;
    let id = Ulid::new();
    let value = "移行テスト secret example";
    // Simulate an older schema without the write guard.
    store.conn.execute_batch("DROP TRIGGER vault_insert")?;
    let insert = "INSERT INTO secrets(id,label,detector,masked_preview,secret_value,
                    content_hash,pinned,created_at_ms)
                  VALUES (?, 'label','manual','••••••••',?,'hash',0,1)";
    store.conn.execute(insert, params![id.to_string(), value])?;
    drop(store);
    let store = open()?;
    assert!(
        store
            .conn
            .execute(insert, params![Ulid::new().to_string(), value])
            .is_err()
    );
    assert!(
        store
            .conn
            .execute("UPDATE secrets SET secret_value=?", [value])
            .is_err()
    );
    let mut encrypted: Vec<u8> =
        store
            .conn
            .query_row("SELECT secret_value FROM secrets", [], |r| r.get(0))?;
    assert!(
        !encrypted
            .windows(value.len())
            .any(|w| w == value.as_bytes())
    );
    assert_eq!(store.get_secret_item(id)?.unwrap().secret_value, value);
    assert!(store.vault()?.open("other", encrypted.clone()).is_err());
    encrypted[12] ^= 1;
    store
        .conn
        .execute("UPDATE secrets SET secret_value=?", [encrypted])?;
    assert!(store.get_secret_item(id).is_err());
    drop(store);
    let path = dir.path().join("vault.key");
    fs::write(&path, [42; 32])?;
    assert!(open()?.vault().is_err());
    fs::remove_file(&path)?;
    let store = open()?;
    assert!(
        store
            .record_secret("label".into(), "manual".into(), "another".into(), None, 0)
            .is_err()
    );
    assert!(!path.exists());
    Ok(())
}
