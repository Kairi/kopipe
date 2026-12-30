//! The keys that open kopipe, kept in a marked block of the user's Hyprland config.

use crate::config_block::{
    COMPOSITOR_CMD_TIMEOUT, run_with_timeout, upsert_marked_block_with_backup,
    validate_hyprland_reload,
};
use anyhow::{Context, Result, ensure};
use kopipe_core::{
    DesktopKind, GlobalShortcutsInspection, Shortcut, ShortcutSlotStatus, ShortcutsConfig,
};
use serde_json::Value;
use std::collections::HashMap;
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
    Ok(shell_quote(path))
}

pub(super) fn shell_quote(path: &str) -> String {
    if path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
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

pub(super) fn marked_lines<'a>(
    text: &'a str,
    comment: &'a str,
) -> impl Iterator<Item = (bool, &'a str)> {
    let start = format!("{comment} >>> kopipe >>>");
    let end = format!("{comment} <<< kopipe <<<");
    let mut managed = false;
    text.lines().filter_map(move |line| {
        if line == start {
            managed = true;
        } else if line == end {
            managed = false;
        }
        let line = line.trim();
        (!line.is_empty() && !line.starts_with(comment)).then_some((managed, line))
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
    let mut cmd = Command::new("hyprctl");
    cmd.args(["-j", "binds"]);
    let out = run_with_timeout(&mut cmd, COMPOSITOR_CMD_TIMEOUT)
        .context("run hyprctl -j binds")?;
    ensure!(out.status.success(), "hyprctl -j binds failed");
    serde_json::from_slice(&out.stdout).context("read keybindings from hyprctl -j binds")
}

fn reload_and_check(expected: &[Bind]) -> Result<()> {
    let mut reload_cmd = Command::new("hyprctl");
    reload_cmd.arg("reload");
    let reload = run_with_timeout(&mut reload_cmd, COMPOSITOR_CMD_TIMEOUT)
        .context("run hyprctl reload")?;
    let mut errors_cmd = Command::new("hyprctl");
    errors_cmd.arg("configerrors");
    let errors = run_with_timeout(&mut errors_cmd, COMPOSITOR_CMD_TIMEOUT)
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
    for (managed, line) in marked_lines(root, comment) {
        if managed {
            continue;
        }
        let line = line.split(comment).next().unwrap_or_default().trim();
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
fn written_key(line: &str, syntax: Syntax, variables: &HashMap<&str, &str>) -> Option<Shortcut> {
    let expanded;
    let (mods, key) = if syntax == Syntax::Lua {
        let (call, rest) = line.split_once("bind")?;
        if call.ends_with("un") {
            return None;
        }
        let rest = rest.split_once('(')?.1.trim_start();
        let quote = rest.find(['"', '\''])?;
        let text = &rest[quote + 1..];
        let combo = &text[..text.find(rest.as_bytes()[quote] as char)?];
        let combo = if quote == 0 {
            combo
        } else {
            let name = rest[..quote].trim_end().strip_suffix("..")?.trim();
            expanded = format!("{}{combo}", variables.get(name)?);
            &expanded
        };
        combo.rsplit_once('+').unwrap_or(("", combo))
    } else {
        let (name, rest) = line.split_once('=')?;
        if !name.trim().starts_with("bind") {
            return None;
        }
        let (mods, rest) = rest.split_once(',')?;
        (mods, rest.split(',').next()?)
    };
    let mods = mods
        .split_ascii_whitespace()
        .map(|name| variables.get(name).copied().unwrap_or(name))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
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

pub(super) fn has_command(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

struct Config {
    syntax: Syntax,
    target: PathBuf,
    omarchy: bool,
    written: Vec<Shortcut>,
    managed: Vec<(Shortcut, &'static str)>,
}

pub(super) fn config_home(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

fn main_config(dir: &Path) -> (PathBuf, Syntax) {
    let lua = dir.join("hyprland.lua");
    let conf = dir.join("hyprland.conf");
    if lua.is_file() || (lua.is_symlink() && !conf.is_file()) {
        (lua, Syntax::Lua)
    } else {
        (conf, Syntax::Conf)
    }
}

pub fn has_config(home: &Path) -> bool {
    let (main, _) = main_config(&config_home(home).join("hypr"));
    main.is_file() || main.is_symlink()
}

impl Syntax {
    fn comment(self) -> &'static str {
        match self {
            Self::Lua => "--",
            Self::Conf => "#",
        }
    }
}

fn read_config(dir: &Path) -> Result<Option<Config>> {
    let (main, syntax) = main_config(dir);
    if !main.is_file() && !main.is_symlink() {
        return Ok(None);
    }
    let comment = syntax.comment();
    let extra = dir.join(if syntax == Syntax::Lua { "bindings.lua" } else { "bindings.conf" });
    let read = |path: &Path| {
        if path.is_symlink() && !path.is_file() {
            return Ok(String::new());
        }
        fs::read_to_string(path).with_context(|| {
            if path.is_symlink() {
                format!("Cannot read symlink {}", path.display())
            } else {
                format!("Cannot read {}", path.display())
            }
        })
    };
    let root = read(&main)?;
    let (imported, omarchy) = imports(&root, comment, &extra, syntax);
    let imported = imported && (extra.is_file() || extra.is_symlink());
    let included = if imported { read(&extra)? } else { String::new() };
    let start = format!("{comment} >>> kopipe >>>");
    let target = if imported && !root.lines().any(|line| line == start) { extra } else { main };
    let mut written = Vec::new();
    let mut managed = Vec::new();
    let mut variables = HashMap::new();
    for text in [&root, &included] {
        for (ours, line) in marked_lines(text, comment) {
            let code = line.split(comment).next().unwrap_or_default().trim();
            if let Some((name, value)) = code.split_once('=') {
                let value = value.trim();
                if syntax == Syntax::Conf && name.starts_with('$') {
                    variables.insert(name.trim(), value);
                    continue;
                }
                if syntax == Syntax::Lua
                    && let Some(name) = name.strip_prefix("local ")
                    && value.starts_with(['"', '\''])
                {
                    variables.insert(name.trim(), value.trim_matches(['"', '\'']));
                    continue;
                }
            }
            let Some(key) = written_key(code, syntax, &variables) else { continue };
            if !ours {
                written.push(key);
            } else if line.contains(DETAILS) || code.ends_with(" toggle --details") {
                managed.push((key, DETAILS));
            } else if line.contains(CLIPBOARD) || code.ends_with(" toggle") {
                managed.push((key, CLIPBOARD));
            }
        }
    }
    Ok(Some(Config { syntax, target, omarchy, written, managed }))
}

pub fn inspect(home: &Path, exe: &Path, keys: &ShortcutsConfig) -> GlobalShortcutsInspection {
    let live = (is_hyprland() && has_command("hyprctl")).then(live_bindings).transpose();
    let dir = config_home(home).join("hypr");
    let mut status = inspect_in(&dir, exe, keys, live.as_ref().ok().and_then(|v| v.as_deref()));
    if let Err(err) = live {
        status.note.get_or_insert_with(|| format!("Cannot check live Hyprland bindings: {err:#}"));
    }
    status
}

fn inspect_in(
    dir: &Path,
    exe: &Path,
    keys: &ShortcutsConfig,
    live: Option<&[Value]>,
) -> GlobalShortcutsInspection {
    let mut note = None;
    let config = match read_config(dir) {
        Ok(Some(config)) => {
            if config.target.is_symlink() {
                note = Some(format!(
                    "{} is a symlink. Add the commands manually.",
                    config.target.display()
                ));
            } else if let Err(err) = executable(exe, config.syntax) {
                note = Some(err.to_string());
            }
            Some(config)
        }
        Ok(None) => {
            note = Some(format!(
                "No hyprland.lua or hyprland.conf in {}. Bind the commands manually.",
                dir.display()
            ));
            None
        }
        Err(err) => {
            note = Some(format!("{err:#}"));
            None
        }
    };
    let slot = |key: &Shortcut, label: &str| {
        if key.is_off() {
            return ShortcutSlotStatus::default();
        }
        let bound = match live {
            Some(binds) => binds.iter().any(|b| key_matches(b, key) && b["description"] == label),
            None => config
                .as_ref()
                .is_some_and(|cfg| cfg.managed.iter().any(|(k, name)| k == key && *name == label)),
        };
        let written = config.as_ref().map_or(&[][..], |cfg| cfg.written.as_slice());
        let omarchy = config.as_ref().is_some_and(|cfg| cfg.omarchy);
        ShortcutSlotStatus { bound, conflict: taken_by(key, written, live.unwrap_or_default(), omarchy) }
    };
    let command = shell_quote(exe.to_str().unwrap_or("kopipe"));
    GlobalShortcutsInspection {
        desktop: DesktopKind::Hyprland,
        manages_shortcuts: note.is_none(),
        toggle: slot(&keys.toggle, CLIPBOARD),
        toggle_details: slot(&keys.toggle_details, DETAILS),
        toggle_command: format!("{command} toggle"),
        details_command: format!("{command} toggle --details"),
        note,
    }
}

/// Writes the shortcuts during setup. Keys that something else uses stay as they are.
pub fn install(home: &Path, exe: &Path, keys: &ShortcutsConfig) -> Result<()> {
    write(home, exe, keys, None, || Ok(())).map(drop)
}

/// Writes changed shortcuts and keeps the exact backup until `commit` (TOML save) succeeds.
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
    let dir = config_home(home).join("hypr");
    let Some(config) = read_config(&dir)? else {
        if before.is_none() && (dir.is_dir() || is_hyprland()) {
            println!(
                "[WARN] No hyprland.lua or hyprland.conf in {}. Bind an unused key to `{} toggle` in your active config.",
                dir.display(),
                exe.display()
            );
        }
        commit()?;
        return Ok(false);
    };
    let Config { syntax, target, written, omarchy, .. } = config;
    let comment = syntax.comment();
    let start = format!("{comment} >>> kopipe >>>");
    let end = format!("{comment} <<< kopipe <<<");
    let active = is_hyprland() && has_command("hyprctl");
    let live = if active {
        live_bindings().context(
            "Cannot check for shortcut conflicts. Check hyprctl or run setup --no-bindings",
        )?
    } else {
        Vec::new()
    };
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
        commit()?;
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
    let backup = upsert_marked_block_with_backup(&target, &start, &end, &content)?;
    let rollback = |err: anyhow::Error, suffix: &str| -> anyhow::Error {
        if let Err(restore_err) = backup.restore() {
            return anyhow::anyhow!(
                "{err:#}. Could not restore {}: {restore_err:#}",
                target.display()
            );
        }
        if active {
            let mut reload_cmd = Command::new("hyprctl");
            reload_cmd.arg("reload");
            if let Err(reload_err) = run_with_timeout(&mut reload_cmd, COMPOSITOR_CMD_TIMEOUT) {
                return anyhow::anyhow!(
                    "{err:#}. kopipe restored {} but could not reload it: {reload_err:#}",
                    target.display()
                );
            }
        }
        anyhow::anyhow!("{err:#}. kopipe restored {}.{}", target.display(), suffix)
    };
    if active && let Err(err) = reload_and_check(&binds) {
        return Err(rollback(
            err,
            &format!(
                " Bind an unused key to `{command} toggle` in your active Hyprland config or run setup --no-bindings."
            ),
        ));
    }
    if let Err(err) = commit() {
        return Err(rollback(err, ""));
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
    fn inspection_distinguishes_managed_user_and_live_bindings() {
        let keys = ShortcutsConfig::default();
        let dir = std::env::temp_dir().join(format!("kopipe-inspect-{}", ulid::Ulid::new()));
        fs::create_dir(&dir).unwrap();
        let exe = Path::new("/opt/My App/kopipe");
        let file = dir.join("hyprland.lua");
        let bindings = dir.join("bindings.lua");
        fs::write(&file, "require('bindings')\n").unwrap();
        let generated = block(
            Syntax::Lua,
            &executable(exe, Syntax::Lua).unwrap(),
            false,
            &[(&keys.toggle_details, DETAILS, "toggle --details")],
        );
        fs::write(
            &bindings,
            format!(
                "hl.bind('SUPER + CTRL + V', other)\n-- >>> kopipe >>>\n{generated}\n-- <<< kopipe <<<\n"
            ),
        )
        .unwrap();
        let status = inspect_in(&dir, exe, &keys, None);
        assert!(status.manages_shortcuts && !status.toggle.bound);
        assert!(status.toggle.conflict.is_some());
        assert!(status.toggle_details.bound && status.toggle_details.conflict.is_none());
        assert_eq!(status.toggle_command, "'/opt/My App/kopipe' toggle");

        let live = [
            json!({"key":"v", "modmask":68, "description": "Paste history"}),
            json!({"key":"V", "modmask":69, "description": DETAILS}),
        ];
        let status = inspect_in(&dir, exe, &keys, Some(&live));
        assert!(status.toggle.conflict.unwrap().contains("Paste history"));
        assert!(status.toggle_details.bound);
        assert!(!inspect_in(&dir, exe, &keys, Some(&[])).toggle_details.bound);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inspection_reports_missing_and_linked_hyprland_config() {
        let dir = std::env::temp_dir().join(format!("kopipe-link-{}", ulid::Ulid::new()));
        fs::create_dir(&dir).unwrap();
        let inspect = || inspect_in(&dir, Path::new("/bin/kopipe"), &ShortcutsConfig::default(), None);
        assert!(!inspect().manages_shortcuts && inspect().note.is_some());
        std::os::unix::fs::symlink("missing", dir.join("hyprland.lua")).unwrap();
        assert!(inspect().note.unwrap().contains("symlink"));
        fs::write(dir.join("hyprland.conf"), "$mainMod = SUPER\nsource = bindings.conf\n").unwrap();
        std::os::unix::fs::symlink("real", dir.join("bindings.conf")).unwrap();
        assert!(inspect().note.unwrap().contains("bindings.conf"));
        fs::write(dir.join("real"), "bind = $mainMod CTRL SHIFT, V, exec, other\n").unwrap();
        let status = inspect();
        assert!(!status.manages_shortcuts && status.note.unwrap().contains("symlink"));
        assert!(status.toggle_details.conflict.is_some());
        assert_eq!(status.details_command, "/bin/kopipe toggle --details");
        fs::write(
            dir.join("real"),
            "# >>> kopipe >>>\nbind = $mainMod CTRL, V, exec, kopipe toggle\n# <<< kopipe <<<\n",
        )
        .unwrap();
        assert!(inspect().toggle.bound);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stock_lua_modifier_concatenation_is_checked_offline() {
        let dir = std::env::temp_dir().join(format!("kopipe-lua-{}", ulid::Ulid::new()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("hyprland.lua"),
            r#"local mainMod = "SUPER" -- as in Hyprland's sample config
hl.bind(mainMod .. " + CTRL + V", hl.dsp.exec_cmd("one"))
local other = hl.bind(mainMod .. ' + CTRL + SHIFT + V', hl.dsp.exec_cmd("two"))
"#,
        ).unwrap();
        let status = inspect_in(&dir, Path::new("/bin/kopipe"), &ShortcutsConfig::default(), None);
        fs::remove_dir_all(dir).unwrap();
        assert!(status.toggle.conflict.is_some() && status.toggle_details.conflict.is_some());
    }

    #[test]
    fn lua_inspection_handles_bare_function_keys_and_inline_comments() {
        let dir = std::env::temp_dir().join(format!("kopipe-fkey-{}", ulid::Ulid::new()));
        fs::create_dir(&dir).unwrap();
        let keys =
            ShortcutsConfig { toggle: "F9".parse().unwrap(), toggle_details: "F10".parse().unwrap() };
        let generated = block(Syntax::Lua, "/bin/kopipe", false, &[(&keys.toggle, CLIPBOARD, "toggle")]);
        fs::write(
            dir.join("hyprland.lua"),
            format!("x = 1 -- hl.bind('F9', ignored)\nhl.bind('F10', other)\n-- >>> kopipe >>>\n{generated}\n-- <<< kopipe <<<\n"),
        ).unwrap();
        let status = inspect_in(&dir, Path::new("/bin/kopipe"), &keys, None);
        assert!(status.toggle.bound && status.toggle.conflict.is_none());
        assert!(!status.toggle_details.bound && status.toggle_details.conflict.is_some());
        fs::remove_dir_all(dir).unwrap();
    }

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
            assert_eq!(written_key(line, syntax, &HashMap::new()), expected.map(key), "{line}");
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
