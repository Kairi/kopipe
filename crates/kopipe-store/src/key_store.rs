use anyhow::{Context, Result, anyhow, bail, ensure};
use kopipe_core::VaultKeyStorage;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const KEYRING_SERVICE: &str = "kopipe";
pub const KEY_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPurpose {
    Vault,
    Sync,
}

impl KeyPurpose {
    pub fn account(self) -> &'static str {
        match self {
            Self::Vault => "vault-key",
            Self::Sync => "sync-key",
        }
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Self::Vault => "kopipe-vk1:",
            Self::Sync => "kopipe-sk1:",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Vault => "Vault key",
            Self::Sync => "Sync key",
        }
    }

    pub fn default_file_path(self) -> PathBuf {
        let filename = match self {
            Self::Vault => "vault.key",
            Self::Sync => "sync.key",
        };
        kopipe_core::default_config_path().with_file_name(filename)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyLocation {
    OsKeyring,
    File,
    NotInitialized,
}

impl KeyLocation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OsKeyring => "os_keyring",
            Self::File => "file",
            Self::NotInitialized => "not_initialized",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyStatus {
    pub policy: VaultKeyStorage,
    pub location: KeyLocation,
    pub keyring_available: bool,
    pub file_exists: bool,
    pub fingerprint: Option<String>,
    pub file_path: PathBuf,
}

#[derive(Debug)]
pub enum KeyringError {
    Unavailable(String),
}

impl std::fmt::Display for KeyringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for KeyringError {}

pub trait KeyringBackend: Send + Sync {
    fn get(&self, service: &str, account: &str) -> std::result::Result<Option<String>, KeyringError>;
    fn set(&self, service: &str, account: &str, value: &str) -> std::result::Result<(), KeyringError>;
    fn delete(&self, service: &str, account: &str) -> std::result::Result<(), KeyringError>;
}

pub struct OsKeyring {
    disabled: bool,
}

impl OsKeyring {
    pub fn for_path(file_path: &Path) -> Self {
        let env_disabled = std::env::var_os("KOPIPE_DISABLE_KEYRING")
            .is_some_and(|v| !v.is_empty() && v != "0");
        let temp_path = is_ephemeral_test_path(file_path);
        Self {
            disabled: env_disabled || temp_path,
        }
    }
}

fn is_ephemeral_test_path(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return true;
    }
    let tmp = std::env::temp_dir();
    if path.starts_with(&tmp) {
        return true;
    }
    if let (Ok(canon_tmp), Some(parent)) = (fs::canonicalize(&tmp), path.parent())
        && let Ok(canon_parent) = fs::canonicalize(parent)
        && canon_parent.starts_with(&canon_tmp)
    {
        return true;
    }
    false
}

impl KeyringBackend for OsKeyring {
    fn get(&self, service: &str, account: &str) -> std::result::Result<Option<String>, KeyringError> {
        if self.disabled {
            return Err(KeyringError::Unavailable("OS keyring disabled for this profile".into()));
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let entry = keyring::Entry::new(service, account)
                .map_err(|e| KeyringError::Unavailable(e.to_string()))?;
            match entry.get_password() {
                Ok(val) => Ok(Some(val)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(err) => Err(KeyringError::Unavailable(err.to_string())),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (service, account);
            Err(KeyringError::Unavailable("OS keyring unsupported on this platform".into()))
        }
    }

    fn set(&self, service: &str, account: &str, value: &str) -> std::result::Result<(), KeyringError> {
        if self.disabled {
            return Err(KeyringError::Unavailable("OS keyring disabled for this profile".into()));
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let entry = keyring::Entry::new(service, account)
                .map_err(|e| KeyringError::Unavailable(e.to_string()))?;
            entry
                .set_password(value)
                .map_err(|e| KeyringError::Unavailable(e.to_string()))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (service, account, value);
            Err(KeyringError::Unavailable("OS keyring unsupported on this platform".into()))
        }
    }

    fn delete(&self, service: &str, account: &str) -> std::result::Result<(), KeyringError> {
        if self.disabled {
            return Err(KeyringError::Unavailable("OS keyring disabled for this profile".into()));
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let entry = keyring::Entry::new(service, account)
                .map_err(|e| KeyringError::Unavailable(e.to_string()))?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(KeyringError::Unavailable(err.to_string())),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (service, account);
            Err(KeyringError::Unavailable("OS keyring unsupported on this platform".into()))
        }
    }
}

/// In-memory keyring backend for deterministic cross-platform tests.
#[derive(Default)]
pub struct MemoryKeyring {
    entries: Mutex<HashMap<(String, String), String>>,
    available: std::sync::atomic::AtomicBool,
}

impl MemoryKeyring {
    pub fn available() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            available: std::sync::atomic::AtomicBool::new(true),
        }
    }

    pub fn unavailable() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            available: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn set_available(&self, available: bool) {
        self.available
            .store(available, std::sync::atomic::Ordering::Release);
    }

    pub fn raw_value(&self, purpose: KeyPurpose) -> Option<String> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(KEYRING_SERVICE.to_string(), purpose.account().to_string()))
            .cloned()
    }
}

impl KeyringBackend for MemoryKeyring {
    fn get(&self, service: &str, account: &str) -> std::result::Result<Option<String>, KeyringError> {
        if !self.available.load(std::sync::atomic::Ordering::Acquire) {
            return Err(KeyringError::Unavailable("mock keyring unavailable".into()));
        }
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn set(&self, service: &str, account: &str, value: &str) -> std::result::Result<(), KeyringError> {
        if !self.available.load(std::sync::atomic::Ordering::Acquire) {
            return Err(KeyringError::Unavailable("mock keyring unavailable".into()));
        }
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((service.to_string(), account.to_string()), value.to_string());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> std::result::Result<(), KeyringError> {
        if !self.available.load(std::sync::atomic::Ordering::Acquire) {
            return Err(KeyringError::Unavailable("mock keyring unavailable".into()));
        }
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }
}

pub fn generate_random_key() -> Result<[u8; KEY_LEN]> {
    let mut bytes = [0u8; KEY_LEN];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("System random source unavailable"))?;
    Ok(bytes)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex_32(hex: &str) -> Result<[u8; KEY_LEN]> {
    let trimmed = hex.trim();
    ensure!(
        trimmed.len() == KEY_LEN * 2,
        "Expected {} hex characters, got {}",
        KEY_LEN * 2,
        trimmed.len()
    );
    let bytes = trimmed.as_bytes();
    let mut out = [0u8; KEY_LEN];
    for i in 0..KEY_LEN {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => bail!("Invalid hex character in key"),
    }
}

pub fn format_exported_key(purpose: KeyPurpose, bytes: &[u8; KEY_LEN]) -> String {
    format!("{}{}", purpose.prefix(), encode_hex(bytes))
}

pub fn parse_exported_key(purpose: KeyPurpose, raw: &str) -> Result<[u8; KEY_LEN]> {
    let trimmed = raw.trim();
    let other_prefix = match purpose {
        KeyPurpose::Vault => KeyPurpose::Sync.prefix(),
        KeyPurpose::Sync => KeyPurpose::Vault.prefix(),
    };
    if trimmed.starts_with(other_prefix) {
        bail!(
            "Refusing to import a {} key as a {} (expected prefix '{}')",
            other_prefix.trim_end_matches(':'),
            purpose.label(),
            purpose.prefix()
        );
    }
    let body = trimmed.strip_prefix(purpose.prefix()).ok_or_else(|| {
        anyhow!(
            "Invalid {} format: expected '{}<64-hex-chars>'",
            purpose.label(),
            purpose.prefix()
        )
    })?;
    decode_hex_32(body).with_context(|| format!("Invalid {} hex payload", purpose.label()))
}

pub fn key_fingerprint_short(bytes: &[u8; KEY_LEN]) -> String {
    blake3::hash(bytes).to_hex()[..16].to_string()
}

pub fn read_key_file(path: &Path, purpose: KeyPurpose) -> Result<[u8; KEY_LEN]> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            fs::symlink_metadata(path)?.permissions().mode() & 0o077 == 0,
            "{} file must be private (chmod 600)",
            purpose.label()
        );
    }
    let raw = fs::read(path)?;
    if raw.len() == KEY_LEN {
        let mut out = [0u8; KEY_LEN];
        out.copy_from_slice(&raw);
        return Ok(out);
    }
    // Also tolerate hex-encoded key files if created by external tooling.
    if let Ok(text) = std::str::from_utf8(&raw)
        && let Ok(decoded) = decode_hex_32(text)
    {
        return Ok(decoded);
    }
    bail!(
        "Invalid {} length at {} ({} bytes; expected 32)",
        purpose.label(),
        path.display(),
        raw.len()
    )
}

pub fn write_key_file_atomic(path: &Path, bytes: &[u8; KEY_LEN], overwrite: bool) -> Result<()> {
    let parent = path.parent().context("Missing key directory")?;
    fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if overwrite {
        tmp.persist(path).map_err(|e| e.error)?;
    } else if let Err(err) = tmp.persist_noclobber(path)
        && err.error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(err.error.into());
    }
    #[cfg(unix)]
    {
        let _ = fs::File::open(parent).and_then(|d| d.sync_all());
    }
    Ok(())
}

pub fn secure_remove_file(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    if let Ok(meta) = fs::metadata(path) {
        let len = meta.len().min(4096) as usize;
        if len > 0
            && let Ok(mut f) = fs::OpenOptions::new().write(true).open(path)
        {
            let _ = f.write_all(&vec![0u8; len]);
            let _ = f.sync_all();
        }
    }
    fs::remove_file(path)?;
    Ok(())
}

fn write_and_verify_keyring(
    backend: &dyn KeyringBackend,
    purpose: KeyPurpose,
    bytes: &[u8; KEY_LEN],
) -> std::result::Result<(), KeyringError> {
    let hex = encode_hex(bytes);
    backend.set(KEYRING_SERVICE, purpose.account(), &hex)?;
    let readback = backend.get(KEYRING_SERVICE, purpose.account())?;
    if readback.as_deref() != Some(hex.as_str()) {
        return Err(KeyringError::Unavailable(format!(
            "OS keyring readback verification failed for {}",
            purpose.label()
        )));
    }
    Ok(())
}

fn read_keyring_key(
    backend: &dyn KeyringBackend,
    purpose: KeyPurpose,
) -> std::result::Result<Option<[u8; KEY_LEN]>, KeyringError> {
    match backend.get(KEYRING_SERVICE, purpose.account())? {
        None => Ok(None),
        Some(hex) => {
            let decoded = decode_hex_32(&hex)
                .map_err(|e| KeyringError::Unavailable(format!("Corrupt keyring entry: {e}")))?;
            Ok(Some(decoded))
        }
    }
}

/// Load (and optionally create or auto-migrate) a 32-byte key according to `policy`.
pub fn load_key(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    create: bool,
    backend: &dyn KeyringBackend,
) -> Result<([u8; KEY_LEN], KeyLocation)> {
    match policy {
        VaultKeyStorage::File => {
            if create && !file_path.try_exists()? {
                let fresh = generate_random_key()?;
                write_key_file_atomic(file_path, &fresh, false)?;
            }
            let bytes = read_key_file(file_path, purpose)?;
            Ok((bytes, KeyLocation::File))
        }
        VaultKeyStorage::Keyring => {
            let existing = read_keyring_key(backend, purpose).map_err(|err| {
                anyhow!(
                    "OS keyring unavailable for {} while storage policy is 'keyring': {err}",
                    purpose.label()
                )
            })?;
            if let Some(bytes) = existing {
                if file_path.try_exists()? {
                    let file_bytes = read_key_file(file_path, purpose)?;
                    ensure!(
                        file_bytes == bytes,
                        "{} conflict: OS keyring and {} contain different keys; resolve manually before deleting either copy",
                        purpose.label(),
                        file_path.display()
                    );
                    let _ = secure_remove_file(file_path);
                }
                return Ok((bytes, KeyLocation::OsKeyring));
            }
            if file_path.try_exists()? {
                let bytes = read_key_file(file_path, purpose)?;
                write_and_verify_keyring(backend, purpose, &bytes).map_err(|err| {
                    anyhow!(
                        "Failed to migrate {} from {} to OS keyring: {err}",
                        purpose.label(),
                        file_path.display()
                    )
                })?;
                let _ = secure_remove_file(file_path);
                return Ok((bytes, KeyLocation::OsKeyring));
            }
            if create {
                let fresh = generate_random_key()?;
                write_and_verify_keyring(backend, purpose, &fresh).map_err(|err| {
                    anyhow!("Failed to store new {} in OS keyring: {err}", purpose.label())
                })?;
                return Ok((fresh, KeyLocation::OsKeyring));
            }
            bail!(
                "{} not found in OS keyring or at {}",
                purpose.label(),
                file_path.display()
            )
        }
        VaultKeyStorage::Auto => {
            match read_keyring_key(backend, purpose) {
                Ok(Some(bytes)) => {
                    if file_path.try_exists()? {
                        let file_bytes = read_key_file(file_path, purpose)?;
                        ensure!(
                            file_bytes == bytes,
                            "{} conflict: OS keyring and {} contain different keys; resolve manually before deleting either copy",
                            purpose.label(),
                            file_path.display()
                        );
                        let _ = secure_remove_file(file_path);
                    }
                    Ok((bytes, KeyLocation::OsKeyring))
                }
                Ok(None) => {
                    if file_path.try_exists()? {
                        let bytes = read_key_file(file_path, purpose)?;
                        if write_and_verify_keyring(backend, purpose, &bytes).is_ok() {
                            let _ = secure_remove_file(file_path);
                            return Ok((bytes, KeyLocation::OsKeyring));
                        }
                        return Ok((bytes, KeyLocation::File));
                    }
                    if !create {
                        bail!(
                            "{} not found in OS keyring or at {}",
                            purpose.label(),
                            file_path.display()
                        );
                    }
                    let fresh = generate_random_key()?;
                    if write_and_verify_keyring(backend, purpose, &fresh).is_ok() {
                        Ok((fresh, KeyLocation::OsKeyring))
                    } else {
                        write_key_file_atomic(file_path, &fresh, false)?;
                        let bytes = read_key_file(file_path, purpose)?;
                        Ok((bytes, KeyLocation::File))
                    }
                }
                Err(_) => {
                    // Keyring unavailable or locked (e.g. headless Linux / no Secret Service): fall back to 0600 file.
                    if create && !file_path.try_exists()? {
                        let fresh = generate_random_key()?;
                        write_key_file_atomic(file_path, &fresh, false)?;
                    }
                    let bytes = read_key_file(file_path, purpose)?;
                    Ok((bytes, KeyLocation::File))
                }
            }
        }
    }
}

/// Store an explicitly provided 32-byte key according to `policy` (removing the stale mirror copy on success).
pub fn save_key(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    bytes: &[u8; KEY_LEN],
    backend: &dyn KeyringBackend,
) -> Result<KeyLocation> {
    match policy {
        VaultKeyStorage::File => {
            write_key_file_atomic(file_path, bytes, true)?;
            let _ = backend.delete(KEYRING_SERVICE, purpose.account());
            Ok(KeyLocation::File)
        }
        VaultKeyStorage::Keyring => {
            write_and_verify_keyring(backend, purpose, bytes).map_err(|err| {
                anyhow!("Failed to save {} to OS keyring: {err}", purpose.label())
            })?;
            let _ = secure_remove_file(file_path);
            Ok(KeyLocation::OsKeyring)
        }
        VaultKeyStorage::Auto => {
            if write_and_verify_keyring(backend, purpose, bytes).is_ok() {
                let _ = secure_remove_file(file_path);
                Ok(KeyLocation::OsKeyring)
            } else {
                write_key_file_atomic(file_path, bytes, true)?;
                Ok(KeyLocation::File)
            }
        }
    }
}

/// Inspect current key status without mutating or creating any key.
pub fn inspect_key_status(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> KeyStatus {
    let file_exists = file_path.is_file();
    let (keyring_available, keyring_key) = match read_keyring_key(backend, purpose) {
        Ok(val) => (true, val),
        Err(_) => (false, None),
    };
    let file_key = if file_exists {
        read_key_file(file_path, purpose).ok()
    } else {
        None
    };

    let (location, active_key) = match policy {
        VaultKeyStorage::File => match file_key {
            Some(k) => (KeyLocation::File, Some(k)),
            None => match keyring_key {
                Some(k) => (KeyLocation::OsKeyring, Some(k)),
                None => (KeyLocation::NotInitialized, None),
            },
        },
        VaultKeyStorage::Keyring | VaultKeyStorage::Auto => match keyring_key {
            Some(k) => (KeyLocation::OsKeyring, Some(k)),
            None => match file_key {
                Some(k) => (KeyLocation::File, Some(k)),
                None => (KeyLocation::NotInitialized, None),
            },
        },
    };

    KeyStatus {
        policy,
        location,
        keyring_available,
        file_exists,
        fingerprint: active_key.as_ref().map(key_fingerprint_short),
        file_path: file_path.to_path_buf(),
    }
}

/// Explicitly migrate an existing key between OS Keyring and 0600 file according to `target_policy`.
pub fn migrate_key(
    purpose: KeyPurpose,
    target_policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> Result<KeyStatus> {
    let keyring_key = read_keyring_key(backend, purpose).ok().flatten();
    let file_key = if file_path.try_exists()? {
        Some(read_key_file(file_path, purpose)?)
    } else {
        None
    };
    let bytes = match (keyring_key, file_key) {
        (Some(k), Some(f)) => {
            ensure!(
                k == f,
                "{} conflict: OS keyring and {} hold different keys",
                purpose.label(),
                file_path.display()
            );
            k
        }
        (Some(k), None) => k,
        (None, Some(f)) => f,
        (None, None) => bail!(
            "No existing {} found in OS keyring or at {}",
            purpose.label(),
            file_path.display()
        ),
    };
    save_key(purpose, target_policy, file_path, &bytes, backend)?;
    Ok(inspect_key_status(purpose, target_policy, file_path, backend))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_key_format_rejects_wrong_purpose_and_roundtrips() -> Result<()> {
        let key = generate_random_key()?;
        let vk = format_exported_key(KeyPurpose::Vault, &key);
        assert!(vk.starts_with("kopipe-vk1:"));
        assert_eq!(parse_exported_key(KeyPurpose::Vault, &vk)?, key);
        assert!(parse_exported_key(KeyPurpose::Sync, &vk).is_err());

        let sk = format_exported_key(KeyPurpose::Sync, &key);
        assert!(sk.starts_with("kopipe-sk1:"));
        assert_eq!(parse_exported_key(KeyPurpose::Sync, &sk)?, key);
        assert!(parse_exported_key(KeyPurpose::Vault, &sk).is_err());
        Ok(())
    }

    #[test]
    fn auto_policy_migrates_legacy_file_to_keyring_and_removes_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("vault.key");
        let original = generate_random_key()?;
        write_key_file_atomic(&file, &original, false)?;
        assert!(file.exists());

        let keyring = MemoryKeyring::available();
        let (loaded, loc) = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)?;
        assert_eq!(loaded, original);
        assert_eq!(loc, KeyLocation::OsKeyring);
        assert!(!file.exists(), "legacy file must be removed after verified migration");
        assert!(keyring.raw_value(KeyPurpose::Vault).is_some());

        // Subsequent load reads from keyring directly.
        let (again, loc2) = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)?;
        assert_eq!(again, original);
        assert_eq!(loc2, KeyLocation::OsKeyring);
        Ok(())
    }

    #[test]
    fn auto_falls_back_to_file_when_keyring_unavailable_and_keyring_policy_fails_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("vault.key");
        let keyring = MemoryKeyring::unavailable();

        let (created, loc) = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, true, &keyring)?;
        assert_eq!(loc, KeyLocation::File);
        assert!(file.exists());

        // Strict keyring policy refuses to fall back to file when keyring is unavailable.
        let err = load_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, false, &keyring)
            .unwrap_err();
        assert!(err.to_string().contains("OS keyring unavailable"));

        // Once keyring comes online, migrate_key moves the key cleanly.
        keyring.set_available(true);
        let status = migrate_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, &keyring)?;
        assert_eq!(status.location, KeyLocation::OsKeyring);
        assert!(!file.exists());
        assert_eq!(status.fingerprint.as_deref(), Some(key_fingerprint_short(&created).as_str()));

        // Migrating back to File restores file and removes keyring entry.
        let back = migrate_key(KeyPurpose::Vault, VaultKeyStorage::File, &file, &keyring)?;
        assert_eq!(back.location, KeyLocation::File);
        assert!(file.exists());
        assert!(keyring.raw_value(KeyPurpose::Vault).is_none());
        Ok(())
    }

    #[test]
    fn conflict_between_keyring_and_file_refuses_silent_deletion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("vault.key");
        let file_key = generate_random_key()?;
        let kr_key = generate_random_key()?;
        write_key_file_atomic(&file, &file_key, false)?;
        let keyring = MemoryKeyring::available();
        keyring.set(KEYRING_SERVICE, KeyPurpose::Vault.account(), &encode_hex(&kr_key))?;

        let err = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)
            .unwrap_err();
        assert!(err.to_string().contains("conflict"));
        assert!(file.exists(), "conflicting key file must NOT be deleted");
        Ok(())
    }
}
