use crate::key_store::{
    KEY_LEN, KeyLocation, KeyPurpose, KeyStatus, KeyringBackend, OsKeyring,
    acquire_key_lock, format_exported_key, generate_random_key, inspect_key_with_bytes, load_key,
    parse_exported_key, save_key, save_key_locked,
};
use anyhow::{Context, Result, ensure};
use kopipe_core::{EncryptedSyncEvent, SyncEvent, SyncPayload, VaultKeyStorage};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use ring::rand::{SecureRandom, SystemRandom};
use std::path::Path;
use ulid::Ulid;

const SYNC_HKDF_SALT: &[u8] = b"kopipe-sync-v2";
const EVENT_KEY_INFO: &[u8] = b"event-payload-aes-256-gcm";
const BLOB_KEY_INFO: &[u8] = b"blob-aes-256-gcm";
const BLOB_ID_KEY_INFO: &[u8] = b"blob-wire-id-blake3";
const ITEM_TOKEN_KEY_INFO: &[u8] = b"history-item-token-blake3";

struct KeyLen32;
impl hkdf::KeyType for KeyLen32 {
    fn len(&self) -> usize {
        32
    }
}

pub(crate) fn derive_subkey(prk: &hkdf::Prk, info: &[u8]) -> Result<[u8; 32]> {
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, KeyLen32)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed"))?;
    let mut out = [0u8; 32];
    okm.fill(&mut out)
        .map_err(|_| anyhow::anyhow!("HKDF fill failed"))?;
    Ok(out)
}

pub(crate) fn random_nonce() -> Result<[u8; 12]> {
    let mut nonce = [0u8; 12];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow::anyhow!("Sync random source unavailable"))?;
    Ok(nonce)
}

fn push_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

struct EventAadFields<'a> {
    id: Ulid,
    host_id: &'a str,
    hostname: &'a str,
    tag: kopipe_core::SyncTag,
    seq: i64,
    timestamp_ms: i64,
    key_id: &'a str,
    item_token: Option<&'a str>,
    is_purge: bool,
}

/// Application-layer E2EE cipher for Tailscale Sync Protocol v2.
/// Derives independent AES-256-GCM subkeys for events and blobs plus keyed BLAKE3 keys
/// for blob wire IDs and purge correlation tokens from a shared 32-byte master Sync Key.
pub struct SyncCipher {
    key_id: String,
    event_key: LessSafeKey,
    blob_key: LessSafeKey,
    blob_id_key: [u8; 32],
    item_token_key: [u8; 32],
}

impl SyncCipher {
    pub fn from_bytes(master: &[u8; KEY_LEN]) -> Result<Self> {
        let mut id_hasher = blake3::Hasher::new();
        id_hasher.update(b"kopipe-sync-key-id-v2:");
        id_hasher.update(master);
        let key_id = id_hasher.finalize().to_hex()[..16].to_string();

        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, SYNC_HKDF_SALT);
        let prk = salt.extract(master);
        let event_raw = derive_subkey(&prk, EVENT_KEY_INFO)?;
        let blob_raw = derive_subkey(&prk, BLOB_KEY_INFO)?;
        let blob_id_key = derive_subkey(&prk, BLOB_ID_KEY_INFO)?;
        let item_token_key = derive_subkey(&prk, ITEM_TOKEN_KEY_INFO)?;

        let event_key = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &event_raw)
                .map_err(|_| anyhow::anyhow!("Invalid sync event key"))?,
        );
        let blob_key = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &blob_raw)
                .map_err(|_| anyhow::anyhow!("Invalid sync blob key"))?,
        );

        Ok(Self {
            key_id,
            event_key,
            blob_key,
            blob_id_key,
            item_token_key,
        })
    }

    pub fn from_exported(encoded: &str) -> Result<Self> {
        let bytes = parse_exported_key(KeyPurpose::Sync, encoded)?;
        Self::from_bytes(&bytes)
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Deterministic keyed BLAKE3 wire ID for a plaintext blob hash so Relay-Only Hubs can
    /// deduplicate encrypted blobs without seeing the plaintext image hash.
    pub fn blob_wire_id(&self, plain_hash: &str) -> String {
        blake3::keyed_hash(&self.blob_id_key, plain_hash.as_bytes())
            .to_hex()
            .to_string()
    }

    /// Deterministic keyed BLAKE3 token for a history item ULID so a Relay-Only Hub can
    /// delete prior encrypted envelopes for a purged item without learning the ULID.
    pub fn history_item_token(&self, id: Ulid) -> String {
        blake3::keyed_hash(&self.item_token_key, id.to_string().as_bytes())
            .to_hex()
            .to_string()
    }

    fn event_aad(fields: &EventAadFields<'_>) -> Vec<u8> {
        let mut out = Vec::with_capacity(160);
        out.extend_from_slice(b"kopipe-sync-v2-event\0");
        push_len_prefixed(&mut out, fields.id.to_string().as_bytes());
        push_len_prefixed(&mut out, fields.host_id.as_bytes());
        push_len_prefixed(&mut out, fields.hostname.as_bytes());
        push_len_prefixed(&mut out, fields.tag.as_str().as_bytes());
        out.extend_from_slice(&fields.seq.to_be_bytes());
        out.extend_from_slice(&fields.timestamp_ms.to_be_bytes());
        push_len_prefixed(&mut out, fields.key_id.as_bytes());
        match fields.item_token {
            Some(tok) => {
                out.push(1);
                push_len_prefixed(&mut out, tok.as_bytes());
            }
            None => out.push(0),
        }
        out.push(u8::from(fields.is_purge));
        out
    }

    fn blob_aad(wire_id: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(96);
        out.extend_from_slice(b"kopipe-sync-v2-blob\0");
        push_len_prefixed(&mut out, wire_id.as_bytes());
        out
    }

    pub fn encrypt_event(&self, event: &SyncEvent) -> Result<EncryptedSyncEvent> {
        let (item_token, is_purge) = match event.payload.item_target() {
            Some((target_id, purge)) => (Some(self.history_item_token(target_id)), purge),
            None => (None, false),
        };
        let aad = Self::event_aad(&EventAadFields {
            id: event.id,
            host_id: &event.host_id,
            hostname: &event.hostname,
            tag: event.tag,
            seq: event.seq,
            timestamp_ms: event.timestamp_ms,
            key_id: &self.key_id,
            item_token: item_token.as_deref(),
            is_purge,
        });
        let nonce = random_nonce()?;
        let mut buf = serde_json::to_vec(&event.payload)?;
        self.event_key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&aad),
                &mut buf,
            )
            .map_err(|_| anyhow::anyhow!("Sync event encryption failed"))?;
        let mut raw = Vec::with_capacity(12 + buf.len());
        raw.extend_from_slice(&nonce);
        raw.extend_from_slice(&buf);
        Ok(EncryptedSyncEvent {
            id: event.id,
            host_id: event.host_id.clone(),
            hostname: event.hostname.clone(),
            tag: event.tag,
            seq: event.seq,
            timestamp_ms: event.timestamp_ms,
            key_id: self.key_id.clone(),
            ciphertext: kopipe_core::base64::encode(&raw),
            item_token,
            is_purge,
        })
    }

    pub fn decrypt_event(&self, env: &EncryptedSyncEvent) -> Result<SyncEvent> {
        ensure!(
            env.key_id == self.key_id,
            "Sync key mismatch (received key_id={}, local key_id={}). Import the same Sync Key on all machines.",
            env.key_id,
            self.key_id
        );
        let mut raw = kopipe_core::base64::decode(&env.ciphertext).context("decode encrypted sync event")?;
        ensure!(
            raw.len() >= 12 + AES_256_GCM.tag_len(),
            "Truncated encrypted sync event"
        );
        let (nonce, body) = raw.split_at_mut(12);
        let aad = Self::event_aad(&EventAadFields {
            id: env.id,
            host_id: &env.host_id,
            hostname: &env.hostname,
            tag: env.tag,
            seq: env.seq,
            timestamp_ms: env.timestamp_ms,
            key_id: &env.key_id,
            item_token: env.item_token.as_deref(),
            is_purge: env.is_purge,
        });
        let clear = self
            .event_key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce)
                    .map_err(|_| anyhow::anyhow!("Invalid sync event nonce"))?,
                Aad::from(&aad),
                body,
            )
            .map_err(|_| anyhow::anyhow!("Sync event authentication failed (tampered envelope or wrong key)"))?;
        let payload: SyncPayload =
            serde_json::from_slice(clear).context("decode decrypted sync payload")?;
        ensure!(
            payload.tag() == env.tag,
            "Sync envelope tag {:?} does not match decrypted payload tag {:?}",
            env.tag,
            payload.tag()
        );
        let (expected_token, expected_purge) = match payload.item_target() {
            Some((target_id, purge)) => (Some(self.history_item_token(target_id)), purge),
            None => (None, false),
        };
        ensure!(
            env.item_token == expected_token && env.is_purge == expected_purge,
            "Sync envelope purge metadata does not match decrypted payload"
        );
        Ok(SyncEvent {
            id: env.id,
            host_id: env.host_id.clone(),
            hostname: env.hostname.clone(),
            tag: env.tag,
            seq: env.seq,
            timestamp_ms: env.timestamp_ms,
            payload,
        })
    }

    /// Encrypt a plaintext blob and return `(wire_id, nonce || ciphertext || tag)`.
    pub fn encrypt_blob(&self, plain_hash: &str, plaintext: &[u8]) -> Result<(String, Vec<u8>)> {
        let wire_id = self.blob_wire_id(plain_hash);
        let aad = Self::blob_aad(&wire_id);
        let nonce = random_nonce()?;
        let mut buf = plaintext.to_vec();
        self.blob_key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&aad),
                &mut buf,
            )
            .map_err(|_| anyhow::anyhow!("Sync blob encryption failed"))?;
        let mut out = Vec::with_capacity(12 + buf.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&buf);
        Ok((wire_id, out))
    }

    /// Decrypt an encrypted blob and verify both AEAD tag and keyed wire-ID integrity.
    /// Returns `(plain_hash, plaintext_bytes)`.
    pub fn decrypt_blob(&self, wire_id: &str, encrypted: &[u8]) -> Result<(String, Vec<u8>)> {
        ensure!(
            encrypted.len() >= 12 + AES_256_GCM.tag_len(),
            "Truncated encrypted sync blob"
        );
        let mut raw = encrypted.to_vec();
        let (nonce, body) = raw.split_at_mut(12);
        let aad = Self::blob_aad(wire_id);
        let clear = self
            .blob_key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce)
                    .map_err(|_| anyhow::anyhow!("Invalid sync blob nonce"))?,
                Aad::from(&aad),
                body,
            )
            .map_err(|_| anyhow::anyhow!("Sync blob authentication failed"))?;
        let plaintext = clear.to_vec();
        let plain_hash = blake3::hash(&plaintext).to_hex().to_string();
        let expected_wire_id = self.blob_wire_id(&plain_hash);
        ensure!(
            expected_wire_id.eq_ignore_ascii_case(wire_id),
            "Decrypted sync blob hash does not match wire ID"
        );
        Ok((plain_hash, plaintext))
    }
}

pub fn load_sync_cipher(policy: VaultKeyStorage, file_path: &Path) -> Result<SyncCipher> {
    let backend = OsKeyring::for_path(file_path);
    load_sync_cipher_with(policy, file_path, &backend)
}

pub fn load_sync_cipher_with(
    policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> Result<SyncCipher> {
    let (bytes, _) = load_key(KeyPurpose::Sync, policy, file_path, false, backend)
        .context("Sync E2EE key is not configured. Run `kopipe sync init` or `kopipe sync key import`.")?;
    SyncCipher::from_bytes(&bytes)
}

pub fn ensure_sync_key(
    policy: VaultKeyStorage,
    file_path: &Path,
    force_regenerate: bool,
) -> Result<(String, SyncCipher, KeyLocation)> {
    let backend = OsKeyring::for_path(file_path);
    ensure_sync_key_with(policy, file_path, force_regenerate, &backend)
}

/// Return the existing Sync Key or generate a fresh one ONLY when no key exists anywhere for this profile.
/// Conflicts, corruption, permission errors, locked keyring, or a key stored in the other location
/// always return an error and NEVER overwrite or delete existing key material.
pub fn ensure_sync_key_with(
    policy: VaultKeyStorage,
    file_path: &Path,
    force_regenerate: bool,
    backend: &dyn KeyringBackend,
) -> Result<(String, SyncCipher, KeyLocation)> {
    if force_regenerate {
        let _lock = acquire_key_lock(KeyPurpose::Sync, file_path)?;
        let fresh = generate_random_key()?;
        let loc = save_key_locked(KeyPurpose::Sync, policy, file_path, &fresh, backend)?;
        let cipher = SyncCipher::from_bytes(&fresh)?;
        return Ok((format_exported_key(KeyPurpose::Sync, &fresh), cipher, loc));
    }

    let (bytes, loc) = load_key(KeyPurpose::Sync, policy, file_path, true, backend)?;
    let cipher = SyncCipher::from_bytes(&bytes)?;
    Ok((format_exported_key(KeyPurpose::Sync, &bytes), cipher, loc))
}

pub fn import_sync_key(
    policy: VaultKeyStorage,
    file_path: &Path,
    encoded: &str,
) -> Result<(SyncCipher, KeyLocation)> {
    let backend = OsKeyring::for_path(file_path);
    import_sync_key_with(policy, file_path, encoded, &backend)
}

pub fn import_sync_key_with(
    policy: VaultKeyStorage,
    file_path: &Path,
    encoded: &str,
    backend: &dyn KeyringBackend,
) -> Result<(SyncCipher, KeyLocation)> {
    let bytes = parse_exported_key(KeyPurpose::Sync, encoded)?;
    let loc = save_key(KeyPurpose::Sync, policy, file_path, &bytes, backend)?;
    let cipher = SyncCipher::from_bytes(&bytes)?;
    Ok((cipher, loc))
}

pub fn export_sync_key(policy: VaultKeyStorage, file_path: &Path) -> Result<String> {
    let backend = OsKeyring::for_path(file_path);
    let (bytes, _) = load_key(KeyPurpose::Sync, policy, file_path, false, &backend)?;
    Ok(format_exported_key(KeyPurpose::Sync, &bytes))
}

/// Strictly read-only inspection of Sync Key status (never migrates, creates, or deletes files).
pub fn sync_key_status(policy: VaultKeyStorage, file_path: &Path) -> KeyStatus {
    let backend = OsKeyring::for_path(file_path);
    sync_key_status_with(policy, file_path, &backend)
}

pub fn sync_key_status_with(
    policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> KeyStatus {
    let (mut status, active_bytes) =
        inspect_key_with_bytes(KeyPurpose::Sync, policy, file_path, backend);
    status.fingerprint = active_bytes
        .as_ref()
        .and_then(|bytes| SyncCipher::from_bytes(bytes).ok())
        .map(|cipher| cipher.key_id().to_string());
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_store::{MemoryKeyring, encode_hex, write_key_file_atomic};
    use kopipe_core::SyncTag;

    #[test]
    fn event_encryption_binds_unambiguous_aad_and_detects_tampering_or_wrong_key() -> Result<()> {
        let key_a = generate_random_key()?;
        let key_b = generate_random_key()?;
        let cipher_a = SyncCipher::from_bytes(&key_a)?;
        let cipher_b = SyncCipher::from_bytes(&key_b)?;

        let event = SyncEvent {
            id: Ulid::new(),
            host_id: "a:b".into(),
            hostname: "c".into(),
            tag: SyncTag::Shell,
            seq: 7,
            timestamp_ms: 1_700_000_000_000,
            payload: SyncPayload::ShellCommand {
                command: "cargo test --workspace".into(),
                shell: "zsh".into(),
                cwd: Some("/home/kairi/kopipe".into()),
                timestamp_ms: 1_700_000_000_000,
            },
        };

        let env = cipher_a.encrypt_event(&event)?;
        assert_eq!(env.key_id, cipher_a.key_id());
        assert!(!env.ciphertext.contains("cargo test"));
        assert_eq!(cipher_a.decrypt_event(&env)?, event);

        // Moving ':' boundary between host_id and hostname MUST fail AAD authentication.
        let mut shifted = env.clone();
        shifted.host_id = "a".into();
        shifted.hostname = "b:c".into();
        assert!(cipher_a.decrypt_event(&shifted).is_err());

        // Wrong key fails fast with key_id mismatch.
        let wrong_err = cipher_b.decrypt_event(&env).unwrap_err();
        assert!(wrong_err.to_string().contains("Sync key mismatch"));

        // Tampering with metadata (AAD) fails authentication.
        let mut tampered_seq = env.clone();
        tampered_seq.seq = 8;
        assert!(cipher_a.decrypt_event(&tampered_seq).is_err());

        let mut tampered_purge = env.clone();
        tampered_purge.is_purge = true;
        assert!(cipher_a.decrypt_event(&tampered_purge).is_err());
        Ok(())
    }

    #[test]
    fn blob_encryption_hides_plain_hash_and_verifies_wire_id() -> Result<()> {
        let key = generate_random_key()?;
        let cipher = SyncCipher::from_bytes(&key)?;
        let data = b"\x89PNG\r\n\x1a\nsecret-screenshot-bytes";
        let plain_hash = blake3::hash(data).to_hex().to_string();

        let (wire_id, encrypted) = cipher.encrypt_blob(&plain_hash, data)?;
        assert_ne!(wire_id, plain_hash, "wire_id must not leak plaintext hash");
        assert_eq!(wire_id, cipher.blob_wire_id(&plain_hash));
        assert!(!encrypted.windows(data.len()).any(|w| w == data));

        let (dec_hash, dec_bytes) = cipher.decrypt_blob(&wire_id, &encrypted)?;
        assert_eq!(dec_hash, plain_hash);
        assert_eq!(dec_bytes, data);

        assert!(cipher.decrypt_blob(&plain_hash, &encrypted).is_err());
        Ok(())
    }

    #[test]
    fn ensure_sync_key_never_replaces_conflict_or_other_location_and_status_never_migrates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("sync.key");
        let kr = MemoryKeyring::available();
        let key_a = generate_random_key()?;
        let key_b = generate_random_key()?;

        // Conflict: keyring has A, file has B -> ensure_sync_key MUST error and preserve both.
        kr.set_for(KeyPurpose::Sync, &file, &key_a);
        write_key_file_atomic(&file, &key_b, false)?;
        assert!(ensure_sync_key_with(VaultKeyStorage::Auto, &file, false, &kr).is_err());
        assert_eq!(kr.raw_value_for(KeyPurpose::Sync, &file), Some(encode_hex(&key_a)));
        assert_eq!(crate::key_store::read_key_file(&file, KeyPurpose::Sync)?, key_b);

        // File policy with key only in keyring -> MUST NOT create a new key or erase keyring.
        std::fs::remove_file(&file)?;
        assert!(ensure_sync_key_with(VaultKeyStorage::File, &file, false, &kr).is_err());
        assert_eq!(kr.raw_value_for(KeyPurpose::Sync, &file), Some(encode_hex(&key_a)));
        assert!(!file.exists());

        // sync_key_status_with MUST be strictly read-only and never migrate or delete a key file.
        let dir2 = tempfile::tempdir()?;
        let file2 = dir2.path().join("sync.key");
        write_key_file_atomic(&file2, &key_b, false)?;
        let st = sync_key_status_with(VaultKeyStorage::Auto, &file2, &kr);
        assert_eq!(st.location, KeyLocation::File);
        assert!(st.usable);
        assert_eq!(
            st.fingerprint.as_deref(),
            Some(SyncCipher::from_bytes(&key_b)?.key_id())
        );
        assert!(file2.exists(), "sync_key_status must NOT migrate or remove sync.key");
        assert!(kr.raw_value_for(KeyPurpose::Sync, &file2).is_none());
        Ok(())
    }
}
