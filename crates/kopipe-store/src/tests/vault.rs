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

#[test]
fn an_empty_vault_starts_over_after_its_key_is_lost() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let save = |store: &Store, value: &str| store.record_secret("label".into(), "manual".into(), value.into(), None, 0);
    let store = Store::open_in_dir(dir.path())?;
    let id = save(&store, "old value")?.id;
    drop(store);
    fs::remove_file(dir.path().join("vault.key"))?;
    let store = Store::open_in_dir(dir.path())?;
    assert!(save(&store, "new value").is_err());
    store.delete_secret(id)?;
    let id = save(&store, "new value")?.id;
    drop(store);
    let store = Store::open_in_dir(dir.path())?;
    assert_eq!(store.get_secret_item(id)?.unwrap().secret_value, "new value");
    Ok(())
}

#[test]
fn opening_an_old_file_removes_secrets_from_its_unused_space() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_dir(dir.path())?;
    // v1.1.0 kept plain text and did not clear what it freed.
    store.conn.execute_batch("DROP TRIGGER vault_insert; PRAGMA secure_delete = OFF; PRAGMA user_version = 0")?;
    let value = |i: usize| format!("plain-secret-{i}-{}", "x".repeat(200));
    for i in 0..60 {
        store.conn.execute(
            "INSERT INTO secrets(id,label,detector,masked_preview,secret_value,content_hash,pinned,created_at_ms)
             VALUES (?1,'label','manual','••••••••',?2,?1,1,1)",
            params![Ulid::new().to_string(), value(i)],
        )?;
    }
    store.conn.execute_batch("DELETE FROM secrets WHERE rowid % 2; PRAGMA wal_checkpoint(TRUNCATE)")?;
    drop(store);
    let leaked = || -> Result<bool> {
        let mut found = false;
        for name in ["kopipe.db", "kopipe.db-wal"] {
            let bytes = fs::read(dir.path().join(name)).unwrap_or_default();
            found |= bytes.windows(13).any(|w| w == b"plain-secret-");
        }
        Ok(found)
    };
    assert!(leaked()?);
    let store = Store::open_in_dir(dir.path())?;
    assert!(!leaked()?);
    assert_eq!(store.list_secrets("")?.len(), 30);
    Ok(())
}

#[test]
fn vault_auto_migrates_legacy_key_to_keyring_and_supports_export_import_migrate() -> Result<()> {
    let dir = tempfile::tempdir()?;
    // Start with a file-backed vault containing a real secret.
    let file_store = Store::open_in_dir_with_policy(dir.path(), VaultKeyStorage::File)?;
    let secret = file_store.record_secret(
        "API Key".into(),
        "manual".into(),
        "sk-super-secret-value-123".into(),
        None,
        0,
    )?;
    let key_file = dir.path().join("vault.key");
    assert!(key_file.exists());
    drop(file_store);

    // Reopen with Auto policy and an available keyring: migrates key and deletes legacy file.
    let keyring = MemoryKeyring::available();
    let auto_store = Store::open_in_dir_with_policy(dir.path(), VaultKeyStorage::Auto)?;
    let exported = auto_store.export_vault_key_with(&keyring)?;
    assert!(exported.starts_with("kopipe-vk1:"));
    assert!(!key_file.exists(), "legacy vault.key should be deleted after verified migration");
    let status = auto_store.vault_key_status_with(&keyring);
    assert_eq!(status.location, KeyLocation::OsKeyring);
    assert!(status.keyring_available);
    assert!(!status.file_exists);

    // Existing secret still opens with the migrated key.
    let raw_cipher: Vec<u8> = auto_store.conn.query_row(
        "SELECT secret_value FROM secrets WHERE id = ?1",
        [secret.id.to_string()],
        |r| r.get(0),
    )?;
    let decrypted = auto_store
        .vault_with_backend(&keyring)?
        .open(&secret.id.to_string(), raw_cipher)?;
    assert_eq!(decrypted, "sk-super-secret-value-123");

    // Importing a mismatched key into a non-empty vault must be refused.
    let wrong_key = crate::key_store::format_exported_key(
        KeyPurpose::Vault,
        &crate::key_store::generate_random_key()?,
    );
    let mismatch = auto_store
        .import_vault_key_with(&wrong_key, &keyring)
        .unwrap_err();
    assert!(mismatch.to_string().contains("fingerprint does not match"));

    // Strict Keyring policy fails closed when keyring is unavailable.
    keyring.set_available(false);
    let strict_store = Store::open_in_dir_with_policy(dir.path(), VaultKeyStorage::Keyring)?;
    assert!(strict_store.vault_with_backend(&keyring).is_err());

    // Re-enabling keyring lets explicit migration move back to File cleanly.
    keyring.set_available(true);
    let migrated = auto_store.migrate_vault_key_with(VaultKeyStorage::File, &keyring)?;
    assert_eq!(migrated.location, KeyLocation::File);
    assert!(key_file.exists());
    assert!(keyring.raw_value(KeyPurpose::Vault).is_none());

    // Reopening in File mode still decrypts the original secret.
    let reopened = Store::open_in_dir_with_policy(dir.path(), VaultKeyStorage::File)?;
    assert_eq!(
        reopened.get_secret_item(secret.id)?.unwrap().secret_value,
        "sk-super-secret-value-123"
    );
    Ok(())
}
