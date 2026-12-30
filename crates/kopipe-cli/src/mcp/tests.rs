use super::*;
use kopipe_core::{
    ContextBundle, NewHistoryEntry, PROGRAM_WRITE_TITLE, SecretItem, SecretSummary, SharedBundle,
    SnippetBundle, StatsSummary,
};
use kopipe_platform::ShellHistoryEntry;
use kopipe_store::Store;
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
    fn hostname(&self) -> Result<String> {
        Ok("test-host".into())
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
            html_content: None,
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

fn call(server: &McpServer<InMemoryBackend>, method: &str, params: Value) -> Value {
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    server.handle_line(&request.to_string()).unwrap()
}

fn add_snippet(server: &McpServer<InMemoryBackend>, folder: Option<&str>, title: &str, body: &str, keyword: Option<&str>) -> Ulid {
    let keyword = keyword.map(String::from);
    server.backend.save_snippet(folder.map(String::from), title.into(), body.into(), keyword).unwrap().id
}

fn prompt_names(server: &McpServer<InMemoryBackend>) -> Vec<String> {
    let listed = call(server, "prompts/list", json!({}));
    let mut names: Vec<_> = listed["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|prompt| prompt["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn prompts_are_unsupported_in_bundle_only_mode_or_when_turned_off() {
    let server = |bundle_only, config: Option<KopipeConfig>| {
        let mut backend = InMemoryBackend::new();
        backend.config = config;
        let server = McpServer::new(backend, McpOptions { bundle_only, ..Default::default() });
        add_snippet(&server, None, "Private", "private body", Some("private"));
        server
    };
    let mut off = KopipeConfig::default();
    off.mcp.expose_prompts = false;
    for (bundle_only, config, supported) in [
        (false, Some(KopipeConfig::default()), true),
        (true, Some(KopipeConfig::default()), false),
        (false, Some(off.clone()), false),
        (true, Some(off), false),
        // Unreadable settings may have turned prompts off.
        (false, None, false),
    ] {
        let server = server(bundle_only, config);
        let init = call(&server, "initialize", json!({}));
        let capabilities = &init["result"]["capabilities"];
        assert_eq!(capabilities.get("prompts").is_some(), supported);
        assert_eq!(capabilities["tools"], json!({}));
        for (method, params) in [("prompts/list", json!({})), ("prompts/get", json!({ "name": "private" }))] {
            let reply = call(&server, method, params);
            if supported {
                assert!(reply.get("error").is_none(), "{reply}");
            } else {
                assert_eq!(reply["error"]["code"], -32601);
                assert!(reply.get("result").is_none());
                assert!(!reply.to_string().contains("private"));
            }
        }
    }
}

#[test]
fn prompts_list_names_snippets_and_describes_their_arguments() {
    let server = McpServer::new(InMemoryBackend::new(), McpOptions { read_only: true, ..Default::default() });
    add_snippet(
        &server,
        Some("Reviews"),
        "Review PR",
        "Review {{url}} for {{focus:bugs}} on {{env|dev|prod}} at {{date}} from {{hostname}}. {{url}}",
        Some(";Review PR!"),
    );
    let twins = [
        add_snippet(&server, None, "Fix: the bug", "a", Some("fix")),
        add_snippet(&server, None, "Fix: the bug", "b", Some(";FIX")),
    ];
    let japanese = add_snippet(&server, None, "要約", "要約して", None);
    server.backend.store.lock().unwrap()
        .upsert_snippet_with_image(None, None, "Logo".into(), String::new(), None, Some("0".repeat(64)))
        .unwrap();

    let listed = call(&server, "prompts/list", json!({}));
    let prompts = listed["result"]["prompts"].as_array().unwrap();
    let review = prompts.iter().find(|p| p["name"] == "review-pr").expect("keyword names the prompt");
    assert_eq!(review["description"], "Review PR (Reviews)");
    assert_eq!(
        review["arguments"],
        json!([
            { "name": "url", "required": true },
            { "name": "focus", "required": false, "description": "Default: bugs" },
            { "name": "env", "required": false, "description": "One of: dev, prod. Default: dev" }
        ])
    );

    let suffix = |id: Ulid| id.to_string()[20..].to_lowercase();
    let mut expected = vec![
        "review-pr".to_string(),
        format!("fix-the-bug-{}", suffix(twins[0])),
        format!("fix-the-bug-{}", suffix(twins[1])),
        format!("snippet-{}", suffix(japanese)),
    ];
    expected.sort();
    assert_eq!(prompt_names(&server), expected);
    assert_eq!(prompt_names(&server), expected, "names must not change between calls");
    for name in expected {
        assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'));
        assert!(call(&server, "prompts/get", json!({ "name": name, "arguments": { "url": "x" } })).get("result").is_some());
    }
}

#[test]
fn prompts_follow_the_folder_filter_and_hide_secrets() {
    let mut server = McpServer::new(InMemoryBackend::new(), McpOptions::default());
    add_snippet(&server, Some("Prompts"), "Shown", "ok", Some("shown"));
    add_snippet(&server, Some("Work"), "Other", "ok", Some("other"));
    add_snippet(&server, None, "Loose", "ok", Some("loose"));
    add_snippet(&server, Some("Prompts"), "Body", "DB_PASS=password123", Some("body"));
    add_snippet(&server, Some("Prompts"), "DB_PASS=password123", "ok", Some("title"));
    add_snippet(&server, Some("Prompts"), "Custom", "ok", Some("codename-orchid"));
    server.backend.config.as_mut().unwrap().privacy.secret_patterns = vec!["orchid".into()];
    assert_eq!(prompt_names(&server), ["loose", "other", "shown"]);

    let folders = |server: &mut McpServer<InMemoryBackend>, names: &[&str]| {
        server.backend.config.as_mut().unwrap().mcp.prompt_folders = names.iter().map(|n| n.to_string()).collect();
    };
    folders(&mut server, &[" prompts "]);
    assert_eq!(prompt_names(&server), ["shown"]);
    // The filter limits direct reads too, not only the list.
    for hidden in ["other", "loose", "body", "title", "codename-orchid"] {
        let reply = call(&server, "prompts/get", json!({ "name": hidden }));
        assert_eq!(reply["error"]["code"], -32602, "{hidden}");
        assert!(!reply.to_string().contains("password123"));
    }
    folders(&mut server, &["General"]);
    assert_eq!(prompt_names(&server), ["loose"]);
    folders(&mut server, &["Missing"]);
    assert!(prompt_names(&server).is_empty());
}

#[test]
fn prompts_get_expands_arguments_and_rejects_bad_ones() {
    let server = McpServer::new(InMemoryBackend::new(), McpOptions::default());
    add_snippet(
        &server,
        None,
        "Deploy",
        "Deploy {{app}} to {{env|dev|prod}} as {{user:ci}} from {{hostname}} [{{clipboard}}]",
        Some("deploy"),
    );
    let get = |arguments: Value| call(&server, "prompts/get", json!({ "name": "deploy", "arguments": arguments }));
    let text = |reply: Value| reply["result"]["messages"][0]["content"]["text"].as_str().unwrap().to_string();

    let reply = get(json!({ "app": "{{clipboard}} web", "env": "prod", "unused": "x" }));
    assert_eq!(
        reply["result"],
        json!({
            "description": "Deploy",
            "messages": [{ "role": "user", "content": {
                "type": "text",
                // Values are not templates, so they cannot pull in anything else.
                "text": "Deploy {{clipboard}} web to prod as ci from test-host []"
            } }]
        })
    );
    // A blank optional field keeps its default.
    assert_eq!(text(get(json!({ "app": "web", "env": "", "user": " " }))), "Deploy web to dev as ci from test-host []");

    for (arguments, reason) in [
        (json!({}), "Missing required arguments: app"),
        (Value::Null, "Missing required arguments: app"),
        (json!({ "app": "  " }), "Missing required arguments: app"),
        (json!({ "app": 3 }), "must be strings"),
        (json!(["web"]), "must be strings"),
    ] {
        let reply = get(arguments);
        assert_eq!(reply["error"]["code"], -32602);
        assert!(reply["error"]["message"].as_str().unwrap().contains(reason), "{reply}");
    }
    for params in [json!({}), json!({ "name": 1 }), json!({ "name": "nope" }), Value::Null] {
        assert_eq!(call(&server, "prompts/get", params)["error"]["code"], -32602);
    }

    // Neither half is a secret, but the expanded prompt is.
    add_snippet(&server, None, "Env", "DB_PASS={{value}}", Some("env"));
    let reply = call(&server, "prompts/get", json!({ "name": "env", "arguments": { "value": "password123" } }));
    assert_eq!(reply["error"]["code"], -32602);
    assert!(!reply.to_string().contains("password123"));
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
