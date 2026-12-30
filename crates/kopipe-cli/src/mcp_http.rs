use crate::http_util::{
    HttpRequest, check_bearer_auth, read_http_request, take_connection_slot, write_http_read_error,
    write_http_response_with_headers, write_json_response, write_json_response_with_headers,
};
use crate::mcp::{LiveMcpBackend, McpBackend, McpOptions, McpServer};
use anyhow::{Context, Result};
use kopipe_platform::{query_tailscale_status, resolve_bind_addr};
use serde_json::{Value, json};
#[cfg(test)]
use std::net::SocketAddr;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const MAX_MCP_BODY: usize = 16 * 1024 * 1024;
const MCP_ALLOW_METHODS: &str = "POST, DELETE";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailscaleMcpConfig {
    pub bind: String,
    pub port: u16,
    pub auth_token: String,
    pub read_only: bool,
    pub bundle_only: bool,
}

/// Bind and serve kopipe MCP over Streamable HTTP on the machine's Tailscale IP.
/// Secret tools (`secret_list`, `secret_get`) are unconditionally disabled for remote MCP.
pub fn run_tailscale_mcp_server(
    cfg: TailscaleMcpConfig,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let bind = cfg.bind.trim();
    let ts_status = if bind.is_empty() || bind.eq_ignore_ascii_case("tailscale") {
        query_tailscale_status()
    } else {
        kopipe_core::TailscaleStatus::unavailable("direct bind")
    };
    let addr = resolve_bind_addr(&cfg.bind, cfg.port, &ts_status)?;
    let listener = TcpListener::bind(addr)
        .with_context(|| format!("bind Tailscale MCP server on {addr}"))?;
    tracing::info!(
        "kopipe Tailscale MCP server listening on http://{addr}/mcp (secrets disabled)"
    );
    let options = McpOptions {
        read_only: cfg.read_only,
        bundle_only: cfg.bundle_only,
        disable_secrets: true,
    };
    let server = Arc::new(McpServer::new(LiveMcpBackend::default_live(), options));
    serve_mcp_listener(listener, server, cfg.auth_token, shutdown)
}

pub fn serve_mcp_listener<B: McpBackend + Send + Sync + 'static>(
    listener: TcpListener,
    server: Arc<McpServer<B>>,
    auth_token: String,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    listener.set_nonblocking(true)?;
    let auth_token = Arc::new(auth_token);
    let slots = Arc::new(());
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let Some(slot) = take_connection_slot(&slots) else {
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let srv = server.clone();
                let tok = auth_token.clone();
                thread::spawn(move || {
                    let _slot = slot;
                    if let Err(err) = handle_mcp_http_connection(stream, &srv, &tok) {
                        tracing::debug!("MCP HTTP connection error: {err:#}");
                    }
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                tracing::warn!("MCP HTTP accept error: {err:#}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

fn is_json_content_type(req: &HttpRequest) -> bool {
    let Some(raw) = req.header("content-type") else {
        return false;
    };
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
}

fn handle_mcp_http_connection<B: McpBackend>(
    mut stream: TcpStream,
    server: &McpServer<B>,
    auth_token: &str,
) -> Result<()> {
    let req = match read_http_request(&stream, MAX_MCP_BODY) {
        Ok(req) => req,
        Err(err) => {
            if write_http_read_error(&mut stream, &err)? {
                return Ok(());
            }
            return Err(err);
        }
    };

    if req.method == "GET" && req.path == "/health" {
        return write_json_response(
            &mut stream,
            200,
            "OK",
            &json!({
                "ok": true,
                "server": "kopipe-mcp",
                "transport": "streamable-http",
                "secrets_enabled": false,
            }),
        );
    }

    if !check_bearer_auth(&req, auth_token) {
        return write_json_response_with_headers(
            &mut stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", "Bearer")],
            &json!({ "error": "unauthorized" }),
        );
    }

    if req.path != "/mcp" && req.path != "/" {
        return write_json_response(
            &mut stream,
            404,
            "Not Found",
            &json!({ "error": "not found; use /mcp for MCP Streamable HTTP" }),
        );
    }

    match req.method.as_str() {
        // Stateless server: acknowledge session termination cleanly.
        "DELETE" => {
            return write_http_response_with_headers(
                &mut stream,
                204,
                "No Content",
                None,
                &[],
                &[],
            );
        }
        // Per MCP Streamable HTTP spec, servers without standalone SSE streams return 405 to GET.
        "GET" => {
            return write_json_response_with_headers(
                &mut stream,
                405,
                "Method Not Allowed",
                &[("Allow", MCP_ALLOW_METHODS)],
                &json!({ "error": "SSE stream not offered; use POST /mcp for JSON-RPC requests" }),
            );
        }
        "POST" => {}
        _ => {
            return write_json_response_with_headers(
                &mut stream,
                405,
                "Method Not Allowed",
                &[("Allow", MCP_ALLOW_METHODS)],
                &json!({ "error": "method not allowed; use POST /mcp or DELETE /mcp" }),
            );
        }
    }

    if !is_json_content_type(&req) {
        return write_json_response(
            &mut stream,
            415,
            "Unsupported Media Type",
            &json!({ "error": "Content-Type must be application/json" }),
        );
    }

    let raw = match String::from_utf8(req.body) {
        Ok(s) => s,
        Err(err) => {
            return write_json_response(
                &mut stream,
                400,
                "Bad Request",
                &json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: invalid UTF-8: {err}") }
                }),
            );
        }
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return write_json_response(
            &mut stream,
            400,
            "Bad Request",
            &json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32600, "message": "Invalid Request: empty JSON-RPC body" }
            }),
        );
    }

    let parsed: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => {
            return write_json_response(
                &mut stream,
                400,
                "Bad Request",
                &json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                }),
            );
        }
    };

    match parsed {
        Value::Array(items) => {
            if items.is_empty() {
                return write_json_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32600, "message": "Invalid Request: empty batch" }
                    }),
                );
            }
            let mut responses = Vec::new();
            for item in items {
                if let Some(resp) = server.handle_value(item) {
                    responses.push(resp);
                }
            }
            if responses.is_empty() {
                return write_http_response_with_headers(
                    &mut stream,
                    202,
                    "Accepted",
                    Some("application/json"),
                    &[],
                    &[],
                );
            }
            write_json_response(&mut stream, 200, "OK", &Value::Array(responses))
        }
        Value::Object(_) => match server.handle_value(parsed) {
            Some(resp) => write_json_response(&mut stream, 200, "OK", &resp),
            None => write_http_response_with_headers(
                &mut stream,
                202,
                "Accepted",
                Some("application/json"),
                &[],
                &[],
            ),
        },
        _ => write_json_response(
            &mut stream,
            400,
            "Bad Request",
            &json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32600, "message": "Invalid Request: expected JSON object or batch array" }
            }),
        ),
    }
}

pub fn print_tailscale_mcp_config(cfg: &TailscaleMcpConfig) {
    let ts = query_tailscale_status();
    let host = ts
        .self_node
        .as_ref()
        .map(|n| {
            let dns = n.dns_name.trim_end_matches('.');
            if !dns.is_empty() {
                dns.to_string()
            } else {
                ts.self_ipv4().unwrap_or("100.x.y.z").to_string()
            }
        })
        .unwrap_or_else(|| "100.x.y.z".to_string());
    let url = format!("http://{host}:{}/mcp", cfg.port);
    let mut entry = json!({
        "type": "http",
        "url": url,
    });
    if !cfg.auth_token.trim().is_empty() {
        entry["headers"] = json!({
            "Authorization": format!("Bearer {}", cfg.auth_token.trim())
        });
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "kopipe-remote": entry
            }
        }))
        .unwrap_or_default()
    );
}

#[cfg(test)]
pub fn spawn_test_mcp_http<B: McpBackend + Send + Sync + 'static>(
    backend: B,
    mut options: McpOptions,
    auth_token: String,
) -> Result<(SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>)> {
    options.disable_secrets = true;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let bound = listener.local_addr()?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = shutdown.clone();
    let server = Arc::new(McpServer::new(backend, options));
    let handle = thread::spawn(move || {
        let _ = serve_mcp_listener(listener, server, auth_token, flag);
    });
    Ok((bound, shutdown, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_util::{HttpClientRequest, http_request};
    use kopipe_core::{
        ContextBundle, HistoryItem, HistoryQuery, KopipeConfig, SecretItem, SecretSummary,
        SharedBundle, Snippet, SnippetBundle, StatsSummary,
    };
    use kopipe_platform::ShellHistoryEntry;
    use std::io::Write;
    use ulid::Ulid;

    struct DummyBackend;

    impl McpBackend for DummyBackend {
        fn history_config(&self) -> Result<KopipeConfig> {
            Ok(KopipeConfig::default())
        }
        fn search_history(&self, _: HistoryQuery, _: bool) -> Result<Vec<HistoryItem>> {
            Ok(Vec::new())
        }
        fn get_item(&self, _: Option<Ulid>) -> Result<Option<HistoryItem>> {
            Ok(None)
        }
        fn load_blob(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn write_clipboard(&self, _: String, _: bool, _: Option<String>) -> Result<()> {
            Ok(())
        }
        fn list_snippets(&self, _: &str) -> Result<SnippetBundle> {
            Ok(SnippetBundle {
                folders: Vec::new(),
                snippets: Vec::new(),
            })
        }
        fn save_snippet(
            &self,
            _: Option<String>,
            _: String,
            _: String,
            _: Option<String>,
        ) -> Result<Snippet> {
            anyhow::bail!("unused")
        }
        fn delete_snippet(&self, _: Ulid) -> Result<bool> {
            Ok(false)
        }
        fn toggle_pin(&self, _: Ulid) -> Result<Option<bool>> {
            Ok(None)
        }
        fn search_shell_history(
            &self,
            _: &str,
            _: usize,
            _: &KopipeConfig,
        ) -> Result<Vec<ShellHistoryEntry>> {
            Ok(Vec::new())
        }
        fn list_secrets(&self, _: &str) -> Result<Vec<SecretSummary>> {
            panic!("secret_list backend must never be called over Tailscale HTTP MCP");
        }
        fn request_secret_access(
            &self,
            _: Ulid,
            _: String,
            _: Option<String>,
        ) -> Result<Result<(SecretItem, String), String>> {
            panic!("secret_get backend must never be called over Tailscale HTTP MCP");
        }
        fn stats(&self) -> Result<StatsSummary> {
            anyhow::bail!("unused")
        }
        fn hostname(&self) -> Result<String> {
            Ok(String::new())
        }
        fn get_shared_bundle(&self, _: Ulid) -> Result<SharedBundle> {
            anyhow::bail!("not found")
        }
        fn create_bundle(&self, _: String, _: Vec<Ulid>, _: String) -> Result<ContextBundle> {
            anyhow::bail!("unused")
        }
    }

    #[test]
    fn streamable_http_methods_auth_content_type_and_json_validation() -> Result<()> {
        let (addr, shutdown, handle) =
            spawn_test_mcp_http(DummyBackend, McpOptions::default(), "secret-tok".into())?;

        // GET /health does not require auth.
        let health = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "GET", "/health")
                .max_response_bytes(4096),
        )?;
        assert_eq!(health.status, 200);
        let hj: Value = serde_json::from_slice(&health.body)?;
        assert_eq!(hj["secrets_enabled"], false);

        // Unauthorized requests return 401 with WWW-Authenticate.
        for (method, path) in [("GET", "/mcp"), ("DELETE", "/mcp"), ("POST", "/mcp")] {
            let resp = http_request(
                &HttpClientRequest::new("127.0.0.1", addr.port(), method, path)
                    .auth_token("wrong")
                    .content_type(Some("application/json"))
                    .body(b"{}")
                    .max_response_bytes(4096),
            )?;
            assert_eq!(resp.status, 401, "{method} {path}");
            assert_eq!(resp.headers.get("www-authenticate").map(String::as_str), Some("Bearer"));
        }

        // Unknown path returns 404.
        let missing = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/unknown")
                .auth_token("secret-tok")
                .content_type(Some("application/json"))
                .body(b"{}")
                .max_response_bytes(4096),
        )?;
        assert_eq!(missing.status, 404);

        // GET /mcp and PUT /mcp return 405 with Allow: POST, DELETE.
        for method in ["GET", "PUT"] {
            let resp = http_request(
                &HttpClientRequest::new("127.0.0.1", addr.port(), method, "/mcp")
                    .auth_token("secret-tok")
                    .max_response_bytes(4096),
            )?;
            assert_eq!(resp.status, 405, "{method} /mcp");
            assert_eq!(resp.headers.get("allow").map(String::as_str), Some(MCP_ALLOW_METHODS));
        }

        // DELETE /mcp terminates stateless session cleanly with 204.
        let del = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "DELETE", "/mcp")
                .auth_token("secret-tok")
                .max_response_bytes(4096),
        )?;
        assert_eq!(del.status, 204);
        assert!(del.body.is_empty());

        // Missing or non-JSON Content-Type returns 415.
        for ct in [None, Some("text/plain"), Some("application/x-www-form-urlencoded")] {
            let resp = http_request(
                &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                    .auth_token("secret-tok")
                    .content_type(ct)
                    .body(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#)
                    .max_response_bytes(4096),
            )?;
            assert_eq!(resp.status, 415, "ct={ct:?}");
        }

        // Content-Type with charset parameter is accepted.
        let ok = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("secret-tok")
                .content_type(Some("application/json; charset=utf-8"))
                .body(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#)
                .max_response_bytes(4096),
        )?;
        assert_eq!(ok.status, 200);
        assert_eq!(serde_json::from_slice::<Value>(&ok.body)?["id"], 1);

        // Empty body, invalid JSON, empty batch, and non-object JSON return 400.
        for bad_body in [&b""[..], b"   ", b"{not json", b"[]", b"42", b"\"str\""] {
            let resp = http_request(
                &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                    .auth_token("secret-tok")
                    .content_type(Some("application/json"))
                    .body(bad_body)
                    .max_response_bytes(4096),
            )?;
            assert_eq!(resp.status, 400, "body={:?}", String::from_utf8_lossy(bad_body));
            let err_json: Value = serde_json::from_slice(&resp.body)?;
            assert!(err_json["error"]["code"].is_i64());
        }

        shutdown.store(true, Ordering::Release);
        let _ = handle.join();
        Ok(())
    }

    #[test]
    fn handles_notifications_batches_chunked_requests_and_blocks_secrets() -> Result<()> {
        let (addr, shutdown, handle) =
            spawn_test_mcp_http(DummyBackend, McpOptions::default(), "tok".into())?;

        // Single notification returns 202 Accepted with empty body.
        let notif = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("tok")
                .content_type(Some("application/json"))
                .body(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .max_response_bytes(4096),
        )?;
        assert_eq!(notif.status, 202);
        assert!(notif.body.is_empty());

        // Notification-only batch returns 202 Accepted.
        let notif_batch = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("tok")
                .content_type(Some("application/json"))
                .body(br#"[{"jsonrpc":"2.0","method":"notifications/initialized"}]"#)
                .max_response_bytes(4096),
        )?;
        assert_eq!(notif_batch.status, 202);
        assert!(notif_batch.body.is_empty());

        // Mixed batch: ping + notification + secret_list + secret_get + invalid item.
        // Secret backend panics if invoked, proving complete blocking.
        let batch_body = serde_json::to_vec(&json!([
            { "jsonrpc": "2.0", "id": 10, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
            { "jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": { "name": "secret_list", "arguments": {} } },
            { "jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": { "name": "secret_get", "arguments": { "id": Ulid::new().to_string() } } },
            123
        ]))?;
        let batch = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "POST", "/mcp")
                .auth_token("tok")
                .content_type(Some("application/json"))
                .body(&batch_body)
                .max_response_bytes(65536),
        )?;
        assert_eq!(batch.status, 200);
        let arr: Vec<Value> = serde_json::from_slice(&batch.body)?;
        assert_eq!(arr.len(), 4);
        assert_eq!(arr[0]["id"], 10);
        assert_eq!(arr[1]["id"], 11);
        assert_eq!(arr[1]["result"]["isError"], true);
        assert_eq!(arr[2]["id"], 12);
        assert_eq!(arr[2]["result"]["isError"], true);
        assert_eq!(arr[3]["error"]["code"], -32600);

        // Chunked Transfer-Encoding POST /mcp succeeds.
        let payload = br#"{"jsonrpc":"2.0","id":77,"method":"ping"}"#;
        let part1 = &payload[..15];
        let part2 = &payload[15..];
        let mut raw_stream = TcpStream::connect(addr)?;
        let raw_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer tok\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            addr.port(),
            part1.len(),
            std::str::from_utf8(part1)?,
            part2.len(),
            std::str::from_utf8(part2)?,
        );
        raw_stream.write_all(raw_req.as_bytes())?;
        raw_stream.flush()?;
        let mut raw_resp = String::new();
        std::io::Read::read_to_string(&mut raw_stream, &mut raw_resp)?;
        assert!(raw_resp.starts_with("HTTP/1.1 200 OK"), "{raw_resp}");
        let body_str = raw_resp.split_once("\r\n\r\n").unwrap().1;
        let parsed: Value = serde_json::from_str(body_str)?;
        assert_eq!(parsed["id"], 77);

        shutdown.store(true, Ordering::Release);
        let _ = handle.join();
        Ok(())
    }
}
