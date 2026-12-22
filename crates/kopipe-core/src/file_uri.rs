use std::path::Path;

pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = match raw.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string(),
    };
    let is_drive = raw.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && raw.as_bytes().get(1) == Some(&b':');
    let is_share = raw.starts_with(r"\\");
    // Elsewhere a backslash is a legal file name character.
    let normalized = if cfg!(windows) || is_drive || is_share {
        raw.replace('\\', "/")
    } else {
        raw
    };

    let mut encoded = String::with_capacity(normalized.len() + 16);
    encoded.push_str(if is_drive {
        "file:///"
    } else if is_share {
        "file:"
    } else {
        "file://"
    });
    for &b in normalized.as_bytes() {
        let is_unreserved = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~')
            || (is_drive && b == b':');
        if is_unreserved {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_unix_windows_and_network_paths() {
        for (path, uri) in [
            ("/home/kairi/ス 01.png", "file:///home/kairi/%E3%82%B9%2001.png"),
            (r"\\?\C:\Users\kairi\shot 01.png", "file:///C:/Users/kairi/shot%2001.png"),
            (r"\\nas\docs\a.txt", "file://nas/docs/a.txt"),
            (r"\\?\UNC\nas\docs\a.txt", "file://nas/docs/a.txt"),
        ] {
            assert_eq!(path_to_file_uri(Path::new(path)), uri);
        }
        #[cfg(not(windows))]
        assert_eq!(path_to_file_uri(Path::new(r"/tmp/a\b.txt")), "file:///tmp/a%5Cb.txt");
    }
}
