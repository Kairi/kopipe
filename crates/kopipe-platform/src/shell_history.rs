use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellHistoryEntry {
    pub command: String,
    pub shell: String,
    #[serde(default)]
    pub cwd: Option<String>,
    pub timestamp_ms: Option<i64>,
    pub frequency: u32,
}

#[derive(Debug)]
struct RawEntry {
    command: String,
    shell: String,
    cwd: Option<String>,
    timestamp_ms: Option<i64>,
    frequency: u32,
    seq: usize,
}

fn is_default_count(count: &u32) -> bool {
    *count <= 1
}

#[derive(Debug, Serialize, Deserialize)]
struct KopipeShellLogLine {
    cmd: String,
    shell: String,
    #[serde(default)]
    cwd: Option<String>,
    ts: i64,
    #[serde(default, skip_serializing_if = "is_default_count")]
    count: u32,
}

pub fn kopipe_shell_history_log_path() -> PathBuf {
    kopipe_core::default_data_dir().join("shell_history.jsonl")
}

/// Cap kopipe's shell log at 4 MiB by deduplicating and compacting it when it grows past this limit.
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

fn read_log_tail(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(max);
    // Include the byte before the cut, so a record starting there is kept.
    file.seek(SeekFrom::Start(start.saturating_sub(1)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if start > 0 {
        let end = bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| i + 1);
        bytes.drain(..end);
    }
    Ok(bytes)
}

fn append_shell_log_line(path: &Path, line: &KopipeShellLogLine, max_bytes: u64) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Without a lock the command is still recorded, but the log is left uncompacted.
    let lock = lock_shell_log(path).ok();
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(format!("{}\n", serde_json::to_string(line)?).as_bytes())?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    drop(file);
    if size > max_bytes && lock.is_some() {
        let _ = compact_shell_log(path, max_bytes);
    }
    Ok(())
}

/// Held while writing, so that compaction never replaces the log under another process's append.
fn lock_shell_log(log_path: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(log_path.with_extension("jsonl.lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn replace_file_atomic(tmp_path: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        unsafe extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }
        let src: Vec<u16> = tmp_path.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let ok = unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
        if ok != 0 {
            return Ok(());
        }
        return Err(io::Error::last_os_error());
    }
    #[cfg(not(windows))]
    {
        fs::rename(tmp_path, target)
    }
}

/// Deduplicate and compact `shell_history.jsonl` so older unique commands and accurate
/// frequencies survive past `max_bytes` while keeping disk size bounded.
/// The caller holds the lock from [`lock_shell_log`].
fn compact_shell_log(path: &Path, max_bytes: u64) -> anyhow::Result<()> {
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut merged: HashMap<(String, String, Option<String>), (i64, u32)> = HashMap::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<KopipeShellLogLine>(trimmed) else {
            continue;
        };
        let cmd = rec.cmd.trim();
        if cmd.is_empty() || kopipe_core::contains_private_command(cmd) {
            continue;
        }
        let key = (cmd.to_string(), rec.shell, rec.cwd);
        let inc = rec.count.max(1);
        merged
            .entry(key)
            .and_modify(|(ts, count)| {
                *ts = (*ts).max(rec.ts);
                *count = count.saturating_add(inc);
            })
            .or_insert((rec.ts, inc));
    }

    let mut items: Vec<KopipeShellLogLine> = merged
        .into_iter()
        .map(|((cmd, shell, cwd), (ts, count))| KopipeShellLogLine {
            cmd,
            shell,
            cwd,
            ts,
            count,
        })
        .collect();
    // Keep newest entries within a 75% target budget so compaction does not re-trigger on the next command.
    items.sort_by_key(|a| std::cmp::Reverse(a.ts));
    let target_bytes = (max_bytes * 3 / 4).max(256) as usize;
    let mut kept = Vec::new();
    let mut used = 0usize;
    for item in items {
        let serialized = serde_json::to_string(&item)?;
        let line_len = serialized.len() + 1;
        if used + line_len > target_bytes && !kept.is_empty() {
            break;
        }
        used += line_len;
        kept.push(serialized);
    }
    kept.reverse();

    let tmp_path = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    {
        let mut out = File::create(&tmp_path)?;
        for line in &kept {
            writeln!(out, "{line}")?;
        }
        out.flush()?;
    }
    if let Err(err) = replace_file_atomic(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Append a single shell command with its working directory to kopipe's local shell log.
pub fn record_shell_command(command: &str, shell: &str, cwd: Option<&str>) -> anyhow::Result<()> {
    let trimmed = command.trim();
    if trimmed.is_empty() || kopipe_core::contains_private_command(trimmed) {
        return Ok(());
    }
    let path = kopipe_shell_history_log_path();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let clean_cwd = cwd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let line = KopipeShellLogLine {
        cmd: trimmed.to_string(),
        shell: shell.trim().to_ascii_lowercase(),
        cwd: clean_cwd,
        ts,
        count: 1,
    };
    append_shell_log_line(&path, &line, MAX_LOG_BYTES)
}

/// Append a shell command synced from another Tailscale machine into kopipe's local shell log.
pub fn record_remote_shell_command(
    command: &str,
    shell: &str,
    cwd: Option<&str>,
    timestamp_ms: i64,
) -> anyhow::Result<()> {
    let trimmed = command.trim();
    if trimmed.is_empty() || kopipe_core::contains_private_command(trimmed) {
        return Ok(());
    }
    let path = kopipe_shell_history_log_path();
    let clean_cwd = cwd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let line = KopipeShellLogLine {
        cmd: trimmed.to_string(),
        shell: shell.trim().to_ascii_lowercase(),
        cwd: clean_cwd,
        ts: timestamp_ms,
        count: 1,
    };
    append_shell_log_line(&path, &line, MAX_LOG_BYTES)
}

/// Generate a lightweight shell hook snippet that records executed commands along with `$PWD`.
pub fn shell_init_script(shell: &str) -> anyhow::Result<String> {
    match shell.trim().to_ascii_lowercase().as_str() {
        "zsh" => Ok(r#"# kopipe shell history hook (records command + working directory)
_kopipe_preexec() {
  local cmd="$1"
  # zsh can keep commands typed after a space out of its own history.
  [[ -z "$cmd" || "$cmd" == [[:space:]]* ]] && return
  (kopipe shell-record --shell zsh --cwd "$PWD" --cmd "$cmd" >/dev/null 2>&1 &)
}
autoload -Uz add-zsh-hook
add-zsh-hook preexec _kopipe_preexec
"#
        .to_string()),
        "bash" => Ok(r#"# kopipe shell history hook (records command + working directory)
_kopipe_prompt_cmd() {
  local last_cmd
  last_cmd=$(HISTTIMEFORMAT='' history 1 | sed 's/^[[:space:]]*[0-9][0-9]*[[:space:]]*//')
  # The first prompt still shows the previous session's last command.
  if [[ -z "${_KOPIPE_LAST_CMD+x}" ]]; then _KOPIPE_LAST_CMD="$last_cmd"; return; fi
  if [[ -n "$last_cmd" && "$last_cmd" != "$_KOPIPE_LAST_CMD" ]]; then
    _KOPIPE_LAST_CMD="$last_cmd"
    (kopipe shell-record --shell bash --cwd "$PWD" --cmd "$last_cmd" >/dev/null 2>&1 &)
  fi
}
PROMPT_COMMAND="_kopipe_prompt_cmd${PROMPT_COMMAND:+; $PROMPT_COMMAND}"
"#
        .to_string()),
        "fish" => Ok(r#"# kopipe shell history hook (records command + working directory)
function _kopipe_preexec --on-event fish_preexec
    # fish keeps commands typed after a space out of its own history.
    if test -n "$argv[1]"; and not string match -qr '^\s' -- "$argv[1]"
        kopipe shell-record --shell fish --cwd "$PWD" --cmd "$argv[1]" >/dev/null 2>&1 &
    end
end
"#
        .to_string()),
        "powershell" | "pwsh" => Ok(r#"# kopipe shell history hook (records command + working directory)
$global:_KopipeLastHistoryId = -1
$function:_KopipeOrigPrompt = $function:prompt
function prompt {
    $last = Get-History -Count 1 -ErrorAction SilentlyContinue
    if ($null -ne $last -and $last.Id -ne $global:_KopipeLastHistoryId) {
        $global:_KopipeLastHistoryId = $last.Id
        # Start-Process joins its arguments with spaces and does not quote them.
        $kopipeArgs = @("shell-record", "--shell", "powershell", "--cwd", (Get-Location).Path, "--cmd", $last.CommandLine) |
            ForEach-Object { '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"' }
        Start-Process -NoNewWindow -FilePath "kopipe" -ArgumentList $kopipeArgs -ErrorAction SilentlyContinue
    }
    & $function:_KopipeOrigPrompt
}
"#
        .to_string()),
        other => anyhow::bail!(
            "unsupported shell '{other}' (supported: zsh, bash, fish, powershell)"
        ),
    }
}

/// Shorten a directory path by replacing the user's home directory prefix with `~`.
pub fn shorten_display_dir(path: &str) -> String {
    if let Some(home) = home_dir() {
        let home_str = home.to_string_lossy();
        if path == home_str.as_ref() {
            return "~".to_string();
        }
        if let Some(rest) = path.strip_prefix(home_str.as_ref())
            && (rest.starts_with('/') || rest.starts_with('\\'))
        {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// Read recent shell commands from kopipe's directory-aware log, Atuin (if present),
/// and zsh/bash/fish/powershell history files, deduplicating while preserving
/// working directories (`cwd`), most recent timestamp, and frequency.
pub fn scan_shell_history(limit: usize) -> Vec<ShellHistoryEntry> {
    let mut raw = Vec::new();
    let mut seq = 0usize;
    let mut visited = HashSet::new();

    // 1. kopipe's own cwd-aware shell history log (highest fidelity for cwd).
    let log_path = kopipe_shell_history_log_path();
    if let Ok(bytes) = read_log_tail(&log_path, MAX_LOG_BYTES) {
        parse_kopipe_shell_log(&bytes, &mut raw, &mut seq);
    }

    // 2. Atuin SQLite history DB (if installed) already tracks exact cwd per command.
    for path in candidate_atuin_db_paths() {
        if let Some(canon) = canonical_if_file(&path)
            && visited.insert(canon)
        {
            parse_atuin_history(&path, limit.saturating_mul(4).max(1000), &mut raw, &mut seq);
        }
    }

    for path in candidate_zsh_paths() {
        if let Some(canon) = canonical_if_file(&path)
            && visited.insert(canon)
            && let Ok(bytes) = fs::read(&path)
        {
            parse_zsh_history(&bytes, &mut raw, &mut seq);
        }
    }

    for path in candidate_bash_paths() {
        if let Some(canon) = canonical_if_file(&path)
            && visited.insert(canon)
            && let Ok(bytes) = fs::read(&path)
        {
            parse_bash_history(&bytes, &mut raw, &mut seq);
        }
    }

    for path in candidate_fish_paths() {
        if let Some(canon) = canonical_if_file(&path)
            && visited.insert(canon)
            && let Ok(bytes) = fs::read(&path)
        {
            parse_fish_history(&bytes, &mut raw, &mut seq);
        }
    }

    for path in candidate_powershell_paths() {
        if let Some(canon) = canonical_if_file(&path)
            && visited.insert(canon)
            && let Ok(bytes) = fs::read(&path)
        {
            parse_powershell_history(&bytes, &mut raw, &mut seq);
        }
    }

    deduplicate_and_sort(raw, limit)
}

fn candidate_atuin_db_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(data) = std::env::var("XDG_DATA_HOME")
        && !data.is_empty()
    {
        paths.push(PathBuf::from(data).join("atuin/history.db"));
    }
    if let Some(home) = home_dir() {
        paths.push(home.join(".local/share/atuin/history.db"));
        #[cfg(target_os = "macos")]
        paths.push(home.join("Library/Application Support/atuin/history.db"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
        paths.push(PathBuf::from(appdata).join("atuin").join("history.db"));
    }
    paths
}

fn parse_kopipe_shell_log(bytes: &[u8], out: &mut Vec<RawEntry>, seq: &mut usize) {
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<KopipeShellLogLine>(trimmed) {
            let shell = if rec.shell.is_empty() {
                "shell".to_string()
            } else {
                rec.shell
            };
            push_entry_with_cwd_and_freq(
                out,
                seq,
                shell,
                rec.cwd,
                Some(rec.ts),
                rec.count.max(1),
                rec.cmd,
            );
        }
    }
}

fn parse_atuin_history(path: &Path, max_rows: usize, out: &mut Vec<RawEntry>, seq: &mut usize) {
    let Ok(conn) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT command, cwd, timestamp FROM history WHERE deleted_at IS NULL ORDER BY timestamp DESC LIMIT ?1",
    ) else {
        return;
    };
    let Ok(rows) = stmt.query_map([max_rows as i64], |row| {
        let cmd: String = row.get(0)?;
        let cwd: Option<String> = row.get(1)?;
        let ts_ns: i64 = row.get(2)?;
        Ok((cmd, cwd, ts_ns))
    }) else {
        return;
    };
    for row in rows.flatten() {
        let (cmd, cwd, ts_ns) = row;
        let ts_ms = if ts_ns > 1_000_000_000_000_000 {
            Some(ts_ns / 1_000_000)
        } else if ts_ns > 1_000_000_000_000 {
            Some(ts_ns)
        } else if ts_ns > 0 {
            Some(ts_ns * 1000)
        } else {
            None
        };
        let clean_cwd = cwd.and_then(|d| {
            let t = d.trim();
            if t.is_empty() || t == "unknown" {
                None
            } else {
                Some(t.to_string())
            }
        });
        push_entry_with_cwd(out, seq, "atuin".to_string(), clean_cwd, ts_ms, cmd);
    }
}

fn canonical_if_file(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    Some(fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}

fn home_dir() -> Option<PathBuf> {
    kopipe_core::user_home_dir()
}

fn candidate_zsh_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(histfile) = std::env::var("HISTFILE")
        && !histfile.is_empty()
        && histfile.to_ascii_lowercase().contains("zsh")
    {
        paths.push(PathBuf::from(histfile));
    }
    if let Ok(zdotdir) = std::env::var("ZDOTDIR")
        && !zdotdir.is_empty()
    {
        paths.push(PathBuf::from(zdotdir).join(".zsh_history"));
    }
    if let Some(home) = home_dir() {
        paths.push(home.join(".zsh_history"));
        paths.push(home.join(".zhistory"));
    }
    if let Ok(state) = std::env::var("XDG_STATE_HOME")
        && !state.is_empty()
    {
        paths.push(PathBuf::from(state).join("zsh/history"));
    } else if let Some(home) = home_dir() {
        paths.push(home.join(".local/state/zsh/history"));
    }
    paths
}

fn candidate_bash_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(histfile) = std::env::var("HISTFILE")
        && !histfile.is_empty()
        && histfile.to_ascii_lowercase().contains("bash")
    {
        paths.push(PathBuf::from(histfile));
    }
    if let Some(home) = home_dir() {
        paths.push(home.join(".bash_history"));
    }
    if let Ok(state) = std::env::var("XDG_STATE_HOME")
        && !state.is_empty()
    {
        paths.push(PathBuf::from(state).join("bash/history"));
    } else if let Some(home) = home_dir() {
        paths.push(home.join(".local/state/bash/history"));
    }
    paths
}

fn candidate_fish_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(data) = std::env::var("XDG_DATA_HOME")
        && !data.is_empty()
    {
        paths.push(PathBuf::from(data).join("fish/fish_history"));
    } else if let Some(home) = home_dir() {
        paths.push(home.join(".local/share/fish/fish_history"));
    }
    paths
}

fn candidate_powershell_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
        paths.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("PowerShell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt"),
        );
    }
    if let Some(xdg_data) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        paths.push(
            PathBuf::from(xdg_data)
                .join("powershell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt"),
        );
    } else if let Some(home) = home_dir() {
        paths.push(
            home.join(".local")
                .join("share")
                .join("powershell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt"),
        );
    }
    paths
}

fn parse_powershell_history(bytes: &[u8], out: &mut Vec<RawEntry>, seq: &mut usize) {
    let text = String::from_utf8_lossy(bytes);
    let mut current = String::new();
    let mut in_continuation = false;

    for line in text.lines() {
        if in_continuation {
            current.push('\n');
            if let Some(stripped) = line.strip_suffix('`') {
                current.push_str(stripped);
            } else {
                current.push_str(line);
                push_entry(out, seq, "powershell", None, std::mem::take(&mut current));
                in_continuation = false;
            }
            continue;
        }
        if let Some(stripped) = line.strip_suffix('`') {
            current.clear();
            current.push_str(stripped);
            in_continuation = true;
        } else {
            push_entry(out, seq, "powershell", None, line.to_string());
        }
    }
    if in_continuation && !current.is_empty() {
        push_entry(out, seq, "powershell", None, current);
    }
}

/// Zsh metafies bytes >= 0x80 (and some control chars) by prefixing 0x83 and XORing with 0x20.
fn unmeta_zsh_bytes(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x83 && i + 1 < bytes.len() {
            out.push(bytes[i + 1] ^ 0x20);
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_zsh_history(bytes: &[u8], out: &mut Vec<RawEntry>, seq: &mut usize) {
    let decoded = unmeta_zsh_bytes(bytes);
    let mut current_ts: Option<i64> = None;
    let mut current_cmd = String::new();
    let mut in_continuation = false;

    for line in decoded.lines() {
        if in_continuation {
            current_cmd.push('\n');
            if let Some(stripped) = line.strip_suffix('\\') {
                current_cmd.push_str(stripped);
            } else {
                current_cmd.push_str(line);
                push_entry(out, seq, "zsh", current_ts, std::mem::take(&mut current_cmd));
                current_ts = None;
                in_continuation = false;
            }
            continue;
        }

        let (ts, body) = if let Some(rest) = line.strip_prefix(": ") {
            if let Some((meta, cmd)) = rest.split_once(';') {
                let ts_secs = meta.split(':').next().and_then(|s| s.trim().parse::<i64>().ok());
                (ts_secs.map(|s| s * 1000), cmd)
            } else {
                (None, line)
            }
        } else {
            (None, line)
        };

        if let Some(stripped) = body.strip_suffix('\\') {
            current_ts = ts;
            current_cmd.clear();
            current_cmd.push_str(stripped);
            in_continuation = true;
        } else {
            push_entry(out, seq, "zsh", ts, body.to_string());
        }
    }

    if in_continuation && !current_cmd.is_empty() {
        push_entry(out, seq, "zsh", current_ts, current_cmd);
    }
}

fn parse_bash_history(bytes: &[u8], out: &mut Vec<RawEntry>, seq: &mut usize) {
    let text = String::from_utf8_lossy(bytes);
    let mut pending_ts: Option<i64> = None;

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('#')
            && rest.len() >= 9
            && rest.bytes().all(|b| b.is_ascii_digit())
            && let Ok(secs) = rest.parse::<i64>()
        {
            pending_ts = Some(secs * 1000);
            continue;
        }
        push_entry(out, seq, "bash", pending_ts.take(), line.to_string());
    }
}

fn parse_fish_history(bytes: &[u8], out: &mut Vec<RawEntry>, seq: &mut usize) {
    let text = String::from_utf8_lossy(bytes);
    let mut pending_cmd: Option<String> = None;
    let mut pending_ts: Option<i64> = None;

    for line in text.lines() {
        if let Some(cmd_raw) = line.strip_prefix("- cmd: ") {
            if let Some(prev) = pending_cmd.take() {
                push_entry(out, seq, "fish", pending_ts.take(), prev);
            }
            pending_cmd = Some(unescape_fish_cmd(cmd_raw));
            pending_ts = None;
        } else if let Some(when_raw) = line.trim_start().strip_prefix("when: ")
            && let Ok(secs) = when_raw.trim().parse::<i64>()
        {
            pending_ts = Some(secs * 1000);
        }
    }

    if let Some(last) = pending_cmd {
        push_entry(out, seq, "fish", pending_ts, last);
    }
}

fn unescape_fish_cmd(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn push_entry(
    out: &mut Vec<RawEntry>,
    seq: &mut usize,
    shell: &'static str,
    timestamp_ms: Option<i64>,
    command: String,
) {
    push_entry_with_cwd(out, seq, shell.to_string(), None, timestamp_ms, command);
}

fn push_entry_with_cwd(
    out: &mut Vec<RawEntry>,
    seq: &mut usize,
    shell: String,
    cwd: Option<String>,
    timestamp_ms: Option<i64>,
    command: String,
) {
    push_entry_with_cwd_and_freq(out, seq, shell, cwd, timestamp_ms, 1, command);
}

fn push_entry_with_cwd_and_freq(
    out: &mut Vec<RawEntry>,
    seq: &mut usize,
    shell: String,
    cwd: Option<String>,
    timestamp_ms: Option<i64>,
    frequency: u32,
    command: String,
) {
    let trimmed = command.trim();
    if trimmed.is_empty() || kopipe_core::contains_private_command(trimmed) {
        return;
    }
    *seq += 1;
    out.push(RawEntry {
        command: trimmed.to_string(),
        shell,
        cwd,
        timestamp_ms,
        frequency: frequency.max(1),
        seq: *seq,
    });
}

fn deduplicate_and_sort(raw: Vec<RawEntry>, limit: usize) -> Vec<ShellHistoryEntry> {
    struct Agg {
        shell: String,
        timestamp_ms: Option<i64>,
        last_seq: usize,
        frequency: u32,
    }

    // Track which commands already have at least one cwd-aware entry so plain shell history
    // without cwd does not duplicate them as separate `(cmd, None)` rows.
    let mut cmds_with_cwd: HashSet<String> = HashSet::new();
    for entry in &raw {
        if entry.cwd.is_some() {
            cmds_with_cwd.insert(entry.command.clone());
        }
    }

    let mut map: HashMap<(String, Option<String>), Agg> = HashMap::new();
    for entry in raw {
        if entry.cwd.is_none() && cmds_with_cwd.contains(&entry.command) {
            continue;
        }
        map.entry((entry.command, entry.cwd))
            .and_modify(|agg| {
                agg.frequency = agg.frequency.saturating_add(entry.frequency);
                let newer = match (entry.timestamp_ms, agg.timestamp_ms) {
                    (Some(a), Some(b)) => a >= b,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => entry.seq >= agg.last_seq,
                };
                if newer {
                    agg.shell = entry.shell.clone();
                    agg.timestamp_ms = entry.timestamp_ms.or(agg.timestamp_ms);
                    agg.last_seq = entry.seq;
                }
            })
            .or_insert(Agg {
                shell: entry.shell,
                timestamp_ms: entry.timestamp_ms,
                last_seq: entry.seq,
                frequency: entry.frequency,
            });
    }

    let mut rows: Vec<(Option<i64>, usize, ShellHistoryEntry)> = map
        .into_iter()
        .map(|((command, cwd), agg)| {
            (
                agg.timestamp_ms,
                agg.last_seq,
                ShellHistoryEntry {
                    command,
                    shell: agg.shell,
                    cwd,
                    timestamp_ms: agg.timestamp_ms,
                    frequency: agg.frequency,
                },
            )
        })
        .collect();

    rows.sort_by(|a, b| {
        b.0.unwrap_or(0)
            .cmp(&a.0.unwrap_or(0))
            .then_with(|| b.1.cmp(&a.1))
    });
    rows.truncate(limit);
    rows.into_iter().map(|(_, _, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_tail_keeps_only_whole_records() {
        let path = std::env::temp_dir().join(format!("kopipe-log-tail-{}", std::process::id()));
        fs::write(&path, "one\n日本\nthree\n").unwrap();
        // The file is 17 bytes long and "three" starts at byte 11.
        let results = [100, 17, 16, 8, 6, 5, 1].map(|max| read_log_tail(&path, max).unwrap());
        fs::remove_file(&path).unwrap();
        let all = "one\n日本\nthree\n";
        let expected = [all, all, "日本\nthree\n", "three\n", "three\n", "", ""];
        assert_eq!(results.map(|b| String::from_utf8(b).unwrap()), expected);
    }

    #[cfg(unix)]
    #[test]
    fn bash_hook_skips_the_previous_sessions_last_command() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        if Command::new("bash").arg("--version").output().is_err() {
            return;
        }
        let home = std::env::temp_dir().join(format!("kopipe-bash-hook-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let log = home.join("log");
        let stub = home.join("kopipe");
        fs::write(&stub, "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$HOME/log\"\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(home.join(".bash_history"), "echo previous\n").unwrap();
        fs::write(home.join("rc"), shell_init_script("bash").unwrap()).unwrap();

        let path = std::env::var("PATH").unwrap_or_default();
        let mut bash = Command::new("bash")
            .arg("--rcfile")
            .arg(home.join("rc"))
            .arg("-i")
            .env("HOME", &home)
            .env("PATH", format!("{}:{path}", home.display()))
            .env_remove("HISTFILE")
            .env_remove("HISTCONTROL")
            .env("HISTTIMEFORMAT", "%F %T ")
            .env_remove("PROMPT_COMMAND")
            .env_remove("_KOPIPE_LAST_CMD")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        bash.stdin.take().unwrap().write_all(b"cd /\nexit\n").unwrap();
        bash.wait().unwrap();

        // The hook records in the background.
        let deadline = Instant::now() + Duration::from_secs(10);
        let recorded = loop {
            let recorded = fs::read_to_string(&log).unwrap_or_default();
            if !recorded.is_empty() || Instant::now() >= deadline {
                break recorded;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let _ = fs::remove_dir_all(&home);
        assert_eq!(recorded, "shell-record --shell bash --cwd / --cmd cd /\n");
    }

    #[test]
    fn hooks_keep_hidden_commands_out_and_quote_arguments() {
        assert!(shell_init_script("zsh").unwrap().contains(r#""$cmd" == [[:space:]]*"#));
        let fish = shell_init_script("fish").unwrap();
        assert!(fish.contains(r#"not string match -qr '^\s' -- "$argv[1]""#));
        let powershell = shell_init_script("powershell").unwrap();
        assert!(powershell.contains(
            r#"'"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'"#
        ));
        assert!(powershell.contains("-ArgumentList $kopipeArgs"));
    }

    #[test]
    fn parses_zsh_extended_multiline_and_metafied_utf8() {
        // "日本語" in UTF-8 is E6 97 A5 E6 9C AC E8 AA 9E.
        // Metafy 0x97 as 0x83 (0x97 ^ 0x20 = 0xB7) to verify zsh unmeta.
        let mut bytes = b": 1700000001:0;git status\n: 1700000002:0;echo \\\nhello world\n: 1700000003:0;echo ".to_vec();
        bytes.extend_from_slice(&[0xE6, 0x83, 0x97 ^ 0x20, 0xA5, b'\n']);
        bytes.extend_from_slice(b": 1700000004:0;git status\n");

        let mut raw = Vec::new();
        let mut seq = 0;
        parse_zsh_history(&bytes, &mut raw, &mut seq);
        let entries = deduplicate_and_sort(raw, 20);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].command, "git status");
        assert_eq!(entries[0].frequency, 2);
        assert_eq!(entries[0].timestamp_ms, Some(1_700_000_004_000));
        assert_eq!(entries[1].command, "echo 日");
        assert_eq!(entries[2].command, "echo \nhello world");
    }

    #[test]
    fn share_ids_stay_out_of_command_search() {
        let input = b"cargo test\nkopipe bundle get 01ARZ3NDEKTSV4RRFFQ69G5FAV --json\nkopipe bundle get --help\n";
        let mut raw = Vec::new();
        parse_bash_history(input, &mut raw, &mut 0);
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0].command, "cargo test");
        assert_eq!(raw[1].command, "kopipe bundle get --help");
    }

    #[test]
    fn vault_arguments_stay_out_of_imported_shell_history() {
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_bash_history(
            b"kopipe secret add --label 'example' --value 'winter orchard'\nkopipe secret add --help\ncargo run --bin kopipe -- secret add --value=private --label work\n",
            &mut raw, &mut seq,
        );
        parse_powershell_history(
            br#"& 'C:\Local Tools\kopipe.exe' --json secret add --label example --value='private'
Get-Content token | kopipe.exe secret add --label example --stdin
other-tool add --value 'ordinary'
"#,
            &mut raw, &mut seq,
        );
        let commands: Vec<_> = raw.iter().map(|e| e.command.as_str()).collect();
        assert_eq!(commands, ["kopipe secret add --help", "other-tool add --value 'ordinary'"]);
    }

    #[test]
    fn parses_bash_with_and_without_timestamps() {
        let data = b"#1700000010\ncargo test\n#1700000020\nrg kopipe\nls -la\n";
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_bash_history(data, &mut raw, &mut seq);
        let entries = deduplicate_and_sort(raw, 20);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].command, "rg kopipe");
        assert_eq!(entries[0].timestamp_ms, Some(1_700_000_020_000));
        assert_eq!(entries[1].command, "cargo test");
        assert_eq!(entries[2].command, "ls -la");
        assert_eq!(entries[2].timestamp_ms, None);
    }

    #[test]
    fn parses_fish_history_and_unescapes_newlines() {
        let data = b"- cmd: echo a\\nb\n  when: 1700000050\n- cmd: git diff\n  when: 1700000060\n";
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_fish_history(data, &mut raw, &mut seq);
        let entries = deduplicate_and_sort(raw, 20);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].command, "git diff");
        assert_eq!(entries[0].shell, "fish");
        assert_eq!(entries[1].command, "echo a\nb");
    }

    #[test]
    fn parses_powershell_history_with_backtick_continuations() {
        let data = b"git status\r\nGet-ChildItem `\r\n  -Recurse\r\ngit status\r\n";
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_powershell_history(data, &mut raw, &mut seq);
        let entries = deduplicate_and_sort(raw, 20);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].command, "git status");
        assert_eq!(entries[0].shell, "powershell");
        assert_eq!(entries[0].frequency, 2);
        assert_eq!(entries[1].command, "Get-ChildItem \n  -Recurse");
    }

    #[test]
    fn preserves_cwd_and_deduplicates_plain_entries() {
        let log = concat!(
            r#"{"cmd":"cargo test","shell":"zsh","cwd":"/home/kairi/kopipe","ts":1700000100000}"#,
            "\n",
            r#"{"cmd":"cargo test","shell":"zsh","cwd":"/home/kairi/other","ts":1700000200000}"#,
            "\n"
        );
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_kopipe_shell_log(log.as_bytes(), &mut raw, &mut seq);
        // Plain zsh history entry for the same command without cwd should not create a duplicate None row.
        parse_zsh_history(b": 1700000050:0;cargo test\n: 1700000060:0;ls -la\n", &mut raw, &mut seq);

        let entries = deduplicate_and_sort(raw, 20);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].command, "cargo test");
        assert_eq!(entries[0].cwd.as_deref(), Some("/home/kairi/other"));
        assert_eq!(entries[1].command, "cargo test");
        assert_eq!(entries[1].cwd.as_deref(), Some("/home/kairi/kopipe"));
        assert_eq!(entries[2].command, "ls -la");
        assert_eq!(entries[2].cwd, None);
    }

    #[test]
    fn compacts_shell_log_above_threshold_preserving_old_unique_commands_and_counts() {
        let dir = std::env::temp_dir().join(format!("kopipe-shell-compact-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shell_history.jsonl");

        // Record an early rare command, followed by many repetitions of a common command.
        append_shell_log_line(
            &path,
            &KopipeShellLogLine {
                cmd: "cargo build --release --locked".into(),
                shell: "zsh".into(),
                cwd: Some("/home/kairi/kopipe".into()),
                ts: 1_700_000_001_000,
                count: 1,
            },
            1024,
        )
        .unwrap();
        for i in 0..25 {
            append_shell_log_line(
                &path,
                &KopipeShellLogLine {
                    cmd: "git status".into(),
                    shell: "zsh".into(),
                    cwd: Some("/home/kairi/kopipe".into()),
                    ts: 1_700_000_002_000 + i * 1_000,
                    count: 1,
                },
                1024,
            )
            .unwrap();
        }

        // File must stay compact (< 1024 bytes) while keeping BOTH commands and exact count=25.
        assert!(fs::metadata(&path).unwrap().len() <= 1024);
        let bytes = fs::read(&path).unwrap();
        let mut raw = Vec::new();
        let mut seq = 0;
        parse_kopipe_shell_log(&bytes, &mut raw, &mut seq);
        let entries = deduplicate_and_sort(raw, 20);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].command, "git status");
        assert_eq!(entries[0].frequency, 25);
        assert_eq!(entries[1].command, "cargo build --release --locked");
        assert_eq!(entries[1].frequency, 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_appends_survive_compaction() {
        let dir = std::env::temp_dir().join(format!("kopipe-shell-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("shell_history.jsonl");
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    for i in 0..200 {
                        let line = KopipeShellLogLine {
                            cmd: format!("command {thread}"),
                            shell: "zsh".into(),
                            cwd: None,
                            ts: i,
                            count: 1,
                        };
                        append_shell_log_line(path, &line, 1024).unwrap();
                    }
                });
            }
        });
        let mut raw = Vec::new();
        parse_kopipe_shell_log(&fs::read(&path).unwrap(), &mut raw, &mut 0);
        let entries = deduplicate_and_sort(raw, 20);
        assert_eq!(entries.iter().map(|e| e.frequency).collect::<Vec<_>>(), [200; 4]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
