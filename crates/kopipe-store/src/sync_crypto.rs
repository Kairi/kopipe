use crate::key_store::{
    KEY_LEN, KeyLocation, KeyPurpose, KeyStatus, KeyringBackend, OsKeyring, format_exported_key,
    generate_random_key, inspect_key_status, load_key, parse_exported_key, save_key,
};
use anyhow::{Context, Result, bail, ensure};
use kopipe_core::{EncryptedSyncEvent, SyncEvent, SyncPayload, VaultKeyStorage};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use ring::rand::{SecureRandom, SystemRandom};
use std::path::Path;

const SYNC_HKDF_SALT: &[u8] = b"kopipe-sync-v2";
const EVENT_KEY_INFO: &[u8] = b"event-payload-aes-256-gcm";
const BLOB_KEY_INFO: &[u8] = b"blob-aes-256-gcm";
const BLOB_ID_KEY_INFO: &[u8] = b"blob-wire-id-blake3";

struct KeyLen32;
impl hkdf::KeyType for KeyLen32 {
    fn len(&self) -> usize {
        32
    }
}

fn derive_subkey(prk: &hkdf::Prk, info: &[u8]) -> Result<[u8; 32]> {
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, KeyLen32)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed"))?;
    let mut out = [0u8; 32];
    okm.fill(&mut out)
        .map_err(|_| anyhow::anyhow!("HKDF fill failed"))?;
    Ok(out)
}

fn random_nonce() -> Result<[u8; 12]> {
    let mut nonce = [0u8; 12];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow::anyhow!("Sync random source unavailable"))?;
    Ok(nonce)
}

/// Application-layer E2EE cipher for Tailscale Sync Protocol v2.
/// Derives independent AES-256-GCM subkeys for events and blobs plus a keyed BLAKE3 wire-ID key
/// from a shared 32-byte master Sync Key using HKDF-SHA256.
pub struct SyncCipher {
    key_id: String,
    event_key: LessSafeKey,
    blob_key: LessSafeKey,
    blob_id_key: [u8; 32],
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
        })
    }

    pub fn from_exported(encoded: &str) -> Result<Self> {
        let bytes = parse_exported_key(KeyPurpose::Sync, encoded)?;
        Self::from_bytes(&bytes)
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Deterministic keyed BLAKE3 wire ID for a plaintext blob hash so relay-only Hubs can
    /// deduplicate encrypted blobs without ever seeing the plaintext image hash.
    pub fn blob_wire_id(&self, plain_hash: &str) -> String {
        blake3::keyed_hash(&self.blob_id_key, plain_hash.as_bytes())
            .to_hex()
            .to_string()
    }

    fn event_aad(
        id: ulid::Ulid,
        host_id: &str,
        hostname: &str,
        tag: kopipe_core::SyncTag,
        seq: i64,
        timestamp_ms: i64,
        key_id: &str,
    ) -> Vec<u8> {
        format!(
            "kopipe-sync-v2:event:{id}:{host_id}:{hostname}:{}:{seq}:{timestamp_ms}:{key_id}",
            tag.as_str()
        )
        .into_bytes()
    }

    fn blob_aad(wire_id: &str) -> Vec<u8> {
        format!("kopipe-sync-v2:blob:{wire_id}").into_bytes()
    }

    pub fn encrypt_event(&self, event: &SyncEvent) -> Result<EncryptedSyncEvent> {
        let aad = Self::event_aad(
            event.id,
            &event.host_id,
            &event.hostname,
            event.tag,
            event.seq,
            event.timestamp_ms,
            &self.key_id,
        );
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
            ciphertext: base64_encode(&raw),
        })
    }

    pub fn decrypt_event(&self, env: &EncryptedSyncEvent) -> Result<SyncEvent> {
        ensure!(
            env.key_id == self.key_id,
            "Sync key mismatch (received key_id={}, local key_id={}). Import the same Sync Key on all machines.",
            env.key_id,
            self.key_id
        );
        let mut raw = base64_decode(&env.ciphertext).context("decode encrypted sync event")?;
        ensure!(
            raw.len() >= 12 + AES_256_GCM.tag_len(),
            "Truncated encrypted sync event"
        );
        let (nonce, body) = raw.split_at_mut(12);
        let aad = Self::event_aad(
            env.id,
            &env.host_id,
            &env.hostname,
            env.tag,
            env.seq,
            env.timestamp_ms,
            &env.key_id,
        );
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

pub fn ensure_sync_key_with(
    policy: VaultKeyStorage,
    file_path: &Path,
    force_regenerate: bool,
    backend: &dyn KeyringBackend,
) -> Result<(String, SyncCipher, KeyLocation)> {
    if !force_regenerate
        && let Ok((bytes, loc)) = load_key(KeyPurpose::Sync, policy, file_path, false, backend)
    {
        let cipher = SyncCipher::from_bytes(&bytes)?;
        return Ok((format_exported_key(KeyPurpose::Sync, &bytes), cipher, loc));
    }
    let fresh = generate_random_key()?;
    let loc = save_key(KeyPurpose::Sync, policy, file_path, &fresh, backend)?;
    let cipher = SyncCipher::from_bytes(&fresh)?;
    Ok((format_exported_key(KeyPurpose::Sync, &fresh), cipher, loc))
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

pub fn sync_key_status(policy: VaultKeyStorage, file_path: &Path) -> KeyStatus {
    let backend = OsKeyring::for_path(file_path);
    let mut status = inspect_key_status(KeyPurpose::Sync, policy, file_path, &backend);
    if let Ok((bytes, _)) = load_key(KeyPurpose::Sync, policy, file_path, false, &backend)
        && let Ok(cipher) = SyncCipher::from_bytes(&bytes)
    {
        status.fingerprint = Some(cipher.key_id().to_string());
    }
    status
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_val(b: u8) -> Result<u32> {
    match b {
        b'A'..=b'Z' => Ok((b - b'A') as u32),
        b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
        b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => bail!("Invalid base64 byte"),
    }
}

fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let bytes = input.trim().as_bytes();
    ensure!(bytes.len().is_multiple_of(4), "Invalid base64 length");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        ensure!(!(pad2 && !pad3), "Invalid base64 padding");
        let v2 = if pad2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if pad3 { 0 } else { b64_val(chunk[3])? };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::SyncTag;
    use ulid::Ulid;

    #[test]
    fn event_encryption_binds_aad_and_detects_tampering_or_wrong_key() -> Result<()> {
        let key_a = generate_random_key()?;
        let key_b = generate_random_key()?;
        let cipher_a = SyncCipher::from_bytes(&key_a)?;
        let cipher_b = SyncCipher::from_bytes(&key_b)?;

        let event = SyncEvent {
            id: Ulid::new(),
            host_id: "host-a".into(),
            hostname: "omarchy".into(),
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

        // Exact roundtrip succeeds.
        assert_eq!(cipher_a.decrypt_event(&env)?, event);

        // Wrong key fails fast with key_id mismatch.
        let wrong_err = cipher_b.decrypt_event(&env).unwrap_err();
        assert!(wrong_err.to_string().contains("Sync key mismatch"));

        // Tampering with metadata (AAD) fails authentication.
        let mut tampered_seq = env.clone();
        tampered_seq.seq = 8;
        assert!(cipher_a.decrypt_event(&tampered_seq).is_err());

        let mut tampered_host = env.clone();
        tampered_host.hostname = "evil".into();
        assert!(cipher_a.decrypt_event(&tampered_host).is_err());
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

        // Wrong wire_id fails AAD verification.
        assert!(cipher.decrypt_blob(&plain_hash, &encrypted).is_err());
        Ok(())
    }
}
