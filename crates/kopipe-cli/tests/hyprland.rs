#![cfg(target_os = "linux")]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let home = Self(std::env::temp_dir().join(format!("kopipe-hypr-{}", ulid::Ulid::new())));
        fs::create_dir_all(home.0.join(".config/hypr")).unwrap();
        home
    }

    fn setup(&self) -> Command {
        self.kopipe(&["setup", "--no-service"])
    }

    fn kopipe(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kopipe"));
        command
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0);
        command
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn doctor_reports_live_conflicts_for_both_shortcut_slots() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    fs::write(home.0.join(".config/hypr/hyprland.conf"), "# empty\n").unwrap();
    let ctl = home.0.join("hyprctl");
    fs::write(
        &ctl,
        r#"#!/bin/sh
[ "$*" = "-j binds" ] || exit 1
echo '[{"modmask":68,"key":"v","description":"Paste menu"},{"modmask":69,"key":"v","description":"History viewer"}]'
"#,
    ).unwrap();
    fs::set_permissions(&ctl, fs::Permissions::from_mode(0o700)).unwrap();
    let result = home.kopipe(&["doctor"]).env("HYPRLAND_INSTANCE_SIGNATURE", "test").output().unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    let status = stdout.lines().find(|line| line.contains("Global shortcuts (Hyprland)")).unwrap();
    assert!(status.contains("Super+Ctrl+V") && status.contains("Paste menu"), "{status}");
    assert!(status.contains("Super+Ctrl+Shift+V") && status.contains("History viewer"), "{status}");
}

#[test]
fn fresh_hyprland_uses_native_lua_and_installed_binary_without_path() {
    let home = Home::new();
    let dir = home.0.join(".config/hypr");
    let main = dir.join("hyprland.lua");
    let original = "hl.bind('SUPER + Q', hl.dsp.exec_cmd('kitty'))\n";
    fs::write(&main, original).unwrap();
    let output = home.setup().output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let config = fs::read_to_string(&main).unwrap();
    assert!(config.starts_with(original));
    assert_eq!(config.matches("SUPER + CTRL + V").count(), 1, "{config}");
    assert!(config.contains("SUPER + CTRL + SHIFT + V") && config.contains(" toggle --details\""), "{config}");
    assert!(config.contains("hl.dsp.exec_cmd("));
    assert!(config.contains(env!("CARGO_BIN_EXE_kopipe")));
    assert!(!dir.join("bindings.conf").exists());
    assert!(home.setup().output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&main).unwrap(), config);
}

#[test]
fn setup_prefers_imported_bindings_and_leaves_other_files_alone() {
    for (ext, import, expected) in [
        (
            "lua",
            "require('default.hypr.omarchy')\nrequire(\"hypr.bindings\")\n",
            "o.rebind(",
        ),
        (
            "lua",
            "require 'bindings'\n",
            "hl.bind(\"SUPER + CTRL + V\"",
        ),
        (
            "conf",
            "source = ~/.config/hypr/bindings.conf\n",
            "bindd = SUPER CTRL, V",
        ),
    ] {
        let home = Home::new();
        let dir = home.0.join(".config/hypr");
        let main = dir.join(format!("hyprland.{ext}"));
        let file = dir.join(format!("bindings.{ext}"));
        fs::write(&main, import).unwrap();
        fs::write(&file, "").unwrap();
        assert!(
            home.setup()
                .arg("--no-bindings")
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "");
        for _ in 0..2 {
            let output = home.setup().output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(fs::read_to_string(&main).unwrap(), import);
            let config = fs::read_to_string(&file).unwrap();
            assert_eq!(config.matches(expected).count(), 1, "{config}");
            assert_eq!(
                config.matches(env!("CARGO_BIN_EXE_kopipe")).count(),
                3,
                "{config}"
            );
        }
    }
}

#[test]
fn setup_preserves_custom_keys_and_ignores_commented_imports() {
    let home = Home::new();
    let dir = home.0.join("xdg/hypr");
    fs::create_dir_all(&dir).unwrap();
    let main = dir.join("hyprland.conf");
    let bindings = dir.join("bindings.conf");
    let custom = "# source = ~/.config/hypr/bindings.conf\nbind = SUPER ALT, C, exec, custom\nbind = CTRL SHIFT SUPER, V, exec, custom\n";
    fs::write(&main, custom).unwrap();
    fs::write(&bindings, "# untouched").unwrap();
    let output = home
        .setup()
        .env("XDG_CONFIG_HOME", home.0.join("xdg"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let updated = fs::read_to_string(&main).unwrap();
    assert!(updated.starts_with(custom));
    assert!(updated.contains("SUPER CTRL, V"), "{updated}");
    assert!(!updated.contains("pick-color"));
    assert!(!updated.contains("--details"));
    assert!(!updated.contains("unbind"));
    assert_eq!(fs::read_to_string(&bindings).unwrap(), "# untouched");
}

#[test]
fn setup_rolls_back_when_reload_succeeds_without_installing_the_key() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let main = home.0.join(".config/hypr/hyprland.lua");
    let original = "-- original\n";
    fs::write(&main, original).unwrap();
    let ctl = home.0.join("hyprctl");
    fs::write(
        &ctl,
        "#!/bin/sh\ncase \"$*\" in *binds*) echo '[]';; reload) echo ok;; esac\n",
    )
    .unwrap();
    fs::set_permissions(&ctl, fs::Permissions::from_mode(0o700)).unwrap();
    let output = home
        .setup()
        .env("HYPRLAND_INSTANCE_SIGNATURE", "test")
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(
        err.contains("Super+Ctrl+V") && err.contains("restored"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(&main).unwrap(), original);
}

#[test]
fn setup_keeps_a_private_config_private_and_leaves_existing_backups_intact() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let dir = home.0.join(".config/hypr");
    let main = dir.join("hyprland.lua");
    let backup = dir.join("hyprland.lua.kopipe.bak");
    fs::write(&main, "-- user config\n").unwrap();
    fs::set_permissions(&main, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&backup, "old backup").unwrap();
    assert!(home.setup().output().unwrap().status.success());
    assert_eq!(
        fs::metadata(&main).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(backup).unwrap(), "old backup");
}

#[test]
fn setup_skips_existing_clipboard_shortcuts() {
    let home = Home::new();
    let main = home.0.join(".config/hypr/hyprland.lua");
    let original = "hl.bind('CTRL + SUPER + V', hl.dsp.exec_cmd('custom'))\n";
    fs::write(&main, original).unwrap();
    let output = home.setup().output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(&main).unwrap(), original);
    assert!(String::from_utf8_lossy(&output.stdout).contains("already assigned"));
}

#[test]
fn config_set_moves_the_shortcuts_and_setup_keeps_them() {
    let home = Home::new();
    let main = home.0.join(".config/hypr/hyprland.conf");
    let user = "bind = SUPER, K, exec, mine\n";
    fs::write(&main, user).unwrap();
    assert!(home.setup().output().unwrap().status.success());
    let set = |key: &str, value: &str| home.kopipe(&["config", "set", key, value]).output().unwrap();
    assert!(set("shortcuts.toggle", "super+shift+space").status.success());
    assert!(set("shortcuts.toggle_details", "F9").status.success());
    let config = fs::read_to_string(&main).unwrap();
    assert!(config.starts_with(user), "{config}");
    assert!(config.contains("bindd = SUPER SHIFT, space,") && config.contains("bindd = , F9,"), "{config}");
    assert!(!config.contains("SUPER CTRL"), "{config}");

    let output = set("shortcuts.toggle", "Super+K");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Super+K is already used"), "{output:?}");
    assert!(!set("shortcuts.toggle", "K").status.success());
    assert!(home.setup().output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&main).unwrap(), config);
}
