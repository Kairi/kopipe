use anyhow::Result;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        set_dir_permissions_0700(&root)?;
        Ok(Self { root })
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
}
