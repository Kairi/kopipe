use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, KopipeConfig, NewHistoryEntry, contains_secret,
};
use kopipe_ipc::{IpcRequest, write_clipboard_or_local};
use kopipe_platform::PlatformClipboardBackend;
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    Prompt,
    Response,
}

impl HookKind {
    fn suffix(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Response => "response",
        }
    }
}

pub fn handle_hook_event(
    sock: &Path,
    kind: HookKind,
    agent: &str,
    explicit_text: Option<String>,
    force_copy: Option<bool>,
) -> Result<()> {
    // Defaults would ignore a capture opt-out and the user's secret patterns.
    let cfg = match KopipeConfig::load() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!("skipped agent capture: {err:#}");
            print_empty_hook_ack();
            return Ok(());
        }
    };
    if !cfg.agent_capture.enabled {
        print_empty_hook_ack();
        return Ok(());
    }

    let raw_input = match explicit_text {
        Some(t) => t,
        None => {
            let mut buf = String::new();
            let _ = std::io::stdin().read_to_string(&mut buf);
            buf
        }
    };

    // Codex runs its notify program once per turn, with the prompt and the response together.
    let kinds: &[HookKind] = if kind == HookKind::Response && is_codex_turn(&raw_input) {
        &[HookKind::Prompt, HookKind::Response]
    } else {
        &[kind]
    };
    for &kind in kinds {
        capture(sock, &cfg, kind, agent, &raw_input, force_copy)?;
    }
    print_empty_hook_ack();
    Ok(())
}

fn capture(
    sock: &Path,
    cfg: &KopipeConfig,
    kind: HookKind,
    agent: &str,
    raw_input: &str,
    force_copy: Option<bool>,
) -> Result<()> {
    let wanted = match kind {
        HookKind::Prompt => cfg.agent_capture.capture_prompts,
        HookKind::Response => cfg.agent_capture.capture_responses,
    };
    if !wanted {
        return Ok(());
    }

    let Some(extracted) = extract_text_from_hook_payload(raw_input, kind) else {
        return Ok(());
    };
    let text = match kind {
        HookKind::Prompt => kopipe_core::clean_agent_prompt_text(&extracted),
        HookKind::Response => extracted.trim().to_string(),
    };
    if text.is_empty()
        || kopipe_core::contains_bundle_reference(&text)
        || kopipe_core::contains_private_command(&text)
    {
        return Ok(());
    }

    // Never leak detected secrets from prompts/responses into normal history or live clipboard.
    if contains_secret(&text, &cfg.privacy) {
        return Ok(());
    }

    let copy_to_clipboard = force_copy.unwrap_or(match kind {
        HookKind::Prompt => cfg.agent_capture.copy_prompt_to_clipboard,
        HookKind::Response => cfg.agent_capture.copy_response_to_clipboard,
    });

    let source_app = format!("{agent}:{}", kind.suffix());
    if cfg.is_app_excluded(&source_app) {
        return Ok(());
    }

    let store = kopipe_store::Store::open_default()?;
    let entry = NewHistoryEntry::text(source_app.clone(), &source_app, text.clone());
    if store.has_active_secret_hash(&entry.content_hash, cfg.privacy.secret_detection)? {
        return Ok(());
    }

    if copy_to_clipboard {
        let req = IpcRequest::WriteClipboard {
            text: text.clone(),
            record: true,
            source_app: Some(source_app),
        };
        write_clipboard_or_local(sock, &req, || {
            store.record_history(entry)?;
            PlatformClipboardBackend.set_content(&ClipboardPayload::text(&text))
        })?;
    } else {
        // Record in kopipe history only, without overwriting the live OS clipboard.
        store.record_history(entry)?;
    }
    Ok(())
}

fn print_empty_hook_ack() {
    // Claude Code, Antigravity and Cursor accept `{}` on stdout as a clean no-op hook response.
    println!("{{}}");
}

const CODEX_TURN: &str = "agent-turn-complete";

fn is_codex_turn(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw).is_ok_and(|payload| payload["type"] == CODEX_TURN)
}

/// Parses hook JSON from Claude Code, Antigravity (including `transcriptPath`), Cursor and
/// Codex `notify`, or falls back to raw plain text.
pub fn extract_text_from_hook_payload(raw: &str, kind: HookKind) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(obj) = val.as_object()
    {
        // Antigravity PreInvocation fires on every model call within a turn;
        // only capture the prompt on invocationNum == 0 to avoid duplicate work.
        if kind == HookKind::Prompt
            && let Some(inv) = obj.get("invocationNum").and_then(|v| v.as_u64())
            && inv > 0
        {
            return None;
        }

        if obj.get("type").is_some_and(|event| event == CODEX_TURN) {
            let text = match kind {
                // The list can hold the earlier messages of the session too.
                HookKind::Prompt => obj.get("input-messages")?.as_array()?.last()?,
                HookKind::Response => obj.get("last-assistant-message")?,
            };
            return text.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
        }

        let direct_keys: &[&str] = match kind {
            HookKind::Prompt => &["prompt", "user_prompt", "message", "text"],
            HookKind::Response => &[
                "last_assistant_message",
                "response",
                "assistant_message",
                "message",
                "text",
            ],
        };
        for &k in direct_keys {
            if let Some(s) = obj.get(k).and_then(|v| v.as_str())
                && !s.trim().is_empty()
            {
                return Some(s.to_string());
            }
        }

        // Cursor also reports runs that stopped early. Their transcript can end with an older reply.
        if kind == HookKind::Response
            && matches!(obj.get("status").and_then(|v| v.as_str()), Some("aborted" | "error"))
        {
            return None;
        }

        let transcript_path = obj
            .get("transcript_path")
            .or_else(|| obj.get("transcriptPath"))
            .and_then(|v| v.as_str());
        if let Some(path) = transcript_path {
            return extract_latest_from_transcript(Path::new(path), kind);
        }

        return None;
    }

    // Plain text fallback
    Some(trimmed.to_string())
}

pub fn extract_latest_from_transcript(path: &Path, kind: HookKind) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines().rev() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if let Some(text) = extract_message_from_transcript_line(&v, kind) {
            return Some(text);
        }
    }
    None
}

fn extract_message_from_transcript_line(v: &Value, kind: HookKind) -> Option<String> {
    let want_user = kind == HookKind::Prompt;

    // Format A: Claude Code JSONL (`{ "type": "user"|"assistant", "message": { "role": ..., "content": ... } }`)
    // and Cursor JSONL (`{ "role": "user"|"assistant", "message": { "content": ... } }`)
    if let Some(msg) = v.get("message") {
        let role = msg
            .get("role")
            .or_else(|| v.get("role"))
            .or_else(|| v.get("type"))
            .and_then(|r| r.as_str())
            .unwrap_or("");
        let matches = if want_user {
            role == "user"
        } else {
            role == "assistant"
        };
        if matches && let Some(text) = extract_content_text(msg.get("content")?) {
            return Some(text);
        }
    }

    // Format B: Antigravity compact transcript JSONL (`{ "role": "user"|"model"|"assistant", "text"|"content": ... }`)
    if let Some(role) = v
        .get("role")
        .or_else(|| v.get("type"))
        .and_then(|r| r.as_str())
    {
        let r = role.to_ascii_lowercase();
        let matches = if want_user {
            r == "user" || r == "user_input"
        } else {
            r == "assistant" || r == "model" || r == "planner_response"
        };
        if matches {
            for field in ["text", "response", "content", "userInput", "prompt"] {
                if let Some(val) = v.get(field)
                    && let Some(text) = extract_content_text(val)
                {
                    return Some(text);
                }
            }
        }
    }

    // Format C: Antigravity step-based transcript (`userInput.items` / `plannerResponse.response`)
    if want_user {
        if let Some(ui) = v.get("userInput")
            && let Some(text) = ui
                .get("userResponse")
                .or_else(|| ui.get("items"))
                .and_then(extract_content_text)
        {
            return Some(text);
        }
    } else if let Some(pr) = v.get("plannerResponse")
        && let Some(text) = pr
            .get("modifiedResponse")
            .or_else(|| pr.get("response"))
            .and_then(extract_content_text)
    {
        return Some(text);
    }

    None
}

fn extract_content_text(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then_some(t.to_string())
        }
        Value::Array(arr) => {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|item| {
                    if let Some(s) = item.as_str() {
                        return Some(s.to_string());
                    }
                    if item.get("type").and_then(|t| t.as_str()) == Some("text")
                        || item.get("text").is_some()
                    {
                        return item
                            .get("text")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string());
                    }
                    None
                })
                .filter(|s| !s.trim().is_empty())
                .collect();
            (!parts.is_empty()).then_some(parts.join("\n"))
        }
        _ => None,
    }
}

pub fn install_agent_hooks(target: &str) -> Result<()> {
    let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
    let exe_raw = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "kopipe".to_string());
    let exe = if exe_raw.contains(char::is_whitespace) {
        format!("\"{exe_raw}\"")
    } else {
        exe_raw.clone()
    };

    let targets: Vec<&str> = if target.eq_ignore_ascii_case("all") {
        vec!["claude", "antigravity", "codex", "cursor"]
    } else {
        vec![target]
    };

    for t in targets {
        match t.to_ascii_lowercase().as_str() {
            "claude" => {
                let path = home.join(".claude/settings.json");
                install_claude_hooks(&path, &exe)?;
                println!("Installed kopipe hooks in Claude Code: {}", path.display());
            }
            "antigravity" | "agy" => {
                let path = home.join(".gemini/config/hooks.json");
                install_antigravity_hooks(&path, &exe)?;
                println!("Installed kopipe hooks in Antigravity: {}", path.display());
            }
            "codex" => {
                let path = home.join(".codex/config.toml");
                match install_codex_notify(&path, &exe_raw)? {
                    CodexNotifyInstall::Installed => {
                        println!("Installed kopipe hooks in Codex: {}", path.display());
                    }
                    CodexNotifyInstall::KeptExistingOther => {
                        eprintln!(
                            "[WARN] Codex already runs another notify program, so {} was left unchanged.\n\
                             To capture Codex too, make that program pass its JSON argument on to:\n  \
                             {exe} {} <JSON>",
                            path.display(),
                            CODEX_NOTIFY_ARGS.join(" ")
                        );
                    }
                }
            }
            "cursor" => {
                let path = home.join(".cursor/hooks.json");
                install_cursor_hooks(&path, &exe)?;
                println!("Installed kopipe hooks in Cursor: {}", path.display());
            }
            other => {
                anyhow::bail!(
                    "unknown hook target '{other}' (supported: claude, antigravity, codex, cursor, all)"
                );
            }
        }
    }
    Ok(())
}

fn read_hook_config(path: &Path) -> Result<Value> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(err) => return Err(err).with_context(|| format!("Read {}", path.display())),
    };
    serde_json::from_str(&raw)
        .ok()
        .filter(Value::is_object)
        .with_context(|| format!("Expected a JSON object in {}. File left unchanged", path.display()))
}

fn install_claude_hooks(path: &Path, exe: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut doc = read_hook_config(path)?;
    let hooks = doc
        .as_object_mut()
        .unwrap()
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("Expected a hooks object in {}", path.display()))?;

    upsert_claude_event(hooks, "UserPromptSubmit", exe, "hook prompt --agent claude")?;
    upsert_claude_event(hooks, "Stop", exe, "hook response --agent claude")?;

    fs::write(path, serde_json::to_string_pretty(&doc)? + "\n")?;
    Ok(())
}

fn upsert_claude_event(hooks: &mut serde_json::Map<String, Value>, event: &str, exe: &str, args: &str) -> Result<()> {
    let list = hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .with_context(|| format!("Expected an array for hooks.{event}"))?;
    // The executable can be quoted, renamed or kopipe.exe, so match only its arguments.
    for entry in list.iter_mut() {
        if let Some(commands) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
            commands.retain(|hook| !hook["command"].as_str().is_some_and(|cmd| cmd.ends_with(args)));
        }
    }
    list.retain(|entry| entry["hooks"].as_array().is_none_or(|commands| !commands.is_empty()));
    list.push(json!({
        "hooks": [
            {
                "type": "command",
                "command": format!("{exe} {args}")
            }
        ]
    }));
    Ok(())
}

fn install_antigravity_hooks(path: &Path, exe: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut doc = read_hook_config(path)?;
    doc.as_object_mut().unwrap().insert(
        "kopipe-capture".to_string(),
        json!({
            "enabled": true,
            "PreInvocation": [
                {
                    "type": "command",
                    "command": format!("{exe} hook prompt --agent agy"),
                    "timeout": 5
                }
            ],
            "Stop": [
                {
                    "type": "command",
                    "command": format!("{exe} hook response --agent agy"),
                    "timeout": 5
                }
            ]
        }),
    );
    fs::write(path, serde_json::to_string_pretty(&doc)? + "\n")?;
    Ok(())
}

fn install_cursor_hooks(path: &Path, exe: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut doc = read_hook_config(path)?;
    let root = doc.as_object_mut().unwrap();
    root.entry("version").or_insert_with(|| json!(1));
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("Expected a hooks object in {}", path.display()))?;

    for (event, args) in [
        ("beforeSubmitPrompt", "hook prompt --agent cursor"),
        ("stop", "hook response --agent cursor"),
    ] {
        let list = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .with_context(|| format!("Expected an array for hooks.{event}"))?;
        list.retain(|hook| !hook["command"].as_str().is_some_and(|cmd| cmd.ends_with(args)));
        list.push(json!({ "command": format!("{exe} {args}"), "timeout": 5 }));
    }

    fs::write(path, serde_json::to_string_pretty(&doc)? + "\n")?;
    Ok(())
}

/// Codex starts `notify` without a shell and appends the JSON, which becomes the value of `--text`.
const CODEX_NOTIFY_ARGS: [&str; 5] = ["hook", "response", "--agent", "codex", "--text"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodexNotifyInstall {
    Installed,
    KeptExistingOther,
}

fn install_codex_notify(path: &Path, exe: &str) -> Result<CodexNotifyInstall> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err).with_context(|| format!("Read {}", path.display())),
    };
    let mut doc = raw
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| anyhow::anyhow!("Invalid Codex configuration TOML in {}. File left unchanged", path.display()))?;
    match doc.get_mut("notify") {
        None => {
            let command: toml_edit::Array = std::iter::once(exe).chain(CODEX_NOTIFY_ARGS).collect();
            doc.insert("notify", toml_edit::value(command));
        }
        Some(item) => match item.as_array_mut() {
            Some(command) if command.iter().skip(1).take(2).filter_map(|v| v.as_str()).eq(["hook", "response"]) => {
                command.replace(0, exe);
            }
            _ => return Ok(CodexNotifyInstall::KeptExistingOther),
        },
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, crate::mcp::toml_with_line_endings_of(&raw, &doc))?;
    Ok(CodexNotifyInstall::Installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_claude_code_prompt_and_response() {
        let p = r#"{"prompt":"Explain Rust lifetimes","session_id":"abc"}"#;
        assert_eq!(
            extract_text_from_hook_payload(p, HookKind::Prompt).as_deref(),
            Some("Explain Rust lifetimes")
        );

        let r = r#"{"last_assistant_message":"Lifetimes ensure references stay valid."}"#;
        assert_eq!(
            extract_text_from_hook_payload(r, HookKind::Response).as_deref(),
            Some("Lifetimes ensure references stay valid.")
        );
    }

    #[test]
    fn skips_non_zero_antigravity_pre_invocation_and_parses_transcript() {
        let tmp = std::env::temp_dir().join(format!("kopipe-transcript-{}.jsonl", ulid::Ulid::new()));
        let content = concat!(
            r#"{"role":"user","text":"Build a clipboard manager"}"#,
            "\n",
            r#"{"role":"assistant","text":"Done! Built kopipe."}"#,
            "\n"
        );
        fs::write(&tmp, content).unwrap();

        let skip_payload = json!({
            "invocationNum": 2,
            "transcriptPath": tmp.to_string_lossy(),
        })
        .to_string();
        assert!(extract_text_from_hook_payload(&skip_payload, HookKind::Prompt).is_none());

        let first_payload = json!({
            "invocationNum": 0,
            "transcriptPath": tmp.to_string_lossy(),
        })
        .to_string();
        assert_eq!(
            extract_text_from_hook_payload(&first_payload, HookKind::Prompt).as_deref(),
            Some("Build a clipboard manager")
        );

        let stop_payload = json!({
            "transcriptPath": tmp.to_string_lossy(),
        })
        .to_string();
        assert_eq!(
            extract_text_from_hook_payload(&stop_payload, HookKind::Response).as_deref(),
            Some("Done! Built kopipe.")
        );

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn reads_the_current_prompt_and_response_of_a_codex_turn() {
        let turn = json!({
            "type": "agent-turn-complete", "thread-id": "t", "turn-id": "1", "cwd": "/tmp",
            "input-messages": ["First question", "Rename `foo` to `bar`"],
            "last-assistant-message": "Renamed."
        })
        .to_string();
        assert!(is_codex_turn(&turn));
        let extract = |kind| extract_text_from_hook_payload(&turn, kind);
        assert_eq!(extract(HookKind::Prompt).as_deref(), Some("Rename `foo` to `bar`"));
        assert_eq!(extract(HookKind::Response).as_deref(), Some("Renamed."));

        let empty = r#"{"type":"agent-turn-complete","input-messages":[],"last-assistant-message":null}"#;
        for kind in [HookKind::Prompt, HookKind::Response] {
            assert_eq!(extract_text_from_hook_payload(empty, kind), None);
        }
        assert!(!is_codex_turn(r#"{"prompt":"agent-turn-complete"}"#));
        assert!(!is_codex_turn("agent-turn-complete"));
    }

    #[test]
    fn reads_cursor_prompts_and_the_reply_from_its_transcript() {
        let prompt = json!({ "hook_event_name": "beforeSubmitPrompt", "prompt": "Add tests", "attachments": [] });
        assert_eq!(
            extract_text_from_hook_payload(&prompt.to_string(), HookKind::Prompt).as_deref(),
            Some("Add tests")
        );
        for key in ["response", "assistant_message"] {
            let payload = json!({ key: "Added." }).to_string();
            assert_eq!(extract_text_from_hook_payload(&payload, HookKind::Response).as_deref(), Some("Added."));
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript.jsonl");
        fs::write(&path, concat!(
            r#"{"role":"user","message":{"content":[{"type":"text","text":"Add tests"}]}}"#, "\n",
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"Added two tests."}]}}"#, "\n",
            r#"{"role":"assistant","message":{"content":[{"type":"tool_use","name":"Shell","input":{}}]}}"#, "\n",
            r#"{"type":"turn_ended","status":"completed"}"#, "\n",
        ))
        .unwrap();
        let stop = |status: &str| {
            let payload = json!({ "hook_event_name": "stop", "status": status, "loop_count": 0, "transcript_path": path });
            extract_text_from_hook_payload(&payload.to_string(), HookKind::Response)
        };
        assert_eq!(stop("completed").as_deref(), Some("Added two tests."));
        assert_eq!(stop("aborted"), None);
        assert_eq!(stop("error"), None);
    }

    #[test]
    fn cursor_install_keeps_other_hooks_and_replaces_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".cursor/hooks.json");
        install_cursor_hooks(&path, "/old/kopipe").unwrap();
        let read = || serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            read(),
            json!({ "version": 1, "hooks": {
                "beforeSubmitPrompt": [{ "command": "/old/kopipe hook prompt --agent cursor", "timeout": 5 }],
                "stop": [{ "command": "/old/kopipe hook response --agent cursor", "timeout": 5 }]
            } })
        );

        let mut doc = read();
        doc["version"] = json!(2);
        doc["note"] = json!("mine");
        doc["hooks"]["afterFileEdit"] = json!([{ "command": "./format.sh" }]);
        doc["hooks"]["stop"].as_array_mut().unwrap().insert(0, json!({ "command": "./audit.sh", "loop_limit": 10 }));
        fs::write(&path, doc.to_string()).unwrap();
        for _ in 0..2 {
            install_cursor_hooks(&path, "\"/new dir/kopipe\"").unwrap();
        }
        let doc = read();
        assert_eq!((&doc["version"], &doc["note"]), (&json!(2), &json!("mine")));
        assert_eq!(doc["hooks"]["afterFileEdit"], json!([{ "command": "./format.sh" }]));
        assert_eq!(
            doc["hooks"]["stop"],
            json!([
                { "command": "./audit.sh", "loop_limit": 10 },
                { "command": "\"/new dir/kopipe\" hook response --agent cursor", "timeout": 5 }
            ])
        );
        assert_eq!(doc["hooks"]["beforeSubmitPrompt"].as_array().unwrap().len(), 1);

        for invalid in ["{", "[]", r#"{"hooks":[]}"#, r#"{"hooks":{"stop":{}}}"#] {
            fs::write(&path, invalid).unwrap();
            assert!(install_cursor_hooks(&path, "kopipe").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        }
    }

    #[test]
    fn codex_install_edits_only_its_own_notify() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".codex/config.toml");
        let read = || fs::read_to_string(&path).unwrap();
        assert_eq!(install_codex_notify(&path, "/bin/kopipe").unwrap(), CodexNotifyInstall::Installed);
        let ours = r#"notify = ["/bin/kopipe", "hook", "response", "--agent", "codex", "--text"]"#;
        assert_eq!(read(), format!("{ours}\n"));

        let config = "# Mine\r\nmodel = 'example' # keep\r\n\r\n[features]\r\nexample = true\r\n";
        fs::write(&path, config).unwrap();
        assert_eq!(install_codex_notify(&path, "/bin/kopipe").unwrap(), CodexNotifyInstall::Installed);
        assert_eq!(read(), config.replace("# keep\r\n", &format!("# keep\r\n{ours}\r\n")));
        let installed = read();
        assert_eq!(install_codex_notify(&path, "/bin/kopipe").unwrap(), CodexNotifyInstall::Installed);
        assert_eq!(read(), installed);

        let custom_options = r#"notify = ['C:\old\kopipe.exe', "hook", "response", "--no-copy", "--text"] # quiet"#;
        fs::write(&path, custom_options).unwrap();
        assert_eq!(install_codex_notify(&path, "/bin/kopipe").unwrap(), CodexNotifyInstall::Installed);
        assert_eq!(read().trim_end(), custom_options.replace(r"'C:\old\kopipe.exe'", r#""/bin/kopipe""#));

        for other in ["notify = ['notify-send', 'Codex']\n", "notify = 'beep'\n", "notify = []\n"] {
            fs::write(&path, other).unwrap();
            assert_eq!(install_codex_notify(&path, "/bin/kopipe").unwrap(), CodexNotifyInstall::KeptExistingOther);
            assert_eq!(read(), other);
        }
        fs::write(&path, "[broken").unwrap();
        assert!(install_codex_notify(&path, "/bin/kopipe").is_err());
        assert_eq!(read(), "[broken");
    }

    #[test]
    fn cleans_xml_wrapped_agent_prompts() {
        let agy_xml = "<USER_REQUEST>\n検索機能を改善してほしい\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-22\n</ADDITIONAL_METADATA>";
        assert_eq!(
            kopipe_core::clean_agent_prompt_text(agy_xml),
            "検索機能を改善してほしい"
        );

        let claude_xml = "<ide_opened_file>src/main.rs</ide_opened_file>\n<system-reminder>internal</system-reminder>\nFix the toast position";
        assert_eq!(
            kopipe_core::clean_agent_prompt_text(claude_xml),
            "Fix the toast position"
        );
    }
}
