use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub fn user_home_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(home));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(profile));
    }
    if let (Some(drive), Some(path)) = (
        std::env::var_os("HOMEDRIVE").filter(|s| !s.is_empty()),
        std::env::var_os("HOMEPATH").filter(|s| !s.is_empty()),
    ) {
        let mut combined = drive;
        combined.push(path);
        return Some(PathBuf::from(combined));
    }
    None
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe");
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(local).join("kopipe");
        }
        if let Some(roaming) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(roaming).join("kopipe");
        }
        if let Some(home) = user_home_dir() {
            return home.join("AppData").join("Local").join("kopipe");
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = user_home_dir() {
        return home.join("Library/Application Support/kopipe");
    }
    if let Some(home) = user_home_dir() {
        return home.join(".local/share/kopipe");
    }
    std::env::temp_dir().join("kopipe")
}

/// Linux apps say in their desktop file whether they are terminals.
/// shortcut: finds only a file named after the window class, `terminal_apps` covers other apps.
pub(super) fn is_registered_terminal(class: &str) -> bool {
    // An app chooses its own class, which must not lead to another folder.
    if cfg!(not(target_os = "linux")) || class.contains('/') {
        return false;
    }
    let file = format!("{class}.desktop");
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    // The user's own file replaces the one of the system.
    let entry = default_data_dir().parent().map(Path::to_path_buf).into_iter()
        .chain(std::env::split_paths(&system))
        .find_map(|dir| fs::read_to_string(dir.join("applications").join(&file)).ok());
    entry.is_some_and(|entry| {
        entry.lines().filter_map(|line| line.split_once('=')).any(|(key, value)| {
            key.trim() == "Categories" && value.split(';').any(|category| category.trim() == "TerminalEmulator")
        })
    })
}

/// Parse the editor's arguments without invoking a shell. In particular,
/// emacsclient -a '' needs a real empty argument to start its daemon.
pub fn editor_command(default: &str) -> Result<std::process::Command> {
    let editor = ["VISUAL", "EDITOR"].into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.into());
    if Path::new(&editor).is_file() {
        return Ok(std::process::Command::new(editor));
    }
    // Windows paths use backslashes even outside quotes.
    #[cfg(windows)]
    let editor = editor.replace('\\', "\\\\");
    let words = shlex::split(&editor).context("invalid quoting in editor command")?;
    let (program, args) = words.split_first().context("empty editor command")?;
    let mut command = std::process::Command::new(program);
    command.args(args);
    Ok(command)
}

pub fn default_config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe").join("config.toml");
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(home) = user_home_dir() {
            let dot_cfg = home.join(".config").join("kopipe").join("config.toml");
            if dot_cfg.exists() {
                return dot_cfg;
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(appdata).join("kopipe").join("config.toml");
        }
    }
    if let Some(home) = user_home_dir() {
        return home.join(".config").join("kopipe").join("config.toml");
    }
    std::env::temp_dir().join("kopipe-config.toml")
}

pub fn is_agent_prompt_or_response(source_app: Option<&str>) -> bool {
    let Some(app) = source_app else {
        return false;
    };
    let lower = app.to_ascii_lowercase();
    lower.ends_with(":prompt") || lower.ends_with(":response")
}

/// Strip agent wrapper XML tags (such as `<USER_REQUEST>...</USER_REQUEST>`,
/// `<ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>`, `<system-reminder>...</system-reminder>`,
/// `<ide_opened_file>...</ide_opened_file>`, etc.) so captured prompts store and display
/// only the text the user actually typed.
pub fn clean_agent_prompt_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // 1. If wrapped in `<USER_REQUEST>...</USER_REQUEST>` (case-insensitive), extract its body directly.
    if let Some(inner) = extract_xml_tag_inner(trimmed, "user_request") {
        let cleaned = strip_known_agent_xml_blocks(&inner);
        let t = cleaned.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }

    // 2. Otherwise strip known agent metadata / IDE context XML blocks.
    let cleaned = strip_known_agent_xml_blocks(trimmed);
    let t = cleaned.trim();
    if t.is_empty() {
        trimmed.to_string()
    } else {
        t.to_string()
    }
}

fn extract_xml_tag_inner(text: &str, tag_lower: &str) -> Option<String> {
    let open = format!("<{tag_lower}>");
    let close = format!("</{tag_lower}>");
    let lower = text.to_ascii_lowercase();
    let start_tag = lower.find(&open)?;
    let content_start = start_tag + open.len();
    let content_end = lower[content_start..].find(&close)? + content_start;
    if text.is_char_boundary(content_start) && text.is_char_boundary(content_end) {
        Some(text[content_start..content_end].to_string())
    } else {
        None
    }
}

fn strip_known_agent_xml_blocks(input: &str) -> String {
    const SYSTEM_TAGS: &[&str] = &[
        "additional_metadata",
        "user_settings_change",
        "system-reminder",
        "ide_opened_file",
        "ide_selection",
        "local-command-caveat",
        "environment_details",
        "command-message",
        "command-name",
        "command-args",
    ];

    let mut current = input.to_string();
    for &tag in SYSTEM_TAGS {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        loop {
            let lower = current.to_ascii_lowercase();
            let Some(start) = lower.find(&open) else {
                break;
            };
            // Verify tag boundary (`>` or whitespace after tag name)
            let after_name = start + open.len();
            let valid_open = lower
                .as_bytes()
                .get(after_name)
                .is_some_and(|&b| b == b'>' || b.is_ascii_whitespace() || b == b'/');
            if !valid_open {
                break;
            }
            let Some(rel_end) = lower[after_name..].find(&close) else {
                break;
            };
            let end = after_name + rel_end + close.len();
            if current.is_char_boundary(start) && current.is_char_boundary(end) {
                current.replace_range(start..end, "");
            } else {
                break;
            }
        }
    }
    current
}

/// Infer a clean file extension for exported clipboard text (`json`, `md`, or `txt`).
pub fn infer_text_extension(text: &str) -> &'static str {
    let trimmed = text.trim();
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return "json";
    }
    if trimmed.lines().any(|l| {
        l.starts_with("# ") || l.starts_with("## ") || l.starts_with("```")
    }) {
        return "md";
    }
    "txt"
}

/// Write raw bytes to `<dir>/kopipe-<timestamp>.<ext>` (creating `<dir>` if needed) and return the path.
pub fn export_bytes_to_dir(dir: &Path, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    fs::create_dir_all(dir)
        .with_context(|| format!("create export directory {}", dir.display()))?;
    let clean_ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let ext = if clean_ext.is_empty() { "bin" } else { clean_ext.as_str() };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut path = dir.join(format!("kopipe-{secs}.{ext}"));
    let mut suffix = 1u32;
    while path.exists() {
        path = dir.join(format!("kopipe-{secs}-{suffix}.{ext}"));
        suffix += 1;
    }
    fs::write(&path, bytes)
        .with_context(|| format!("write exported file {}", path.display()))?;
    Ok(path)
}

/// Pretty-print a JSON string (returns Err if input is not valid JSON).
pub fn format_json_pretty(raw: &str) -> Result<String> {
    let val: serde_json::Value = serde_json::from_str(raw.trim()).context("invalid JSON")?;
    serde_json::to_string_pretty(&val).context("format JSON")
}

/// Write clipboard text to `<dir>/kopipe-<timestamp>.<json|md|txt>` and return the path.
pub fn export_text_to_dir(dir: &Path, text: &str) -> Result<PathBuf> {
    let ext = infer_text_extension(text);
    export_bytes_to_dir(dir, ext, text.as_bytes())
}

/// Marker file path inside `data_dir`, created only by `kopipe setup` on a brand-new installation.
pub fn onboarding_pending_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("onboarding.pending")
}

/// Marker file created only by `kopipe setup` on a brand-new installation.
pub fn onboarding_pending_path() -> PathBuf {
    onboarding_pending_path_in(&default_data_dir())
}

/// Whether the first-run onboarding walkthrough is waiting to be shown inside `data_dir`.
pub fn is_onboarding_pending_in(data_dir: &Path) -> bool {
    onboarding_pending_path_in(data_dir).is_file()
}

/// Whether the first-run onboarding walkthrough is waiting to be shown.
pub fn is_onboarding_pending() -> bool {
    is_onboarding_pending_in(&default_data_dir())
}

/// Records that first-run onboarding should open on the user's next launch inside `data_dir`.
pub fn mark_onboarding_pending_in(data_dir: &Path) -> Result<()> {
    let path = onboarding_pending_path_in(data_dir);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create data directory {}", parent.display()))?;
    }
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            anyhow::ensure!(
                !meta.file_type().is_symlink() && meta.is_file(),
                "refusing to use non-regular onboarding marker {}",
                path.display()
            );
            return Ok(());
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| format!("inspect onboarding marker {}", path.display()));
        }
    }
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("create onboarding marker {}", path.display()))?;
    file.write_all(b"pending\n")
        .with_context(|| format!("write onboarding marker {}", path.display()))?;
    Ok(())
}

/// Records that first-run onboarding should open on the user's next launch.
pub fn mark_onboarding_pending() -> Result<()> {
    mark_onboarding_pending_in(&default_data_dir())
}

/// Marks first-run onboarding as finished or skipped inside `data_dir` (idempotent).
pub fn clear_onboarding_pending_in(data_dir: &Path) -> Result<()> {
    let path = onboarding_pending_path_in(data_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("remove onboarding marker {}", path.display())),
    }
}

/// Marks first-run onboarding as finished or skipped (idempotent).
pub fn clear_onboarding_pending() -> Result<()> {
    clear_onboarding_pending_in(&default_data_dir())
}

