#![cfg(target_os = "linux")]

use std::fs;
use std::process::Command;

#[test]
fn setup_guides_first_paste_even_when_wayland_and_wl_copy_are_missing() {
    let home = std::env::temp_dir().join(format!("kopipe-setup-{}", ulid::Ulid::new()));
    fs::create_dir(&home).unwrap();
    let mut setup = Command::new(env!("CARGO_BIN_EXE_kopipe"));
    setup
        .args(["setup", "--no-service", "--no-bindings"])
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &home)
        .env("XDG_DATA_HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_RUNTIME_DIR", &home);

    let missing = setup.output().unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_kopipe"), home.join("wl-copy")).unwrap();
    let present = setup
        .env("WAYLAND_DISPLAY", "wayland-test")
        .output()
        .unwrap();
    let entry = fs::read_to_string(home.join("applications/dev.kopipe.Kopipe.desktop")).unwrap();
    assert!(entry.contains("Name=Kopipe") && entry.contains("\" toggle\n"));
    fs::remove_dir_all(&home).unwrap();

    let warnings = String::from_utf8_lossy(&missing.stdout);
    assert!(warnings.contains("WAYLAND_DISPLAY"), "{warnings}");
    assert!(
        warnings.contains("wl-copy") && warnings.contains("wl-clipboard"),
        "{warnings}"
    );
    let ready = String::from_utf8_lossy(&present.stdout);
    assert!(
        !ready.contains("WAYLAND_DISPLAY") && !ready.contains("wl-clipboard"),
        "{ready}"
    );
    for output in [&missing, &present] {
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stdout);
        for hint in [
            "kopipe daemon",
            "Copy two",
            "kopipe toggle",
            "first line",
            "Enter",
            "Shift+Enter",
        ] {
            assert!(text.contains(hint), "Missing {hint:?} in:\n{text}");
        }
        assert!(!text.contains("Enabled & started"), "{text}");
        assert!(!text.contains("Super+Ctrl+V"), "{text}");
    }
}
