use crate::bundle;
use anyhow::{Context, Result};
use kopipe_core::{
    BundleContent, ClipboardBackend, ClipboardPayload, ContentKind, ContextBundle, HistoryItem,
    HistoryQuery, KopipeConfig, NewHistoryEntry, PROGRAM_WRITE_TITLE, PrivacyConfig, SecretItem,
    SecretSummary, SharedBundle, SnippetBundle, StatsSummary, contains_secret,
    extract_custom_placeholders,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, default_socket_path, send_request, send_request_if_running,
    send_request_with_timeout,
};
use kopipe_platform::{PlatformClipboardBackend, ShellHistoryEntry, scan_shell_history};
use kopipe_store::{BlobStore, Store};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use ulid::Ulid;

const SERVER_NAME: &str = "kopipe";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

pub trait McpBackend {
    fn history_config(&self) -> Result<KopipeConfig>;
    fn search_history(&self, query: HistoryQuery, romaji: bool) -> Result<Vec<HistoryItem>>;
    fn get_item(&self, id: Option<Ulid>) -> Result<Option<HistoryItem>>;
    fn load_blob(&self, hash: &str) -> Result<Option<Vec<u8>>>;
    fn write_clipboard(&self, text: String, record: bool, source_app: Option<String>)
    -> Result<()>;
    fn list_snippets(&self, query: &str) -> Result<SnippetBundle>;
    fn save_snippet(
        &self,
        folder: Option<String>,
        title: String,
        body: String,
        keyword: Option<String>,
    ) -> Result<kopipe_core::Snippet>;
    fn delete_snippet(&self, id: Ulid) -> Result<bool>;
    fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>>;
    fn search_shell_history(
        &self,
        query: &str,
        limit: usize,
        cfg: &KopipeConfig,
    ) -> Result<Vec<ShellHistoryEntry>>;
    fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>>;
    fn request_secret_access(
        &self,
        id: Ulid,
        requester: String,
        reason: Option<String>,
    ) -> Result<Result<(SecretItem, String), String>>;
    fn stats(&self) -> Result<StatsSummary>;
    fn get_shared_bundle(&self, id: Ulid) -> Result<SharedBundle>;
    fn create_bundle(
        &self,
        name: String,
        item_ids: Vec<Ulid>,
        combined_text: String,
    ) -> Result<ContextBundle>;
}

/// Only an absent daemon permits a local change. A lost reply can follow a completed one.
pub fn request_or_local<T>(
    sock: &Path,
    req: &IpcRequest,
    expect: impl FnOnce(IpcResponse) -> Option<T>,
    local: impl FnOnce(Store) -> Result<T>,
) -> Result<T> {
    match send_request_if_running(sock, req) {
        Ok(None) => local(Store::open_default()?),
        Ok(Some(IpcResponse::Error { message })) => anyhow::bail!(message),
        reply => reply
            .ok()
            .flatten()
            .and_then(expect)
            .context("change unconfirmed, check before retrying"),
    }
}

pub struct LiveMcpBackend {
    socket_path: PathBuf,
    blobs_dir: PathBuf,
}

impl LiveMcpBackend {
    pub fn default_live() -> Self {
        Self {
            socket_path: default_socket_path(),
            blobs_dir: kopipe_core::default_data_dir().join("blobs"),
        }
    }
}

impl McpBackend for LiveMcpBackend {
    fn history_config(&self) -> Result<KopipeConfig> {
        KopipeConfig::load()
    }

    fn search_history(&self, query: HistoryQuery, romaji: bool) -> Result<Vec<HistoryItem>> {
        if let Ok(IpcResponse::HistoryList { items }) = send_request(
            &self.socket_path,
            &IpcRequest::Search {
                query: query.clone(),
            },
        ) {
            return Ok(items);
        }
        Store::open_default()?.search_history_with_romaji(&query, romaji)
    }

    fn get_item(&self, id: Option<Ulid>) -> Result<Option<HistoryItem>> {
        if let Ok(IpcResponse::HistoryItemDetail { item }) =
            send_request(&self.socket_path, &IpcRequest::GetItem { id })
        {
            return Ok(item);
        }
        let store = Store::open_default()?;
        match id {
            Some(ulid) => store.get_history_item(ulid),
            None => Ok(store
                .search_history(&HistoryQuery {
                    limit: 1,
                    ..Default::default()
                })?
                .into_iter()
                .next()),
        }
    }

    fn load_blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        BlobStore::open(&self.blobs_dir)?.get(hash)
    }

    fn write_clipboard(
        &self,
        text: String,
        record: bool,
        source_app: Option<String>,
    ) -> Result<()> {
        let req = IpcRequest::WriteClipboard {
            text: text.clone(),
            record,
            source_app: source_app.clone(),
        };
        kopipe_ipc::write_clipboard_or_local(&self.socket_path, &req, || {
            if record {
                let store = Store::open_default()?;
                let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
                let entry = NewHistoryEntry::text(app, PROGRAM_WRITE_TITLE, text.clone());
                crate::daemon::record_entry(&store, &KopipeConfig::load()?, entry)?;
            }
            PlatformClipboardBackend.set_content(&ClipboardPayload::text(text))
        })?;
        Ok(())
    }

    fn list_snippets(&self, query: &str) -> Result<SnippetBundle> {
        if let Ok(IpcResponse::SnippetList { bundle }) = send_request(
            &self.socket_path,
            &IpcRequest::ListSnippets {
                query: query.to_string(),
            },
        ) {
            return Ok(bundle);
        }
        let romaji = KopipeConfig::load_or_default().features.romaji_search;
        Store::open_default()?.list_snippets_with_romaji(query, romaji)
    }

    fn save_snippet(
        &self,
        folder: Option<String>,
        title: String,
        body: String,
        keyword: Option<String>,
    ) -> Result<kopipe_core::Snippet> {
        let req = IpcRequest::UpsertSnippet {
            id: None,
            folder_name: folder.clone(),
            title: title.clone(),
            body: body.clone(),
            shortcut_keyword: keyword.clone(),
            image_blob_hash: None,
        };
        request_or_local(
            &self.socket_path,
            &req,
            |reply| match reply {
                IpcResponse::SnippetSaved { snippet } => Some(snippet),
                _ => None,
            },
            |store| store.upsert_snippet(None, folder.as_deref(), title, body, keyword),
        )
    }

    fn delete_snippet(&self, id: Ulid) -> Result<bool> {
        request_or_local(
            &self.socket_path,
            &IpcRequest::DeleteSnippet { id },
            |reply| match reply {
                IpcResponse::Deleted { deleted } => Some(deleted),
                _ => None,
            },
            |store| store.delete_snippet(id),
        )
    }

    fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>> {
        request_or_local(
            &self.socket_path,
            &IpcRequest::TogglePin { id },
            |reply| match reply {
                IpcResponse::PinState { pinned } => Some(Some(pinned)),
                _ => None,
            },
            |store| store.toggle_pin(id),
        )
    }

    fn search_shell_history(
        &self,
        query: &str,
        limit: usize,
        cfg: &KopipeConfig,
    ) -> Result<Vec<ShellHistoryEntry>> {
        let all = scan_shell_history(cfg.sources.shell_history_limit.max(limit));
        let matcher = kopipe_core::KopipeMatcher::with_romaji(query, cfg.features.romaji_search);
        let filtered: Vec<ShellHistoryEntry> = all
            .into_iter()
            .filter(|e| {
                matcher.is_empty()
                    || matcher.matches_shell_entry(
                        &e.command,
                        &e.shell,
                        e.cwd.as_deref(),
                        e.timestamp_ms,
                    )
            })
            .take(limit)
            .collect();
        Ok(filtered)
    }

    fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>> {
        if let Ok(IpcResponse::SecretList { secrets }) = send_request(
            &self.socket_path,
            &IpcRequest::ListSecrets {
                query: query.to_string(),
            },
        ) {
            return Ok(secrets);
        }
        Store::open_default()?.list_secrets(query)
    }

    fn request_secret_access(
        &self,
        id: Ulid,
        requester: String,
        reason: Option<String>,
    ) -> Result<Result<(SecretItem, String), String>> {
        let resp = send_request_with_timeout(
            &self.socket_path,
            &IpcRequest::RequestSecretAccess {
                id,
                requester,
                reason,
            },
            std::time::Duration::from_secs(35),
        )?;
        match resp {
            IpcResponse::SecretAccessGranted { item, decision } => Ok(Ok((item, decision))),
            IpcResponse::SecretAccessDenied { reason } => Ok(Err(reason)),
            IpcResponse::Error { message } => Ok(Err(message)),
            other => Ok(Err(format!("unexpected IPC response: {other:?}"))),
        }
    }

    fn stats(&self) -> Result<StatsSummary> {
        if let Ok(IpcResponse::Stats { summary }) =
            send_request(&self.socket_path, &IpcRequest::Stats)
        {
            return Ok(summary);
        }
        Store::open_default()?.stats()
    }

    fn get_shared_bundle(&self, id: Ulid) -> Result<SharedBundle> {
        bundle::read_share(id)
    }

    fn create_bundle(
        &self,
        name: String,
        item_ids: Vec<Ulid>,
        combined_text: String,
    ) -> Result<ContextBundle> {
        Store::open_default()?.create_context_bundle(name, item_ids, combined_text)
    }
}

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
                Some(json_rpc_ok(
                    id,
                    json!({
                        "protocolVersion": proto,
                        "capabilities": {
                            "tools": {}
                        },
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

fn update_json_config(raw: Option<&str>, exe: &str, options: McpOptions) -> Result<String> {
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

fn update_codex_config(raw: Option<&str>, exe: &str, options: McpOptions) -> Result<String> {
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
    let updated = doc.to_string();
    if raw.contains("\r\n") {
        Ok(updated.replace('\n', "\r\n"))
    } else {
        Ok(updated)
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

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn json_rpc_error(id: Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

pub(super) fn base64_encode(input: &[u8]) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct InMemoryBackend {
        config: Option<KopipeConfig>,
        store: Mutex<Store>,
        last_written: Mutex<Option<String>>,
    }

    impl InMemoryBackend {
        fn new() -> Self {
            Self {
                config: Some(KopipeConfig::default()),
                store: Mutex::new(Store::open_in_memory().expect("in-memory store")),
                last_written: Mutex::new(None),
            }
        }
    }

    impl McpBackend for InMemoryBackend {
        fn history_config(&self) -> Result<KopipeConfig> {
            self.config
                .clone()
                .context("bad setting with sensitive value")
        }

        fn search_history(&self, query: HistoryQuery, romaji: bool) -> Result<Vec<HistoryItem>> {
            self.store
                .lock()
                .unwrap()
                .search_history_with_romaji(&query, romaji)
        }
        fn get_item(&self, id: Option<Ulid>) -> Result<Option<HistoryItem>> {
            let store = self.store.lock().unwrap();
            match id {
                Some(u) => store.get_history_item(u),
                None => Ok(store
                    .search_history(&HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })?
                    .into_iter()
                    .next()),
            }
        }
        fn load_blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
            self.store.lock().unwrap().blobs().get(hash)
        }
        fn write_clipboard(
            &self,
            text: String,
            record: bool,
            source_app: Option<String>,
        ) -> Result<()> {
            *self.last_written.lock().unwrap() = Some(text.clone());
            if record {
                let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
                let entry = NewHistoryEntry::text(app, PROGRAM_WRITE_TITLE, text);
                self.store.lock().unwrap().record_history(entry)?;
            }
            Ok(())
        }
        fn list_snippets(&self, query: &str) -> Result<SnippetBundle> {
            self.store.lock().unwrap().list_snippets(query)
        }
        fn save_snippet(
            &self,
            folder: Option<String>,
            title: String,
            body: String,
            keyword: Option<String>,
        ) -> Result<kopipe_core::Snippet> {
            self.store
                .lock()
                .unwrap()
                .upsert_snippet(None, folder.as_deref(), title, body, keyword)
        }
        fn delete_snippet(&self, id: Ulid) -> Result<bool> {
            self.store.lock().unwrap().delete_snippet(id)
        }
        fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>> {
            self.store.lock().unwrap().toggle_pin(id)
        }
        fn search_shell_history(
            &self,
            _query: &str,
            _limit: usize,
            _cfg: &KopipeConfig,
        ) -> Result<Vec<ShellHistoryEntry>> {
            Ok(vec![
                ShellHistoryEntry {
                    command: "export BUILD_TOKEN=abcdef123456789".to_string(),
                    shell: "bash".to_string(),
                    cwd: None,
                    frequency: 1,
                    timestamp_ms: None,
                },
                ShellHistoryEntry {
                    command: "omarchy update".to_string(),
                    shell: "bash".to_string(),
                    cwd: Some("/home/kairi/kopipe".to_string()),
                    frequency: 3,
                    timestamp_ms: Some(1_700_000_000_000),
                },
            ])
        }
        fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>> {
            self.store.lock().unwrap().list_secrets(query)
        }
        fn request_secret_access(
            &self,
            id: Ulid,
            requester: String,
            _reason: Option<String>,
        ) -> Result<Result<(SecretItem, String), String>> {
            let store = self.store.lock().unwrap();
            let Some(item) = store.get_secret_item(id)? else {
                return Ok(Err("not found".to_string()));
            };
            let _ = store.record_secret_audit(
                item.id,
                item.label.clone(),
                requester,
                "approved_once".to_string(),
            );
            Ok(Ok((item, "approved_once".to_string())))
        }
        fn stats(&self) -> Result<StatsSummary> {
            self.store.lock().unwrap().stats()
        }
        fn get_shared_bundle(&self, id: Ulid) -> Result<SharedBundle> {
            let shared = self.store.lock().unwrap().get_shared_bundle(id)?
                .context("Shared bundle not found")?;
            shared.validate(KopipeConfig::load()?.mcp.max_image_bytes)?;
            Ok(shared)
        }
        fn create_bundle(
            &self,
            name: String,
            item_ids: Vec<Ulid>,
            combined_text: String,
        ) -> Result<ContextBundle> {
            self.store
                .lock()
                .unwrap()
                .create_context_bundle(name, item_ids, combined_text)
        }
    }

    #[test]
    fn ordinary_history_reads_hide_legacy_secrets_before_preview_or_lookup() {
        let backend = InMemoryBackend::new();
        let secret = format!("legacy record {}\nDB_PASS=password123", "x".repeat(160));
        backend.write_clipboard(secret, true, None).unwrap();
        let id = backend.get_item(None).unwrap().unwrap().id;
        let server = McpServer::new(
            backend,
            McpOptions {
                read_only: true,
                ..Default::default()
            },
        );

        let search = server.tool_clipboard_search(&json!({})).unwrap();
        assert_eq!(search[0]["text"], "[]");
        for args in [json!({}), json!({"id": id})] {
            assert!(server.tool_clipboard_get(&args).is_err());
        }

        let shell = server.tool_shell_history_search(&json!({})).unwrap();
        let text = shell[0]["text"].as_str().unwrap();
        assert!(!text.contains("abcdef123456789"));
        assert!(text.contains("omarchy update"));
    }

    #[test]
    fn history_reads_apply_current_patterns_and_fail_closed_on_config_errors() {
        let mut server = McpServer::new(InMemoryBackend::new(), McpOptions::default());
        server
            .backend
            .write_clipboard("ordinary".into(), true, Some("private-app".into()))
            .unwrap();
        let privacy = &mut server.backend.config.as_mut().unwrap().privacy;
        privacy.secret_patterns = vec!["private-app".into(), "omarchy".into()];
        for body in ["curl private-app", "ordinary"] {
            server.backend.save_snippet(None, "title".into(), body.into(), None).unwrap();
        }
        let snippets = server.tool_snippet_list(&json!({})).unwrap()[0]["text"].to_string();
        assert!(snippets.contains("ordinary") && !snippets.contains("private-app"));
        for name in ["clipboard_search", "shell_history_search"] {
            let reply = server.handle_tool_call(json!(1), &json!({"name": name}));
            assert_eq!(reply["result"]["content"][0]["text"], "[]");
        }
        assert!(server.tool_clipboard_get(&json!({})).is_err());

        server
            .backend
            .config
            .as_mut()
            .unwrap()
            .privacy
            .secret_detection = false;
        assert!(server.tool_clipboard_get(&json!({})).is_ok());
        let shell = server.tool_shell_history_search(&json!({})).unwrap();
        assert!(
            shell[0]["text"]
                .as_str()
                .unwrap()
                .contains("abcdef123456789")
        );

        server.backend.config.as_mut().unwrap().features.shell_history = false;
        assert!(server.tool_shell_history_search(&json!({})).is_err());

        server.backend.config = None;
        for name in ["clipboard_search", "clipboard_get", "shell_history_search"] {
            let reply = server.handle_tool_call(json!(1), &json!({"name": name}));
            assert_eq!(reply["result"]["isError"], true);
            assert!(!reply.to_string().contains("sensitive value"));
        }
    }

    #[test]
    fn mcp_initialize_search_romaji_write_image_and_readonly_guard() {
        let backend = InMemoryBackend::new();
        // Seed an image item to test MCP image content block
        let png_bytes = vec![137u8, 80, 78, 71, 13, 10, 26, 10];
        let img_item = backend
            .store
            .lock()
            .unwrap()
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Image,
                mime_types: vec!["image/png".to_string()],
                text_content: Some("Image 10x10".to_string()),
                byte_size: png_bytes.len() as u64,
                blob_bytes: Some(png_bytes.clone()),
                image_width: Some(10),
                image_height: Some(10),
                content_hash: blake3::hash(&png_bytes).to_hex().to_string(),
            })
            .unwrap();

        let server = McpServer::new(backend, McpOptions::default());

        // 1. Initialize handshake
        let init = server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#)
            .expect("init resp");
        assert_eq!(init["result"]["serverInfo"]["name"], "kopipe");

        // Notifications emit no response
        assert!(server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());

        // 2. Write Japanese text via MCP tool
        let write = server
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"clipboard_write","arguments":{"text":"日本語の検索テスト"}}}"#)
            .expect("write resp");
        assert_eq!(write["result"]["isError"], false);

        // 3. Search via Romaji ("kennsaku" -> "検索")
        let search = server
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"clipboard_search","arguments":{"query":"kennsaku"}}}"#)
            .expect("search resp");
        let text = search["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("日本語の検索テスト"));

        // 4. Get image item returns MCP image base64 block
        let get_img_req = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "clipboard_get",
                "arguments": { "id": img_item.id.to_string() }
            }
        });
        let get_img = server.handle_line(&get_img_req.to_string()).unwrap();
        assert_eq!(get_img["result"]["content"][1]["type"], "image");
        assert_eq!(get_img["result"]["content"][1]["mimeType"], "image/png");
        assert_eq!(
            get_img["result"]["content"][1]["data"],
            base64_encode(&png_bytes)
        );

        // 5. Read-only mode hides and blocks write tools
        let ro_server = McpServer::new(
            InMemoryBackend::new(),
            McpOptions {
                read_only: true,
                ..Default::default()
            },
        );
        let tools = ro_server
            .handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/list"}"#)
            .unwrap();
        let list = tools["result"]["tools"].as_array().unwrap();
        assert_eq!(list.len(), 8);
        assert!(!list.iter().any(|t| t["name"] == "clipboard_write"));
        assert!(!list.iter().any(|t| t["name"] == "clipboard_create_bundle"));
        assert!(!list.iter().any(|t| t["name"] == "snippet_delete"));
        assert!(list.iter().any(|t| t["name"] == "clipboard_get_bundle"));
        assert!(list.iter().any(|t| t["name"] == "secret_list"));
        assert!(list.iter().any(|t| t["name"] == "secret_get"));
        assert!(list.iter().any(|t| t["name"] == "shell_history_search"));

        let blocked = ro_server
            .handle_line(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"clipboard_write","arguments":{"text":"nope"}}}"#)
            .unwrap();
        assert_eq!(blocked["result"]["isError"], true);

        // 6. Shell history & secret_list / secret_get roundtrip
        let sh = server
            .handle_line(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"shell_history_search","arguments":{"query":"omarchy"}}}"#)
            .unwrap();
        assert_eq!(sh["result"]["isError"], false);
        assert!(sh["result"]["content"][0]["text"].as_str().unwrap().contains("omarchy update"));
    }

    #[test]
    fn bundle_only_blocks_direct_calls_to_every_other_tool() {
        let regular = McpServer::new(InMemoryBackend::new(), McpOptions::default());
        for read_only in [false, true] {
            let server = McpServer::new(
                InMemoryBackend::new(),
                McpOptions {
                    read_only,
                    bundle_only: true,
                    ..Default::default()
                },
            );
            let listed = server
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap();
            let tools = listed["result"]["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0]["name"], "clipboard_get_bundle");
            assert_eq!(tools[0]["inputSchema"]["required"], json!(["id"]));
            for tool in regular.tool_definitions() {
                let name = &tool["name"];
                if name == "clipboard_get_bundle" {
                    continue;
                }
                let request = json!({
                    "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {
                        "name": name,
                        "arguments": {"id": Ulid::new(), "text":"hidden", "name":"private"}
                    }
                });
                let reply = server.handle_line(&request.to_string()).unwrap();
                assert_eq!(reply["result"]["isError"], true, "{name}");
                let reason = reply["result"]["content"][0]["text"].as_str().unwrap();
                assert!(reason.contains("--bundle-only"), "{name}: {reason}");
            }
        }
    }

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn tailscale_http_mcp_serves_tools_and_always_disables_secrets() -> Result<()> {
        let backend = InMemoryBackend::new();
        backend.write_clipboard("shared over tailscale mcp".into(), true, None)?;
        let (addr, shutdown, handle) = crate::mcp_http::spawn_test_mcp_http(
            backend,
            McpOptions::default(),
            "mcp-token-123".into(),
        )?;

        // Health endpoint works without auth and reports secrets_enabled = false.
        let health = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", addr.port(), "GET", "/health")
                .max_response_bytes(4096),
        )?;
        assert_eq!(health.status, 200);
        let hjson: Value = serde_json::from_slice(&health.body)?;
        assert_eq!(hjson["secrets_enabled"], false);

        // Missing or wrong Bearer token returns 401.
        let unauth = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("wrong-token")
                .content_type(Some("application/json"))
                .body(br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .max_response_bytes(65536),
        )?;
        assert_eq!(unauth.status, 401);

        // Authorized tools/list omits secret_list and secret_get.
        let listed = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("mcp-token-123")
                .content_type(Some("application/json"))
                .body(br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .max_response_bytes(65536),
        )?;
        assert_eq!(listed.status, 200);
        let ljson: Value = serde_json::from_slice(&listed.body)?;
        let tools = ljson["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "clipboard_search"));
        assert!(tools.iter().any(|t| t["name"] == "clipboard_get_bundle"));
        assert!(!tools.iter().any(|t| t["name"] == "secret_list"));
        assert!(!tools.iter().any(|t| t["name"] == "secret_get"));

        // Direct call to secret_list is rejected even with valid token.
        let secret_call = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("mcp-token-123")
                .content_type(Some("application/json"))
                .body(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"secret_list","arguments":{}}}"#)
                .max_response_bytes(65536),
        )?;
        assert_eq!(secret_call.status, 200);
        let sjson: Value = serde_json::from_slice(&secret_call.body)?;
        assert_eq!(sjson["result"]["isError"], true);
        assert!(
            sjson["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled")
        );

        // clipboard_search works over HTTP.
        let search_call = crate::http_util::http_request(
            &crate::http_util::HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("mcp-token-123")
                .content_type(Some("application/json"))
                .body(br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"clipboard_search","arguments":{"query":"tailscale"}}}"#)
                .max_response_bytes(65536),
        )?;
        assert_eq!(search_call.status, 200);
        let srjson: Value = serde_json::from_slice(&search_call.body)?;
        assert_eq!(srjson["result"]["isError"], false);
        assert!(
            srjson["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("shared over tailscale mcp")
        );

        shutdown.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = handle.join();
        Ok(())
    }
}
