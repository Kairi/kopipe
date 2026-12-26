use super::now_ms;
use anyhow::Result;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use ulid::Ulid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Starts the name of an outbox. The time it was made follows, as a ULID.
const OUTBOX: &str = "drag-";

#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        set_dir_permissions_0700(&root)?;
        let _ = sweep_outboxes(&root);
        Ok(Self { root })
    }

    /// Makes a folder for copies that another app reads after a drop.
    /// They stay for a day, or until a clip is deleted for good.
    pub fn outbox(root: &Path) -> Result<PathBuf> {
        sweep_outboxes(root)?;
        let dir = root.join(format!("{OUTBOX}{}", Ulid::new()));
        fs::create_dir_all(&dir)?;
        set_dir_permissions_0700(&dir)?;
        Ok(dir)
    }

    pub(crate) fn sweep_outboxes(&self) -> Result<()> {
        sweep_outboxes(&self.root)
    }

    pub fn put(&self, bytes: &[u8]) -> Result<String> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let path = self.blob_path(&hash);
        if path.exists() {
            return Ok(hash);
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            set_dir_permissions_0700(parent)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes)?;
        set_file_permissions_0600(&tmp)?;
        fs::rename(&tmp, &path)?;
        Ok(hash)
    }

    pub fn get(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let path = self.blob_path(hash);
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(fs::read(path)?))
    }

    pub fn blob_path(&self, hash: &str) -> PathBuf {
        Self::blob_path_in(&self.root, hash)
    }

    pub fn blob_path_in(root: &Path, hash: &str) -> PathBuf {
        let prefix = hash.get(..2).unwrap_or("00");
        root.join(prefix).join(hash)
    }

    pub fn gc_unreferenced(&self, referenced: &HashSet<String>) -> Result<usize> {
        let mut removed = 0usize;
        if !self.root.exists() {
            return Ok(0);
        }
        for shard in fs::read_dir(&self.root)? {
            let shard = shard?;
            if !shard.file_type()?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(shard.path())? {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if !referenced.contains(name_str.as_ref()) {
                    fs::remove_file(entry.path())?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }
}

fn sweep_outboxes(root: &Path) -> Result<()> {
    let day_ago = now_ms() - 86_400_000;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let id = name.to_str().and_then(|name| Ulid::from_string(name.strip_prefix(OUTBOX)?).ok());
        if id.is_some_and(|id| id.timestamp_ms() as i64 <= day_ago) {
            // Another process may sweep it at the same time.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

fn set_file_permissions_0600(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::set_permissions(_path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn set_dir_permissions_0700(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::set_permissions(_path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_deduplicates_sets_0600_and_gcs_orphans() {
        let tmp_dir = std::env::temp_dir().join(format!("kopipe-blob-test-{}", ulid::Ulid::new()));
        let store = BlobStore::open(&tmp_dir).expect("open blob store");

        let h1 = store.put(b"hello image bytes").expect("put 1");
        let h2 = store.put(b"hello image bytes").expect("put 2");
        assert_eq!(h1, h2);

        let h3 = store.put(b"orphan bytes").expect("put 3");
        assert_eq!(store.get(&h1).expect("get"), Some(b"hello image bytes".to_vec()));

        #[cfg(unix)]
        {
            let mode = fs::metadata(store.blob_path(&h1)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let mut keep = HashSet::new();
        keep.insert(h1.clone());
        let removed = store.gc_unreferenced(&keep).expect("gc");
        assert_eq!(removed, 1);
        assert!(store.get(&h1).expect("get kept").is_some());
        assert!(store.get(&h3).expect("get removed").is_none());

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn copies_for_other_apps_go_after_a_day_or_with_a_permanent_deletion() -> Result<()> {
        let root = std::env::temp_dir().join(format!("kopipe-outbox-test-{}", Ulid::new()));
        let store = BlobStore::open(&root)?;
        let copy_in = |folder: PathBuf| -> Result<PathBuf> {
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("picture.png"), "copy")?;
            Ok(folder.join("picture.png"))
        };
        let made_hours_ago = |hours: u64| {
            let id = Ulid::from_parts(now_ms() as u64 - hours * 3_600_000, 0);
            copy_in(root.join(format!("{OUTBOX}{id}")))
        };
        let (old, recent) = (made_hours_ago(25)?, made_hours_ago(23)?);
        let new = copy_in(BlobStore::outbox(&root)?)?;
        assert!(!old.exists() && recent.exists() && new.exists());

        store.gc_unreferenced(&HashSet::new())?;
        assert!(!recent.exists() && !new.exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
