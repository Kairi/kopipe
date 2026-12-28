use anyhow::{Context, Result, bail};
use std::sync::Arc;
use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(15);
pub const MAX_REQUEST_LINE_BYTES: usize = 8 * 1024;
pub const MAX_HEADER_LINE_BYTES: usize = 16 * 1024;
pub const MAX_HEADER_COUNT: usize = 128;
pub const MAX_CHUNK_LINE_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpReadError {
    Empty,
    BadRequest(String),
    HeaderTooLarge(String),
    PayloadTooLarge(String),
    /// Sent by a web page.
    FromBrowser,
}

impl fmt::Display for HttpReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty HTTP request"),
            Self::BadRequest(msg) | Self::HeaderTooLarge(msg) | Self::PayloadTooLarge(msg) => {
                f.write_str(msg)
            }
            Self::FromBrowser => f.write_str("requests from web pages are not allowed"),
        }
    }
}

impl std::error::Error for HttpReadError {}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    pub fn bearer_token(&self) -> Option<&str> {
        let auth = self.header("authorization")?;
        auth.strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
            .map(str::trim)
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    #[allow(dead_code)]
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub fn check_bearer_auth(req: &HttpRequest, expected: &str) -> bool {
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    let Some(provided) = req.bearer_token() else {
        return false;
    };
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
    label: &str,
) -> Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader
        .by_ref()
        .take((max_bytes + 1) as u64)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(HttpReadError::HeaderTooLarge(format!(
            "{label} exceeds limit ({max_bytes} bytes)"
        ))
        .into());
    }
    let line = String::from_utf8(buf)
        .map_err(|_| HttpReadError::BadRequest(format!("{label} is not valid UTF-8")))?;
    Ok(Some(line))
}

fn read_chunked_body<R: BufRead>(reader: &mut R, max_body_bytes: usize) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let Some(size_line) = read_bounded_line(reader, MAX_CHUNK_LINE_BYTES, "HTTP chunk header")?
        else {
            return Err(HttpReadError::BadRequest("unexpected EOF in chunked body".into()).into());
        };
        let trimmed = size_line.trim_end_matches(['\r', '\n']);
        let size_hex = trimmed.split(';').next().unwrap_or("").trim();
        if size_hex.is_empty() {
            return Err(HttpReadError::BadRequest("empty HTTP chunk size".into()).into());
        }
        let chunk_size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| HttpReadError::BadRequest(format!("invalid HTTP chunk size '{size_hex}'")))?;

        if chunk_size == 0 {
            let mut trailer_count = 0usize;
            loop {
                let Some(line) =
                    read_bounded_line(reader, MAX_HEADER_LINE_BYTES, "HTTP trailer header")?
                else {
                    break;
                };
                if line.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
                trailer_count += 1;
                if trailer_count > MAX_HEADER_COUNT {
                    return Err(
                        HttpReadError::HeaderTooLarge("too many HTTP trailer headers".into())
                            .into(),
                    );
                }
            }
            break;
        }

        let next_total = body
            .len()
            .checked_add(chunk_size)
            .ok_or_else(|| HttpReadError::PayloadTooLarge("HTTP chunked body size overflow".into()))?;
        if next_total > max_body_bytes {
            return Err(HttpReadError::PayloadTooLarge(format!(
                "HTTP body exceeds limit ({next_total} > {max_body_bytes})"
            ))
            .into());
        }

        let start = body.len();
        body.resize(next_total, 0);
        reader.read_exact(&mut body[start..]).map_err(|err| {
            if err.kind() == std::io::ErrorKind::UnexpectedEof {
                anyhow::Error::new(HttpReadError::BadRequest(
                    "truncated HTTP chunk payload".into(),
                ))
            } else {
                err.into()
            }
        })?;

        let mut crlf = [0u8; 1];
        reader.read_exact(&mut crlf).map_err(|err| {
            if err.kind() == std::io::ErrorKind::UnexpectedEof {
                anyhow::Error::new(HttpReadError::BadRequest(
                    "missing line ending after HTTP chunk".into(),
                ))
            } else {
                err.into()
            }
        })?;
        if crlf[0] == b'\r' {
            let mut lf = [0u8; 1];
            reader.read_exact(&mut lf).map_err(|err| {
                if err.kind() == std::io::ErrorKind::UnexpectedEof {
                    anyhow::Error::new(HttpReadError::BadRequest(
                        "incomplete CRLF after HTTP chunk".into(),
                    ))
                } else {
                    err.into()
                }
            })?;
            if lf[0] != b'\n' {
                return Err(HttpReadError::BadRequest(
                    "invalid CRLF after HTTP chunk".into(),
                )
                .into());
            }
        } else if crlf[0] != b'\n' {
            return Err(
                HttpReadError::BadRequest("missing CRLF after HTTP chunk".into()).into(),
            );
        }
    }
    Ok(body)
}

/// Requests one server handles at the same time. A client that is turned away tries again.
const MAX_CONNECTIONS: usize = 32;

/// A place among the running requests, free again when dropped. `None` when all are taken.
pub fn take_connection_slot(slots: &Arc<()>) -> Option<Arc<()>> {
    let slot = slots.clone();
    (Arc::strong_count(slots) <= MAX_CONNECTIONS + 1).then_some(slot)
}

pub fn read_http_request(stream: &TcpStream, max_body_bytes: usize) -> Result<HttpRequest> {
    stream.set_read_timeout(Some(DEFAULT_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(DEFAULT_IO_TIMEOUT))?;

    let mut reader = BufReader::new(stream);
    read_http_request_from_reader(&mut reader, max_body_bytes)
}

pub fn read_http_request_from_reader<R: BufRead>(
    reader: &mut R,
    max_body_bytes: usize,
) -> Result<HttpRequest> {
    let Some(request_line) =
        read_bounded_line(reader, MAX_REQUEST_LINE_BYTES, "HTTP request line")?
    else {
        return Err(HttpReadError::Empty.into());
    };
    let mut parts = request_line.trim_end_matches(['\r', '\n']).split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpReadError::BadRequest("missing HTTP method".into()))?
        .to_string();
    let raw_target = parts
        .next()
        .ok_or_else(|| HttpReadError::BadRequest("missing HTTP path".into()))?;
    let version = parts
        .next()
        .ok_or_else(|| HttpReadError::BadRequest("missing HTTP version".into()))?;
    if !version.starts_with("HTTP/") || parts.next().is_some() {
        return Err(HttpReadError::BadRequest("invalid HTTP request line".into()).into());
    }
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_string();

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_count = 0usize;
    loop {
        let Some(line) = read_bounded_line(reader, MAX_HEADER_LINE_BYTES, "HTTP header line")?
        else {
            break;
        };
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            return Err(HttpReadError::HeaderTooLarge("too many HTTP headers".into()).into());
        }
        let Some((k, v)) = trimmed.split_once(':') else {
            return Err(HttpReadError::BadRequest("malformed HTTP header".into()).into());
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().to_string();
        if key.is_empty() {
            return Err(HttpReadError::BadRequest("empty HTTP header name".into()).into());
        }
        if key == "content-length" {
            if let Some(prev) = headers.get(&key)
                && prev != &val
            {
                return Err(HttpReadError::BadRequest(
                    "conflicting Content-Length headers".into(),
                )
                .into());
            }
            headers.insert(key, val);
        } else if key == "transfer-encoding" {
            headers
                .entry(key)
                .and_modify(|prev| {
                    prev.push_str(", ");
                    prev.push_str(&val);
                })
                .or_insert(val);
        } else {
            headers.insert(key, val);
        }
    }

    // A page open in a browser on a trusted computer could otherwise reach the servers.
    // Browsers add this header, and neither kopipe nor MCP clients do.
    if headers.contains_key("origin") {
        return Err(HttpReadError::FromBrowser.into());
    }

    let body = if let Some(te) = headers.get("transfer-encoding") {
        if headers.contains_key("content-length") {
            return Err(HttpReadError::BadRequest(
                "conflicting Transfer-Encoding and Content-Length headers".into(),
            )
            .into());
        }
        let codings: Vec<String> = te
            .split(',')
            .map(|c| c.trim().to_ascii_lowercase())
            .filter(|c| !c.is_empty())
            .collect();
        if codings.is_empty() || codings.iter().any(|c| c != "chunked") {
            return Err(HttpReadError::BadRequest(format!(
                "unsupported Transfer-Encoding '{te}'"
            ))
            .into());
        }
        read_chunked_body(reader, max_body_bytes)?
    } else if let Some(raw_len) = headers.get("content-length") {
        let content_length: usize = raw_len
            .parse()
            .map_err(|_| HttpReadError::BadRequest(format!("invalid Content-Length '{raw_len}'")))?;
        if content_length > max_body_bytes {
            return Err(HttpReadError::PayloadTooLarge(format!(
                "HTTP body exceeds limit ({content_length} > {max_body_bytes})"
            ))
            .into());
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body).map_err(|err| {
                if err.kind() == std::io::ErrorKind::UnexpectedEof {
                    anyhow::Error::new(HttpReadError::BadRequest("truncated HTTP body".into()))
                } else {
                    err.into()
                }
            })?;
        }
        body
    } else {
        Vec::new()
    };

    Ok(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

/// Write an HTTP error response when `read_http_request` fails with a structured `HttpReadError`.
/// Returns `Ok(true)` if the error was handled and responded to, or `Ok(false)` for I/O errors.
pub fn write_http_read_error(stream: &mut TcpStream, err: &anyhow::Error) -> Result<bool> {
    let Some(http_err) = err.downcast_ref::<HttpReadError>() else {
        return Ok(false);
    };
    match http_err {
        HttpReadError::Empty => Ok(true),
        HttpReadError::FromBrowser => {
            let _ = write_json_response(
                stream,
                403,
                "Forbidden",
                &serde_json::json!({ "error": http_err.to_string() }),
            );
            Ok(true)
        }
        HttpReadError::BadRequest(msg) => {
            let _ = write_json_response(
                stream,
                400,
                "Bad Request",
                &serde_json::json!({ "error": msg }),
            );
            Ok(true)
        }
        HttpReadError::HeaderTooLarge(msg) => {
            let _ = write_json_response(
                stream,
                431,
                "Request Header Fields Too Large",
                &serde_json::json!({ "error": msg }),
            );
            Ok(true)
        }
        HttpReadError::PayloadTooLarge(msg) => {
            let _ = write_json_response(
                stream,
                413,
                "Payload Too Large",
                &serde_json::json!({ "error": msg }),
            );
            Ok(true)
        }
    }
}

pub fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    write_http_response_with_headers(stream, status, reason, Some(content_type), &[], body)
}

pub fn write_http_response_with_headers(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Result<()> {
    let mut header = format!("HTTP/1.1 {status} {reason}\r\n");
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    for (k, v) in extra_headers {
        header.push_str(&format!("{k}: {v}\r\n"));
    }
    header.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    stream.write_all(header.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;
    Ok(())
}

pub fn write_json_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    value: &serde_json::Value,
) -> Result<()> {
    write_json_response_with_headers(stream, status, reason, &[], value)
}

pub fn write_json_response_with_headers(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    extra_headers: &[(&str, &str)],
    value: &serde_json::Value,
) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    write_http_response_with_headers(
        stream,
        status,
        reason,
        Some("application/json"),
        extra_headers,
        &body,
    )
}

pub fn write_json_bytes(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &[u8],
) -> Result<()> {
    write_http_response(stream, status, reason, "application/json", body)
}

pub struct HttpClientRequest<'a> {
    pub host: &'a str,
    pub port: u16,
    pub method: &'a str,
    pub path: &'a str,
    pub auth_token: &'a str,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
    pub max_response_bytes: usize,
}

impl<'a> HttpClientRequest<'a> {
    pub fn new(host: &'a str, port: u16, method: &'a str, path: &'a str) -> Self {
        Self {
            host,
            port,
            method,
            path,
            auth_token: "",
            content_type: None,
            body: &[],
            max_response_bytes: 16 * 1024 * 1024,
        }
    }

    pub fn auth_token(mut self, auth_token: &'a str) -> Self {
        self.auth_token = auth_token;
        self
    }

    pub fn content_type(mut self, content_type: Option<&'a str>) -> Self {
        self.content_type = content_type;
        self
    }

    pub fn body(mut self, body: &'a [u8]) -> Self {
        self.body = body;
        self
    }

    pub fn max_response_bytes(mut self, max_response_bytes: usize) -> Self {
        self.max_response_bytes = max_response_bytes;
        self
    }
}

pub fn http_request(request: &HttpClientRequest<'_>) -> Result<HttpResponse> {
    let HttpClientRequest {
        host,
        port,
        method,
        path,
        auth_token,
        content_type,
        body,
        max_response_bytes,
    } = *request;
    let addr = resolve_socket_addr(host, port)?;
    let mut stream = TcpStream::connect_timeout(&addr, DEFAULT_CONNECT_TIMEOUT)
        .with_context(|| format!("connect to {host}:{port}"))?;
    stream.set_read_timeout(Some(DEFAULT_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(DEFAULT_IO_TIMEOUT))?;

    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         User-Agent: kopipe/{}\r\n\
         Accept: application/json\r\n\
         Connection: close\r\n",
        env!("CARGO_PKG_VERSION")
    );
    if !auth_token.trim().is_empty() {
        req.push_str(&format!("Authorization: Bearer {}\r\n", auth_token.trim()));
    }
    if let Some(ct) = content_type {
        req.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT") {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let status_line = read_bounded_line(&mut reader, MAX_REQUEST_LINE_BYTES, "HTTP status line")?
        .context("empty HTTP response")?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .context("missing HTTP status code")?
        .parse()
        .context("invalid HTTP status code")?;

    let mut headers = HashMap::new();
    let mut header_count = 0usize;
    loop {
        let Some(line) = read_bounded_line(&mut reader, MAX_HEADER_LINE_BYTES, "HTTP header line")?
        else {
            break;
        };
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            bail!("too many HTTP response headers");
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let mut resp_body = Vec::new();
    if method != "HEAD" && status != 204 {
        let is_chunked = headers.get("transfer-encoding").is_some_and(|te| {
            te.split(',')
                .any(|c| c.trim().eq_ignore_ascii_case("chunked"))
        });
        if is_chunked {
            resp_body = read_chunked_body(&mut reader, max_response_bytes)?;
        } else if let Some(len) = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
        {
            if len > max_response_bytes {
                return Err(HttpReadError::PayloadTooLarge(format!(
                    "HTTP response exceeds limit ({len} > {max_response_bytes})"
                ))
                .into());
            }
            resp_body.resize(len, 0);
            if len > 0 {
                reader.read_exact(&mut resp_body)?;
            }
        } else {
            let mut limited = reader.take((max_response_bytes + 1) as u64);
            limited.read_to_end(&mut resp_body)?;
            if resp_body.len() > max_response_bytes {
                return Err(HttpReadError::PayloadTooLarge(format!(
                    "HTTP response exceeds limit ({max_response_bytes} bytes)"
                ))
                .into());
            }
        }
    }

    Ok(HttpResponse {
        status,
        headers,
        body: resp_body,
    })
}

fn resolve_socket_addr(host: &str, port: u16) -> Result<SocketAddr> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    (host, port)
        .to_socket_addrs()
        .with_context(|| format!("resolve {host}:{port}"))?
        .next()
        .with_context(|| format!("no address resolved for {host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_pages_and_too_many_requests_are_turned_away() {
        let page = b"POST /mcp HTTP/1.1\r\nOrigin: http://evil.example\r\nContent-Length: 2\r\n\r\n{}";
        let err = read_http_request_from_reader(&mut Cursor::new(&page[..]), 1024).unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&HttpReadError::FromBrowser));

        let slots = Arc::new(());
        let mut taken: Vec<_> =
            (0..MAX_CONNECTIONS).map(|_| take_connection_slot(&slots).unwrap()).collect();
        assert!(take_connection_slot(&slots).is_none());
        taken.pop();
        assert!(take_connection_slot(&slots).is_some());
    }

    use std::io::Cursor;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn parses_standard_post_with_content_length_and_query_string() -> Result<()> {
        let raw = b"POST /mcp?v=1 HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAuthorization: Bearer secret-tok\r\nContent-Length: 13\r\n\r\n{\"hello\":123}";
        let mut cursor = Cursor::new(&raw[..]);
        let req = read_http_request_from_reader(&mut cursor, 1024)?;
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/mcp");
        assert_eq!(req.header("content-type"), Some("application/json"));
        assert_eq!(req.bearer_token(), Some("secret-tok"));
        assert_eq!(req.body, br#"{"hello":123}"#);
        Ok(())
    }

    #[test]
    fn decodes_chunked_transfer_encoding_with_extensions_and_trailers() -> Result<()> {
        let raw = concat!(
            "POST /mcp HTTP/1.1\r\n",
            "Host: localhost\r\n",
            "Transfer-Encoding: Chunked\r\n",
            "Content-Type: application/json\r\n",
            "\r\n",
            "7;ext=1\r\n",
            "{\"a\":1,\r\n",
            "8\r\n",
            "\"b\":\"hi\"\r\n",
            "1\r\n",
            "}\r\n",
            "0\r\n",
            "X-Trailer: done\r\n",
            "\r\n"
        );
        let mut cursor = Cursor::new(raw.as_bytes());
        let req = read_http_request_from_reader(&mut cursor, 1024)?;
        assert_eq!(req.body, br#"{"a":1,"b":"hi"}"#);

        // Zero-length chunked body is valid.
        let empty = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        let req_empty = read_http_request_from_reader(&mut Cursor::new(&empty[..]), 1024)?;
        assert!(req_empty.body.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_chunked_body_exceeding_max_bytes_and_malformed_chunks() {
        let oversized = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n5\r\nworld\r\n0\r\n\r\n";
        let err = read_http_request_from_reader(&mut Cursor::new(&oversized[..]), 8).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::PayloadTooLarge(_))
        ));

        let bad_hex = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nZZ\r\nhi\r\n0\r\n\r\n";
        let err = read_http_request_from_reader(&mut Cursor::new(&bad_hex[..]), 1024).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));

        let truncated = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhi";
        let err = read_http_request_from_reader(&mut Cursor::new(&truncated[..]), 1024).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));

        let missing_crlf = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhiXX0\r\n\r\n";
        let err = read_http_request_from_reader(&mut Cursor::new(&missing_crlf[..]), 1024).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));
    }

    #[test]
    fn enforces_request_line_header_line_header_count_and_body_limits() {
        let long_path = "a".repeat(MAX_REQUEST_LINE_BYTES + 16);
        let long_req_line = format!("GET /{long_path} HTTP/1.1\r\n\r\n");
        let err = read_http_request_from_reader(&mut Cursor::new(long_req_line.as_bytes()), 1024)
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::HeaderTooLarge(_))
        ));

        let long_val = "v".repeat(MAX_HEADER_LINE_BYTES + 16);
        let long_hdr = format!("GET /health HTTP/1.1\r\nX-Big: {long_val}\r\n\r\n");
        let err = read_http_request_from_reader(&mut Cursor::new(long_hdr.as_bytes()), 1024)
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::HeaderTooLarge(_))
        ));

        let mut many_hdrs = String::from("GET /health HTTP/1.1\r\n");
        for i in 0..=MAX_HEADER_COUNT {
            many_hdrs.push_str(&format!("X-H-{i}: 1\r\n"));
        }
        many_hdrs.push_str("\r\n");
        let err = read_http_request_from_reader(&mut Cursor::new(many_hdrs.as_bytes()), 1024)
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::HeaderTooLarge(_))
        ));

        let big_cl = b"POST /mcp HTTP/1.1\r\nContent-Length: 2048\r\n\r\n";
        let err = read_http_request_from_reader(&mut Cursor::new(&big_cl[..]), 1024).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<HttpReadError>(),
            Some(HttpReadError::PayloadTooLarge(_))
        ));
    }

    #[test]
    fn rejects_ambiguous_or_malformed_framing_headers() {
        let both = b"POST /mcp HTTP/1.1\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n";
        assert!(matches!(
            read_http_request_from_reader(&mut Cursor::new(&both[..]), 1024)
                .unwrap_err()
                .downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));

        let conflict_cl = b"POST /mcp HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\nhi";
        assert!(matches!(
            read_http_request_from_reader(&mut Cursor::new(&conflict_cl[..]), 1024)
                .unwrap_err()
                .downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));

        let bad_cl = b"POST /mcp HTTP/1.1\r\nContent-Length: nope\r\n\r\n";
        assert!(matches!(
            read_http_request_from_reader(&mut Cursor::new(&bad_cl[..]), 1024)
                .unwrap_err()
                .downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));

        let unsupported_te = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n";
        assert!(matches!(
            read_http_request_from_reader(&mut Cursor::new(&unsupported_te[..]), 1024)
                .unwrap_err()
                .downcast_ref::<HttpReadError>(),
            Some(HttpReadError::BadRequest(_))
        ));
    }

    #[test]
    fn checks_bearer_auth_in_constant_time() {
        let make = |auth: Option<&str>| {
            let mut headers = HashMap::new();
            if let Some(v) = auth {
                headers.insert("authorization".to_string(), v.to_string());
            }
            HttpRequest {
                method: "GET".into(),
                path: "/".into(),
                headers,
                body: Vec::new(),
            }
        };

        assert!(check_bearer_auth(&make(None), ""));
        assert!(check_bearer_auth(&make(None), "   "));
        assert!(!check_bearer_auth(&make(None), "secret"));
        assert!(!check_bearer_auth(&make(Some("Basic abc")), "secret"));
        assert!(!check_bearer_auth(&make(Some("Bearer wrong")), "secret"));
        assert!(!check_bearer_auth(&make(Some("Bearer secre")), "secret"));
        assert!(check_bearer_auth(&make(Some("Bearer secret")), "secret"));
        assert!(check_bearer_auth(&make(Some("bearer secret")), "secret"));
    }

    #[test]
    fn client_decodes_chunked_http_responses_over_tcp() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_http_request(&stream, 4096).unwrap();
            let resp = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: application/json\r\n",
                "Transfer-Encoding: chunked\r\n",
                "Connection: close\r\n\r\n",
                "6\r\n{\"ok\":\r\n",
                "5\r\ntrue}\r\n",
                "0\r\n\r\n"
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        });

        let resp = http_request(
            &HttpClientRequest::new("127.0.0.1", addr.port(), "GET", "/test")
                .max_response_bytes(4096),
        )?;
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, br#"{"ok":true}"#);
        server.join().unwrap();
        Ok(())
    }
}
