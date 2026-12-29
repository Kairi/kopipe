//! Sway's two global shortcuts, in a single replaceable block in the user's config.

use crate::config_block::upsert_marked_block_with_backup;
use crate::shortcuts::{config_home, has_command, marked_lines, shell_quote};
use anyhow::{Context, Result, bail, ensure};
use kopipe_core::{
    DesktopKind, GlobalShortcutsInspection, Shortcut, ShortcutSlotStatus, ShortcutsConfig,
};
use serde_json::Value;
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

fn parse_key(combo: &str, modifier: &str) -> Option<Shortcut> {
    let parts: Vec<_> = combo
        .split('+')
        .map(|part| {
            let name = if part.eq_ignore_ascii_case("$mod") { modifier } else { part };
            if name.eq_ignore_ascii_case("Mod4") {
                "Super"
            } else if name.eq_ignore_ascii_case("Mod1") {
                "Alt"
            } else {
                name
            }
        })
        .collect();
    parts.join("+").parse().ok()
}

fn slots(text: &str, keys: &ShortcutsConfig) -> [ShortcutSlotStatus; 2] {
    let mut slots = [ShortcutSlotStatus::default(), ShortcutSlotStatus::default()];
    let mut modifier = "Mod4";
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
        if verb.eq_ignore_ascii_case("set")
            && words.next().is_some_and(|s| s.eq_ignore_ascii_case("$mod"))
        {
            if let Some(value) = words.next() {
                modifier = value;
            }
            continue;
        }
        if !verb.eq_ignore_ascii_case("bindsym") {
            continue;
        }
        let Some(combo) = words.find(|word| !word.starts_with("--")) else { continue };
        let Some(key) = parse_key(combo, modifier) else { continue };
        for (index, (wanted, suffix)) in
            [(&keys.toggle, " toggle"), (&keys.toggle_details, " toggle --details")]
                .into_iter()
                .enumerate()
        {
            if key != *wanted || wanted.is_off() {
                continue;
            }
            if managed {
                slots[index].bound |= line.ends_with(suffix);
            } else {
                slots[index].conflict = Some(format!("your Sway config ({combo})"));
            }
        }
    }
    slots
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
            Ok(text) => status = slots(&text, keys),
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
    let output = Command::new(program)
        .args(["-t", "command", "reload"])
        .output()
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
    write(home, exe, keys, None).map(drop)
}

pub fn change(
    home: &Path,
    exe: &Path,
    before: &ShortcutsConfig,
    keys: &ShortcutsConfig,
) -> Result<bool> {
    write(home, exe, keys, Some(before))
}

fn write(
    home: &Path,
    exe: &Path,
    keys: &ShortcutsConfig,
    before: Option<&ShortcutsConfig>,
) -> Result<bool> {
    let active = is_sway() && has_command("swaymsg");
    write_at(&config_path(home), exe, keys, before, active.then_some(Path::new("swaymsg")))
}

fn write_at(
    path: &Path,
    exe: &Path,
    keys: &ShortcutsConfig,
    before: Option<&ShortcutsConfig>,
    swaymsg: Option<&Path>,
) -> Result<bool> {
    if path.is_symlink() {
        ensure!(before.is_none(), "{} is a symlink. Add the shortcuts manually.", path.display());
        println!("[WARN] {} is a symlink. Kept your Sway config unchanged.", path.display());
        return Ok(false);
    }
    if !path.is_file() {
        if before.is_none() {
            println!(
                "[WARN] No Sway config at {}. Bind kopipe toggle in your active config.",
                path.display()
            );
        }
        return Ok(false);
    }
    ensure!(
        keys.toggle.is_off() || keys.toggle != keys.toggle_details,
        "{} cannot open both the simple and the detailed window",
        keys.toggle
    );
    let exe = executable(exe)?;
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let [toggle, details] = slots(&text, keys);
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
    if let Some(program) = swaymsg
        && let Err(err) = reload(program)
    {
        backup.restore().with_context(|| format!("{err:#}. Could not restore {}", path.display()))?;
        reload(program).with_context(|| {
            format!("{err:#}. kopipe restored {} but could not reload it", path.display())
        })?;
        bail!("{err:#}. kopipe restored {}.", path.display());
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
        let [toggle, details] = slots(text, &keys);
        assert!(toggle.conflict.is_some() && !toggle.bound);
        assert_eq!(details, ShortcutSlotStatus::default());
        let text =
            "set $mod Mod1\nbindsym $mod+Control+v exec other\nbindsym Shift+ctrl+MOD4+V exec another";
        let [toggle, details] = slots(text, &keys);
        assert!(toggle.conflict.is_none() && details.conflict.is_some());
        let alt = ShortcutsConfig { toggle: "Alt+Ctrl+V".parse().unwrap(), ..keys };
        assert!(slots(text, &alt)[0].conflict.is_some());
        let text = "mode \"resize\" {\n bindsym Mod1+Ctrl+v exec resize\n}\nbindsym Mod4+Ctrl+Shift+v exec other";
        let [toggle, details] = slots(text, &alt);
        assert!(toggle.conflict.is_none() && details.conflict.is_some());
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
            write_at(&path, exe, keys, before, None)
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
        assert!(!write_at(&path, exe, &keys, None, None).unwrap());
        assert!(write_at(&path, exe, &keys, Some(&keys), None).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(real).unwrap(), "# mine");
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
            let err = write_at(&path, exe, &keys, None, Some(&program)).unwrap_err();
            assert!(err.to_string().contains("restored"), "{err:#}");
            assert_eq!(fs::read_to_string(&path).unwrap(), "# preserve\n");
            assert_eq!(fs::read_to_string(&log).unwrap(), "-t command reload\n-t command reload\n");
        }
    }
}
