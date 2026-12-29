#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::Command;

fn isolated_setup(home: &Path) -> Command {
    let mut setup = Command::new(env!("CARGO_BIN_EXE_kopipe"));
    setup
        .args(["setup", "--no-service", "--no-bindings"])
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("XDG_DATA_HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_RUNTIME_DIR", home);
    setup
}

#[test]
fn upgrades_do_not_rearm_onboarding() {
    for file in ["config.toml", "kopipe.db"] {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("kopipe");
        fs::create_dir(&data).unwrap();
        fs::write(data.join(file), "").unwrap();
        let output = isolated_setup(home.path()).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(!data.join("onboarding.pending").exists(), "{file}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("--welcome"));
    }
}

#[test]
fn fresh_setup_defers_the_window_without_losing_the_marker() {
    for case in ["no-ui", "ci", "missing", "regular-file"] {
        let home = tempfile::tempdir().unwrap();
        let display = home.path().join("wayland-test");
        let mut setup = isolated_setup(home.path());
        setup.env("WAYLAND_DISPLAY", "wayland-test");
        let _socket = match case {
            "no-ui" => {
                setup.arg("--no-ui");
                Some(UnixListener::bind(&display).unwrap())
            }
            "ci" => {
                setup.env("CI", "true");
                Some(UnixListener::bind(&display).unwrap())
            }
            "regular-file" => {
                fs::write(display, "").unwrap();
                None
            }
            _ => None,
        };
        let output = setup.output().unwrap();
        assert!(output.status.success(), "{case}: {output:?}");
        let marker = home.path().join("kopipe/onboarding.pending");
        assert!(marker.is_file(), "{case}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("kopipe ui --welcome"), "{case}");
        fs::remove_file(&marker).unwrap();
        assert!(setup.output().unwrap().status.success());
        assert!(!marker.exists(), "running setup again rearmed {case}");
    }
}

#[test]
fn fresh_setup_asks_the_resident_ui_to_open_welcome() {
    use kopipe_ipc::{UiCommand, UiResponse, bind_ui_listener, handle_ui_connection};
    use std::sync::mpsc;
    use std::time::Duration;

    for absolute in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let display = home.path().join("wayland-test");
        let _socket = UnixListener::bind(&display).unwrap();
        let ui = bind_ui_listener(&home.path().join("kopipe-ui.sock")).unwrap();
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            handle_ui_connection(ui.accept().unwrap(), |command| {
                tx.send(command).unwrap();
                UiResponse::Ok
            })
            .unwrap();
        });
        let output = isolated_setup(home.path())
            .env("WAYLAND_DISPLAY", if absolute { display.as_path() } else { Path::new("wayland-test") })
            .env("CI", "")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("welcome window"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), UiCommand::OpenWelcome);
        server.join().unwrap();
        assert!(home.path().join("kopipe/onboarding.pending").is_file());
    }
}

#[test]
fn setup_guides_first_paste_even_when_wayland_and_wl_copy_are_missing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut setup = isolated_setup(home);

    let missing = setup.output().unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_kopipe"), home.join("wl-copy")).unwrap();
    let present = setup
        .env("WAYLAND_DISPLAY", "wayland-test")
        .output()
        .unwrap();
    let entry = fs::read_to_string(home.join("applications/dev.kopipe.Kopipe.desktop")).unwrap();
    assert!(entry.contains("Name=Kopipe") && entry.contains("\" toggle\n"));
    if Command::new("bash").arg("--version").output().is_ok() {
        let completion = Command::new("bash")
            .env_clear()
            .current_dir(home)
            .args([
                "-ec",
                r#"
                source ./bash-completion/completions/kopipe
                : > 'project *.txt'
                : > 'unrelated.txt'
                COMP_WORDS=(kopipe export --output proj)
                COMP_CWORD=3
                _kopipe kopipe proj --output
                printf '%s\n' "${COMPREPLY[@]}"
            "#,
            ])
            .output()
            .unwrap();
        assert!(completion.status.success(), "{completion:?}");
        assert_eq!(completion.stdout, b"project *.txt\n");
    }
    let warnings = String::from_utf8_lossy(&missing.stdout);
    assert!(warnings.contains("kopipe ui --welcome"), "{warnings}");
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
