use super::McpOptions;
use anyhow::{Context, Result};
use serde_json::{Value, json};

pub fn install_mcp_config(target: &str, options: McpOptions) -> Result<()> {
    let home_dir = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "kopipe".to_string());
    let targets: &[&str] = if target.eq_ignore_ascii_case("all") {
        &["claude", "antigravity", "cursor", "codex"]
    } else {
        &[target]
    };
    let mut updates = Vec::new();
    for t in targets {
        let (client, rel) = match t.to_ascii_lowercase().as_str() {
            "claude" => ("Claude Code", ".claude.json"),
            "antigravity" | "agy" => ("Antigravity", ".gemini/antigravity/mcp_config.json"),
            "cursor" => ("Cursor", ".cursor/mcp.json"),
            "codex" => ("Codex", ".codex/config.toml"),
            other => anyhow::bail!(
                "unknown MCP target '{other}' (supported: claude, antigravity, cursor, codex, all)"
            ),
        };
        let path = home_dir.join(rel);
        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err).with_context(|| format!("Read {}", path.display())),
        };
        let updated = if rel.ends_with(".toml") {
            update_codex_config(raw.as_deref(), &exe, options)
        } else {
            update_json_config(raw.as_deref(), &exe, options)
        }
        .with_context(|| format!("Cannot update {}", path.display()))?;
        updates.push((client, path, updated));
    }
    for (client, path, updated) in updates {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, updated)?;
        println!("Registered kopipe MCP in {client}: {}", path.display());
    }
    Ok(())
}

pub(super) fn update_json_config(raw: Option<&str>, exe: &str, options: McpOptions) -> Result<String> {
    let mut doc: Value = serde_json::from_str(raw.unwrap_or("{}"))?;
    let entry = doc
        .as_object_mut()
        .context("Expected a JSON object")?
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("Expected an mcpServers object")?
        .entry("kopipe")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("Expected an mcpServers.kopipe object")?;
    anyhow::ensure!(
        entry.get("command").is_none_or(Value::is_string),
        "Expected a string for mcpServers.kopipe.command"
    );
    let args = entry
        .remove("args")
        .map(serde_json::from_value)
        .transpose()
        .context("Expected a string array for mcpServers.kopipe.args")?
        .unwrap_or_default();
    entry.insert("command".to_string(), json!(exe));
    entry.insert("args".to_string(), json!(options.merge_args(args)));
    Ok(serde_json::to_string_pretty(&doc)? + "\n")
}

pub(super) fn update_codex_config(raw: Option<&str>, exe: &str, options: McpOptions) -> Result<String> {
    let raw = raw.unwrap_or_default();
    let mut doc = raw
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| anyhow::anyhow!("Invalid Codex configuration TOML"))?;
    let servers = doc.entry("mcp_servers").or_insert_with(|| {
        let mut table = toml_edit::Table::new();
        table.set_implicit(true);
        toml_edit::Item::Table(table)
    });
    // Inline tables can only serialize values, not nested section headers.
    let inline = servers.is_inline_table();
    let entry = servers
        .as_table_like_mut()
        .context("Expected an mcp_servers table")?
        .entry("kopipe")
        .or_insert_with(|| {
            if inline {
                toml_edit::value(toml_edit::InlineTable::new())
            } else {
                toml_edit::table()
            }
        })
        .as_table_like_mut()
        .context("Expected an mcp_servers.kopipe table")?;

    let command = entry
        .entry("command")
        .or_insert_with(|| toml_edit::value(exe))
        .as_value_mut()
        .filter(|value| value.is_str())
        .context("Expected a string for mcp_servers.kopipe.command")?;
    if command.as_str() != Some(exe) {
        let decor = command.decor().clone();
        *command = toml_edit::Value::from(exe);
        *command.decor_mut() = decor;
    }

    // Keep comments and formatting on existing arguments, including multi-line arrays.
    let args = entry
        .entry("args")
        .or_insert_with(|| toml_edit::value(toml_edit::Array::new()))
        .as_array_mut()
        .filter(|args| args.iter().all(toml_edit::Value::is_str))
        .context("Expected a string array for mcp_servers.kopipe.args")?;
    for arg in options.merge_args(Vec::new()) {
        if !args.iter().any(|value| value.as_str() == Some(&arg)) {
            if arg == "mcp" {
                args.insert(0, arg);
            } else {
                args.push(arg);
            }
        }
    }
    Ok(toml_with_line_endings_of(raw, &doc))
}

/// toml_edit always writes LF.
pub(crate) fn toml_with_line_endings_of(raw: &str, doc: &toml_edit::DocumentMut) -> String {
    let updated = doc.to_string();
    if raw.contains("\r\n") {
        updated.replace('\n', "\r\n")
    } else {
        updated
    }
}

pub fn print_mcp_config(options: McpOptions) -> Result<()> {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "kopipe".to_string());
    let args = options.merge_args(Vec::new());
    let config = json!({
        "mcpServers": {
            "kopipe": {
                "command": exe,
                "args": args
            }
        }
    });
    println!("{}", serde_json::to_string_pretty(&config)?);
    Ok(())
}

pub(super) fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

pub(super) fn json_rpc_error(id: Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

