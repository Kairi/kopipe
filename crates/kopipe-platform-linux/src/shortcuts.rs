//! The keys that open kopipe, kept in a marked block of the user's Hyprland config.

use crate::config_block::{upsert_marked_block_with_backup, validate_hyprland_reload};
use anyhow::{Context, Result, bail, ensure};
use kopipe_core::{Shortcut, ShortcutsConfig};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLIPBOARD: &str = "Clipboard manager (kopipe)";
const DETAILS: &str = "Clipboard manager with details (kopipe)";
const PICKER: &str = "Color picker (kopipe)";
const PICKER_KEY: &str = "Super+Alt+C";
/// Omarchy's own clipboard manager starts on this key, so kopipe replaces it.
const OMARCHY_KEY: &str = "Super+Ctrl+V";

#[derive(Clone, Copy, PartialEq)]
enum Syntax {
    Lua,
    Conf,
}

fn executable(exe: &Path, syntax: Syntax) -> Result<String> {
    let path = exe
        .to_str()
        .context("Hyprland needs a UTF-8 executable path")?;
    ensure!(
        !(path.contains(char::is_control) || syntax == Syntax::Conf && path.contains(['$', '#'])),
        "Cannot safely write this executable path in Hyprland. Move kopipe to a simpler path or run setup --no-bindings."
    );
    if path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        Ok(path.to_owned())
    } else {
        Ok(format!("'{}'", path.replace('\'', "'\\''")))
    }
}

/// One line of the block: the key, its description and the kopipe command.
type Bind<'a> = (&'a Shortcut, &'static str, &'static str);

fn block(syntax: Syntax, exe: &str, omarchy: bool, binds: &[Bind]) -> String {
    let mut lines = Vec::new();
    for (key, label, command) in binds {
        let mods = key.hypr_mods();
        let replace = omarchy && key.to_string() == OMARCHY_KEY;
        if syntax == Syntax::Conf {
            let keys = format!("{}, {}", mods.join(" "), key.hypr_key());
            if replace {
                lines.push(format!("unbind = {keys}"));
            }
            lines.push(format!("bindd = {keys}, {label}, exec, {exe} {command}"));
            continue;
        }
        let keys = [mods.as_slice(), &[key.hypr_key()]].concat().join(" + ");
        let arg = Value::String(format!("{exe} {command}"));
        lines.push(if omarchy {
            let method = if replace { "rebind" } else { "bind" };
            format!(r#"o.{method}("{keys}", "{label}", {arg})"#)
        } else {
            format!(r#"hl.bind("{keys}", hl.dsp.exec_cmd({arg}), {{ description = "{label}" }})"#)
        });
    }
    lines.push(match syntax {
        Syntax::Conf => r#"layerrule = blur on, match:namespace ^kopipe$
layerrule = ignore_alpha 0.3, match:namespace ^kopipe$
layerrule = no_anim on, match:namespace ^kopipe$
layerrule = animation none, match:namespace ^kopipe$"#,
        Syntax::Lua => r#"hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })"#,
    }.to_owned());
    lines.join("\n")
}

fn active_lines<'a>(text: &'a str, comment: &'a str) -> impl Iterator<Item = &'a str> {
    let mut managed = false;
    text.lines().filter_map(move |line| {
        if let Some(note) = line.strip_prefix(comment) {
            match note.trim() {
                ">>> kopipe >>>" => managed = true,
                "<<< kopipe <<<" => managed = false,
                _ => (),
            }
        }
        let code = line.split(comment).next()?.trim();
        (!managed && !code.is_empty()).then_some(code)
    })
}

fn lua_import(line: &str) -> Option<&str> {
    let arg = line.strip_prefix("require")?.trim().trim_end_matches(';');
    let arg = arg
        .strip_prefix('(')
        .and_then(|arg| arg.strip_suffix(')'))
        .unwrap_or(arg)
        .trim();
    let quote = arg.chars().next()?;
    matches!(quote, '\'' | '"').then(|| arg.trim_matches(quote))
}

fn key_matches(bind: &Value, key: &Shortcut) -> bool {
    let mask: u64 = key
        .hypr_mods()
        .iter()
        .map(|name| match *name {
            "SHIFT" => 1,
            "CTRL" => 4,
            "ALT" => 8,
            _ => 64,
        })
        .sum();
    // Omarchy binds the number row by key code, which reports no name.
    let code = match key.hypr_key() {
        "0" => 19,
        "minus" => 20,
        "equal" => 21,
        "grave" => 49,
        name => name.parse::<u64>().map_or(0, |digit| digit + 9),
    };
    bind["modmask"] == mask
        && (bind["key"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(key.hypr_key()))
            || code != 0 && bind["keycode"] == code)
        && bind["submap"].as_str().is_none_or(str::is_empty)
}

fn live_bindings() -> Result<Vec<Value>> {
    let out = Command::new("hyprctl")
        .args(["-j", "binds"])
        .output()
        .context("run hyprctl -j binds")?;
    ensure!(out.status.success(), "hyprctl -j binds failed");
    serde_json::from_slice(&out.stdout).context("read keybindings from hyprctl -j binds")
}

fn reload_and_check(expected: &[Bind]) -> Result<()> {
    let reload = Command::new("hyprctl")
        .arg("reload")
        .output()
        .context("run hyprctl reload")?;
    let errors = Command::new("hyprctl")
        .arg("configerrors")
        .output()
        .context("run hyprctl configerrors")?;
    let msg = if reload.stderr.is_empty() {
        &reload.stdout
    } else {
        &reload.stderr
    };
    validate_hyprland_reload(
        reload.status.success(),
        &String::from_utf8_lossy(msg),
        errors.status.success(),
        &String::from_utf8_lossy(&errors.stdout),
    )?;
    let binds = live_bindings()?;
    for (key, label, _) in expected {
        let mut matches = binds.iter().filter(|b| key_matches(b, key));
        ensure!(
            matches.next().is_some_and(|b| b["description"] == *label) && matches.next().is_none(),
            "Hyprland did not register a unique {key} shortcut for kopipe"
        );
    }
    Ok(())
}

fn imports(root: &str, comment: &str, extra: &Path, syntax: Syntax) -> (bool, bool) {
    let mut imported = false;
    let mut omarchy = false;
    for line in active_lines(root, comment) {
        if syntax == Syntax::Lua {
            match lua_import(line) {
                Some("bindings" | "hypr.bindings") => imported = true,
                Some("default.hypr.omarchy") => omarchy = true,
                _ => (),
            }
        } else if let Some((name, source)) = line.split_once('=')
            && name.trim() == "source"
        {
            let source = source.trim();
            imported |= matches!(
                source,
                "bindings.conf" | "./bindings.conf" | "~/.config/hypr/bindings.conf"
            ) || Path::new(source) == extra;
            omarchy |= source.contains("/omarchy/default/hypr/");
        }
    }
    (imported, omarchy)
}

/// The key that a line of the user's config binds, if kopipe could use it too.
fn written_key(line: &str, syntax: Syntax) -> Option<Shortcut> {
    let (mods, key) = if syntax == Syntax::Lua {
        let (call, rest) = line.split_once("bind")?;
        if call.ends_with("un") {
            return None;
        }
        let quote = rest.find(['"', '\''])?;
        let text = &rest[quote + 1..];
        text[..text.find(rest.as_bytes()[quote] as char)?].rsplit_once('+')?
    } else {
        let (name, rest) = line.split_once('=')?;
        if !name.trim().starts_with("bind") {
            return None;
        }
        let (mods, rest) = rest.split_once(',')?;
        (mods, rest.split(',').next()?)
    };
    let mods = mods.to_ascii_uppercase();
    let has = |name| mods.contains(name);
    Shortcut::new(has("SUPER"), has("CTRL") || has("CONTROL"), has("ALT"), has("SHIFT"), key.trim()).ok()
}

/// What already uses `key`, other than kopipe's own block.
fn taken_by(key: &Shortcut, written: &[Shortcut], live: &[Value], omarchy: bool) -> Option<String> {
    let used = live.iter().filter(|b| key_matches(b, key)).find_map(|b| {
        let label = b["description"].as_str().unwrap_or_default();
        let replaced = [CLIPBOARD, DETAILS, PICKER].contains(&label)
            || omarchy
                && key.to_string() == OMARCHY_KEY
                && matches!(label, "Clipboard manager" | "Clipboard history");
        (!replaced).then(|| if label.is_empty() { "another shortcut".into() } else { format!("“{label}”") })
    });
    used.or_else(|| written.contains(key).then(|| "your Hyprland config".into()))
}

/// Whether kopipe can manage the shortcuts: a Hyprland session is running.
pub fn is_hyprland() -> bool {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok_and(|s| !s.trim().is_empty())
}

fn has_hyprctl() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("hyprctl").is_file()))
}

/// Writes the shortcuts during setup. Keys that something else uses stay as they are.
pub fn install(home: &Path, exe: &Path, keys: &ShortcutsConfig) -> Result<()> {
    write(home, exe, keys, None).map(drop)
}

/// Writes changed shortcuts, or fails without a change. Returns false without a Hyprland config.
pub fn change(home: &Path, exe: &Path, before: &ShortcutsConfig, keys: &ShortcutsConfig) -> Result<bool> {
    write(home, exe, keys, Some(before))
}

fn write(home: &Path, exe: &Path, keys: &ShortcutsConfig, before: Option<&ShortcutsConfig>) -> Result<bool> {
    let picker: Shortcut = PICKER_KEY.parse()?;
    ensure!(
        keys.toggle.is_off() || keys.toggle != keys.toggle_details,
        "{} cannot open both the simple and the detailed window",
        keys.toggle
    );
    ensure!(
        keys.toggle != picker && keys.toggle_details != picker,
        "{PICKER_KEY} is already used by kopipe's color picker"
    );
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("hypr");
    let (syntax, ext, comment) = if dir.join("hyprland.lua").is_file() {
        (Syntax::Lua, "lua", "--")
    } else {
        (Syntax::Conf, "conf", "#")
    };
    let main = dir.join(format!("hyprland.{ext}"));
    let extra = dir.join(format!("bindings.{ext}"));
    let start = format!("{comment} >>> kopipe >>>");
    let end = format!("{comment} <<< kopipe <<<");
    if !main.is_file() {
        if dir.is_dir() && before.is_none() {
            println!(
                "[WARN] No hyprland.lua or hyprland.conf in {}. Bind an unused key to `{} toggle` in your active config.",
                dir.display(),
                exe.display()
            );
        }
        return Ok(false);
    }

    let root = fs::read_to_string(&main).with_context(|| format!("read {}", main.display()))?;
    let (imported, omarchy) = imports(&root, comment, &extra, syntax);
    let imported = imported && extra.is_file();
    let target = if imported && !root.lines().any(|l| l == start) {
        &extra
    } else {
        &main
    };
    let included = if imported {
        fs::read_to_string(&extra)?
    } else {
        String::new()
    };
    let active = is_hyprland() && has_hyprctl();
    let live = if active {
        live_bindings().context(
            "Cannot check for shortcut conflicts. Check hyprctl or run setup --no-bindings",
        )?
    } else {
        Vec::new()
    };
    let written: Vec<_> = active_lines(&root, comment)
        .chain(active_lines(&included, comment))
        .filter_map(|line| written_key(line, syntax))
        .collect();
    let command = executable(exe, syntax)?;
    if target.is_symlink() {
        ensure!(
            before.is_none(),
            "{} is a symlink, so kopipe leaves it alone. Bind a key to `{command} toggle` there",
            target.display()
        );
        println!(
            "[WARN] The file is a symlink. Kept {} unchanged. Bind a free key to `{command} toggle`.",
            target.display()
        );
        return Ok(false);
    }

    let mut binds: Vec<Bind> = Vec::new();
    let all: [(Bind, Option<&Shortcut>); 3] = [
        ((&keys.toggle, CLIPBOARD, "toggle"), before.map(|b| &b.toggle)),
        ((&keys.toggle_details, DETAILS, "toggle --details"), before.map(|b| &b.toggle_details)),
        ((&picker, PICKER, "pick-color --reopen-ui"), Some(&picker)),
    ];
    for (bind, old) in all {
        let key = bind.0;
        if key.is_off() {
            continue;
        }
        let Some(user) = taken_by(key, &written, &live, omarchy) else {
            binds.push(bind);
            continue;
        };
        ensure!(old.is_none_or(|old| old == key), "{key} is already used by {user}");
        if before.is_none() && bind.1 == CLIPBOARD {
            println!(
                "[WARN] {key} is already assigned to {user}. Kept {} unchanged. Bind a free key to `{command} toggle`, or choose another one with `kopipe config set shortcuts.toggle`.",
                target.display()
            );
            return Ok(false);
        }
        if before.is_none() {
            println!("[INFO] Kept your existing {key} shortcut.");
        }
    }
    let content = block(syntax, &command, omarchy, &binds);
    let backup = upsert_marked_block_with_backup(target, &start, &end, &content)?;
    if active && let Err(err) = reload_and_check(&binds) {
        if let Err(restore_err) = backup.restore() {
            bail!(
                "{err:#}. Could not restore {}: {restore_err:#}",
                target.display()
            );
        }
        let _ = Command::new("hyprctl").arg("reload").output();
        bail!(
            "{err:#}. kopipe restored {}. Bind an unused key to `{command} toggle` in your active Hyprland config or run setup --no-bindings.",
            target.display()
        );
    }
    backup.commit();
    if before.is_some() {
        return Ok(true);
    }
    println!("==> Updated Hyprland shortcuts in {}", target.display());
    for (key, label, _) in &binds {
        match *label {
            CLIPBOARD => println!("    Press {key} to open kopipe."),
            DETAILS => println!("    Press {key} to open it with tabs and a preview."),
            _ => {}
        }
    }
    if !active {
        println!(
            "    The shortcuts are unverified. Run `hyprctl reload` in Hyprland and check `hyprctl binds`."
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hyprland_commands_quote_shell_and_lua_special_characters() {
        let exe = Path::new(r#"/tmp/Jane's "tools"\bin/kopipe"#);
        let shell = executable(exe, Syntax::Lua).unwrap();
        assert_eq!(shell, r#"'/tmp/Jane'\''s "tools"\bin/kopipe'"#);
        assert_eq!(executable(exe, Syntax::Conf).unwrap(), shell);
        for omarchy in [false, true] {
            let key = OMARCHY_KEY.parse().unwrap();
            let block = block(Syntax::Lua, &shell, omarchy, &[(&key, CLIPBOARD, "toggle")]);
            assert!(
                block.contains(r#""'/tmp/Jane'\\''s \"tools\"\\bin/kopipe' toggle""#),
                "{block}"
            );
        }
        for path in ["/tmp/$name/kopipe", "/tmp/#group/kopipe", "/tmp/\n/kopipe"] {
            assert!(executable(Path::new(path), Syntax::Conf).is_err());
        }
    }
    #[test]
    fn finds_what_uses_a_key_in_the_config_and_in_hyprland() {
        let key = |text: &str| text.parse::<Shortcut>().unwrap();
        for (line, syntax, expected) in [
            ("hl.bind('CTRL + SUPER + V', hl.dsp.exec_cmd('x'))", Syntax::Lua, Some("Super+Ctrl+V")),
            (r#"o.rebind("SUPER + SHIFT + comma", "Text", "x")"#, Syntax::Lua, Some("Super+Shift+,")),
            (r#"hl.unbind("SUPER + CTRL + V")"#, Syntax::Lua, None),
            ("bindd = SUPER_SHIFT, Return, Text, exec, x", Syntax::Conf, Some("Super+Shift+Enter")),
            ("unbind = SUPER CTRL, V", Syntax::Conf, None),
            ("bindm = SUPER, mouse:272, movewindow", Syntax::Conf, None),
        ] {
            assert_eq!(written_key(line, syntax), expected.map(key), "{line}");
        }
        let live = [
            json!({"modmask": 64, "key": "", "keycode": 10, "description": "Workspace 1", "submap": ""}),
            json!({"modmask": 68, "key": "V", "keycode": 0, "description": "Clipboard manager", "submap": ""}),
            json!({"modmask": 69, "key": "v", "keycode": 0, "description": DETAILS, "submap": ""}),
        ];
        let user = |text: &str, omarchy| taken_by(&key(text), &[], &live, omarchy);
        assert_eq!(user("Super+1", true).as_deref(), Some("“Workspace 1”"));
        assert_eq!(user("Super+2", true), None);
        assert_eq!(user("Super+Ctrl+V", true), None);
        assert!(user("Super+Ctrl+V", false).is_some());
        assert_eq!(user("Super+Ctrl+Shift+V", false), None);
    }
}
