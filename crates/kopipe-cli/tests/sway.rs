#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

fn kopipe(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kopipe"));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("XDG_CONFIG_HOME", home.join("xdg"))
        .env("SWAYSOCK", home.join("sway.sock"));
    command
}

#[test]
fn setup_and_config_set_use_the_active_compositor_and_preserve_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let config = home.join("xdg/sway/config");
    let hypr = home.join("xdg/hypr/hyprland.conf");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::create_dir_all(hypr.parent().unwrap()).unwrap();
    fs::write(&hypr, "# untouched\n").unwrap();
    let original = "set $mod Mod4\nbindsym --locked $mod+k exec custom\n";
    fs::write(&config, original).unwrap();
    let setup = || kopipe(home, &["setup", "--no-service", "--no-ui"]);
    assert!(setup().arg("--no-bindings").output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), original);

    let program = home.join("swaymsg");
    fs::write(&program, "#!/bin/sh\necho \"$*\" >> \"$HOME/reloads\"\necho '[{\"success\":true}]'\n")
        .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let result = setup().output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.starts_with(original));
    assert!(text.contains("bindsym Mod4+Control+v exec "));
    assert!(text.contains("bindsym Mod4+Control+Shift+v exec "));
    assert!(text.contains(env!("CARGO_BIN_EXE_kopipe")));
    let set = |key| kopipe(home, &["config", "set", "shortcuts.toggle", key]).output().unwrap();
    assert!(set("Super+Shift+Space").status.success());
    let updated = fs::read_to_string(&config).unwrap();
    assert_eq!(updated.matches("# >>> kopipe >>>").count(), 1);
    assert!(updated.contains("Mod4+Shift+space exec ") && !updated.contains("Mod4+Control+v"));
    let settings = home.join("xdg/kopipe/config.toml");
    let saved = fs::read(&settings).unwrap();
    let result = set("Super+K");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Super+K is already used"));
    assert_eq!(fs::read(&settings).unwrap(), saved);
    assert_eq!(fs::read_to_string(&config).unwrap(), updated);
    assert_eq!(fs::read_to_string(&hypr).unwrap(), "# untouched\n");
    assert_eq!(
        fs::read_to_string(home.join("reloads")).unwrap(),
        "-t command reload\n-t command reload\n"
    );

    fs::write(&program, "#!/bin/sh\necho \"$*\" >> \"$HOME/rejected\"\necho '[{\"success\":false}]'\n")
        .unwrap();
    let result = set("Alt+F4");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("restored"), "{result:?}");
    assert_eq!(
        fs::read_to_string(home.join("rejected")).unwrap(),
        "-t command reload\n-t command reload\n"
    );
    assert_eq!(fs::read(&settings).unwrap(), saved);
    assert_eq!(fs::read_to_string(&config).unwrap(), updated);
}

#[test]
fn inactive_sway_config_uses_home_and_linked_configs_are_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let file = home.join(".config/sway/config");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "# user's config\n").unwrap();
    let command = |args: &[&str]| {
        let mut command = kopipe(home, args);
        command.env_remove("SWAYSOCK").env_remove("XDG_CONFIG_HOME");
        command.output().unwrap()
    };
    let setup = ["setup", "--no-service", "--no-ui"];
    assert!(command(&setup).status.success());
    assert!(command(&["config", "set", "shortcuts.toggle_details", "Alt+F3"]).status.success());
    let updated = fs::read_to_string(&file).unwrap();
    assert!(updated.contains("bindsym Mod1+F3 exec ") && updated.contains(" toggle --details"));
    let real = home.join("dotfile");
    fs::rename(&file, &real).unwrap();
    symlink(&real, &file).unwrap();
    assert!(command(&setup).status.success());
    assert!(!command(&["config", "set", "shortcuts.toggle", "F9"]).status.success());
    assert!(file.is_symlink());
    assert_eq!(fs::read_to_string(real).unwrap(), updated);
}

#[test]
fn doctor_and_setup_both_recognize_a_user_binding() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join("xdg/sway/config");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let user = "bindsym --no-repeat Ctrl+$mod+V exec existing\n";
    fs::write(&path, user).unwrap();
    let installed = kopipe(home, &["setup", "--no-service", "--no-ui"]).output().unwrap();
    assert!(installed.status.success(), "{installed:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), user);
    assert!(String::from_utf8_lossy(&installed.stdout).contains("already assigned"));
    let doctor = kopipe(home, &["doctor"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&doctor.stdout);
    let status = stdout.lines().find(|line| line.contains("Global shortcuts (Sway)")).unwrap();
    assert!(status.contains("Super+Ctrl+V (conflict") && status.contains("details="), "{status}");
}
