use anyhow::{Context, Result, anyhow, bail, ensure};
use kopipe_core::VaultKeyStorage;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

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

/// Stable canonicalized profile directory used to scope OS keyring entries and lock files.
fn stable_profile_dir(file_path: &Path) -> PathBuf {
    let dir = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(file_path);
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(dir))
            .unwrap_or_else(|_| dir.to_path_buf())
    };
    let mut suffix = Vec::new();
    let mut cur = abs.as_path();
    loop {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut out = canon;
            for comp in suffix.into_iter().rev() {
                out.push(comp);
            }
            return out;
        }
        let Some(name) = cur.file_name() else {
            return abs;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return abs;
        };
        cur = parent;
    }
}

/// Profile-scoped OS keyring account name so independent profiles never overwrite or delete each other.
pub fn keyring_account(purpose: KeyPurpose, file_path: &Path) -> String {
    let profile_dir = stable_profile_dir(file_path);
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"kopipe-profile-v1:");
    hasher.update(profile_dir.to_string_lossy().as_bytes());
    let id = &hasher.finalize().to_hex()[..16];
    format!("{}:{id}", purpose.account())
}

fn keyring_marker_path(purpose: KeyPurpose, file_path: &Path) -> PathBuf {
    let profile_dir = stable_profile_dir(file_path);
    profile_dir.join(format!(".{}.keyring", purpose.account()))
}

fn write_keyring_marker(purpose: KeyPurpose, file_path: &Path) {
    let path = keyring_marker_path(purpose, file_path);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&path, b"1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
}

fn clear_keyring_marker(purpose: KeyPurpose, file_path: &Path) {
    let path = keyring_marker_path(purpose, file_path);
    let _ = fs::remove_file(path);
}

fn has_keyring_marker(purpose: KeyPurpose, file_path: &Path) -> bool {
    keyring_marker_path(purpose, file_path).is_file()
}

/// Typed key-store error so callers can distinguish genuine `NotFound` from conflicts,
/// corruption, permission problems, or a temporarily locked OS keyring.
#[derive(Debug)]
pub enum KeyStoreError {
    NotFound {
        purpose: KeyPurpose,
        path: PathBuf,
    },
    Conflict {
        purpose: KeyPurpose,
        path: PathBuf,
    },
    KeyringUnavailable {
        purpose: KeyPurpose,
        detail: String,
    },
    KeyExistsInOtherLocation {
        purpose: KeyPurpose,
        location: KeyLocation,
        policy: VaultKeyStorage,
    },
    CorruptKey {
        purpose: KeyPurpose,
        detail: String,
    },
    InvalidPermissions {
        purpose: KeyPurpose,
        path: PathBuf,
    },
    CleanupFailed {
        purpose: KeyPurpose,
        path: PathBuf,
        source: std::io::Error,
    },
    Io(anyhow::Error),
}

impl std::fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { purpose, path } => write!(
                f,
                "{} not found in OS keyring or at {}",
                purpose.label(),
                path.display()
            ),
            Self::Conflict { purpose, path } => write!(
                f,
                "{} conflict: OS keyring and {} contain different keys; resolve manually before deleting either copy",
                purpose.label(),
                path.display()
            ),
            Self::KeyringUnavailable { purpose, detail } => write!(
                f,
                "OS keyring unavailable for {}: {detail}",
                purpose.label()
            ),
            Self::KeyExistsInOtherLocation {
                purpose,
                location,
                policy,
            } => write!(
                f,
                "Refusing to create a new {}: an existing key is already stored in {} while policy is '{}'. Migrate or switch policy instead.",
                purpose.label(),
                location.as_str(),
                policy.as_str()
            ),
            Self::CorruptKey { purpose, detail } => {
                write!(f, "Corrupt {}: {detail}", purpose.label())
            }
            Self::InvalidPermissions { purpose, path } => write!(
                f,
                "{} file {} must be private (chmod 600)",
                purpose.label(),
                path.display()
            ),
            Self::CleanupFailed {
                purpose,
                path,
                source,
            } => write!(
                f,
                "Stored {} in OS keyring, but failed to remove old key file {} ({source}). Remove it manually once directory permissions allow.",
                purpose.label(),
                path.display()
            ),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for KeyStoreError {}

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
    #[serde(default)]
    pub keyring_has_key: bool,
    pub file_exists: bool,
    #[serde(default = "default_true")]
    pub usable: bool,
    #[serde(default)]
    pub conflict: bool,
    pub fingerprint: Option<String>,
    pub file_path: PathBuf,
}

fn default_true() -> bool {
    true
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

    pub fn set_for(&self, purpose: KeyPurpose, file_path: &Path, bytes: &[u8; KEY_LEN]) {
        let account = keyring_account(purpose, file_path);
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((KEYRING_SERVICE.to_string(), account), encode_hex(bytes));
    }

    pub fn raw_value_for(&self, purpose: KeyPurpose, file_path: &Path) -> Option<String> {
        let account = keyring_account(purpose, file_path);
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(KEYRING_SERVICE.to_string(), account))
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

/// Exclusive per-profile, per-purpose lock combining an in-process mutex and an OS file lock.
/// Aligned with the exact profile unit of `keyring_account(purpose, file_path)`.
pub(crate) struct KeyLockGuard {
    _file: Option<File>,
    _mem: std::sync::MutexGuard<'static, ()>,
}

fn process_key_mutex(account: &str) -> &'static Mutex<()> {
    static LOCKS: OnceLock<Mutex<HashMap<String, &'static Mutex<()>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(account.to_string())
        .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))))
}

pub(crate) fn acquire_key_lock(purpose: KeyPurpose, file_path: &Path) -> Result<KeyLockGuard> {
    let account = keyring_account(purpose, file_path);
    let mem = process_key_mutex(&account)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let profile_dir = stable_profile_dir(file_path);
    let lock_name = format!(".{}.lock", purpose.account());
    let primary_path = profile_dir.join(lock_name);

    let open_lock_file = |path: &Path| -> std::io::Result<File> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        file.lock()?;
        Ok(file)
    };

    let file = match open_lock_file(&primary_path) {
        Ok(f) => Some(f),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            // Read-only profile dir (e.g. chmod 0500 during migration): fall back to a per-account temp lock.
            let fallback = std::env::temp_dir().join(format!(
                "kopipe-keylock-{}.lock",
                account.replace(':', "-")
            ));
            open_lock_file(&fallback).ok()
        }
        Err(err) => {
            return Err(anyhow!(KeyStoreError::Io(
                anyhow!(err).context(format!("acquire key lock {}", primary_path.display()))
            )));
        }
    };

    Ok(KeyLockGuard {
        _file: file,
        _mem: mem,
    })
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
        let meta = fs::symlink_metadata(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                anyhow!(KeyStoreError::NotFound {
                    purpose,
                    path: path.to_path_buf(),
                })
            } else {
                anyhow!(KeyStoreError::Io(e.into()))
            }
        })?;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(anyhow!(KeyStoreError::InvalidPermissions {
                purpose,
                path: path.to_path_buf(),
            }));
        }
    }
    let raw = fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            anyhow!(KeyStoreError::NotFound {
                purpose,
                path: path.to_path_buf(),
            })
        } else {
            anyhow!(KeyStoreError::Io(e.into()))
        }
    })?;
    if raw.len() == KEY_LEN {
        let mut out = [0u8; KEY_LEN];
        out.copy_from_slice(&raw);
        return Ok(out);
    }
    if let Ok(text) = std::str::from_utf8(&raw)
        && let Ok(decoded) = decode_hex_32(text)
    {
        return Ok(decoded);
    }
    Err(anyhow!(KeyStoreError::CorruptKey {
        purpose,
        detail: format!(
            "invalid key length at {} ({} bytes; expected 32)",
            path.display(),
            raw.len()
        ),
    }))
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

/// Remove an old key file without overwriting it with zeros first (avoiding a 32-byte all-zero
/// key file on power loss or read-only directory failure). Returns any unlink failure to the caller.
pub fn remove_key_file(path: &Path) -> std::io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    fs::remove_file(path)
}

fn write_and_verify_keyring(
    backend: &dyn KeyringBackend,
    purpose: KeyPurpose,
    file_path: &Path,
    bytes: &[u8; KEY_LEN],
) -> std::result::Result<(), KeyringError> {
    let account = keyring_account(purpose, file_path);
    let hex = encode_hex(bytes);
    backend.set(KEYRING_SERVICE, &account, &hex)?;
    let readback = backend.get(KEYRING_SERVICE, &account)?;
    if readback.as_deref() != Some(hex.as_str()) {
        return Err(KeyringError::Unavailable(format!(
            "OS keyring readback verification failed for {}",
            purpose.label()
        )));
    }
    write_keyring_marker(purpose, file_path);
    Ok(())
}

enum KeyringRead {
    Present([u8; KEY_LEN]),
    Missing,
    Unavailable(String),
    Corrupt(String),
}

fn read_keyring_entry(
    backend: &dyn KeyringBackend,
    purpose: KeyPurpose,
    file_path: &Path,
) -> KeyringRead {
    let account = keyring_account(purpose, file_path);
    match backend.get(KEYRING_SERVICE, &account) {
        Ok(None) => KeyringRead::Missing,
        Ok(Some(hex)) => match decode_hex_32(&hex) {
            Ok(bytes) => KeyringRead::Present(bytes),
            Err(err) => KeyringRead::Corrupt(err.to_string()),
        },
        Err(KeyringError::Unavailable(msg)) => KeyringRead::Unavailable(msg),
    }
}

fn read_file_if_present(
    file_path: &Path,
    purpose: KeyPurpose,
) -> Result<Option<[u8; KEY_LEN]>> {
    if !file_path.try_exists()? {
        return Ok(None);
    }
    read_key_file(file_path, purpose).map(Some)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct KeyLoadOptions<'a> {
    pub create: bool,
    /// Set ONLY by Vault when encrypted secrets already exist in SQLite and DB holds a trusted fingerprint.
    /// When both OS keyring and file hold different keys, a unique match to this fingerprint selects
    /// the matching copy without deleting the other. Sync Key must always leave this `None`.
    pub trusted_vault_fingerprint: Option<&'a [u8; 32]>,
    /// True when the profile already initialized a key (e.g. Vault `vault_key_v1` row exists),
    /// preventing `Auto` from creating a conflicting file key while OS keyring is temporarily locked.
    pub existing_key_expected: bool,
}

fn resolve_conflict(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    keyring_bytes: [u8; KEY_LEN],
    file_bytes: [u8; KEY_LEN],
    trusted_vault_fingerprint: Option<&[u8; 32]>,
) -> Result<([u8; KEY_LEN], KeyLocation)> {
    if keyring_bytes == file_bytes {
        // Identical copy in both places: keep keyring copy, attempt clean file removal without zeroing.
        let _ = remove_key_file(file_path);
        return Ok((keyring_bytes, KeyLocation::OsKeyring));
    }
    if purpose == KeyPurpose::Vault
        && let Some(expected_fp) = trusted_vault_fingerprint
    {
        let kr_matches = blake3::hash(&keyring_bytes).as_bytes() == expected_fp;
        let file_matches = blake3::hash(&file_bytes).as_bytes() == expected_fp;
        if kr_matches && !file_matches {
            return Ok((keyring_bytes, KeyLocation::OsKeyring));
        }
        if file_matches && !kr_matches && policy == VaultKeyStorage::Auto {
            return Ok((file_bytes, KeyLocation::File));
        }
    }
    Err(anyhow!(KeyStoreError::Conflict {
        purpose,
        path: file_path.to_path_buf(),
    }))
}

/// Load (and optionally create or auto-migrate) a 32-byte key according to `policy`.
pub fn load_key(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    create: bool,
    backend: &dyn KeyringBackend,
) -> Result<([u8; KEY_LEN], KeyLocation)> {
    load_key_with_options(
        purpose,
        policy,
        file_path,
        KeyLoadOptions {
            create,
            ..Default::default()
        },
        backend,
    )
}

pub fn load_key_with_options(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    opts: KeyLoadOptions<'_>,
    backend: &dyn KeyringBackend,
) -> Result<([u8; KEY_LEN], KeyLocation)> {
    // Fast unlocked read path: avoids touching lock files when key already exists cleanly,
    // and ensures double-checked locking never deadlocks concurrent readers.
    if let Some(fast) = try_load_existing_fast(purpose, policy, file_path, opts, backend)? {
        return Ok(fast);
    }

    // Slow path (creation or migration): serialize per-profile across threads & processes,
    // then re-read both locations inside the lock before writing anything.
    let _lock = acquire_key_lock(purpose, file_path)?;
    load_key_locked(purpose, policy, file_path, opts, backend)
}

fn try_load_existing_fast(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    opts: KeyLoadOptions<'_>,
    backend: &dyn KeyringBackend,
) -> Result<Option<([u8; KEY_LEN], KeyLocation)>> {
    match policy {
        VaultKeyStorage::File => {
            if let Some(bytes) = read_file_if_present(file_path, purpose)? {
                return Ok(Some((bytes, KeyLocation::File)));
            }
            if !opts.create {
                return Err(anyhow!(KeyStoreError::NotFound {
                    purpose,
                    path: file_path.to_path_buf(),
                }));
            }
            Ok(None)
        }
        VaultKeyStorage::Keyring => {
            let kr = read_keyring_entry(backend, purpose, file_path);
            let file = read_file_if_present(file_path, purpose)?;
            match (kr, file) {
                (KeyringRead::Unavailable(detail), _) => {
                    Err(anyhow!(KeyStoreError::KeyringUnavailable { purpose, detail }))
                }
                (KeyringRead::Corrupt(detail), _) => {
                    Err(anyhow!(KeyStoreError::CorruptKey { purpose, detail }))
                }
                (KeyringRead::Present(k), None) => Ok(Some((k, KeyLocation::OsKeyring))),
                (KeyringRead::Present(k), Some(f)) => {
                    if k == f {
                        // Needs cleanup inside lock.
                        Ok(None)
                    } else {
                        resolve_conflict(
                            purpose,
                            policy,
                            file_path,
                            k,
                            f,
                            opts.trusted_vault_fingerprint,
                        )
                        .map(Some)
                    }
                }
                (KeyringRead::Missing, Some(_)) => Ok(None), // Needs locked migration.
                (KeyringRead::Missing, None) if !opts.create => {
                    Err(anyhow!(KeyStoreError::NotFound {
                        purpose,
                        path: file_path.to_path_buf(),
                    }))
                }
                (KeyringRead::Missing, None) => Ok(None), // Needs locked creation.
            }
        }
        VaultKeyStorage::Auto => {
            let kr = read_keyring_entry(backend, purpose, file_path);
            let file = read_file_if_present(file_path, purpose)?;
            match (kr, file) {
                (KeyringRead::Corrupt(detail), _) => {
                    Err(anyhow!(KeyStoreError::CorruptKey { purpose, detail }))
                }
                (KeyringRead::Present(k), None) => Ok(Some((k, KeyLocation::OsKeyring))),
                (KeyringRead::Present(k), Some(f)) => {
                    if k == f {
                        Ok(None)
                    } else {
                        resolve_conflict(
                            purpose,
                            policy,
                            file_path,
                            k,
                            f,
                            opts.trusted_vault_fingerprint,
                        )
                        .map(Some)
                    }
                }
                (KeyringRead::Unavailable(_), Some(f)) => Ok(Some((f, KeyLocation::File))),
                (KeyringRead::Unavailable(detail), None) => {
                    if opts.existing_key_expected || has_keyring_marker(purpose, file_path) || !opts.create {
                        Err(anyhow!(KeyStoreError::KeyringUnavailable { purpose, detail }))
                    } else {
                        Ok(None) // Headless first-time creation under lock.
                    }
                }
                (KeyringRead::Missing, Some(_)) => Ok(None), // Needs locked auto-migration.
                (KeyringRead::Missing, None) if !opts.create => {
                    Err(anyhow!(KeyStoreError::NotFound {
                        purpose,
                        path: file_path.to_path_buf(),
                    }))
                }
                (KeyringRead::Missing, None) => Ok(None), // Needs locked creation.
            }
        }
    }
}

fn load_key_locked(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    opts: KeyLoadOptions<'_>,
    backend: &dyn KeyringBackend,
) -> Result<([u8; KEY_LEN], KeyLocation)> {
    match policy {
        VaultKeyStorage::File => {
            if let Some(bytes) = read_file_if_present(file_path, purpose)? {
                return Ok((bytes, KeyLocation::File));
            }
            if !opts.create {
                return Err(anyhow!(KeyStoreError::NotFound {
                    purpose,
                    path: file_path.to_path_buf(),
                }));
            }
            // Do not silently mint a second key when this profile already has a key in OS keyring.
            if matches!(
                read_keyring_entry(backend, purpose, file_path),
                KeyringRead::Present(_)
            ) {
                return Err(anyhow!(KeyStoreError::KeyExistsInOtherLocation {
                    purpose,
                    location: KeyLocation::OsKeyring,
                    policy,
                }));
            }
            let fresh = generate_random_key()?;
            write_key_file_atomic(file_path, &fresh, false)?;
            let bytes = read_key_file(file_path, purpose)?;
            Ok((bytes, KeyLocation::File))
        }
        VaultKeyStorage::Keyring => {
            let kr = read_keyring_entry(backend, purpose, file_path);
            let file = read_file_if_present(file_path, purpose)?;
            match (kr, file) {
                (KeyringRead::Unavailable(detail), _) => {
                    Err(anyhow!(KeyStoreError::KeyringUnavailable { purpose, detail }))
                }
                (KeyringRead::Corrupt(detail), _) => {
                    Err(anyhow!(KeyStoreError::CorruptKey { purpose, detail }))
                }
                (KeyringRead::Present(k), None) => Ok((k, KeyLocation::OsKeyring)),
                (KeyringRead::Present(k), Some(f)) => resolve_conflict(
                    purpose,
                    policy,
                    file_path,
                    k,
                    f,
                    opts.trusted_vault_fingerprint,
                ),
                (KeyringRead::Missing, Some(f)) => {
                    write_and_verify_keyring(backend, purpose, file_path, &f).map_err(|err| {
                        anyhow!(KeyStoreError::KeyringUnavailable {
                            purpose,
                            detail: format!("failed to migrate {}: {err}", file_path.display()),
                        })
                    })?;
                    let _ = remove_key_file(file_path);
                    Ok((f, KeyLocation::OsKeyring))
                }
                (KeyringRead::Missing, None) => {
                    if !opts.create {
                        return Err(anyhow!(KeyStoreError::NotFound {
                            purpose,
                            path: file_path.to_path_buf(),
                        }));
                    }
                    let fresh = generate_random_key()?;
                    write_and_verify_keyring(backend, purpose, file_path, &fresh).map_err(|err| {
                        anyhow!(KeyStoreError::KeyringUnavailable {
                            purpose,
                            detail: format!("failed to store new key: {err}"),
                        })
                    })?;
                    Ok((fresh, KeyLocation::OsKeyring))
                }
            }
        }
        VaultKeyStorage::Auto => {
            let kr = read_keyring_entry(backend, purpose, file_path);
            let file = read_file_if_present(file_path, purpose)?;
            match (kr, file) {
                (KeyringRead::Corrupt(detail), _) => {
                    Err(anyhow!(KeyStoreError::CorruptKey { purpose, detail }))
                }
                (KeyringRead::Present(k), None) => Ok((k, KeyLocation::OsKeyring)),
                (KeyringRead::Present(k), Some(f)) => resolve_conflict(
                    purpose,
                    policy,
                    file_path,
                    k,
                    f,
                    opts.trusted_vault_fingerprint,
                ),
                (KeyringRead::Missing, Some(f)) => {
                    if write_and_verify_keyring(backend, purpose, file_path, &f).is_ok() {
                        let _ = remove_key_file(file_path);
                        return Ok((f, KeyLocation::OsKeyring));
                    }
                    Ok((f, KeyLocation::File))
                }
                (KeyringRead::Missing, None) => {
                    if !opts.create {
                        return Err(anyhow!(KeyStoreError::NotFound {
                            purpose,
                            path: file_path.to_path_buf(),
                        }));
                    }
                    let fresh = generate_random_key()?;
                    if write_and_verify_keyring(backend, purpose, file_path, &fresh).is_ok() {
                        Ok((fresh, KeyLocation::OsKeyring))
                    } else {
                        write_key_file_atomic(file_path, &fresh, false)?;
                        let bytes = read_key_file(file_path, purpose)?;
                        Ok((bytes, KeyLocation::File))
                    }
                }
                (KeyringRead::Unavailable(_), Some(f)) => Ok((f, KeyLocation::File)),
                (KeyringRead::Unavailable(detail), None) => {
                    if opts.existing_key_expected || has_keyring_marker(purpose, file_path) || !opts.create {
                        return Err(anyhow!(KeyStoreError::KeyringUnavailable { purpose, detail }));
                    }
                    let fresh = generate_random_key()?;
                    write_key_file_atomic(file_path, &fresh, false)?;
                    let bytes = read_key_file(file_path, purpose)?;
                    Ok((bytes, KeyLocation::File))
                }
            }
        }
    }
}

/// Store an explicitly provided 32-byte key according to `policy`.
/// - Under `File`: writes only `file_path` and NEVER deletes any OS keyring entry.
/// - Under `Keyring` / `Auto`: writes and verifies keyring, then removes `file_path` and
///   propagates any unlink failure so the caller knows cleanup is required.
/// - Under `Auto` when keyring is unavailable but this profile previously used OS keyring:
///   fails closed instead of writing a conflicting file copy.
pub fn save_key(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    bytes: &[u8; KEY_LEN],
    backend: &dyn KeyringBackend,
) -> Result<KeyLocation> {
    let _lock = acquire_key_lock(purpose, file_path)?;
    save_key_locked(purpose, policy, file_path, bytes, backend)
}

pub(crate) fn save_key_locked(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    bytes: &[u8; KEY_LEN],
    backend: &dyn KeyringBackend,
) -> Result<KeyLocation> {
    match policy {
        VaultKeyStorage::File => {
            write_key_file_atomic(file_path, bytes, true)?;
            Ok(KeyLocation::File)
        }
        VaultKeyStorage::Keyring => {
            write_and_verify_keyring(backend, purpose, file_path, bytes).map_err(|err| {
                anyhow!(KeyStoreError::KeyringUnavailable {
                    purpose,
                    detail: err.to_string(),
                })
            })?;
            remove_key_file(file_path).map_err(|source| {
                anyhow!(KeyStoreError::CleanupFailed {
                    purpose,
                    path: file_path.to_path_buf(),
                    source,
                })
            })?;
            Ok(KeyLocation::OsKeyring)
        }
        VaultKeyStorage::Auto => {
            match write_and_verify_keyring(backend, purpose, file_path, bytes) {
                Ok(()) => {
                    remove_key_file(file_path).map_err(|source| {
                        anyhow!(KeyStoreError::CleanupFailed {
                            purpose,
                            path: file_path.to_path_buf(),
                            source,
                        })
                    })?;
                    Ok(KeyLocation::OsKeyring)
                }
                Err(err) => {
                    if has_keyring_marker(purpose, file_path) {
                        return Err(anyhow!(KeyStoreError::KeyringUnavailable {
                            purpose,
                            detail: format!(
                                "OS keyring is locked/unavailable ({err}); unlock it before replacing the key stored in OS keyring"
                            ),
                        }));
                    }
                    write_key_file_atomic(file_path, bytes, true)?;
                    Ok(KeyLocation::File)
                }
            }
        }
    }
}

/// Inspect current key status strictly read-only (NEVER creates, migrates, or deletes keys).
pub fn inspect_key_status(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> KeyStatus {
    inspect_key_with_bytes(purpose, policy, file_path, backend).0
}

pub fn inspect_key_with_bytes(
    purpose: KeyPurpose,
    policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> (KeyStatus, Option<[u8; KEY_LEN]>) {
    let file_exists = file_path.is_file();
    let (keyring_available, keyring_key) = match read_keyring_entry(backend, purpose, file_path) {
        KeyringRead::Present(k) => (true, Some(k)),
        KeyringRead::Missing => (true, None),
        KeyringRead::Corrupt(_) => (true, None),
        KeyringRead::Unavailable(_) => (false, None),
    };
    let file_key = if file_exists {
        read_key_file(file_path, purpose).ok()
    } else {
        None
    };

    let keyring_has_key = keyring_key.is_some();
    let conflict = matches!((keyring_key, file_key), (Some(k), Some(f)) if k != f);

    let (location, usable, active_key) = match policy {
        VaultKeyStorage::File => match file_key {
            Some(k) => (KeyLocation::File, true, Some(k)),
            None => (KeyLocation::NotInitialized, false, None),
        },
        VaultKeyStorage::Keyring => {
            if !keyring_available {
                (
                    if file_key.is_some() {
                        KeyLocation::File
                    } else {
                        KeyLocation::NotInitialized
                    },
                    false,
                    None,
                )
            } else if conflict {
                (KeyLocation::OsKeyring, false, None)
            } else if let Some(k) = keyring_key {
                (KeyLocation::OsKeyring, true, Some(k))
            } else if let Some(f) = file_key {
                (KeyLocation::File, true, Some(f))
            } else {
                (KeyLocation::NotInitialized, false, None)
            }
        }
        VaultKeyStorage::Auto => {
            if conflict {
                (KeyLocation::OsKeyring, false, None)
            } else if let Some(k) = keyring_key {
                (KeyLocation::OsKeyring, true, Some(k))
            } else if let Some(f) = file_key {
                (KeyLocation::File, true, Some(f))
            } else {
                (KeyLocation::NotInitialized, false, None)
            }
        }
    };

    let status = KeyStatus {
        policy,
        location,
        keyring_available,
        keyring_has_key,
        file_exists,
        usable,
        conflict,
        fingerprint: active_key.as_ref().map(key_fingerprint_short),
        file_path: file_path.to_path_buf(),
    };
    (status, active_key)
}

/// Explicitly migrate an existing key between OS Keyring and 0600 file according to `target_policy`.
/// Verifies both copies agree before removing the old location, and propagates any cleanup failure.
pub fn migrate_key(
    purpose: KeyPurpose,
    target_policy: VaultKeyStorage,
    file_path: &Path,
    backend: &dyn KeyringBackend,
) -> Result<KeyStatus> {
    let _lock = acquire_key_lock(purpose, file_path)?;
    let kr = read_keyring_entry(backend, purpose, file_path);
    let keyring_key = match kr {
        KeyringRead::Present(k) => Some(k),
        KeyringRead::Missing => None,
        KeyringRead::Corrupt(detail) => {
            return Err(anyhow!(KeyStoreError::CorruptKey { purpose, detail }));
        }
        KeyringRead::Unavailable(detail) => {
            if target_policy == VaultKeyStorage::Keyring {
                return Err(anyhow!(KeyStoreError::KeyringUnavailable { purpose, detail }));
            }
            None
        }
    };
    let file_key = read_file_if_present(file_path, purpose)?;

    let bytes = match (keyring_key, file_key) {
        (Some(k), Some(f)) => {
            if k != f {
                return Err(anyhow!(KeyStoreError::Conflict {
                    purpose,
                    path: file_path.to_path_buf(),
                }));
            }
            k
        }
        (Some(k), None) => k,
        (None, Some(f)) => f,
        (None, None) => {
            return Err(anyhow!(KeyStoreError::NotFound {
                purpose,
                path: file_path.to_path_buf(),
            }));
        }
    };

    match target_policy {
        VaultKeyStorage::File => {
            write_key_file_atomic(file_path, &bytes, true)?;
            let readback = read_key_file(file_path, purpose)?;
            ensure!(
                readback == bytes,
                "Readback verification failed for {}",
                file_path.display()
            );
            // Delete the SAME profile's keyring entry ONLY when it holds the exact same key.
            if keyring_key == Some(bytes) {
                let account = keyring_account(purpose, file_path);
                backend.delete(KEYRING_SERVICE, &account).map_err(|err| {
                    anyhow!(KeyStoreError::KeyringUnavailable {
                        purpose,
                        detail: format!("wrote {}, but failed to remove OS keyring copy: {err}", file_path.display()),
                    })
                })?;
                clear_keyring_marker(purpose, file_path);
            }
        }
        VaultKeyStorage::Keyring | VaultKeyStorage::Auto => {
            save_key_locked(purpose, target_policy, file_path, &bytes, backend)?;
        }
    }

    Ok(inspect_key_status(purpose, target_policy, file_path, backend))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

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
        let (loaded, loc) =
            load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)?;
        assert_eq!(loaded, original);
        assert_eq!(loc, KeyLocation::OsKeyring);
        assert!(!file.exists(), "legacy file must be removed after verified migration");
        assert_eq!(
            keyring.raw_value_for(KeyPurpose::Vault, &file),
            Some(encode_hex(&original))
        );

        let (again, loc2) =
            load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)?;
        assert_eq!(again, original);
        assert_eq!(loc2, KeyLocation::OsKeyring);
        Ok(())
    }

    #[test]
    fn auto_falls_back_to_file_when_keyring_unavailable_and_keyring_policy_fails_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("vault.key");
        let keyring = MemoryKeyring::unavailable();

        let (created, loc) =
            load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, true, &keyring)?;
        assert_eq!(loc, KeyLocation::File);
        assert!(file.exists());

        let err = load_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, false, &keyring)
            .unwrap_err();
        assert!(err.to_string().contains("OS keyring unavailable"));

        keyring.set_available(true);
        let status = migrate_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, &keyring)?;
        assert_eq!(status.location, KeyLocation::OsKeyring);
        assert!(!file.exists());
        assert_eq!(
            status.fingerprint.as_deref(),
            Some(key_fingerprint_short(&created).as_str())
        );

        let back = migrate_key(KeyPurpose::Vault, VaultKeyStorage::File, &file, &keyring)?;
        assert_eq!(back.location, KeyLocation::File);
        assert!(file.exists());
        assert!(keyring.raw_value_for(KeyPurpose::Vault, &file).is_none());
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
        keyring.set_for(KeyPurpose::Vault, &file, &kr_key);

        let err = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring)
            .unwrap_err();
        assert!(err.to_string().contains("conflict"));
        assert!(file.exists(), "conflicting key file must NOT be deleted");
        Ok(())
    }

    #[test]
    fn concurrent_creation_returns_one_shared_key_without_deadlock() -> Result<()> {
        struct Racing<'a> {
            inner: &'a MemoryKeyring,
            gate: Barrier,
            first: std::sync::atomic::AtomicUsize,
        }
        impl KeyringBackend for Racing<'_> {
            fn get(&self, s: &str, a: &str) -> std::result::Result<Option<String>, KeyringError> {
                let v = self.inner.get(s, a);
                if self.first.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
                    self.gate.wait();
                }
                v
            }
            fn set(&self, s: &str, a: &str, v: &str) -> std::result::Result<(), KeyringError> {
                self.inner.set(s, a, v)
            }
            fn delete(&self, s: &str, a: &str) -> std::result::Result<(), KeyringError> {
                self.inner.delete(s, a)
            }
        }

        for _ in 0..50 {
            let dir = tempfile::tempdir()?;
            let file = dir.path().join("vault.key");
            let mem = MemoryKeyring::available();
            let racing = Racing {
                inner: &mem,
                gate: Barrier::new(2),
                first: Default::default(),
            };
            let (a, b) = std::thread::scope(|s| {
                let x = s.spawn(|| {
                    load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, true, &racing)
                });
                let y = s.spawn(|| {
                    load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, true, &racing)
                });
                (x.join().unwrap(), y.join().unwrap())
            });
            assert_eq!(a?.0, b?.0, "concurrent creators must converge on one key");
        }
        Ok(())
    }

    #[test]
    fn two_profiles_have_isolated_keyring_entries_and_file_save_preserves_other_profile() -> Result<()> {
        let dir_a = tempfile::tempdir()?;
        let dir_b = tempfile::tempdir()?;
        let file_a = dir_a.path().join("vault.key");
        let file_b = dir_b.path().join("vault.key");
        let keyring = MemoryKeyring::available();

        let key_a = generate_random_key()?;
        let key_b = generate_random_key()?;
        save_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file_a, &key_a, &keyring)?;
        // Saving profile B in File mode must never erase profile A's keyring entry.
        save_key(KeyPurpose::Vault, VaultKeyStorage::File, &file_b, &key_b, &keyring)?;
        assert_eq!(
            keyring.raw_value_for(KeyPurpose::Vault, &file_a),
            Some(encode_hex(&key_a))
        );
        // Saving profile B in Auto mode uses a distinct account and leaves profile A untouched.
        save_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file_b, &key_b, &keyring)?;
        assert_eq!(
            keyring.raw_value_for(KeyPurpose::Vault, &file_a),
            Some(encode_hex(&key_a))
        );
        assert_eq!(
            keyring.raw_value_for(KeyPurpose::Vault, &file_b),
            Some(encode_hex(&key_b))
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn undeletable_legacy_file_does_not_zero_key_or_cause_conflict_and_migrate_reports_error() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let sub = dir.path().join("ro");
        let file = sub.join("vault.key");
        let original = generate_random_key()?;
        write_key_file_atomic(&file, &original, false)?;
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o500))?;

        let keyring = MemoryKeyring::available();
        let first = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring);
        let second = load_key(KeyPurpose::Vault, VaultKeyStorage::Auto, &file, false, &keyring);
        // Explicit migrate_key surfaces cleanup failure to the caller while leaving intact bytes.
        let migrate_err = migrate_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, &keyring);

        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700))?;
        assert_eq!(first?.0, original);
        assert_eq!(second?.0, original);
        assert_eq!(read_key_file(&file, KeyPurpose::Vault)?, original);
        assert!(migrate_err.is_err(), "migrate_key must surface unlink failure");
        Ok(())
    }

    #[test]
    fn file_policy_status_reports_unusable_when_key_is_only_in_keyring() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("vault.key");
        let keyring = MemoryKeyring::available();
        let key = generate_random_key()?;
        save_key(KeyPurpose::Vault, VaultKeyStorage::Keyring, &file, &key, &keyring)?;

        let status = inspect_key_status(KeyPurpose::Vault, VaultKeyStorage::File, &file, &keyring);
        assert_eq!(status.location, KeyLocation::NotInitialized);
        assert!(!status.usable);
        assert!(status.keyring_has_key);
        assert!(!status.file_exists);
        Ok(())
    }
}
