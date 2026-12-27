use crate::http_util::{
    check_bearer_auth, read_http_request, write_http_response, write_json_response,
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
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = stream.set_nonblocking(false);
                let srv = server.clone();
                let tok = auth_token.clone();
                thread::spawn(move || {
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

fn handle_mcp_http_connection<B: McpBackend>(
    mut stream: TcpStream,
    server: &McpServer<B>,
    auth_token: &str,
) -> Result<()> {
    let req = read_http_request(&stream, MAX_MCP_BODY)?;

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
        return write_json_response(
            &mut stream,
            401,
            "Unauthorized",
            &json!({ "error": "unauthorized" }),
        );
    }

    if req.method != "POST" || (req.path != "/mcp" && req.path != "/") {
        return write_json_response(
            &mut stream,
            404,
            "Not Found",
            &json!({ "error": "use POST /mcp for MCP Streamable HTTP JSON-RPC requests" }),
        );
    }

    let raw = String::from_utf8(req.body).context("MCP HTTP request body must be UTF-8")?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return write_json_response(
            &mut stream,
            400,
            "Bad Request",
            &json!({ "error": "empty JSON-RPC body" }),
        );
    }

    // Support both single JSON-RPC request and JSON-RPC batch arrays.
    if trimmed.starts_with('[') {
        let items: Vec<Value> = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                return write_json_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32700, "message": format!("Parse error: {err}") } }),
                );
            }
        };
        let mut responses = Vec::new();
        for item in items {
            if let Ok(line) = serde_json::to_string(&item)
                && let Some(resp) = server.handle_line(&line)
            {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return write_http_response(&mut stream, 202, "Accepted", "application/json", &[]);
        }
        return write_json_response(&mut stream, 200, "OK", &Value::Array(responses));
    }

    match server.handle_line(trimmed) {
        Some(resp) => write_json_response(&mut stream, 200, "OK", &resp),
        None => write_http_response(&mut stream, 202, "Accepted", "application/json", &[]),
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
