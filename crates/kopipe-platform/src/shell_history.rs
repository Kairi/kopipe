use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellHistoryEntry {
    pub command: String,
    pub shell: String,
    pub timestamp_ms: Option<i64>,
    pub frequency: u32,
}

#[derive(Debug)]
struct RawEntry {
    command: String,
    shell: &'static str,
    timestamp_ms: Option<i64>,
    seq: usize,
}

/// Read recent shell commands from zsh, bash, and fish history files,
/// deduplicating identical commands while preserving the most recent timestamp
/// and total frequency.
pub fn scan_shell_history(limit: usize) -> Vec<ShellHistoryEntry> {
    let mut raw = Vec::new();
    let mut seq = 0usize;
    let mut visited = HashSet::new();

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
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return;
    }
    *seq += 1;
    out.push(RawEntry {
        command: trimmed.to_string(),
        shell,
        timestamp_ms,
        seq: *seq,
    });
}

fn deduplicate_and_sort(raw: Vec<RawEntry>, limit: usize) -> Vec<ShellHistoryEntry> {
    struct Agg {
        shell: &'static str,
        timestamp_ms: Option<i64>,
        last_seq: usize,
        frequency: u32,
    }

    let mut map: HashMap<String, Agg> = HashMap::new();
    for entry in raw {
        map.entry(entry.command)
            .and_modify(|agg| {
                agg.frequency = agg.frequency.saturating_add(1);
                let newer = match (entry.timestamp_ms, agg.timestamp_ms) {
                    (Some(a), Some(b)) => a >= b,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => entry.seq >= agg.last_seq,
                };
                if newer {
                    agg.shell = entry.shell;
                    agg.timestamp_ms = entry.timestamp_ms.or(agg.timestamp_ms);
                    agg.last_seq = entry.seq;
                }
            })
            .or_insert(Agg {
                shell: entry.shell,
                timestamp_ms: entry.timestamp_ms,
                last_seq: entry.seq,
                frequency: 1,
            });
    }

    let mut rows: Vec<(Option<i64>, usize, ShellHistoryEntry)> = map
        .into_iter()
        .map(|(command, agg)| {
            (
                agg.timestamp_ms,
                agg.last_seq,
                ShellHistoryEntry {
                    command,
                    shell: agg.shell.to_string(),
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
}
