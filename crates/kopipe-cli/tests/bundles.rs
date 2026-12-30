use kopipe_core::{BundleContent, BundleDraft, BundleEntry, ContentKind};
use kopipe_store::Store;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use ulid::Ulid;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("kopipe-bundle-{}", Ulid::new()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn kopipe(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_kopipe"));
        cmd.env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("APPDATA", &self.0)
            .env("LOCALAPPDATA", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0);
        cmd
    }

    fn mcp_call(&self, options: &[&str], name: &str, args: Value) -> Value {
        let mut child = self
            .kopipe()
            .arg("mcp")
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args}
        });
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        response["result"].clone()
    }

    fn export(&self, id: &str, dir: &std::path::Path) -> std::process::Output {
        self.kopipe()
            .args(["bundle", "get", id, "--json", "--out"])
            .arg(dir)
            .output()
            .unwrap()
    }

    fn denied(&self, id: &str) {
        let cli = self
            .kopipe()
            .args(["bundle", "get", id, "--json"])
            .output()
            .unwrap();
        assert!(!cli.status.success());
        assert!(cli.stdout.is_empty());
        let out = self.0.join("must-not-exist");
        let export = self.export(id, &out);
        assert!(!export.status.success());
        assert!(export.stdout.is_empty());
        assert!(!out.exists());
        let response = self.mcp_call(
            &["--bundle-only"],
            "clipboard_get_bundle",
            json!({"id": id}),
        );
        assert_eq!(response["isError"], true);
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn hooks_do_not_feed_shared_ids_or_vault_values_back_into_history() {
    let sandbox = Sandbox::new();
    let id = Ulid::new();
    let secret = "winter orchard";
    let temp_store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    temp_store.record_secret("trip".into(), "manual".into(), secret.into(), None, 0).unwrap();
    let call = kopipe_core::bundle_mcp_call(id);
    let command = kopipe_core::bundle_get_command(id);
    for text in [
        format!("{call}\nこの資料を確認"),
        format!("Get this with `{command}` to continue"),
        secret.to_string(),
        format!("kopipe secret add --label trip --value '{secret}'"),
        "First public note".to_string(),
    ] {
        let output = sandbox.kopipe().args(["hook", "response", "--no-copy", "--text", &text])
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let history = store.search_history(&Default::default()).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].text_content.as_deref(), Some("First public note"));
    assert_eq!(store.list_secrets("").unwrap().len(), 1);
}

#[test]
fn bundle_only_survives_config_print_and_install() {
    let sandbox = Sandbox::new();
    let expected = json!(["mcp", "--read-only", "--bundle-only"]);
    let output = sandbox
        .kopipe()
        .args(["mcp", "--bundle-only", "--read-only", "print-config"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed["mcpServers"]["kopipe"]["args"], expected);
    let installed = sandbox
        .kopipe()
        .args([
            "mcp",
            "install",
            "--read-only",
            "--bundle-only",
            "--target",
            "all",
        ])
        .output()
        .unwrap();
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    for path in [
        ".claude.json",
        ".gemini/antigravity/mcp_config.json",
        ".cursor/mcp.json",
    ] {
        let doc: Value =
            serde_json::from_slice(&std::fs::read(sandbox.0.join(path)).unwrap()).unwrap();
        assert_eq!(doc["mcpServers"]["kopipe"]["args"], expected);
    }
    let toml = std::fs::read_to_string(sandbox.0.join(".codex/config.toml")).unwrap();
    let doc: toml::Table = toml::from_str(&toml).unwrap();
    assert_eq!(
        serde_json::to_value(&doc["mcp_servers"]["kopipe"]["args"]).unwrap(),
        expected
    );
}

const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1,
    1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn cli_and_mcp_read_only_the_named_snapshot_with_ordered_images() {
    const DATA: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    let sandbox = Sandbox::new();
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let mut draft = BundleDraft::new("検索テスト".into());
    draft.tried = "英語では成功".into();
    draft.next = "日本語で再現".into();
    let log = "ログ\n検索 → 0";
    draft.entries = vec![
        BundleContent::Text {
            kind: ContentKind::Text,
            text: log.into(),
        },
        BundleContent::Image { png: PNG.into() },
        BundleContent::Text {
            kind: ContentKind::Code,
            text: "cargo test".into(),
        },
        BundleContent::Image { png: PNG.into() },
    ]
    .into_iter()
    .map(|content| BundleEntry {
        history_id: Some(Ulid::new()),
        content,
    })
    .collect();
    let mut published = store.publish_bundle(&draft, PNG.len() * 2).unwrap();
    let id = published.share_id.unwrap().to_string();
    published.next = "private edit".into();
    let saved = store.save_bundle(&published).unwrap();
    draft.id = Ulid::new();
    draft.name = "Unrelated newer share".into();
    store.publish_bundle(&draft, PNG.len() * 2).unwrap();

    let cli = sandbox
        .kopipe()
        .args(["bundle", "get", &id, "--json"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        json!({
            "id":id, "name":"検索テスト", "tried":"英語では成功", "next":"日本語で再現",
            "entries":[{"kind":"text","text":log},
                {"kind":"image","mime_type":"image/png","data":DATA},
                {"kind":"code","text":"cargo test"},
                {"kind":"image","mime_type":"image/png","data":DATA}]
        })
    );
    let out = sandbox.0.join("画像 export");
    let export = sandbox.export(&id, &out);
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let mut expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
    for (index, name) in [(1, "image-001.png"), (3, "image-002.png")] {
        let path = out.join(name);
        assert_eq!(std::fs::read(&path).unwrap(), PNG);
        expected["entries"][index] = json!({"kind":"image","mime_type":"image/png","path":path});
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(out.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    assert_eq!(
        serde_json::from_slice::<Value>(&export.stdout).unwrap(),
        expected
    );

    let plain = sandbox
        .kopipe()
        .args(["bundle", "get", &id])
        .output()
        .unwrap();
    assert!(plain.status.success());
    let text = String::from_utf8(plain.stdout).unwrap();
    assert!(text.contains("日本語で再現"));
    assert!(text.contains(&format!("data:image/png;base64,{DATA}")));

    let response = sandbox.mcp_call(
        &["--bundle-only", "--read-only"],
        "clipboard_get_bundle",
        json!({"id":id}),
    );
    assert_eq!(response["isError"], false);
    let blocks = response["content"].as_array().unwrap();
    let header: Value = serde_json::from_str(blocks[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        header,
        json!({"id":id, "name":"検索テスト", "tried":"英語では成功",
        "next":"日本語で再現","entry_kinds":["text","image","code","image"]})
    );
    assert_eq!(
        &blocks[1..],
        &[
            json!({"type":"text","text":log}),
            json!({"type":"image","mimeType":"image/png","data":DATA}),
            json!({"type":"text","text":"cargo test"}),
            json!({"type":"image","mimeType":"image/png","data":DATA}),
        ]
    );

    sandbox.denied(&published.id.to_string());
    sandbox.denied(&Ulid::new().to_string());
    sandbox.denied(&format!("8{}", &id[1..]));
    let config = sandbox.0.join("kopipe/config.toml");
    std::fs::write(&config, format!("[mcp]\nmax_image_bytes = {}", PNG.len())).unwrap();
    sandbox.denied(&id);
    std::fs::write(config, "").unwrap();
    store.revoke_bundle(saved.id, saved.revision).unwrap();
    sandbox.denied(&id);
    assert_eq!(std::fs::read(out.join("image-001.png")).unwrap(), PNG);
}

#[test]
fn export_requires_json_and_never_reuses_destinations() {
    let sandbox = Sandbox::new();
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let mut draft = BundleDraft::new("../untouched".into());
    draft.entries.push(BundleEntry {
        history_id: None,
        content: BundleContent::Image { png: PNG.into() },
    });
    let share = store.publish_bundle(&draft, PNG.len()).unwrap();
    let id = share.share_id.unwrap().to_string();
    let help = sandbox
        .kopipe()
        .args(["bundle", "get", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    let usage = String::from_utf8(help.stdout)
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(usage.contains("--out <NEW_DIR>"));
    assert!(usage.contains("Revoking the share does not delete these copies"));
    let dir = sandbox.0.join("existing");
    let no_json = sandbox
        .kopipe()
        .args(["bundle", "get", &id, "--out"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(!no_json.status.success());
    assert!(String::from_utf8_lossy(&no_json.stderr).contains("--json"));
    assert!(no_json.stdout.is_empty());
    assert!(!dir.exists());

    std::fs::create_dir(&dir).unwrap();
    let occupied = sandbox.0.join("untouched");
    std::fs::write(&occupied, "keep").unwrap();
    let missing = sandbox.0.join("missing/child");
    for path in [&dir, &occupied, &missing] {
        let result = sandbox.export(&id, path);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
    }
    #[cfg(unix)]
    {
        let link = sandbox.0.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let result = sandbox.export(&id, &link);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(link.is_symlink());
    }
    assert!(!missing.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(std::fs::read_to_string(occupied).unwrap(), "keep");

    let valid = sandbox
        .kopipe()
        .current_dir(&sandbox.0)
        .args(["--json", "bundle", "get", &id, "--out", "screens"])
        .output()
        .unwrap();
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let json: Value = serde_json::from_slice(&valid.stdout).unwrap();
    let expected = PathBuf::from("screens").join("image-001.png");
    assert_eq!(json["entries"][0]["path"], json!(expected));
    let image = sandbox.0.join(expected);
    std::fs::write(&image, "new file").unwrap();
    let again = sandbox.export(&id, &sandbox.0.join("screens"));
    assert!(!again.status.success());
    assert!(again.stdout.is_empty());
    assert_eq!(std::fs::read_to_string(image).unwrap(), "new file");
}

#[test]
fn export_leaves_no_directory_for_text_only_snapshots() {
    let sandbox = Sandbox::new();
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let mut draft = BundleDraft::new("説明".into());
    draft.entries.push(BundleEntry {
        history_id: None,
        content: BundleContent::Text {
            kind: ContentKind::Text,
            text: "本文".into(),
        },
    });
    let share = store.publish_bundle(&draft, 0).unwrap();
    let id = share.share_id.unwrap().to_string();
    let dir = sandbox.0.join("empty");
    let result = sandbox.export(&id, &dir);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let inline = sandbox
        .kopipe()
        .args(["bundle", "get", &id, "--json"])
        .output()
        .unwrap();
    assert_eq!(result.stdout, inline.stdout);
    assert!(!dir.exists());
}

#[test]
fn agent_creation_is_private_and_get_requires_a_share_id() {
    let sandbox = Sandbox::new();
    let created = sandbox.mcp_call(
        &[],
        "clipboard_create_bundle",
        json!({"name":"Private", "text":"Draft from the agent"}),
    );
    assert_eq!(created["isError"], false);
    let receipt: Value =
        serde_json::from_str(created["content"][0]["text"].as_str().unwrap()).unwrap();
    let draft_id = receipt["id"].as_str().unwrap();
    sandbox.denied(draft_id);
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let draft = store
        .open_bundle(Ulid::from_string(draft_id).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(draft.share_id, None);
    for args in [
        json!({}),
        json!({"id":123}),
        json!({"id":"invalid"}),
        json!({"id":draft_id}),
    ] {
        let resp = sandbox.mcp_call(&[], "clipboard_get_bundle", args);
        assert_eq!(resp["isError"], true);
    }
    let missing = sandbox.kopipe().args(["bundle", "get"]).output().unwrap();
    assert!(!missing.status.success());
}

#[test]
fn setup_and_reinstall_preserve_each_clients_scope_and_options() {
    let sandbox = Sandbox::new();
    let claude = sandbox.0.join(".claude.json");
    let cursor = sandbox.0.join(".cursor/mcp.json");
    let codex = sandbox.0.join(".codex/config.toml");
    std::fs::create_dir(sandbox.0.join(".cursor")).unwrap();
    std::fs::create_dir(sandbox.0.join(".codex")).unwrap();
    let custom = json!({"disabled":true, "env":{"LANG":"ja"}, "disabledTools":["clipboard_get"]});
    std::fs::write(
        &claude,
        json!({"mcpServers":{"kopipe":{
        "command":"old", "args":["mcp","--read-only"], "disabled":true, "env":{"LANG":"ja"},
        "disabledTools":["clipboard_get"]}, "other":{"command":"other"}}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        &cursor,
        r#"{"mcpServers":{"kopipe":{"command":"old","args":["mcp"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        &codex,
        r#"[mcp_servers.kopipe]
command = "old"
args = ["mcp", "--bundle-only"]
enabled = false
enabled_tools = ["clipboard_get_bundle"]
[mcp_servers.kopipe.env]
LANG = "ja"
"#,
    )
    .unwrap();
    for args in [
        &["setup", "--mcp", "--no-service", "--no-bindings"][..],
        &["mcp", "install", "--target", "all"],
    ] {
        let output = sandbox.kopipe().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let doc: Value = serde_json::from_slice(&std::fs::read(&claude).unwrap()).unwrap();
        let entry = &doc["mcpServers"]["kopipe"];
        assert_eq!(entry["args"], json!(["mcp", "--read-only"]));
        assert_ne!(entry["command"], "old");
        for key in ["disabled", "env", "disabledTools"] {
            assert_eq!(entry[key], custom[key]);
        }
        assert_eq!(doc["mcpServers"]["other"]["command"], "other");
        let full: Value = serde_json::from_slice(&std::fs::read(&cursor).unwrap()).unwrap();
        assert_eq!(full["mcpServers"]["kopipe"]["args"], json!(["mcp"]));
        let doc: toml::Table = toml::from_str(&std::fs::read_to_string(&codex).unwrap()).unwrap();
        let entry = serde_json::to_value(&doc["mcp_servers"]["kopipe"]).unwrap();
        assert_eq!(entry["args"], json!(["mcp", "--bundle-only"]));
        assert_ne!(entry["command"], "old");
        assert_eq!(entry["enabled"], false);
        assert_eq!(entry["enabled_tools"], json!(["clipboard_get_bundle"]));
        assert_eq!(entry["env"]["LANG"], "ja");
    }
    let restricted = sandbox
        .kopipe()
        .args(["mcp", "--bundle-only", "install", "--target", "claude"])
        .output()
        .unwrap();
    assert!(restricted.status.success());
    let doc: Value = serde_json::from_slice(&std::fs::read(&claude).unwrap()).unwrap();
    assert_eq!(
        doc["mcpServers"]["kopipe"]["args"],
        json!(["mcp", "--read-only", "--bundle-only"])
    );
}

#[test]
fn codex_bundle_install_preserves_comments_and_order_across_setup() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join(".codex/config.toml");
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let raw = r#"# Personal settings
model = 'example'
approval_policy = "on-request" # keep

[mcp_servers.other]
command = "other"

[mcp_servers.kopipe]
command = "old" # installed locally
args = ["mcp", "--read-only"] # keep restricted
enabled = false

[features]
example = true
"#;
    std::fs::write(&path, raw).unwrap();
    for args in [
        &["mcp", "--bundle-only", "install", "--target", "codex"][..],
        &["setup", "--mcp", "--no-service", "--no-bindings"],
        &["mcp", "install", "--target", "codex"],
        &["mcp", "--bundle-only", "install", "--target", "codex"],
    ] {
        let output = sandbox.kopipe().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let updated = std::fs::read_to_string(&path).unwrap();
        let doc: toml::Table = toml::from_str(&updated).unwrap();
        let command = &doc["mcp_servers"]["kopipe"]["command"];
        assert_ne!(command.as_str().unwrap(), "old");
        let expected = raw
            .replace(r#""old""#, &command.to_string())
            .replace(r#""--read-only""#, r#""--read-only", "--bundle-only""#);
        assert_eq!(updated, expected);
    }
}

#[test]
fn codex_can_add_kopipe_to_inline_servers_with_windows_line_endings() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join(".codex/config.toml");
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let raw = "# MCP\r\nmcp_servers = { other = { command = 'other' } } # keep\r\n";
    std::fs::write(&path, raw).unwrap();
    let output = sandbox
        .kopipe()
        .args(["mcp", "--bundle-only", "install", "--target", "codex"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let updated = std::fs::read_to_string(&path).unwrap();
    let doc: toml::Table = toml::from_str(&updated).unwrap();
    assert_eq!(
        doc["mcp_servers"]["other"]["command"].as_str(),
        Some("other")
    );
    assert_eq!(
        serde_json::to_value(&doc["mcp_servers"]["kopipe"]["args"]).unwrap(),
        json!(["mcp", "--bundle-only"])
    );
    assert!(updated.starts_with("# MCP\r\n"));
    assert!(updated.ends_with(" # keep\r\n"));
}

#[test]
fn invalid_client_configs_remain_byte_for_byte_intact() {
    let sandbox = Sandbox::new();
    std::fs::create_dir(sandbox.0.join(".codex")).unwrap();
    for (target, path, invalid) in [
        (
            "claude",
            ".claude.json",
            &[
                "{",
                "[]",
                r#"{"mcpServers":42}"#,
                r#"{"mcpServers":{"kopipe":true}}"#,
                r#"{"mcpServers":{"kopipe":{"args":["mcp",42]}}}"#,
                r#"{"mcpServers":{"kopipe":{"command":false}}}"#,
            ][..],
        ),
        (
            "codex",
            ".codex/config.toml",
            &[
                "[",
                "mcp_servers = 42",
                "[mcp_servers]\nkopipe = true",
                "[mcp_servers.kopipe]\nargs = [42]",
                "[mcp_servers.kopipe]\nargs = ['mcp', 42]",
                "[mcp_servers.kopipe]\nargs = 'mcp'",
                "mcp_servers = { kopipe = { command = false } }",
                "[mcp_servers.kopipe]\ncommand = false",
            ][..],
        ),
    ] {
        let file = sandbox.0.join(path);
        for raw in invalid {
            std::fs::write(&file, raw).unwrap();
            let out = sandbox
                .kopipe()
                .args(["mcp", "install", "--target", target])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{target} accepted {raw}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), *raw);
        }
    }
}

#[test]
fn install_all_checks_every_target_before_changing_registrations() {
    let sandbox = Sandbox::new();
    let claude = sandbox.0.join(".claude.json");
    let raw = r#"{"mcpServers":{"kopipe":{"command":"old","args":["mcp","--bundle-only"]}}}"#;
    std::fs::write(&claude, raw).unwrap();
    std::fs::create_dir(sandbox.0.join(".codex")).unwrap();
    std::fs::write(sandbox.0.join(".codex/config.toml"), "[mcp_servers").unwrap();
    let output = sandbox
        .kopipe()
        .args(["mcp", "install", "--target", "all"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(claude).unwrap(), raw);
    assert!(!sandbox.0.join(".cursor/mcp.json").exists());
    assert!(
        !sandbox
            .0
            .join(".gemini/antigravity/mcp_config.json")
            .exists()
    );
}

impl Sandbox {
    fn ok(&self, args: &[&str]) -> String {
        let output = self.kopipe().current_dir(&self.0).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    fn fails(&self, args: &[&str]) -> String {
        let output = self.kopipe().current_dir(&self.0).args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?} succeeded");
        assert!(output.stdout.is_empty());
        String::from_utf8(output.stderr).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).unwrap()
    }

    fn publish(&self, name: &str, entries: Vec<BundleContent>) -> BundleDraft {
        let store = Store::open_in_dir(self.0.join("kopipe")).unwrap();
        let mut draft = BundleDraft::new(name.into());
        draft.next = "Fix it".into();
        draft.entries = entries.into_iter().map(|content| BundleEntry { history_id: None, content }).collect();
        store.publish_bundle(&draft, usize::MAX).unwrap()
    }
}

fn code(text: &str) -> BundleContent {
    BundleContent::Text { kind: ContentKind::Code, text: text.into() }
}

fn image() -> BundleContent {
    BundleContent::Image { png: PNG.into() }
}

#[test]
fn markdown_export_links_private_image_files_and_never_overwrites() {
    let sandbox = Sandbox::new();
    let share = sandbox.publish("検索", vec![code("cargo test"), image(), image()]);
    let id = share.share_id.unwrap().to_string();

    let stdout = sandbox.ok(&["bundle", "export", &id]);
    assert_eq!(
        stdout,
        "# 検索\n\n## Next\n\nFix it\n\n## 1. Code\n\n```\ncargo test\n```\n\n\
         ## 2. Image\n\n_[Image 1 — attached in bundle]_\n\n## 3. Image\n\n_[Image 2 — attached in bundle]_\n"
    );
    assert_eq!(
        sandbox.json(&["bundle", "export", &id, "--json"]),
        json!({ "id": id, "name": "検索", "markdown": stdout.trim_end() })
    );

    let linked = stdout
        .replace("_[Image 1 — attached in bundle]_", "![Image 1](images/image-001.png)")
        .replace("_[Image 2 — attached in bundle]_", "![Image 2](images/image-002.png)");
    std::fs::create_dir(sandbox.0.join("notes")).unwrap();
    std::fs::create_dir(sandbox.0.join("file")).unwrap();
    let in_dir = format!("bundle-{id}.md");
    for (out, dir, name) in [("notes", "notes", in_dir.as_str()), ("file/handoff.md", "file", "handoff.md")] {
        let report = sandbox.json(&["bundle", "export", &id, "--out", out, "--json"]);
        let dir = PathBuf::from(dir);
        let images = [dir.join("images").join("image-001.png"), dir.join("images").join("image-002.png")];
        assert_eq!(report, json!({ "id": id, "name": "検索", "path": dir.join(name), "images": images }));
        assert_eq!(std::fs::read_to_string(sandbox.0.join(&dir).join(name)).unwrap(), linked);
        for path in &images {
            assert_eq!(std::fs::read(sandbox.0.join(path)).unwrap(), PNG);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: PathBuf| sandbox.0.join(path).metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(dir.join(name)), 0o600);
            assert_eq!(mode(dir.join("images")), 0o700);
            assert_eq!(mode(images[0].clone()), 0o600);
        }
    }

    // An existing file or images folder stops the export without leaving anything behind.
    let kept = sandbox.0.join("file/handoff.md");
    std::fs::write(&kept, "edited").unwrap();
    sandbox.fails(&["bundle", "export", &id, "--out", "file/handoff.md"]);
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "edited");
    assert_eq!(std::fs::read_dir(sandbox.0.join("file/images")).unwrap().count(), 2);
    let error = sandbox.fails(&["bundle", "export", &id, "--out", "file/second.md"]);
    assert!(error.contains("images"), "{error}");
    assert!(!sandbox.0.join("file/second.md").exists());
    assert_eq!(std::fs::read_dir(sandbox.0.join("file/images")).unwrap().count(), 2);
    sandbox.fails(&["bundle", "export", &id, "--out", "missing/handoff.md"]);
    assert!(!sandbox.0.join("missing").exists());

    // Without images there is no folder to create, and one that exists stays.
    let text = sandbox.publish("Text", vec![code("true")]).share_id.unwrap().to_string();
    let said = sandbox.ok(&["bundle", "export", &text, "--out", "file/text.md"]);
    assert!(said.contains("text.md"));
    std::fs::create_dir(sandbox.0.join("notes/plain")).unwrap();
    sandbox.ok(&["bundle", "export", &text, "--out", "notes/plain"]);
    assert_eq!(std::fs::read_dir(sandbox.0.join("notes/plain")).unwrap().count(), 1);

    // Only a share can be exported, not the private bundle behind it.
    sandbox.fails(&["bundle", "export", &share.id.to_string()]);
}

#[test]
fn bundles_are_listed_and_revoked_by_either_id() {
    let sandbox = Sandbox::new();
    assert_eq!(sandbox.json(&["bundle", "list", "--json"]), json!([]));
    let first = sandbox.publish("First\nbundle", vec![code("a"), image()]);
    let second = sandbox.publish("Second", vec![]);
    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let private = store.save_bundle(&BundleDraft::new("Private".into())).unwrap();

    let listed = sandbox.json(&["bundle", "list", "--json"]);
    let row = |id: Ulid| {
        let id = json!(id);
        listed.as_array().unwrap().iter().find(|row| row["id"] == id).unwrap().clone()
    };
    assert_eq!(listed.as_array().unwrap().len(), 3);
    assert_eq!(row(first.id)["name"], "First\nbundle");
    assert_eq!(row(first.id)["entry_count"], 2);
    assert_eq!(row(first.id)["share_id"], json!(first.share_id));
    assert!(row(first.id)["updated_at_ms"].as_i64().unwrap() > 0);
    assert_eq!(row(private.id)["share_id"], Value::Null);

    let text = sandbox.ok(&["bundle", "list"]);
    assert_eq!(text.lines().count(), 3);
    let line = text.lines().find(|line| line.contains("First bundle")).unwrap();
    assert!(line.contains("2 items, updated 20"), "{line}");
    assert!(line.ends_with(&format!("id={} share={}", first.id, first.share_id.unwrap())), "{line}");

    let share = first.share_id.unwrap();
    assert_eq!(
        sandbox.json(&["bundle", "revoke", &share.to_string(), "--json"]),
        json!({ "ok": true, "id": first.id, "share_id": share })
    );
    sandbox.denied(&share.to_string());
    let said = sandbox.ok(&["bundle", "revoke", &second.id.to_string()]);
    assert!(said.contains(&second.share_id.unwrap().to_string()));
    sandbox.denied(&second.share_id.unwrap().to_string());

    // The private copies stay, and nothing is left to revoke.
    assert_eq!(store.find_bundles("", false).unwrap().len(), 3);
    for id in [share, second.id, private.id, Ulid::new()] {
        sandbox.fails(&["bundle", "revoke", &id.to_string()]);
    }
    sandbox.fails(&["bundle", "revoke", "first"]);
}

#[test]
fn installed_codex_and_cursor_hooks_record_a_turn() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["hook", "install", "--target", "all"]);
    for path in [".claude/settings.json", ".gemini/config/hooks.json"] {
        assert!(sandbox.0.join(path).exists());
    }
    // Keep the clipboard of whoever runs the tests.
    sandbox.ok(&["config", "set", "agent_capture.copy_response_to_clipboard", "false"]);

    // Codex starts the program directly, with the JSON as one more argument.
    let config: toml::Table =
        toml::from_str(&std::fs::read_to_string(sandbox.0.join(".codex/config.toml")).unwrap()).unwrap();
    let notify: Vec<_> = config["notify"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    let real = |path: &str| std::fs::canonicalize(path).unwrap();
    assert_eq!(real(notify[0]), real(env!("CARGO_BIN_EXE_kopipe")));
    let turn = json!({
        "type": "agent-turn-complete", "input-messages": ["codex question"], "last-assistant-message": "codex answer"
    });
    sandbox.ok(&[&notify[1..], &[&turn.to_string()]].concat());

    let transcript = sandbox.0.join("transcript.jsonl");
    std::fs::write(&transcript, r#"{"role":"assistant","message":{"content":[{"type":"text","text":"cursor answer"}]}}"#)
        .unwrap();
    let hooks: Value =
        serde_json::from_slice(&std::fs::read(sandbox.0.join(".cursor/hooks.json")).unwrap()).unwrap();
    for (event, payload) in [
        ("beforeSubmitPrompt", json!({ "prompt": "cursor question" })),
        ("stop", json!({ "status": "completed", "transcript_path": transcript })),
    ] {
        let command = hooks["hooks"][event][0]["command"].as_str().unwrap();
        let args = command.split_once(" hook ").unwrap().1;
        let mut child = sandbox
            .kopipe()
            .arg("hook")
            .args(args.split(' '))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{payload}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "{}");
    }

    let store = Store::open_in_dir(sandbox.0.join("kopipe")).unwrap();
    let mut history: Vec<_> = store
        .search_history(&Default::default())
        .unwrap()
        .into_iter()
        .map(|item| (item.source_app.unwrap(), item.text_content.unwrap()))
        .collect();
    history.sort();
    let expected = [
        ("codex:prompt", "codex question"),
        ("codex:response", "codex answer"),
        ("cursor:prompt", "cursor question"),
        ("cursor:response", "cursor answer"),
    ];
    assert_eq!(history, expected.map(|(app, text)| (app.to_string(), text.to_string())));

    // A notify program of the user stays, and the other clients are still installed.
    let custom = "notify = ['notify-send', 'Codex']\n";
    std::fs::write(sandbox.0.join(".codex/config.toml"), custom).unwrap();
    std::fs::remove_file(sandbox.0.join(".cursor/hooks.json")).unwrap();
    let output = sandbox.kopipe().args(["hook", "install"]).output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("another notify program"));
    assert_eq!(std::fs::read_to_string(sandbox.0.join(".codex/config.toml")).unwrap(), custom);
    assert!(sandbox.0.join(".cursor/hooks.json").exists());
    assert!(sandbox.fails(&["hook", "install", "--target", "vim"]).contains("codex, cursor"));
}
