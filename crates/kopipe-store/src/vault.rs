use crate::Store;
use anyhow::{Context, Result, anyhow, ensure};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, params};
use std::{fs, io::Write, path::Path};

pub(super) struct VaultKey {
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
        let key = UnboundKey::new(&AES_256_GCM, bytes).map_err(|_| anyhow!("Invalid Vault key"))?;
        Ok(Self {
            key: LessSafeKey::new(key),
            fingerprint: blake3::hash(bytes),
        })
    }

    pub(super) fn ephemeral() -> Result<Self> {
        Self::new(&random::<32>()?)
    }

    fn load(path: &Path, create: bool) -> Result<Self> {
        if create && !path.try_exists()? {
            let parent = path.parent().context("Missing Vault key directory")?;
            fs::create_dir_all(parent)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(&random::<32>()?)?;
            tmp.as_file().sync_all()?;
            if let Err(err) = tmp.persist_noclobber(path)
                && err.error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(err.into());
            }
            #[cfg(unix)]
            fs::File::open(parent)?.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                fs::symlink_metadata(path)?.permissions().mode() & 0o077 == 0,
                "Vault key must be private (chmod 600)"
            );
        }
        Self::new(&fs::read(path)?)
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
        let key = VaultKey::load(path, fingerprint.is_none() || unused).with_context(|| {
            format!(
                "Cannot load Vault key at {}. Restore the original key.",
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
            "Wrong Vault key at {}",
            path.display()
        );
        Ok(self.vault_key.get_or_init(|| key))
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
