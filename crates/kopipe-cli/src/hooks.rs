use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, KopipeConfig, NewHistoryEntry, WindowContext,
    classify_text, contains_secret, history_text_hash,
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
    match kind {
        HookKind::Prompt if !cfg.agent_capture.capture_prompts => {
            print_empty_hook_ack();
            return Ok(());
        }
        HookKind::Response if !cfg.agent_capture.capture_responses => {
            print_empty_hook_ack();
            return Ok(());
        }
        _ => {}
    }

    let raw_input = match explicit_text {
        Some(t) => t,
        None => {
            let mut buf = String::new();
            let _ = std::io::stdin().read_to_string(&mut buf);
            buf
        }
    };

    let Some(extracted) = extract_text_from_hook_payload(&raw_input, kind) else {
        print_empty_hook_ack();
        return Ok(());
    };
    let text = match kind {
        HookKind::Prompt => kopipe_core::clean_agent_prompt_text(&extracted),
        HookKind::Response => extracted.trim().to_string(),
    };
    if text.is_empty() || kopipe_core::contains_bundle_reference(&text) {
        print_empty_hook_ack();
        return Ok(());
    }

    // Never leak detected secrets from prompts/responses into normal history or live clipboard.
    if contains_secret(&text, &cfg.privacy) {
        print_empty_hook_ack();
        return Ok(());
    }

    let copy_to_clipboard = force_copy.unwrap_or(match kind {
        HookKind::Prompt => cfg.agent_capture.copy_prompt_to_clipboard,
        HookKind::Response => cfg.agent_capture.copy_response_to_clipboard,
    });

    let source_app = format!("{agent}:{}", kind.suffix());
    if cfg.is_app_excluded(&source_app) {
        print_empty_hook_ack();
        return Ok(());
    }

    let store = kopipe_store::Store::open_default()?;
    let hash = history_text_hash(&text);
    if store.has_active_secret_hash(&hash, cfg.privacy.secret_detection)? {
        print_empty_hook_ack();
        return Ok(());
    }

    if copy_to_clipboard {
        let req = IpcRequest::WriteClipboard {
            text: text.clone(),
            record: true,
            source_app: Some(source_app.clone()),
        };
        write_clipboard_or_local(sock, &req, || {
            record_history_offline(&store, &text, hash, &source_app)?;
            PlatformClipboardBackend.set_content(&ClipboardPayload::text(&text))
        })?;
    } else {
        // Record in kopipe history only, without overwriting the live OS clipboard.
        record_history_offline(&store, &text, hash, &source_app)?;
    }

    print_empty_hook_ack();
    Ok(())
}

fn print_empty_hook_ack() {
    // Both Claude Code and Antigravity accept `{}` on stdout as a clean no-op hook response.
    println!("{{}}");
}

fn record_history_offline(
    store: &kopipe_store::Store,
    text: &str,
    content_hash: String,
    source_app: &str,
) -> Result<()> {
    let entry = NewHistoryEntry {
        source: Some(WindowContext {
            address: None,
            app_class: source_app.to_string(),
            title: source_app.to_string(),
        }),
        kind: classify_text(text),
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        byte_size: text.len() as u64,
        content_hash,
        text_content: Some(text.to_string()),
        blob_bytes: None,
        image_width: None,
        image_height: None,
    };
    let _ = store.record_history(entry)?;
    Ok(())
}

/// Parses Claude Code hook JSON, Antigravity hook JSON (including `transcriptPath`),
/// or falls back to raw plain text.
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

        // Direct text fields (Claude Code / custom hooks)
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

        // Transcript JSONL fallback (Claude Code `transcript_path` / Antigravity `transcriptPath`)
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
    if let Some(msg) = v.get("message") {
        let role = msg
            .get("role")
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
        exe_raw
    };

    let targets: Vec<&str> = if target.eq_ignore_ascii_case("all") {
        vec!["claude", "antigravity"]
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
            other => {
                anyhow::bail!(
                    "unknown hook target '{other}' (supported: claude, antigravity, all)"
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
