//! What a copied link points to. The address is read locally. The page is only
//! requested when the user asks, because opening a link can use up a sign-in
//! link or confirm an unsubscribe request.
use crate::*;
use kopipe_core::BundleContent;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;

const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_CACHED_PAGES: usize = 32;

#[derive(Clone, Default)]
pub(crate) struct LinkPreview {
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) image: Option<Arc<Image>>,
}

/// Blocking. Call it from the background executor.
fn fetch(url: &str) -> Option<LinkPreview> {
    let body = get(url)?;
    if let Some(image) = decode(&body) {
        return Some(LinkPreview { image: Some(image), ..Default::default() });
    }
    let page = Page::parse(&String::from_utf8_lossy(&body));
    let preview = LinkPreview {
        image: page.image.and_then(|url| decode(&get(&url)?)),
        title: page.title,
        description: page.description,
    };
    (preview.title.is_some() || preview.description.is_some() || preview.image.is_some())
        .then_some(preview)
}

fn get(url: &str) -> Option<Vec<u8>> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let mut command = Command::new("curl");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .args(["-fsSL", "--globoff", "--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--max-time", "5", "-A", "kopipe/1.0", "--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut body = Vec::new();
    let read = child.stdout.take()?.take(MAX_RESPONSE_BYTES).read_to_end(&mut body);
    // Past the limit curl is still sending. Otherwise it has already closed stdout.
    let _ = child.kill();
    let _ = child.wait();
    (read.is_ok() && !body.is_empty()).then_some(body)
}

/// Re-encoding applies the same memory limit as shared images.
fn decode(bytes: &[u8]) -> Option<Arc<Image>> {
    match BundleContent::from_image(bytes).ok()? {
        BundleContent::Image { png } => {
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())))
        }
        BundleContent::Text { .. } => None,
    }
}

#[derive(Debug, Default, PartialEq)]
struct Page {
    title: Option<String>,
    description: Option<String>,
    image: Option<String>,
}

impl Page {
    fn parse(html: &str) -> Self {
        // ASCII case folding keeps byte offsets equal to those in `html`.
        let lower = html.to_ascii_lowercase();
        let mut meta = HashMap::new();
        for (start, tag) in lower.match_indices("<meta") {
            let attrs = attributes(&html[start + tag.len()..]);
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
            image: first(&["og:image", "og:image:url", "twitter:image"], 2048),
        }
    }
}

/// Attributes of the tag whose name ends just before `rest`.
fn attributes(rest: &str) -> Vec<(String, &str)> {
    let mut out = Vec::new();
    let mut rest = rest;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '='));
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .unwrap_or(rest.len());
        if end == 0 {
            return out;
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
        let decoded = rest.find(';').filter(|end| *end <= 10).and_then(|end| {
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

/// The site a browser would contact, and the rest of the address in readable form.
fn address(url: &str) -> (&str, String) {
    let raw = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (authority, path) = raw.split_at(raw.find(['/', '?', '#', '\\']).unwrap_or(raw.len()));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let hex = |i: usize| tail.get(i).and_then(|b| (*b as char).to_digit(16));
        if byte == b'%' && let (Some(high), Some(low)) = (hex(0), hex(1)) {
            bytes.push((high * 16 + low) as u8);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    let readable = String::from_utf8(bytes)
        .ok()
        .filter(|s| !s.chars().any(char::is_control))
        .unwrap_or_else(|| path.to_owned());
    (host, readable.chars().take(300).collect())
}

impl KopipeWindow {
    pub(crate) fn selected_url(&self) -> Option<String> {
        if !matches!(self.right_mode, RightPaneMode::Preview) || self.settings_open {
            return None;
        }
        let rows = self.visible_history();
        let item = rows.get(self.selected_idx.min(rows.len().saturating_sub(1)))?;
        let url = item.text_content.as_deref().filter(|_| item.kind == ContentKind::Url)?;
        Some(url.trim().to_owned())
    }

    pub(crate) fn preview_link(&mut self, _: &PreviewLink, _: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.selected_url() else { return };
        if self.multi_selected.len() > 1 { return; }
        self.compact_mode = false;
        self.load_link_preview(url, cx);
        cx.notify();
    }

    fn load_link_preview(&mut self, url: String, cx: &mut Context<Self>) {
        if self.link_previews.contains_key(&url) {
            return;
        }
        if self.link_previews.len() >= MAX_CACHED_PAGES {
            self.link_previews.clear();
        }
        self.link_previews.insert(url.clone(), None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = url.clone();
            let preview = cx.background_executor().spawn(async move { fetch(&target) }).await;
            let _ = this.update(cx, |this, cx| {
                if preview.is_some() {
                    this.link_previews.insert(url, preview);
                } else {
                    this.link_previews.remove(&url);
                    this.show_toast(this.l10n().pick(
                        "No page information available", "ページ情報を取得できませんでした",
                        "无法获取网页信息", "페이지 정보를 가져올 수 없습니다",
                    ), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn link_card(&self, url: &str, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let (host, path) = address(url);
        let state = self.link_previews.get(url);
        let page = state.and_then(Option::as_ref);
        let target = url.to_owned();
        div()
            .id("link-card")
            .test_support()
            .v_flex()
            .flex_shrink_0()
            .gap_1()
            .p_3()
            .when(compact, |el| el.p_2())
            .rounded_md()
            .bg(rgb(palette.background))
            .border_1()
            .border_color(rgb(palette.accent))
            .when_some(page.and_then(|p| p.image.clone()), |el, image| {
                el.child(
                    img(image)
                        .w_full()
                        .h(px(if compact { 72. } else { 140. }))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when_some(page.and_then(|p| p.title.clone()), |el, title| {
                el.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(title))
            })
            .when_some(page.and_then(|p| p.description.clone()), |el, text| {
                el.child(div().text_xs().text_color(rgb(palette.muted)).line_clamp(if compact { 1 } else { 3 }).child(text))
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon_glyph(icons::LINK, rgb(palette.accent)))
                    .child(
                        div().flex_1().min_w_0().truncate()
                            .when(page.is_none(), |el| el.text_base())
                            .when(page.is_some(), |el| el.text_xs())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
                            .child(host.to_owned()),
                    )
                    .when(state.is_none(), |el| {
                        el.child(
                            action_button_with_icon(
                                icons::EYE,
                                &format!("{}  Ctrl+I", t.preview_link()),
                                true,
                                palette,
                                "preview-link",
                            )
                            .flex_shrink_0()
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_link_preview(target.clone(), cx);
                            })),
                        )
                    })
                    .when(matches!(state, Some(None)), |el| {
                        el.child(div().flex_shrink_0().text_xs().text_color(rgb(palette.muted)).child(
                            t.pick("Loading…", "読み込み中…", "加载中…", "불러오는 중…"),
                        ))
                    }),
            )
            .when(page.is_none() && path.len() > 1, |el| {
                el.child(div().text_xs().text_color(rgb(palette.muted)).truncate().child(path))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_RESPONSE_BYTES, Page, address, fetch, get};
    use std::io::{Read, Write};

    #[test]
    fn reads_page_details_from_common_markup() {
        let page = Page::parse(
            "<HTML><head><title>\n Fallback </title>\
             <meta content='A &gt; B &#x2014; it&#39;s &amp;lt; fine' property=og:title>\
             <META NAME=\"description\" CONTENT=\"資料の\n 一覧\"/>\
             <meta property=\"og:image\" content=\"https://e.org/a.png?w=1&amp;h=2\">",
        );
        assert_eq!(page.title.as_deref(), Some("A > B — it's &lt; fine"));
        assert_eq!(page.description.as_deref(), Some("資料の 一覧"));
        assert_eq!(page.image.as_deref(), Some("https://e.org/a.png?w=1&h=2"));
        assert_eq!(Page::parse("<title lang=ja>見積 &unknown; &</title>").title.as_deref(), Some("見積 &unknown; &"));
        for broken in ["", "<meta", "<meta property=", "<meta content=\"日本", "<title", "<title>日", "<meta = / ="] {
            assert_eq!(Page::parse(broken), Page::default(), "{broken}");
        }
        assert_eq!(Page::parse("<title>\u{FFFD}\u{FFFD}</title>").title, None);
    }

    #[test]
    fn names_the_site_that_opens_and_decodes_the_path() {
        assert_eq!(address("https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC"), ("ja.wikipedia.org", "/wiki/日本".into()));
        assert_eq!(address("https://bank.example@evil.example/x").0, "evil.example");
        assert_eq!(address("https://evil.example\\@bank.example/").0, "evil.example");
        assert_eq!(address("http://e.org:80?q=100%&r=%0A%zz"), ("e.org:80", "?q=100%&r=%0A%zz".into()));
        assert_eq!(address("https://e.org"), ("e.org", String::new()));
    }

    #[test]
    fn fetches_a_page_with_its_image_and_stops_at_the_size_limit() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut png = std::io::Cursor::new(Vec::new());
        // A one-pixel BMP. `decode` turns every supported format into PNG.
        png.write_all(b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0\0\0\0\0\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\xff\0\0\0").unwrap();
        let (image, html) = (png.into_inner(), format!("<title>Room</title><meta property='og:image' content='{base}/i'>"));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut request = [0; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let (status, body) = if request.starts_with("GET /i ") {
                    ("200 OK", image.clone())
                } else if request.starts_with("GET /big ") {
                    ("200 OK", vec![b' '; MAX_RESPONSE_BYTES as usize * 2])
                } else if request.starts_with("GET /p ") {
                    ("200 OK", html.clone().into_bytes())
                } else {
                    ("404 Not Found", b"<title>Missing</title>".to_vec())
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        let page = fetch(&format!("{base}/p")).unwrap();
        assert_eq!(page.title.as_deref(), Some("Room"));
        assert!(page.image.is_some());
        assert!(fetch(&format!("{base}/i")).unwrap().image.is_some());
        assert_eq!(get(&format!("{base}/big")).unwrap().len() as u64, MAX_RESPONSE_BYTES);
        assert!(fetch(&format!("{base}/none")).is_none());
        assert!(fetch("file:///etc/hosts").is_none());
    }
}
