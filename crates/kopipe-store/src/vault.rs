use crate::Store;
use crate::key_store::{
    KeyLocation, KeyPurpose, KeyStatus, KeyringBackend, OsKeyring, format_exported_key,
    inspect_key_status, load_key, migrate_key, parse_exported_key, save_key,
};
use anyhow::{Context, Result, anyhow, ensure};
use kopipe_core::VaultKeyStorage;
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, params};
use std::path::Path;

pub(super) struct VaultKey {
    raw: [u8; 32],
    key: LessSafeKey,
    fingerprint: blake3::Hash,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("Vault random source unavailable"))?;
    Ok(bytes)
}

impl VaultKey {
    pub(super) fn new(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() == 32, "Invalid Vault key length");
        let mut raw = [0u8; 32];
        raw.copy_from_slice(bytes);
        let key = UnboundKey::new(&AES_256_GCM, &raw).map_err(|_| anyhow!("Invalid Vault key"))?;
        Ok(Self {
            raw,
            key: LessSafeKey::new(key),
            fingerprint: blake3::hash(&raw),
        })
    }

    pub(super) fn ephemeral() -> Result<Self> {
        Self::new(&random::<32>()?)
    }

    fn load_with(
        path: &Path,
        policy: VaultKeyStorage,
        create: bool,
        backend: &dyn KeyringBackend,
    ) -> Result<Self> {
        let (bytes, _) = load_key(KeyPurpose::Vault, policy, path, create, backend)?;
        Self::new(&bytes)
    }

    pub(super) fn raw_bytes(&self) -> &[u8; 32] {
        &self.raw
    }

    pub(super) fn seal(&self, id: &str, value: &str) -> Result<Vec<u8>> {
        let nonce = random::<12>()?;
        let mut data = value.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(id.as_bytes()),
                &mut data,
            )
            .map_err(|_| anyhow!("Vault encryption failed"))?;
        Ok([nonce.as_slice(), &data].concat())
    }

    pub(super) fn open(&self, id: &str, mut data: Vec<u8>) -> Result<String> {
        ensure!(
            data.len() >= 12 + AES_256_GCM.tag_len(),
            "Incomplete Vault value"
        );
        let (nonce, body) = data.split_at_mut(12);
        let clear = self
            .key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce)
                    .map_err(|_| anyhow!("Invalid Vault nonce"))?,
                Aad::from(id.as_bytes()),
                body,
            )
            .map_err(|_| anyhow!("Vault authentication failed"))?;
        Ok(std::str::from_utf8(clear)?.to_owned())
    }
}

impl Store {
    pub(super) fn vault(&self) -> Result<&VaultKey> {
        let backend = OsKeyring::for_path(&self.key_path);
        self.vault_with_backend(&backend)
    }

    pub(super) fn vault_with_backend(&self, backend: &dyn KeyringBackend) -> Result<&VaultKey> {
        if let Some(key) = self.vault_key.get() {
            return Ok(key);
        }
        let path = &self.key_path;
        let fingerprint: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| r.get(0))
            .optional()?;
        // Without the old key nothing else can be read, but an empty Vault can start over.
        let unused = !self.conn.prepare("SELECT 1 FROM secrets")?.exists([])?;
        let key = VaultKey::load_with(path, self.key_storage, fingerprint.is_none() || unused, backend)
            .with_context(|| {
                format!(
                    "Cannot load Vault key (policy={}, fallback path={}). Restore the original key.",
                    self.key_storage.as_str(),
                    path.display()
                )
            })?;
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_key_v1 SELECT 1, ?
             WHERE NOT EXISTS (SELECT 1 FROM vault_key_v1) OR NOT EXISTS (SELECT 1 FROM secrets)",
            [key.fingerprint.as_bytes().as_slice()],
        )?;
        let stored: Vec<u8> =
            self.conn
                .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| r.get(0))?;
        ensure!(
            stored == key.fingerprint.as_bytes(),
            "Wrong Vault key (expected fingerprint mismatch for {})",
            path.display()
        );
        Ok(self.vault_key.get_or_init(|| key))
    }

    pub fn vault_key_status(&self) -> KeyStatus {
        let backend = OsKeyring::for_path(&self.key_path);
        self.vault_key_status_with(&backend)
    }

    pub fn vault_key_status_with(&self, backend: &dyn KeyringBackend) -> KeyStatus {
        inspect_key_status(KeyPurpose::Vault, self.key_storage, &self.key_path, backend)
    }

    pub fn export_vault_key(&self) -> Result<String> {
        let backend = OsKeyring::for_path(&self.key_path);
        self.export_vault_key_with(&backend)
    }

    pub fn export_vault_key_with(&self, backend: &dyn KeyringBackend) -> Result<String> {
        let key = self.vault_with_backend(backend)?;
        Ok(format_exported_key(KeyPurpose::Vault, key.raw_bytes()))
    }

    pub fn import_vault_key(&self, encoded: &str) -> Result<KeyLocation> {
        let backend = OsKeyring::for_path(&self.key_path);
        self.import_vault_key_with(encoded, &backend)
    }

    pub fn import_vault_key_with(
        &self,
        encoded: &str,
        backend: &dyn KeyringBackend,
    ) -> Result<KeyLocation> {
        let bytes = parse_exported_key(KeyPurpose::Vault, encoded)?;
        let candidate = VaultKey::new(&bytes)?;
        let has_secrets = self.conn.prepare("SELECT 1 FROM secrets")?.exists([])?;
        if has_secrets
            && let Some(stored) = self
                .conn
                .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .optional()?
        {
            ensure!(
                stored == candidate.fingerprint.as_bytes(),
                "Refusing to import Vault key: fingerprint does not match existing encrypted secrets in database"
            );
        }
        let loc = save_key(
            KeyPurpose::Vault,
            self.key_storage,
            &self.key_path,
            &bytes,
            backend,
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_key_v1(singleton, fingerprint) VALUES (1, ?)",
            [candidate.fingerprint.as_bytes().as_slice()],
        )?;
        Ok(loc)
    }

    pub fn migrate_vault_key(&self, target_policy: VaultKeyStorage) -> Result<KeyStatus> {
        let backend = OsKeyring::for_path(&self.key_path);
        self.migrate_vault_key_with(target_policy, &backend)
    }

    pub fn migrate_vault_key_with(
        &self,
        target_policy: VaultKeyStorage,
        backend: &dyn KeyringBackend,
    ) -> Result<KeyStatus> {
        // Ensure a key exists first if the Vault is initialized, then migrate cleanly.
        migrate_key(KeyPurpose::Vault, target_policy, &self.key_path, backend)
    }

    pub(super) fn encrypt_legacy_values(&self) -> Result<()> {
        // A recorder left running across an upgrade must not write new plaintext.
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS vault_key_v1(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1), fingerprint BLOB NOT NULL);
             CREATE TRIGGER IF NOT EXISTS vault_insert BEFORE INSERT ON secrets
                WHEN typeof(NEW.secret_value) <> 'blob'
                BEGIN SELECT RAISE(ABORT, 'Vault requires encrypted values'); END;
             CREATE TRIGGER IF NOT EXISTS vault_update BEFORE UPDATE OF secret_value ON secrets
                WHEN typeof(NEW.secret_value) <> 'blob'
                BEGIN SELECT RAISE(ABORT, 'Vault requires encrypted values'); END;",
        )?;
        let legacy = "SELECT id FROM secrets WHERE typeof(secret_value)='text'";
        if !self.conn.prepare(legacy)?.exists([])? {
            return Ok(());
        }
        let key = self.vault()?;
        self.with_immediate_tx(|| {
            let ids = self
                .conn
                .prepare(legacy)?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                let value: String = self.conn.query_row(
                    "SELECT secret_value FROM secrets WHERE id=?",
                    [&id],
                    |r| r.get(0),
                )?;
                self.conn.execute(
                    "UPDATE secrets SET secret_value=? WHERE id=?",
                    params![key.seal(&id, &value)?, id],
                )?;
            }
            Ok(())
        })?;
        self.checkpoint_deletion();
        Ok(())
    }
}
