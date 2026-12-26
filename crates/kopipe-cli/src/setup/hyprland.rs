use super::{has_cmd, upsert_marked_block_with_backup, validate_hyprland_reload};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLIPBOARD: &str = "Clipboard manager (kopipe)";
const DETAILS: &str = "Clipboard manager with details (kopipe)";
const PICKER: &str = "Color picker (kopipe)";
const SUPER_CTRL: u64 = 64 | 4;
const SUPER_CTRL_SHIFT: u64 = 64 | 4 | 1;
const SUPER_ALT: u64 = 64 | 8;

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

fn bindings(syntax: Syntax, exe: &str, omarchy: bool, details: bool, picker: bool) -> String {
    let mut lines = Vec::new();
    if syntax == Syntax::Conf {
        if omarchy {
            lines.push("unbind = SUPER CTRL, V".to_owned());
        }
        lines.push(format!(
            "bindd = SUPER CTRL, V, {CLIPBOARD}, exec, {exe} toggle"
        ));
        if details {
            lines.push(format!(
                "bindd = SUPER CTRL SHIFT, V, {DETAILS}, exec, {exe} toggle --details"
            ));
        }
        if picker {
            lines.push(format!(
                "bindd = SUPER ALT, C, {PICKER}, exec, {exe} pick-color --reopen-ui"
            ));
        }
        lines.push(
            r#"layerrule = blur on, match:namespace ^kopipe$
layerrule = ignore_alpha 0.3, match:namespace ^kopipe$
layerrule = no_anim on, match:namespace ^kopipe$
layerrule = animation none, match:namespace ^kopipe$"#
                .to_owned(),
        );
    } else {
        let bind = |key: &str, label: &str, command: &str, replace: bool| {
            let arg = Value::String(format!("{exe} {command}"));
            if omarchy {
                let method = if replace { "rebind" } else { "bind" };
                format!(r#"o.{method}("{key}", "{label}", {arg})"#)
            } else {
                format!(
                    r#"hl.bind("{key}", hl.dsp.exec_cmd({arg}), {{ description = "{label}" }})"#
                )
            }
        };
        lines.push(bind("SUPER + CTRL + V", CLIPBOARD, "toggle", true));
        if details {
            lines.push(bind("SUPER + CTRL + SHIFT + V", DETAILS, "toggle --details", false));
        }
        if picker {
            lines.push(bind(
                "SUPER + ALT + C",
                PICKER,
                "pick-color --reopen-ui",
                false,
            ));
        }
        lines.push(r#"hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })"#.to_owned());
    }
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

fn key_matches(bind: &Value, mask: u64, key: &str) -> bool {
    bind["modmask"] == mask
        && bind["key"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(key))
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

fn reload_and_check() -> Result<()> {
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
    let mut matches = binds.iter().filter(|b| key_matches(b, SUPER_CTRL, "V"));
    ensure!(
        matches
            .next()
            .is_some_and(|b| b["description"] == CLIPBOARD)
            && matches.next().is_none(),
        "Hyprland did not register a unique Super+Ctrl+V shortcut for kopipe"
    );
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

fn occupied_keys<'a>(
    lines: impl Iterator<Item = &'a str>,
    live: &[Value],
    omarchy: bool,
) -> (bool, bool, bool) {
    let mut occupied = live.iter().any(|b| {
        key_matches(b, SUPER_CTRL, "V")
            && b["description"] != CLIPBOARD
            && !(omarchy
                && matches!(
                    b["description"].as_str(),
                    Some("Clipboard manager" | "Clipboard history")
                ))
    });
    let mut details = live
        .iter()
        .any(|b| key_matches(b, SUPER_CTRL_SHIFT, "V") && b["description"] != DETAILS);
    let mut picker = live
        .iter()
        .any(|b| key_matches(b, SUPER_ALT, "C") && b["description"] != PICKER);
    for line in lines {
        if line.contains("bind") {
            let key = line
                .to_ascii_uppercase()
                .replace([' ', '\t', '+', ',', '"', '\''], "");
            occupied |= key.contains("SUPERCTRLV") || key.contains("CTRLSUPERV");
            details |= ["SUPER", "CTRL", "SHIFT"].iter().all(|name| key.contains(name))
                && ["SUPERV", "CTRLV", "SHIFTV"].iter().any(|end| key.contains(end));
            picker |= key.contains("SUPERALTC") || key.contains("ALTSUPERC");
        }
    }
    (occupied, details, picker)
}

pub(super) fn install_hyprland_bindings(home: &Path, exe: &Path) -> Result<()> {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("hypr");
    let (syntax, main, extra, comment, start, end) = if dir.join("hyprland.lua").is_file() {
        (
            Syntax::Lua,
            dir.join("hyprland.lua"),
            dir.join("bindings.lua"),
            "--",
            "-- >>> kopipe >>>",
            "-- <<< kopipe <<<",
        )
    } else {
        (
            Syntax::Conf,
            dir.join("hyprland.conf"),
            dir.join("bindings.conf"),
            "#",
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
        )
    };
    if !main.is_file() {
        if dir.is_dir() {
            println!(
                "[WARN] No hyprland.lua or hyprland.conf in {}. Bind an unused key to `{} toggle` in your active config.",
                dir.display(),
                exe.display()
            );
        }
        return Ok(());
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
    let active = has_cmd("hyprctl")
        && std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok_and(|s| !s.trim().is_empty());
    let live = if active {
        live_bindings().context(
            "Cannot check for shortcut conflicts. Check hyprctl or run setup --no-bindings",
        )?
    } else {
        Vec::new()
    };
    let lines = active_lines(&root, comment).chain(active_lines(&included, comment));
    let (occupied, details_occupied, picker_occupied) = occupied_keys(lines, &live, omarchy);
    let command = executable(exe, syntax)?;
    if occupied || target.is_symlink() {
        let reason = if occupied {
            "Super+Ctrl+V is already assigned"
        } else {
            "The file is a symlink"
        };
        println!(
            "[WARN] {reason}. Kept {} unchanged. Bind a free key to `{command} toggle`.",
            target.display()
        );
        return Ok(());
    }
    if details_occupied {
        println!("[INFO] Kept your existing Super+Ctrl+Shift+V shortcut.");
    }
    if picker_occupied {
        println!("[INFO] Kept your existing Super+Alt+C shortcut.");
    }
    let block = bindings(syntax, &command, omarchy, !details_occupied, !picker_occupied);
    let backup = upsert_marked_block_with_backup(target, start, end, &block)?;
    if active && let Err(err) = reload_and_check() {
        if let Err(restore_err) = backup.restore() {
            bail!(
                "{err:#}. Could not restore {}: {restore_err:#}",
                target.display()
            );
        }
        let _ = Command::new("hyprctl").arg("reload").output();
        bail!(
            "{err:#}. Setup restored {}. Bind an unused key to `{command} toggle` in your active Hyprland config or run setup --no-bindings.",
            target.display()
        );
    }
    backup.commit();
    println!("==> Updated Hyprland shortcuts in {}", target.display());
    if active {
        println!("    Press Super+Ctrl+V to open kopipe.");
        if !details_occupied {
            println!("    Press Super+Ctrl+Shift+V to open it with tabs and a preview.");
        }
    } else {
        println!(
            "    Super+Ctrl+V is configured but unverified. Run `hyprctl reload` in Hyprland and check `hyprctl binds`."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyprland_commands_quote_shell_and_lua_special_characters() {
        let exe = Path::new(r#"/tmp/Jane's "tools"\bin/kopipe"#);
        let shell = executable(exe, Syntax::Lua).unwrap();
        assert_eq!(shell, r#"'/tmp/Jane'\''s "tools"\bin/kopipe'"#);
        assert_eq!(executable(exe, Syntax::Conf).unwrap(), shell);
        for omarchy in [false, true] {
            let block = bindings(Syntax::Lua, &shell, omarchy, true, true);
            assert!(
                block.contains(r#""'/tmp/Jane'\\''s \"tools\"\\bin/kopipe' toggle""#),
                "{block}"
            );
        }
        for path in ["/tmp/$name/kopipe", "/tmp/#group/kopipe", "/tmp/\n/kopipe"] {
            assert!(executable(Path::new(path), Syntax::Conf).is_err());
        }
    }
}
