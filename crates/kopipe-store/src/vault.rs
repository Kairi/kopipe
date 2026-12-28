use crate::Store;
use crate::key_store::{
    KeyLoadOptions, KeyLocation, KeyPurpose, KeyStatus, KeyringBackend, OsKeyring,
    acquire_key_lock, format_exported_key, inspect_key_status, load_key_with_options, migrate_key,
    parse_exported_key, save_key_locked,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use kopipe_core::VaultKeyStorage;
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, params};
use std::path::Path;
use std::sync::Arc;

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
        opts: KeyLoadOptions<'_>,
        backend: &dyn KeyringBackend,
    ) -> Result<Self> {
        let (bytes, _) = load_key_with_options(KeyPurpose::Vault, policy, path, opts, backend)?;
        Self::new(&bytes)
    }

    pub(super) fn raw_bytes(&self) -> &[u8; 32] {
        &self.raw
    }

    pub(super) fn fingerprint_bytes(&self) -> &[u8; 32] {
        self.fingerprint.as_bytes()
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

/// Snapshot of what the daemon needs to unlock or pre-load the Vault key OUTSIDE `Mutex<Store>`.
#[derive(Debug, Clone)]
pub struct VaultUnlockPlan {
    pub policy: VaultKeyStorage,
    pub key_path: std::path::PathBuf,
    pub create: bool,
    pub trusted_vault_fingerprint: Option<[u8; 32]>,
    pub existing_key_expected: bool,
}

/// Execute OS keyring unlock / file read strictly outside `Mutex<Store>`.
pub fn resolve_vault_key_bytes_unlocked(
    plan: &VaultUnlockPlan,
    backend: &dyn KeyringBackend,
) -> Result<[u8; 32]> {
    let opts = KeyLoadOptions {
        create: plan.create,
        trusted_vault_fingerprint: plan.trusted_vault_fingerprint.as_ref(),
        existing_key_expected: plan.existing_key_expected,
    };
    let (bytes, _) = load_key_with_options(
        KeyPurpose::Vault,
        plan.policy,
        &plan.key_path,
        opts,
        backend,
    )?;
    Ok(bytes)
}

impl Store {
    fn active_key_storage(&self) -> Result<VaultKeyStorage> {
        self.key_storage
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ok_or_else(|| {
                anyhow!("config.toml is malformed; fix config.toml before accessing Vault keys")
            })
    }

    /// Update the open Store's active key-storage policy (e.g. after daemon config reload).
    pub fn set_key_storage(&self, policy: VaultKeyStorage) {
        *self.key_storage.lock().unwrap_or_else(|e| e.into_inner()) = Some(policy);
        // Drop cached key so next Vault operation validates against the updated policy & DB.
        if !self.key_path.as_os_str().is_empty() {
            *self.vault_key.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Prepare an unlocked keyring fetch plan if the cached Vault key is missing or stale
    /// compared to `vault_key_v1`. Returns `None` when the cached key already matches DB.
    pub fn vault_unlock_plan(&self) -> Result<Option<VaultUnlockPlan>> {
        let policy = self.active_key_storage()?;
        if self.key_path.as_os_str().is_empty() {
            // In-memory store uses its ephemeral key directly.
            return Ok(None);
        }
        let stored: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| r.get(0))
            .optional()?;
        if let Some(cached) = self.vault_key.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && stored.as_deref() == Some(cached.fingerprint_bytes().as_slice())
        {
            return Ok(None);
        }
        let has_secrets = self.conn.prepare("SELECT 1 FROM secrets")?.exists([])?;
        let trusted_vault_fingerprint = if has_secrets {
            stored.as_deref().and_then(|b| <[u8; 32]>::try_from(b).ok())
        } else {
            None
        };
        Ok(Some(VaultUnlockPlan {
            policy,
            key_path: self.key_path.clone(),
            create: stored.is_none() || !has_secrets,
            trusted_vault_fingerprint,
            existing_key_expected: stored.is_some(),
        }))
    }

    /// Install key bytes pre-loaded outside `Mutex<Store>`, verifying against `vault_key_v1`
    /// atomically inside a write transaction if initialization is needed.
    pub fn install_unlocked_vault_key(&self, bytes: [u8; 32]) -> Result<()> {
        let candidate = Arc::new(VaultKey::new(&bytes)?);
        self.with_immediate_tx(|| {
            self.verify_or_init_vault_fingerprint(&candidate)?;
            Ok(())
        })?;
        *self.vault_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(candidate);
        Ok(())
    }

    fn verify_or_init_vault_fingerprint(&self, key: &VaultKey) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_key_v1 SELECT 1, ?
             WHERE NOT EXISTS (SELECT 1 FROM vault_key_v1) OR NOT EXISTS (SELECT 1 FROM secrets)",
            [key.fingerprint_bytes().as_slice()],
        )?;
        let stored: Vec<u8> =
            self.conn
                .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| r.get(0))?;
        ensure!(
            stored == key.fingerprint_bytes(),
            "Wrong Vault key (expected fingerprint mismatch for {})",
            self.key_path.display()
        );
        Ok(())
    }

    pub(super) fn vault(&self) -> Result<Arc<VaultKey>> {
        let backend = OsKeyring::for_path(&self.key_path);
        self.vault_with_backend(&backend)
    }

    pub(super) fn vault_with_backend(&self, backend: &dyn KeyringBackend) -> Result<Arc<VaultKey>> {
        // In-memory store always keeps its ephemeral key.
        if self.key_path.as_os_str().is_empty() {
            let guard = self.vault_key.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(key) = guard.as_ref() {
                return Ok(key.clone());
            }
            bail!("Ephemeral Vault key missing");
        }
        let policy = self.active_key_storage()?;

        let stored: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT fingerprint FROM vault_key_v1", [], |r| r.get(0))
            .optional()?;

        // Cache hit ONLY when DB fingerprint still matches the cached key!
        if let Some(cached) = self.vault_key.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && stored.as_deref() == Some(cached.fingerprint_bytes().as_slice())
        {
            return Ok(cached.clone());
        }

        let has_secrets = self.conn.prepare("SELECT 1 FROM secrets")?.exists([])?;
        let trusted_fp = if has_secrets {
            stored.as_deref().and_then(|b| <[u8; 32]>::try_from(b).ok())
        } else {
            None
        };
        let opts = KeyLoadOptions {
            create: stored.is_none() || !has_secrets,
            trusted_vault_fingerprint: trusted_fp.as_ref(),
            existing_key_expected: stored.is_some(),
        };
        let key = Arc::new(
            VaultKey::load_with(&self.key_path, policy, opts, backend).with_context(|| {
                format!(
                    "Cannot load Vault key (policy={}, fallback path={}). Restore the original key.",
                    policy.as_str(),
                    self.key_path.display()
                )
            })?,
        );
        self.verify_or_init_vault_fingerprint(&key)?;
        *self.vault_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(key.clone());
        Ok(key)
    }

    pub fn vault_key_status(&self) -> KeyStatus {
        let backend = OsKeyring::for_path(&self.key_path);
        self.vault_key_status_with(&backend)
    }

    pub fn vault_key_status_with(&self, backend: &dyn KeyringBackend) -> KeyStatus {
        let policy = self
            .key_storage
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(VaultKeyStorage::Auto);
        inspect_key_status(KeyPurpose::Vault, policy, &self.key_path, backend)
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
        let policy = self.active_key_storage()?;
        let bytes = parse_exported_key(KeyPurpose::Vault, encoded)?;
        let candidate = Arc::new(VaultKey::new(&bytes)?);

        // Serialize key mutations per profile and update keystore + DB fingerprint atomically.
        let _key_lock = acquire_key_lock(KeyPurpose::Vault, &self.key_path)?;
        let loc = self.with_immediate_tx(|| {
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
                    stored == candidate.fingerprint_bytes(),
                    "Refusing to import Vault key: fingerprint does not match existing encrypted secrets in database"
                );
            }
            let loc = save_key_locked(KeyPurpose::Vault, policy, &self.key_path, &bytes, backend)?;
            self.conn.execute(
                "INSERT OR REPLACE INTO vault_key_v1(singleton, fingerprint) VALUES (1, ?)",
                [candidate.fingerprint_bytes().as_slice()],
            )?;
            Ok(loc)
        })?;
        // Immediately refresh this Store's cached key to the newly imported key.
        *self.vault_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(candidate);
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
        let _ = self.active_key_storage()?;
        let status = migrate_key(KeyPurpose::Vault, target_policy, &self.key_path, backend)?;
        // Keep the open Store's active policy aligned with the migrated storage target.
        *self.key_storage.lock().unwrap_or_else(|e| e.into_inner()) = Some(target_policy);
        Ok(status)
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
