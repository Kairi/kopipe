//! Reads what a web page says about itself. Blocking: run it off the UI thread.
use encoding_rs::{Encoding, UTF_8};
use kopipe_core::{Url, is_public_address, is_public_site, link_prefetch_allowed, page_thumbnail};
use std::collections::HashMap;
use std::io::Read;
use std::net::ToSocketAddrs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const TIME_LIMIT: Duration = Duration::from_secs(10);
/// curl writes this after the body, then the status and the next address.
const RESULT_MARK: &str = "\nkopipe-result:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAccess {
    /// The user asked for this page.
    Requested,
    /// kopipe opens it alone, so it must stay on public pages that change nothing.
    Automatic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageError {
    /// The network or the site didn't answer, or only for now. Trying later can work.
    Unreachable,
    /// The site refused, or the address isn't one kopipe may open.
    Unavailable,
}

#[derive(Debug, Default)]
pub struct WebPage {
    pub title: Option<String>,
    pub description: Option<String>,
    /// A small copy of the page's picture.
    pub picture: Option<Vec<u8>>,
}

pub fn read_page(link: &str, access: LinkAccess) -> Result<WebPage, PageError> {
    let deadline = Instant::now() + TIME_LIMIT;
    let url = Url::parse(link.trim()).map_err(|_| PageError::Unavailable)?;
    let allowed = |url: &Url| access == LinkAccess::Requested || link_prefetch_allowed(url.as_str());
    let (url, body) = get(url, access, deadline, allowed)?;
    if let Ok(picture) = page_thumbnail(&body) {
        return Ok(WebPage { picture: Some(picture), ..Default::default() });
    }
    let page = PageText::parse(&decode_text(&body));
    let picture = page.picture.and_then(|address| {
        let url = url.join(&address).ok()?;
        // Every reader of the page loads its picture, so only the network rule applies.
        let allowed = |url: &Url| access == LinkAccess::Requested || is_public_site(url);
        page_thumbnail(&get(url, access, deadline, allowed).ok()?.1).ok()
    });
    Ok(WebPage { title: page.title, description: page.description, picture })
}

/// Follows redirects itself, so every address on the way passes the same check.
fn get(
    mut url: Url,
    access: LinkAccess,
    deadline: Instant,
    allowed: impl Fn(&Url) -> bool,
) -> Result<(Url, Vec<u8>), PageError> {
    for _ in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme(), "http" | "https") || !allowed(&url) {
            return Err(PageError::Unavailable);
        }
        let address = match access {
            LinkAccess::Requested => None,
            LinkAccess::Automatic => Some(public_address(&url)?),
        };
        let (body, next) = request(&url, address, deadline)?;
        if next.is_empty() {
            return Ok((url, body));
        }
        url = Url::parse(&next).map_err(|_| PageError::Unavailable)?;
    }
    Err(PageError::Unavailable)
}

/// A `--resolve` value, so curl connects to the addresses that were checked.
fn public_address(url: &Url) -> Result<String, PageError> {
    let host = url.host_str().ok_or(PageError::Unavailable)?;
    let port = url.port_or_known_default().ok_or(PageError::Unavailable)?;
    let addresses: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| PageError::Unreachable)?
        .map(|address| address.ip())
        .collect();
    if addresses.is_empty() {
        return Err(PageError::Unreachable);
    }
    if !addresses.iter().all(|address| is_public_address(*address)) {
        // The sign-in page of a public Wi-Fi answers for every name until the user is online.
        return Err(PageError::Unreachable);
    }
    let list: Vec<_> = addresses.iter().map(ToString::to_string).collect();
    Ok(format!("{host}:{port}:{}", list.join(",")))
}

/// The body, and the next address when the page has moved.
fn request(url: &Url, address: Option<String>, deadline: Instant) -> Result<(Vec<u8>, String), PageError> {
    let time_left = deadline.saturating_duration_since(Instant::now());
    if time_left.is_zero() {
        return Err(PageError::Unreachable);
    }
    let mut command = Command::new("curl");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // Without -q, a `location` line in ~/.curlrc would make curl skip the checks on redirects.
    command.arg("-q");
    if let Some(address) = address {
        command.args(["--resolve", &address]);
    }
    let mut child = command
        .args(["-fs", "--globoff", "--proto", "=http,https", "-A", "kopipe/1.0"])
        // curl takes 0.0 for no limit at all.
        .args(["--max-time", &format!("{:.1}", time_left.as_secs_f32().clamp(0.1, 5.0))])
        .args(["-w", &format!("{RESULT_MARK}%{{http_code}} %{{redirect_url}}"), "--", url.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| PageError::Unreachable)?;
    let mut body = Vec::new();
    let read = child.stdout.take().map(|out| out.take(MAX_RESPONSE_BYTES).read_to_end(&mut body));
    let cut = body.len() as u64 == MAX_RESPONSE_BYTES;
    if cut {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| PageError::Unreachable)?;
    if !matches!(read, Some(Ok(_))) {
        return Err(PageError::Unreachable);
    }
    if cut {
        return Ok((body, String::new()));
    }
    let mark = RESULT_MARK.as_bytes();
    let end = body.windows(mark.len()).rposition(|part| part == mark).ok_or(PageError::Unreachable)?;
    let result = String::from_utf8(body.split_off(end)).map_err(|_| PageError::Unavailable)?;
    let (code, next) = result[mark.len()..].split_once(' ').ok_or(PageError::Unavailable)?;
    match code {
        "408" | "425" | "429" => Err(PageError::Unreachable),
        _ if code.starts_with('4') => Err(PageError::Unavailable),
        _ if status.success() => Ok((body, next.to_owned())),
        _ => Err(PageError::Unreachable),
    }
}

/// Some shops and older sites still use Shift_JIS, GBK, Big5 or EUC-KR.
fn decode_text(body: &[u8]) -> String {
    let head = String::from_utf8_lossy(&body[..body.len().min(2048)]).to_ascii_lowercase();
    let named = head.split_once("charset=").and_then(|(_, rest)| {
        let label = rest.trim_start_matches(['"', '\'', ' ']);
        let end = label.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))?;
        Encoding::for_label(&label.as_bytes()[..end])
    });
    named.unwrap_or(UTF_8).decode(body).0.into_owned()
}

#[derive(Debug, Default, PartialEq)]
struct PageText {
    title: Option<String>,
    description: Option<String>,
    picture: Option<String>,
}

impl PageText {
    fn parse(html: &str) -> Self {
        // ASCII case folding keeps byte offsets equal to those in `html`.
        let lower = html.to_ascii_lowercase();
        let mut meta = HashMap::new();
        let mut at = 0;
        while let Some(start) = lower[at..].find("<meta") {
            // Going on after the tag reads every byte once, also when no tag is ever closed.
            let (attrs, rest) = attributes(&html[at + start + "<meta".len()..]);
            at = html.len() - rest.len();
            let value = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v);
            if let (Some(key), Some(content)) = (value("property").or_else(|| value("name")), value("content")) {
                meta.entry(key.to_ascii_lowercase()).or_insert_with(|| decode_entities(content));
            }
        }
        let mut first = |keys: &[&str], max| keys.iter().find_map(|k| clean(&meta.remove(*k)?, max));
        let element = || {
            let start = lower.find("<title")?;
            let start = start + lower[start..].find('>')? + 1;
            let end = start + lower[start..].find("</title")?;
            clean(&decode_entities(&html[start..end]), 160)
        };
        Self {
            title: first(&["og:title", "twitter:title"], 160).or_else(element),
            description: first(&["og:description", "description", "twitter:description"], 240),
            picture: first(&["og:image", "og:image:url", "twitter:image"], 2048),
        }
    }
}

/// Attributes of the tag whose name ends just before `rest`, and the text after them.
fn attributes(rest: &str) -> (Vec<(String, &str)>, &str) {
    let mut out = Vec::new();
    let mut rest = rest;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '='));
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .unwrap_or(rest.len());
        if end == 0 {
            return (out, rest);
        }
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
            let body = &after[quote.map_or(0, char::len_utf8)..];
            let end = match quote {
                Some(quote) => body.find(quote),
                None => body.find(|c: char| c.is_ascii_whitespace() || c == '>'),
            }
            .unwrap_or(body.len());
            value = &body[..end];
            rest = &body[end..];
            if let Some(quote) = quote {
                rest = rest.strip_prefix(quote).unwrap_or(rest);
            }
        }
        out.push((name, value));
    }
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let decoded = rest.bytes().take(11).position(|b| b == b';').and_then(|end| {
            let ch = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                name => {
                    let digits = name.strip_prefix('#')?;
                    let code = match digits.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => digits.parse(),
                    };
                    char::from_u32(code.ok()?)?
                }
            };
            Some((ch, end + 1))
        });
        let (ch, len) = decoded.unwrap_or(('&', 1));
        out.push(ch);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// One line, or nothing when the page isn't readable as UTF-8.
fn clean(text: &str, max: usize) -> Option<String> {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect();
    (!line.is_empty() && !line.contains('\u{FFFD}')).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn reads_page_details_from_common_markup() {
        let page = PageText::parse(
            "<HTML><head><title>\n Fallback </title>\
             <meta content='A &gt; B &#x2014; it&#39;s &amp;lt; fine' property=og:title>\
             <META NAME=\"description\" CONTENT=\"資料の\n 一覧\"/>\
             <meta property=\"og:image\" content=\"https://e.org/a.png?w=1&amp;h=2\">",
        );
        assert_eq!(page.title.as_deref(), Some("A > B — it's &lt; fine"));
        assert_eq!(page.description.as_deref(), Some("資料の 一覧"));
        assert_eq!(page.picture.as_deref(), Some("https://e.org/a.png?w=1&h=2"));
        assert_eq!(PageText::parse("<title lang=ja>見積 &unknown; &</title>").title.as_deref(), Some("見積 &unknown; &"));
        for broken in ["", "<meta", "<meta property=", "<meta content=\"日本", "<title", "<title>日", "<meta = / ="] {
            assert_eq!(PageText::parse(broken), PageText::default(), "{broken}");
        }
        assert_eq!(PageText::parse("<title>\u{FFFD}\u{FFFD}</title>").title, None);
    }

    #[test]
    fn a_crafted_page_cannot_keep_the_reader_busy() {
        let started = Instant::now();
        for (start, part) in [("", "<meta a "), ("", "<meta content='"), ("<title>", "&"), ("<title>", "<title ")] {
            let page = PageText::parse(&(start.to_owned() + &part.repeat(1024 * 1024 / part.len()) + "</title>"));
            assert_eq!(page.description, None);
        }
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn reads_titles_in_older_encodings() {
        for (label, title) in [
            ("Shift_JIS", "買い物かご"),
            ("euc-jp", "買い物かご"),
            ("gb2312", "购物车"),
            ("gbk", "购物车"),
            ("big5", "購物車"),
            ("euc-kr", "장바구니"),
            ("utf-8", "買い物かご"),
        ] {
            let html = format!("<meta http-equiv=Content-Type content=\"text/html; charset={label}\"><title>{title}</title>");
            let body = Encoding::for_label(label.as_bytes()).unwrap().encode(&html).0.into_owned();
            assert_eq!(PageText::parse(&decode_text(&body)).title.as_deref(), Some(title), "{label}");
        }
    }

    fn serve() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        // A one-pixel BMP.
        let picture = b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0\0\0\0\0\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\xff\0\0\0";
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = [0; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let (status, body) = match request.split(' ').nth(1).unwrap_or_default() {
                    "/picture" => ("200 OK", picture.to_vec()),
                    "/big" => ("200 OK", vec![b' '; MAX_RESPONSE_BYTES as usize * 2]),
                    "/moved" => ("302 Found\r\nLocation: /page", Vec::new()),
                    "/loop" => ("302 Found\r\nLocation: /loop", Vec::new()),
                    "/busy" => ("503 Service Unavailable", b"<title>Busy</title>".to_vec()),
                    "/page" => ("200 OK", b"<title>Room</title><meta property='og:image' content='/picture'>".to_vec()),
                    _ => ("404 Not Found", b"<title>Missing</title>".to_vec()),
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        base
    }

    #[test]
    fn follows_redirects_and_keeps_a_small_picture() {
        let base = serve();
        let read = |path: &str| read_page(&format!("{base}{path}"), LinkAccess::Requested);
        let page = read("/moved").unwrap();
        assert_eq!(page.title.as_deref(), Some("Room"));
        assert!(page.picture.is_some());
        assert!(read("/picture").unwrap().picture.is_some());
        assert_eq!(read("/none").unwrap_err(), PageError::Unavailable);
        assert_eq!(read("/busy").unwrap_err(), PageError::Unreachable);
        assert_eq!(read("/loop").unwrap_err(), PageError::Unavailable);
        let deadline = Instant::now() + TIME_LIMIT;
        let big = get(Url::parse(&format!("{base}/big")).unwrap(), LinkAccess::Requested, deadline, |_| true).unwrap();
        assert_eq!(big.1.len() as u64, MAX_RESPONSE_BYTES);
        for link in ["file:///etc/hosts", "not a link"] {
            assert_eq!(read_page(link, LinkAccess::Requested).unwrap_err(), PageError::Unavailable, "{link}");
        }
    }

    #[test]
    fn automatic_reads_never_reach_this_machine() {
        let base = serve();
        assert_eq!(read_page(&format!("{base}/page"), LinkAccess::Automatic).unwrap_err(), PageError::Unavailable);
        // A public name can point to a private address.
        let port = base.rsplit(':').next().unwrap();
        let url = Url::parse(&format!("http://localhost:{port}/page")).unwrap();
        let deadline = Instant::now() + TIME_LIMIT;
        let result = get(url, LinkAccess::Automatic, deadline, |_| true);
        assert_eq!(result.unwrap_err(), PageError::Unreachable);
    }

    #[test]
    fn a_silent_server_never_outlasts_the_time_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let started = Instant::now();
        let deadline = started + Duration::from_millis(40);
        assert_eq!(get(url, LinkAccess::Requested, deadline, |_| true).unwrap_err(), PageError::Unreachable);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
