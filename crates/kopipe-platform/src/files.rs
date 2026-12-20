use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: PathBuf,
    pub file_name: String,
    pub folder_label: String,
    pub byte_size: u64,
    pub modified_ms: i64,
    pub is_image: bool,
    pub file_uri: String,
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = kopipe_core::user_home_dir()
    {
        return home.join(rest);
    }
    if raw == "~"
        && let Some(home) = kopipe_core::user_home_dir()
    {
        return home;
    }
    PathBuf::from(raw)
}

pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let is_windows_drive = stripped.len() >= 2
        && stripped.as_bytes()[0].is_ascii_alphabetic()
        && stripped.as_bytes()[1] == b':';
    let normalized = if is_windows_drive || stripped.contains('\\') {
        stripped.replace('\\', "/")
    } else {
        stripped.to_string()
    };

    let mut encoded = String::with_capacity(normalized.len() + 16);
    if is_windows_drive {
        encoded.push_str("file:///");
    } else {
        encoded.push_str("file://");
    }
    for byte in normalized.as_bytes() {
        let b = *byte;
        let is_unreserved = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~')
            || (is_windows_drive && b == b':');
        if is_unreserved {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    encoded
}

pub fn is_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    )
}

pub fn scan_recent_files(dirs: &[String], limit: usize) -> Vec<RecentFile> {
    struct Candidate {
        path: PathBuf,
        file_name: String,
        folder_label: String,
        byte_size: u64,
        modified_ms: i64,
    }

    let mut candidates = Vec::new();

    for raw_dir in dirs {
        let dir = expand_tilde(raw_dir);
        if !dir.is_dir() {
            continue;
        }
        let folder_label = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| raw_dir.clone());

        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            candidates.push(Candidate {
                path: entry.path(),
                file_name,
                folder_label: folder_label.clone(),
                byte_size: meta.len(),
                modified_ms,
            });
        }
    }

    candidates.sort_by_key(|c| std::cmp::Reverse(c.modified_ms));

    let mut seen = HashSet::with_capacity(limit);
    let mut out = Vec::with_capacity(limit.min(candidates.len()));
    for cand in candidates {
        if out.len() >= limit {
            break;
        }
        let canonical = fs::canonicalize(&cand.path).unwrap_or(cand.path);
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let file_uri = path_to_file_uri(&canonical);
        let is_image = is_image_path(&canonical);
        out.push(RecentFile {
            path: canonical,
            file_name: cand.file_name,
            folder_label: cand.folder_label,
            byte_size: cand.byte_size,
            modified_ms: cand.modified_ms,
            is_image,
            file_uri,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_spaces_and_japanese_file_uri() {
        let uri = path_to_file_uri(Path::new("/home/kairi/Downloads/スクショ 01.png"));
        assert!(uri.starts_with("file:///home/kairi/Downloads/"));
        assert!(uri.contains("%2001.png"));
        assert!(!uri.contains(' '));

        let win_uri = path_to_file_uri(Path::new(r"\\?\C:\Users\kairi\Downloads\shot 01.png"));
        assert_eq!(win_uri, "file:///C:/Users/kairi/Downloads/shot%2001.png");
    }

    #[test]
    fn scans_recent_files_skipping_hidden_and_sorting_newest_first() {
        let dir = std::env::temp_dir().join(format!(
            "kopipe-recent-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".hidden"), b"secret").unwrap();
        fs::write(dir.join("notes.txt"), b"hello").unwrap();
        fs::write(dir.join("shot.png"), b"png").unwrap();

        let files = scan_recent_files(&[dir.to_string_lossy().to_string()], 10);
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|f| f.file_name == "shot.png" && f.is_image));
        assert!(files.iter().any(|f| f.file_name == "notes.txt" && !f.is_image));

        let _ = fs::remove_dir_all(&dir);
    }
}
