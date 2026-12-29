//! Sway's two global shortcuts, in a single replaceable block in the user's config.

use crate::config_block::{
    COMPOSITOR_CMD_TIMEOUT, run_with_timeout, upsert_marked_block_with_backup,
};
use crate::shortcuts::{config_home, has_command, marked_lines, shell_quote};
use anyhow::{Context, Result, ensure};
use kopipe_core::{
    DesktopKind, GlobalShortcutsInspection, Shortcut, ShortcutSlotStatus, ShortcutsConfig,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const START: &str = "# >>> kopipe >>>";
const END: &str = "# <<< kopipe <<<";

pub fn is_sway() -> bool {
    std::env::var_os("SWAYSOCK").is_some_and(|s| !s.as_encoded_bytes().trim_ascii().is_empty())
}

fn config_path(home: &Path) -> PathBuf {
    config_home(home).join("sway/config")
}

pub fn has_config(home: &Path) -> bool {
    let path = config_path(home);
    path.is_file() || path.is_symlink()
}

fn executable(exe: &Path) -> Result<String> {
    let path = exe.to_str().context("Sway needs a UTF-8 executable path")?;
    ensure!(
        !path.is_empty() && !path.contains(char::is_control) && !path.contains(['$', '#', ';']),
        "Cannot safely write this executable path in Sway. Move kopipe to a simpler path or run setup --no-bindings."
    );
    Ok(shell_quote(path))
}

fn bindsym(key: &Shortcut, command: &str, action: &str) -> String {
    // Sway unescapes the binding once before passing it to the shell.
    let escaped = command.replace('\\', "\\\\");
    format!("bindsym {} exec {escaped} {action}", key.sway_keys())
}

fn parse_key(combo: &str, vars: &HashMap<String, String>) -> Option<Shortcut> {
    let mut parts = Vec::new();
    for raw in combo.split('+') {
        let expanded = vars
            .get(&raw.to_ascii_lowercase())
            .map(String::as_str)
            .unwrap_or(raw);
        for sub in expanded.split('+') {
            let name = if sub.eq_ignore_ascii_case("Mod4") {
                "Super"
            } else if sub.eq_ignore_ascii_case("Mod1") {
                "Alt"
            } else {
                sub
            };
            parts.push(name);
        }
    }
    parts.join("+").parse().ok()
}

fn glob_matches(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut match_ni) = (None, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            match_ni = ni;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ni += 1;
            ni = match_ni;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn resolve_include_paths(base_dir: &Path, raw_pattern: &str) -> Vec<PathBuf> {
    let trimmed = raw_pattern.trim().trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        kopipe_core::user_home_dir().map_or_else(|| PathBuf::from(trimmed), |h| h.join(rest))
    } else {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() { p } else { base_dir.join(p) }
    };
    let Some(file_name) = expanded.file_name().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    if !file_name.contains(['*', '?']) {
        return if expanded.is_file() { vec![expanded] } else { Vec::new() };
    }
    let Some(dir) = expanded.parent() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| glob_matches(file_name, name))
        })
        .collect();
    paths.sort();
    paths
}

struct SwayScan<'a> {
    keys: &'a ShortcutsConfig,
    vars: HashMap<String, String>,
    slots: [ShortcutSlotStatus; 2],
    visited: HashSet<PathBuf>,
}

impl<'a> SwayScan<'a> {
    fn scan(&mut self, text: &str, base_dir: Option<&Path>, depth: usize, source_label: &str) {
        let mut other_mode = false;
        for (managed, line) in marked_lines(text, "#") {
            let mut words = line.split_ascii_whitespace();
            let Some(verb) = words.next() else { continue };
            if verb == "}" {
                other_mode = false;
                continue;
            }
            if verb.eq_ignore_ascii_case("mode") && line.ends_with('{') {
                other_mode = !words.next().is_some_and(|mode| mode.trim_matches('"') == "default");
                continue;
            }
            if other_mode {
                continue;
            }
            if verb.eq_ignore_ascii_case("set") {
                if let Some(var) = words.next()
                    && var.starts_with('$')
                {
                    let rest: Vec<&str> = words.collect();
                    if !rest.is_empty() {
                        self.vars.insert(var.to_ascii_lowercase(), rest.join(" "));
                    }
                }
                continue;
            }
            if verb.eq_ignore_ascii_case("include") && depth < 4 {
                if let Some(dir) = base_dir {
                    let pattern = line[verb.len()..].trim();
                    for inc_path in resolve_include_paths(dir, pattern) {
                        let canonical = fs::canonicalize(&inc_path).unwrap_or_else(|_| inc_path.clone());
                        if !self.visited.insert(canonical) {
                            continue;
                        }
                        if let Ok(inc_text) = fs::read_to_string(&inc_path) {
                            let label = inc_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .map(|name| format!("included Sway config {name}"))
                                .unwrap_or_else(|| "an included Sway config".to_owned());
                            self.scan(&inc_text, inc_path.parent(), depth + 1, &label);
                        }
                    }
                }
                continue;
            }
            if !verb.eq_ignore_ascii_case("bindsym") {
                continue;
            }
            let Some(combo) = words.find(|word| !word.starts_with("--")) else { continue };
            let Some(key) = parse_key(combo, &self.vars) else { continue };
            for (index, (wanted, suffix)) in
                [(&self.keys.toggle, " toggle"), (&self.keys.toggle_details, " toggle --details")]
                    .into_iter()
                    .enumerate()
            {
                if key != *wanted || wanted.is_off() {
                    continue;
                }
                if managed && depth == 0 {
                    self.slots[index].bound |= line.ends_with(suffix);
                } else {
                    self.slots[index].conflict = Some(format!("{source_label} ({combo})"));
                }
            }
        }
    }
}

fn slots_for(path: Option<&Path>, text: &str, keys: &ShortcutsConfig) -> [ShortcutSlotStatus; 2] {
    let mut vars = HashMap::new();
    vars.insert("$mod".to_owned(), "Mod4".to_owned());
    let mut visited = HashSet::new();
    if let Some(p) = path {
        visited.insert(fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    }
    let mut state = SwayScan {
        keys,
        vars,
        slots: [ShortcutSlotStatus::default(), ShortcutSlotStatus::default()],
        visited,
    };
    state.scan(text, path.and_then(Path::parent), 0, "your Sway config");
    state.slots
}

pub fn inspect(home: &Path, exe: &Path, keys: &ShortcutsConfig) -> GlobalShortcutsInspection {
    inspect_at(&config_path(home), exe, keys)
}

fn inspect_at(path: &Path, exe: &Path, keys: &ShortcutsConfig) -> GlobalShortcutsInspection {
    let mut note = if path.is_symlink() {
        Some(format!("{} is a symlink. Add the shortcuts manually.", path.display()))
    } else if !path.is_file() {
        Some(format!("No Sway config at {}. Add the shortcuts to your active config.", path.display()))
    } else {
        None
    };
    let mut status = [ShortcutSlotStatus::default(), ShortcutSlotStatus::default()];
    if path.is_file() {
        match fs::read_to_string(path) {
            Ok(text) => status = slots_for(Some(path), &text, keys),
            Err(err) => note = Some(format!("Cannot read {}: {err}", path.display())),
        }
    }
    let [toggle, toggle_details] = status;
    let command = executable(exe);
    if let Err(err) = &command {
        note = Some(err.to_string());
    }
    let copy = |key: &Shortcut, action: &str| match &command {
        Ok(exe) if note.is_some() && !key.is_off() => bindsym(key, exe, action),
        Ok(exe) => format!("{exe} {action}"),
        Err(_) => format!("kopipe {action}"),
    };
    GlobalShortcutsInspection {
        desktop: DesktopKind::Sway,
        manages_shortcuts: note.is_none(),
        toggle,
        toggle_details,
        toggle_command: copy(&keys.toggle, "toggle"),
        details_command: copy(&keys.toggle_details, "toggle --details"),
        note,
    }
}

fn reload(program: &Path) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(["-t", "command", "reload"]);
    let output = run_with_timeout(&mut cmd, COMPOSITOR_CMD_TIMEOUT)
        .context("run swaymsg -t command reload")?;
    ensure!(
        output.status.success(),
        "swaymsg reload failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let response: Value =
        serde_json::from_slice(&output.stdout).context("read the Sway reload response")?;
    let results = response.as_array().map_or(std::slice::from_ref(&response), Vec::as_slice);
    ensure!(
        !results.is_empty() && results.iter().all(|r| r["success"] == true),
        "Sway rejected the reload"
    );
    Ok(())
}

pub fn install(home: &Path, exe: &Path, keys: &ShortcutsConfig) -> Result<()> {
    write(home, exe, keys, None, || Ok(())).map(drop)
}

pub fn change_with_commit(
    home: &Path,
    exe: &Path,
    before: &ShortcutsConfig,
    keys: &ShortcutsConfig,
    commit: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    write(home, exe, keys, Some(before), commit)
}

fn write(
    home: &Path,
    exe: &Path,
    keys: &ShortcutsConfig,
    before: Option<&ShortcutsConfig>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    let active = is_sway() && has_command("swaymsg");
    write_at(
        &config_path(home),
        exe,
        keys,
        before,
        active.then_some(Path::new("swaymsg")),
        commit,
    )
}

fn write_at(
    path: &Path,
    exe: &Path,
    keys: &ShortcutsConfig,
    before: Option<&ShortcutsConfig>,
    swaymsg: Option<&Path>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    if path.is_symlink() {
        ensure!(before.is_none(), "{} is a symlink. Add the shortcuts manually.", path.display());
        println!("[WARN] {} is a symlink. Kept your Sway config unchanged.", path.display());
        commit()?;
        return Ok(false);
    }
    if !path.is_file() {
        if before.is_none() {
            println!(
                "[WARN] No Sway config at {}. Bind kopipe toggle in your active config.",
                path.display()
            );
        }
        commit()?;
        return Ok(false);
    }
    ensure!(
        keys.toggle.is_off() || keys.toggle != keys.toggle_details,
        "{} cannot open both the simple and the detailed window",
        keys.toggle
    );
    let exe = executable(exe)?;
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let [toggle, details] = slots_for(Some(path), &text, keys);
    let mut lines = Vec::new();
    for (key, action, status, old) in [
        (&keys.toggle, "toggle", toggle, before.map(|k| &k.toggle)),
        (&keys.toggle_details, "toggle --details", details, before.map(|k| &k.toggle_details)),
    ] {
        if key.is_off() {
            continue;
        }
        if let Some(user) = status.conflict {
            ensure!(old.is_none_or(|old| old == key), "{key} is already used by {user}");
            if before.is_none() {
                println!("[WARN] {key} is already assigned in {user}. Kept your shortcut.");
                if action == "toggle" {
                    return Ok(false);
                }
            }
            continue;
        }
        lines.push(bindsym(key, &exe, action));
    }

    let backup = upsert_marked_block_with_backup(path, START, END, &lines.join("\n"))?;
    let rollback = |err: anyhow::Error| -> anyhow::Error {
        if let Err(restore_err) = backup.restore() {
            return restore_err.context(format!("{err:#}. Could not restore {}", path.display()));
        }
        if let Some(program) = swaymsg
            && let Err(reload_err) = reload(program)
        {
            return reload_err.context(format!(
                "{err:#}. kopipe restored {} but could not reload it",
                path.display()
            ));
        }
        anyhow::anyhow!("{err:#}. kopipe restored {}.", path.display())
    };
    if let Some(program) = swaymsg
        && let Err(err) = reload(program)
    {
        return Err(rollback(err));
    }
    if let Err(err) = commit() {
        return Err(rollback(err));
    }
    backup.commit();
    if before.is_none() {
        println!("==> Updated Sway shortcuts in {}", path.display());
        if swaymsg.is_none() {
            println!("    Run swaymsg reload in Sway to activate the shortcuts.");
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Config(PathBuf);

    impl Config {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("kopipe-sway-{}", ulid::Ulid::new()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Config {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn conflicts_resolve_variables_flags_and_modifier_aliases() {
        let keys = ShortcutsConfig::default();
        let text = "# bindsym Mod4+Control+Shift+v exec ignored\nBiNdSyM --locked --no-repeat $mod+ctrl+V exec other";
        let [toggle, details] = slots_for(None, text, &keys);
        assert!(toggle.conflict.is_some() && !toggle.bound);
        assert_eq!(details, ShortcutSlotStatus::default());
        let text =
            "set $mod Mod1\nbindsym $mod+Control+v exec other\nbindsym Shift+ctrl+MOD4+V exec another";
        let [toggle, details] = slots_for(None, text, &keys);
        assert!(toggle.conflict.is_none() && details.conflict.is_some());
        let alt = ShortcutsConfig { toggle: "Alt+Ctrl+V".parse().unwrap(), ..keys };
        assert!(slots_for(None, text, &alt)[0].conflict.is_some());
        let text = "mode \"resize\" {\n bindsym Mod1+Ctrl+v exec resize\n}\nbindsym Mod4+Ctrl+Shift+v exec other";
        let [toggle, details] = slots_for(None, text, &alt);
        assert!(toggle.conflict.is_none() && details.conflict.is_some());

        // Stock /etc/sway/config style key variables ($left = h) must be expanded too.
        let stock = "set $mod Mod4\nset $left h\nbindsym $mod+$left focus left\n";
        let super_h = ShortcutsConfig { toggle: "Super+H".parse().unwrap(), ..Default::default() };
        assert!(slots_for(None, stock, &super_h)[0].conflict.is_some());
    }

    #[test]
    fn included_sway_configs_are_checked_for_conflicts() {
        let dir = Config::new();
        let conf_d = dir.0.join("conf.d");
        fs::create_dir(&conf_d).unwrap();
        let main_path = dir.0.join("config");
        fs::write(&main_path, "set $mod Mod4\ninclude conf.d/*.conf\n").unwrap();
        fs::write(conf_d.join("keys.conf"), "bindsym $mod+Control+v exec my-other-clip\n").unwrap();
        let status = inspect_at(&main_path, Path::new("/bin/kopipe"), &ShortcutsConfig::default());
        assert!(status.toggle.conflict.as_deref().is_some_and(|c| c.contains("keys.conf")));
        assert!(status.toggle_details.conflict.is_none());
    }

    #[test]
    fn install_change_and_disable_preserve_other_bindings() {
        let dir = Config::new();
        let path = dir.0.join("config");
        let exe = Path::new("/opt/Pat's apps/kopipe");
        let original = "set $mod Mod4\nbindsym --locked $mod+k exec other\n";
        fs::write(&path, original).unwrap();
        let keys = ShortcutsConfig::default();
        let update = |keys: &ShortcutsConfig, before: Option<&ShortcutsConfig>| {
            write_at(&path, exe, keys, before, None, || Ok(()))
        };
        assert!(update(&keys, None).unwrap());
        let initial = fs::read_to_string(&path).unwrap();
        assert!(initial.contains(r"bindsym Mod4+Control+v exec '/opt/Pat'\\''s apps/kopipe' toggle"));
        assert!(initial.contains("Mod4+Control+Shift+v exec ") && initial.contains(" toggle --details"));
        let status = inspect_at(&path, exe, &keys);
        assert!(status.manages_shortcuts && status.toggle.bound && status.toggle_details.bound);
        assert_eq!(status.toggle_command, r"'/opt/Pat'\''s apps/kopipe' toggle");
        assert!(status.toggle.conflict.is_none());
        assert!(update(&keys, None).unwrap());
        assert_eq!(initial, fs::read_to_string(&path).unwrap());
        let mut next = ShortcutsConfig { toggle: "Super+K".parse().unwrap(), ..Default::default() };
        assert!(update(&next, Some(&keys)).is_err());
        assert_eq!(initial, fs::read_to_string(&path).unwrap());
        next.toggle = "Super+Shift+Space".parse().unwrap();
        next.toggle_details = Shortcut::default();
        assert!(update(&next, Some(&keys)).unwrap());
        let changed = fs::read_to_string(&path).unwrap();
        assert!(changed.starts_with(original));
        assert_eq!(changed.matches(START).count(), 1);
        assert!(changed.contains("Mod4+Shift+space") && !changed.contains("--details"));
        let status = inspect_at(&path, exe, &next);
        assert!(status.toggle.bound && !status.toggle_details.bound);
    }

    #[test]
    fn unsafe_paths_and_managed_symlinks_cannot_replace_user_files() {
        let dir = Config::new();
        let path = dir.0.join("config");
        let exe = Path::new("/bin/kopipe");
        let keys = ShortcutsConfig::default();
        let status = inspect_at(&path, exe, &keys);
        assert!(!status.manages_shortcuts && status.note.is_some());
        assert_eq!(status.toggle_command, "bindsym Mod4+Control+v exec /bin/kopipe toggle");
        let status = inspect_at(&path, Path::new(r"/bin/a\b/kopipe"), &keys);
        assert_eq!(status.toggle_command, r"bindsym Mod4+Control+v exec '/bin/a\\b/kopipe' toggle");
        for path in ["/p\nx", "/p\tx", "/p$x", "/p#x", "/p;x"] {
            assert!(executable(Path::new(path)).is_err());
        }
        let real = dir.0.join("real");
        fs::write(&real, "# mine").unwrap();
        symlink(&real, &path).unwrap();
        let status = inspect_at(&path, exe, &keys);
        assert!(!status.manages_shortcuts && status.note.unwrap().contains("symlink"));
        assert!(!write_at(&path, exe, &keys, None, None, || Ok(())).unwrap());
        assert!(write_at(&path, exe, &keys, Some(&keys), None, || Ok(())).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(real).unwrap(), "# mine");
    }

    #[test]
    fn failed_commit_restores_original_sway_config_without_leaving_managed_block() {
        let dir = Config::new();
        let path = dir.0.join("config");
        let original = "set $mod Mod4\nbindsym $mod+Return exec foot\n";
        fs::write(&path, original).unwrap();
        let keys = ShortcutsConfig::default();
        let err = write_at(&path, Path::new("/bin/kopipe"), &keys, Some(&ShortcutsConfig {
            toggle: Shortcut::default(),
            toggle_details: Shortcut::default(),
        }), None, || anyhow::bail!("read-only config.toml")).unwrap_err();
        assert!(err.to_string().contains("read-only config.toml"), "{err:#}");
        assert!(err.to_string().contains("restored"), "{err:#}");
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn reload_failures_restore_the_file_then_reload_again() {
        let dir = Config::new();
        let path = dir.0.join("config");
        let program = dir.0.join("swaymsg");
        let log = dir.0.join("swaymsg.log");
        let exe = Path::new("/bin/kopipe");
        let keys = ShortcutsConfig::default();
        fs::write(&path, "# preserve\n").unwrap();
        for failure in ["exit 1", "echo '[{\"success\":false}]'", "echo '[]'", "echo invalid"] {
            fs::write(&log, "").unwrap();
            fs::write(&program, format!(
                "#!/bin/sh\nlog=\"$0.log\"\nif [ ! -s \"$log\" ]; then\n echo \"$*\" > \"$log\"\n {failure}\nelse\n echo \"$*\" >> \"$log\"\n echo '[{{\"success\":true}}]'\nfi\n"
            )).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
            let err = write_at(&path, exe, &keys, None, Some(&program), || Ok(())).unwrap_err();
            assert!(err.to_string().contains("restored"), "{err:#}");
            assert_eq!(fs::read_to_string(&path).unwrap(), "# preserve\n");
            assert_eq!(fs::read_to_string(&log).unwrap(), "-t command reload\n-t command reload\n");
        }
    }
}
