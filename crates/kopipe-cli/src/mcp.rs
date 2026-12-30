mod backend;
mod config;
mod prompts;
#[cfg(test)]
mod tests;

pub use backend::{LiveMcpBackend, McpBackend, request_or_local};
pub use config::{install_mcp_config, print_mcp_config};
pub(super) use config::{base64_encode, toml_with_line_endings_of};
use config::{json_rpc_error, json_rpc_ok};
use crate::bundle;
use anyhow::{Context, Result};
use kopipe_core::{
    BundleContent, ContentKind, HistoryItem, HistoryQuery, KopipeConfig, PrivacyConfig,
    contains_secret, extract_custom_placeholders,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use ulid::Ulid;

const SERVER_NAME: &str = "kopipe";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";


const GET_BUNDLE: &str = "clipboard_get_bundle";

#[derive(Debug, Clone, Copy, Default, clap::Args)]
pub struct McpOptions {
    /// Disable writes. History and Secret Vault tools remain available.
    #[arg(long, global = true)]
    pub read_only: bool,
    /// Allow only clipboard_get_bundle with a user-provided share ID.
    #[arg(long, global = true)]
    pub bundle_only: bool,
    /// Disable Secret Vault tools (`secret_list`, `secret_get`). Always enforced for Tailscale HTTP MCP.
    #[arg(skip)]
    pub disable_secrets: bool,
}

impl McpOptions {
    pub fn with_defaults(mut self) -> Result<Self> {
        self.read_only |= KopipeConfig::load()?.mcp.default_read_only;
        Ok(self)
    }

    fn merge_args(self, mut args: Vec<String>) -> Vec<String> {
        if !args.iter().any(|arg| arg == "mcp") {
            args.insert(0, "mcp".to_string());
        }
        if self.read_only && !args.iter().any(|arg| arg == "--read-only") {
            args.push("--read-only".to_string());
        }
        if self.bundle_only && !args.iter().any(|arg| arg == "--bundle-only") {
            args.push("--bundle-only".to_string());
        }
        args
    }
}

pub fn shell_query(query: &str, dir: Option<&str>) -> String {
    let dir = dir.map(|dir| dir.replace(char::is_whitespace, ""));
    match dir.filter(|s| !s.is_empty()) {
        Some(d) if query.trim().is_empty() => format!("dir:{d}"),
        Some(d) => format!("dir:{d} {}", query.trim()),
        None => query.to_string(),
    }
}

// Check entire entries before truncating previews or loading attachments.
// Old history may predate detection or the user's current custom patterns.
fn sensitive_history_item(item: &HistoryItem, privacy: &PrivacyConfig) -> bool {
    [
        item.text_content.as_deref(),
        item.source_app.as_deref(),
        item.source_title.as_deref(),
        Some(item.hostname.as_str()),
    ]
    .into_iter()
    .flatten()
    .chain(item.mime_types.iter().map(String::as_str))
    .any(|text| contains_secret(text, privacy))
}

pub struct McpServer<B: McpBackend> {
    backend: B,
    options: McpOptions,
}

impl<B: McpBackend> McpServer<B> {
    pub fn new(backend: B, options: McpOptions) -> Self {
        Self { backend, options }
    }

    pub fn serve_stdio(&self) -> Result<()> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        let reader = BufReader::new(stdin.lock());

        for line in reader.lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_line(trimmed) {
                let mut serialized = serde_json::to_string(&resp)?;
                serialized.push('\n');
                out.write_all(serialized.as_bytes())?;
                out.flush()?;
            }
        }
        Ok(())
    }

    pub fn handle_line(&self, raw: &str) -> Option<Value> {
        let req: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(err) => {
                return Some(json_rpc_error(Value::Null, -32700, format!("Parse error: {err}")));
            }
        };
        self.handle_value(req)
    }

    pub fn handle_value(&self, req: Value) -> Option<Value> {
        if !req.is_object() {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                "Invalid Request: expected JSON object".into(),
            ));
        }

        let id = req.get("id").cloned();
        let Some(method) = req.get("method").and_then(|m| m.as_str()) else {
            return id
                .map(|id| json_rpc_error(id, -32600, "Invalid Request: missing method".into()))
                .or_else(|| {
                    Some(json_rpc_error(
                        Value::Null,
                        -32600,
                        "Invalid Request: missing method".into(),
                    ))
                });
        };

        // JSON-RPC notifications have no `id` and MUST NOT receive a response.
        let id = id?;

        let params = req.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => {
                let proto = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
                let mut capabilities = json!({ "tools": {} });
                if self.prompt_config().is_some() {
                    capabilities["prompts"] = json!({});
                }
                Some(json_rpc_ok(
                    id,
                    json!({
                        "protocolVersion": proto,
                        "capabilities": capabilities,
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        }
                    }),
                ))
            }
            "ping" => Some(json_rpc_ok(id, json!({}))),
            "tools/list" => Some(json_rpc_ok(id, json!({ "tools": self.tool_definitions() }))),
            "tools/call" => Some(self.handle_tool_call(id, &params)),
            "prompts/list" | "prompts/get" if let Some(cfg) = self.prompt_config() => {
                Some(if method == "prompts/list" {
                    self.handle_prompts_list(id, &cfg)
                } else {
                    self.handle_prompts_get(id, &params, &cfg)
                })
            }
            other => Some(json_rpc_error(
                id,
                -32601,
                format!("Method not found: {other}"),
            )),
        }
    }

    fn tool_definitions(&self) -> Vec<Value> {
        let get_bundle = json!({
            "name": GET_BUNDLE,
            "description": "Read a bundle shared by the user. Returns notes and entry kinds, then the reviewed text and images in order.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "additionalProperties": false,
                "properties": {
                    "id": { "type": "string", "description": "Share ID shown after confirmation in Kopipe" }
                }
            }
        });
        if self.options.bundle_only {
            return vec![get_bundle];
        }
        let mut tools = vec![
            json!({
                "name": "clipboard_search",
                "description": "Search kopipe clipboard history. Finds Japanese, Chinese and Korean text by its reading too (e.g. 'kensaku' or 'kennsaku' matches '検索', 'zhongwen' matches '中文', 'geomsaek' matches '검색').",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search query (text, or its reading in romaji, pinyin or romanized Korean)" },
                        "kind": { "type": "string", "enum": ["text", "url", "code", "image", "file", "color"] },
                        "pinned_only": { "type": "boolean" },
                        "source_app": { "type": "string", "description": "Filter by source application class (e.g. firefox, ghostty)" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                    }
                }
            }),
            json!({
                "name": "clipboard_get",
                "description": "Get the full content of a clipboard history item by ULID, or the latest item if `id` is omitted. Returns an MCP image block for image entries.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Item ULID (omit to read the most recent clipboard item)" },
                        "include_image_data": { "type": "boolean", "default": true }
                    }
                }
            }),
            json!({
                "name": "snippet_list",
                "description": "List or search saved reusable snippets (same queries as clipboard_search).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" }
                    }
                }
            }),
            get_bundle,
            json!({
                "name": "clipboard_stats",
                "description": "Get Atuin-style clipboard history statistics (total items, pinned count, top source apps, sync record count).",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            json!({
                "name": "shell_history_search",
                "description": "Search recent shell commands (bash/zsh/fish/powershell/atuin) including working directory (`cwd`). Supports `dir:<path>` and `after:24h` filters.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Optional search query (supports `dir:<path>`, `after:24h`)" },
                        "dir": { "type": "string", "description": "Optional working directory substring filter" },
                        "limit": { "type": "integer", "default": 30, "minimum": 1, "maximum": 200 }
                    }
                }
            }),
        ];
        if !self.options.disable_secrets {
            tools.push(json!({
                "name": "secret_list",
                "description": "List quarantined secrets (API keys, tokens) with masked previews and metadata ONLY. Never returns raw secret values.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Optional filter by label, detector, or source app" }
                    }
                }
            }));
            tools.push(json!({
                "name": "secret_get",
                "description": "Request permissioned access to a specific quarantined secret by ID. Triggers interactive user approval or policy check and writes an audit log.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "string", "description": "ULID of the secret from secret_list" },
                        "requester": { "type": "string", "default": "mcp-agent", "description": "Name of the requesting agent/client" },
                        "reason": { "type": "string", "description": "Brief explanation shown to the user in the approval prompt" }
                    }
                }
            }));
        }

        if !self.options.read_only {
            tools.push(json!({
                "name": "clipboard_write",
                "description": "Write text to the live system clipboard and optionally record it in kopipe history.",
                "inputSchema": {
                    "type": "object",
                    "required": ["text"],
                    "properties": {
                        "text": { "type": "string", "description": "Text to copy to clipboard" },
                        "record": { "type": "boolean", "default": true, "description": "Whether to record this write in kopipe history" },
                        "source_app": { "type": "string", "default": "mcp-agent" }
                    }
                }
            }));
            tools.push(json!({
                "name": "clipboard_pin",
                "description": "Toggle the pinned state of a clipboard history item by ULID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "string", "description": "ULID of the clipboard history item" }
                    }
                }
            }));
            tools.push(json!({
                "name": "snippet_save",
                "description": "Create or save a reusable snippet template (supports {{date}}, {{clipboard}}, {{var:default}}, {{env|a|b}}).",
                "inputSchema": {
                    "type": "object",
                    "required": ["title", "body"],
                    "properties": {
                        "folder": { "type": "string", "default": "General" },
                        "title": { "type": "string" },
                        "body": { "type": "string" },
                        "keyword": { "type": "string" }
                    }
                }
            }));
            tools.push(json!({
                "name": "snippet_delete",
                "description": "Delete a saved snippet by ULID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "string", "description": "ULID of the snippet to delete" }
                    }
                }
            }));
            tools.push(json!({
                "name": "clipboard_create_bundle",
                "description": "Save supplied text as a private draft. Only the user can review and share it in Kopipe. The returned draft ID cannot retrieve a share.",
                "inputSchema": {
                    "type": "object",
                    "required": ["name", "text"],
                    "properties": {
                        "name": { "type": "string", "description": "Short label for the context bundle" },
                        "text": { "type": "string", "description": "Combined context text" }
                    }
                }
            }));
        }

        tools
    }

    fn handle_tool_call(&self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
            return json_rpc_error(id, -32602, "Missing tool name".into());
        };
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let result = match name {
            GET_BUNDLE => self.tool_clipboard_get_bundle(&args),
            _ if self.options.bundle_only => Err(anyhow::anyhow!(
                "Only {GET_BUNDLE} is available in --bundle-only mode"
            )),
            "clipboard_search" => self.tool_clipboard_search(&args),
            "clipboard_get" => self.tool_clipboard_get(&args),
            "clipboard_write" => self.tool_clipboard_write(&args),
            "clipboard_pin" => self.tool_clipboard_pin(&args),
            "snippet_list" => self.tool_snippet_list(&args),
            "snippet_save" => self.tool_snippet_save(&args),
            "snippet_delete" => self.tool_snippet_delete(&args),
            "shell_history_search" => self.tool_shell_history_search(&args),
            "secret_list" | "secret_get" if self.options.disable_secrets => {
                Err(anyhow::anyhow!("Secret Vault tools are disabled on remote Tailscale MCP"))
            }
            "secret_list" => self.tool_secret_list(&args),
            "secret_get" => self.tool_secret_get(&args),
            "clipboard_stats" => self.tool_clipboard_stats(),
            "clipboard_create_bundle" => self.tool_clipboard_create_bundle(&args),
            other => Err(anyhow::anyhow!("Unknown tool: {other}")),
        };

        match result {
            Ok(content) => json_rpc_ok(id, json!({ "content": content, "isError": false })),
            Err(err) => json_rpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": format!("Error: {err}") }],
                    "isError": true
                }),
            ),
        }
    }

    fn history_config(&self) -> Result<KopipeConfig> {
        self.backend
            .history_config()
            .context("Cannot read history without privacy settings")
    }

    fn tool_clipboard_search(&self, args: &Value) -> Result<Vec<Value>> {
        let query_str = args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let kind = args
            .get("kind")
            .and_then(|v| v.as_str())
            .map(ContentKind::parse);
        let pinned_only = args
            .get("pinned_only")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let source_app = args
            .get("source_app")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(20)
            .clamp(1, 100) as usize;

        let cfg = self.history_config()?;
        let items = self.backend.search_history(
            HistoryQuery {
                query: query_str,
                pinned_only,
                kind,
                source_app,
                host_id: None,
                limit,
            },
            cfg.features.romaji_search,
        )?;

        let summaries: Vec<Value> = items
            .iter()
            .filter(|item| !sensitive_history_item(item, &cfg.privacy))
            .map(|it| {
                let preview: String = it
                    .text_content
                    .as_deref()
                    .unwrap_or("[binary]")
                    .chars()
                    .take(160)
                    .collect();
                json!({
                    "id": it.id.to_string(),
                    "kind": it.kind.as_str(),
                    "source_app": it.source_app,
                    "hostname": it.hostname,
                    "pinned": it.pinned,
                    "use_count": it.use_count,
                    "byte_size": it.byte_size,
                    "image_width": it.image_width,
                    "image_height": it.image_height,
                    "created_at_ms": it.created_at_ms,
                    "last_used_at_ms": it.last_used_at_ms,
                    "preview": preview,
                })
            })
            .collect();

        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&summaries)?
        })])
    }

    fn tool_clipboard_get(&self, args: &Value) -> Result<Vec<Value>> {
        let id = match args.get("id").and_then(|v| v.as_str()) {
            Some(raw) if !raw.trim().is_empty() => Some(Ulid::from_string(raw.trim())?),
            _ => None,
        };
        let include_image = args
            .get("include_image_data")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let cfg = self.history_config()?;
        let Some(item) = self
            .backend
            .get_item(id)?
            .filter(|item| !sensitive_history_item(item, &cfg.privacy))
        else {
            anyhow::bail!("clipboard item not found");
        };

        let meta = json!({
            "id": item.id.to_string(),
            "kind": item.kind.as_str(),
            "source_app": item.source_app,
            "source_title": item.source_title,
            "hostname": item.hostname,
            "pinned": item.pinned,
            "use_count": item.use_count,
            "byte_size": item.byte_size,
            "image_width": item.image_width,
            "image_height": item.image_height,
            "created_at_ms": item.created_at_ms,
            "text_content": item.text_content,
        });

        let mut blocks = vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&meta)?
        })];

        let max_image_bytes = cfg.mcp.max_image_bytes;
        if include_image
            && max_image_bytes > 0
            && item.kind == ContentKind::Image
            && let Some(hash) = item.blob_hash.as_deref()
            && let Some(bytes) = self.backend.load_blob(hash)?
            && bytes.len() <= max_image_bytes
        {
            let mime = item
                .mime_types
                .iter()
                .find(|m| m.starts_with("image/"))
                .cloned()
                .unwrap_or_else(|| "image/png".to_string());
            blocks.push(json!({
                "type": "image",
                "data": base64_encode(&bytes),
                "mimeType": mime
            }));
        }

        Ok(blocks)
    }

    fn tool_clipboard_write(&self, args: &Value) -> Result<Vec<Value>> {
        if self.options.read_only {
            anyhow::bail!("kopipe mcp is running in --read-only mode");
        }
        let text = args
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'text'"))?
            .to_string();
        let record = args
            .get("record")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let source_app = args
            .get("source_app")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let byte_len = text.len();
        self.backend.write_clipboard(text, record, source_app)?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({
                "ok": true,
                "bytes": byte_len,
                "recorded": record
            }))?
        })])
    }

    fn tool_snippet_list(&self, args: &Value) -> Result<Vec<Value>> {
        let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let privacy = self.history_config()?.privacy;
        let bundle = self.backend.list_snippets(query)?;
        let folders: HashMap<Ulid, &str> = bundle
            .folders
            .iter()
            .map(|f| (f.id, f.name.as_str()))
            .collect();
        let rows: Vec<Value> = bundle
            .snippets
            .iter()
            .filter(|s| !contains_secret(&s.title, &privacy) && !contains_secret(&s.body, &privacy))
            .map(|s| {
                let folder = s
                    .folder_id
                    .and_then(|id| folders.get(&id).copied())
                    .unwrap_or("General");
                let vars: Vec<String> = extract_custom_placeholders(&s.body)
                    .into_iter()
                    .map(|p| p.name)
                    .collect();
                json!({
                    "id": s.id.to_string(),
                    "folder": folder,
                    "title": s.title,
                    "body": s.body,
                    "shortcut_keyword": s.shortcut_keyword,
                    "variables": vars,
                    "use_count": s.use_count,
                })
            })
            .collect();
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&rows)?
        })])
    }

    fn tool_snippet_save(&self, args: &Value) -> Result<Vec<Value>> {
        if self.options.read_only {
            anyhow::bail!("kopipe mcp is running in --read-only mode");
        }
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'title'"))?
            .to_string();
        let body = args
            .get("body")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'body'"))?
            .to_string();
        let folder = args
            .get("folder")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let keyword = args
            .get("keyword")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let saved = self.backend.save_snippet(folder, title, body, keyword)?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({
                "ok": true,
                "id": saved.id.to_string(),
                "title": saved.title
            }))?
        })])
    }

    fn tool_clipboard_stats(&self) -> Result<Vec<Value>> {
        let stats = self.backend.stats()?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&stats)?
        })])
    }

    fn tool_clipboard_get_bundle(&self, args: &Value) -> Result<Vec<Value>> {
        let raw = args
            .as_object()
            .filter(|args| args.len() == 1)
            .and_then(|args| args.get("id"))
            .and_then(Value::as_str)
            .context("Expected a single 'id' string containing the bundle share ID")?;
        let bundle = self.backend.get_shared_bundle(bundle::parse_share_id(raw)?)?;
        let entry_kinds: Vec<_> = bundle
            .entries
            .iter()
            .map(|entry| match entry {
                BundleContent::Text { kind, .. } => *kind,
                BundleContent::Image { .. } => ContentKind::Image,
            })
            .collect();
        let header = json!({
            "id": bundle.id, "name": bundle.name, "tried": bundle.tried,
            "next": bundle.next, "entry_kinds": entry_kinds
        });
        let mut blocks = vec![json!({ "type": "text", "text": header.to_string() })];
        blocks.extend(bundle.entries.into_iter().map(|entry| match entry {
            BundleContent::Text { text, .. } => json!({ "type": "text", "text": text }),
            BundleContent::Image { png } => json!({
                "type": "image", "mimeType": "image/png", "data": base64_encode(&png)
            }),
        }));
        Ok(blocks)
    }

    fn tool_clipboard_create_bundle(&self, args: &Value) -> Result<Vec<Value>> {
        if self.options.read_only {
            anyhow::bail!("kopipe mcp is running in --read-only mode");
        }
        let name = args
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Agent Bundle")
            .to_string();
        let text = args
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'text'"))?
            .to_string();
        let bundle = self.backend.create_bundle(name, Vec::new(), text)?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&bundle)?
        })])
    }

    fn tool_clipboard_pin(&self, args: &Value) -> Result<Vec<Value>> {
        if self.options.read_only {
            anyhow::bail!("kopipe mcp is running in --read-only mode");
        }
        let id_str = args
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'id'"))?;
        let id = Ulid::from_string(id_str)?;
        let pinned = self
            .backend
            .toggle_pin(id)?
            .ok_or_else(|| anyhow::anyhow!("clipboard item {id} not found"))?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({ "ok": true, "id": id.to_string(), "pinned": pinned }))?
        })])
    }

    fn tool_snippet_delete(&self, args: &Value) -> Result<Vec<Value>> {
        if self.options.read_only {
            anyhow::bail!("kopipe mcp is running in --read-only mode");
        }
        let id_str = args
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'id'"))?;
        let id = Ulid::from_string(id_str)?;
        let deleted = self.backend.delete_snippet(id)?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&json!({ "ok": deleted, "id": id.to_string() }))?
        })])
    }

    fn tool_shell_history_search(&self, args: &Value) -> Result<Vec<Value>> {
        let raw_query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let query = shell_query(raw_query, args.get("dir").and_then(|v| v.as_str()));
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 200) as usize)
            .unwrap_or(30);
        let cfg = self.history_config()?;
        anyhow::ensure!(cfg.features.shell_history, "shell history is turned off in kopipe settings");
        let entries = self.backend.search_shell_history(&query, limit, &cfg)?;
        let rows: Vec<Value> = entries
            .into_iter()
            .filter(|e| {
                !contains_secret(&e.command, &cfg.privacy)
                    && !contains_secret(&e.shell, &cfg.privacy)
                    && !e
                        .cwd
                        .as_deref()
                        .is_some_and(|dir| contains_secret(dir, &cfg.privacy))
            })
            .map(|e| {
                json!({
                    "command": e.command,
                    "shell": e.shell,
                    "cwd": e.cwd,
                    "frequency": e.frequency,
                    "timestamp_ms": e.timestamp_ms,
                })
            })
            .collect();
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&rows)?
        })])
    }

    fn tool_secret_list(&self, args: &Value) -> Result<Vec<Value>> {
        let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let secrets = self.backend.list_secrets(query)?;
        Ok(vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&secrets)?
        })])
    }

    fn tool_secret_get(&self, args: &Value) -> Result<Vec<Value>> {
        let id_str = args
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter 'id'"))?;
        let id = Ulid::from_string(id_str)?;
        let requester = args
            .get("requester")
            .and_then(|v| v.as_str())
            .unwrap_or("mcp-agent")
            .to_string();
        let reason = args
            .get("reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        match self.backend.request_secret_access(id, requester, reason)? {
            Ok((item, decision)) => Ok(vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&json!({
                    "granted": true,
                    "decision": decision,
                    "id": item.id.to_string(),
                    "label": item.label,
                    "detector": item.detector,
                    "value": item.secret_value,
                }))?
            })]),
            Err(reason) => anyhow::bail!("Secret access denied: {reason}"),
        }
    }
}

