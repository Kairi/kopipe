use kopipe_store::Store;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Output};
use ulid::Ulid;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(Ulid::new().to_string());
        std::fs::create_dir_all(dir.join("kopipe")).unwrap();
        Self(dir)
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_kopipe"));
        for key in [
            "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
            "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR",
        ] {
            cmd.env(key, &self.0);
        }
        cmd.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY");
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn hooks_capture_nothing_while_the_config_is_broken() {
    let home = Sandbox::new();
    let config = home.0.join("kopipe/config.toml");
    let hook = ["hook", "response", "--no-copy", "--text", "First note"];
    for (raw, count) in [("[agent_capture]\nenabled = fals", 0), ("", 1)] {
        std::fs::write(&config, raw).unwrap();
        let output = home.run(&hook);
        assert!(output.status.success());
        assert_eq!(output.stdout, b"{}\n");
        let store = Store::open_in_dir(home.0.join("kopipe")).unwrap();
        assert_eq!(store.history_count().unwrap(), count);
    }
}

#[test]
fn hook_install_keeps_unreadable_settings_intact() {
    let home = Sandbox::new();
    for (target, path, invalid) in [
        (
            "claude",
            ".claude/settings.json",
            &["{\"model\":\"x\",}", "[]", r#"{"hooks":[]}"#, r#"{"hooks":{"Stop":{}}}"#][..],
        ),
        ("antigravity", ".gemini/config/hooks.json", &["{ // note", "[]"]),
    ] {
        let file = home.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for raw in invalid {
            std::fs::write(&file, raw).unwrap();
            let output = home.run(&["hook", "install", "--target", target]);
            assert!(!output.status.success(), "{target} accepted {raw}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), *raw);
        }
    }
}

#[test]
fn hook_reinstall_replaces_only_kopipe_commands() {
    let home = Sandbox::new();
    let file = home.0.join(".claude/settings.json");
    std::fs::create_dir(file.parent().unwrap()).unwrap();
    let other = json!({"type": "command", "command": "notify"});
    let old = |exe: &str| json!({"type": "command", "command": format!("{exe} hook response --agent claude")});
    std::fs::write(
        &file,
        json!({"model": "x", "hooks": {"Stop": [
            {"hooks": [old(r"C:\kopipe.exe"), other]},
            {"hooks": [old("\"/my dir/kopipe\"")]},
        ]}})
        .to_string(),
    )
    .unwrap();
    for _ in 0..2 {
        assert!(home.run(&["hook", "install"]).status.success());
        let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(doc["model"], "x");
        let stop = doc["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "{doc}");
        assert_eq!(stop[0], json!({"hooks": [other]}));
        assert_eq!(doc["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 1);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn daemon_with_a_broken_config_stays_paused_until_it_is_reloaded() {
    struct Daemon(std::process::Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let home = Sandbox::new();
    let config = home.0.join("kopipe/config.toml");
    std::fs::write(&config, "[privacy").unwrap();
    let _daemon = Daemon(home.command().arg("daemon").spawn().unwrap());
    let status = || {
        serde_json::from_slice::<Value>(&home.run(&["status", "--json"]).stdout).unwrap()
    };
    for _ in 0..100 {
        if status()["running"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(status()["paused"], true);
    let resume = home.run(&["resume"]);
    assert!(!resume.status.success());
    assert!(String::from_utf8_lossy(&resume.stderr).contains("config.toml"));
    assert!(!home.run(&["config", "reload"]).status.success());
    assert_eq!(status()["paused"], true);

    std::fs::write(&config, "").unwrap();
    assert!(home.run(&["config", "reload"]).status.success());
    assert_eq!(status()["paused"], false);
}

#[test]
fn a_broken_config_keeps_history_readable_but_locks_keys_and_is_not_replaced() {
    let home = Sandbox::new();
    let dir = home.0.join("kopipe");
    Store::open_in_dir(&dir)
        .unwrap()
        .record_history(kopipe_core::NewHistoryEntry::text("a", "b", "still here".into()))
        .unwrap();
    let raw = "[privacy]\nvault_key_storage = 'keyring'\nexcluded_apps = ['x']\n[sync]\nenabled = tru";
    std::fs::write(dir.join("config.toml"), raw).unwrap();

    let found = home.run(&["search", "still here", "--json"]);
    assert!(String::from_utf8_lossy(&found.stdout).contains("still here"));
    for args in [
        &["secret", "add", "--label", "l", "--value", "v"][..],
        &["secret", "migrate-key", "--to", "file"],
        &["sync", "init", "--hub"],
        &["sync", "key", "generate"],
    ] {
        assert!(!home.run(args).status.success(), "{args:?} accepted a broken config");
    }
    assert_eq!(std::fs::read_to_string(dir.join("config.toml")).unwrap(), raw);
    assert!(!dir.join("vault.key").exists() && !dir.join("sync.key").exists());
}
