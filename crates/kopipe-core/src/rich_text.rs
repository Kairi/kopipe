//! HTML that an app offers next to plain text: reading it from a clipboard,
//! writing it back, and turning it into Markdown.

/// More HTML than this is left out, and only the plain text is kept.
pub const MAX_HTML_CONTENT_BYTES: usize = 512 * 1024;

const START_FRAGMENT: &str = "<!--StartFragment-->";
const END_FRAGMENT: &str = "<!--EndFragment-->";

fn readable(bytes: Vec<u8>) -> Option<String> {
    let mut html = String::from_utf8(bytes).ok()?;
    html.truncate(html.trim_end_matches('\0').len());
    (!html.trim().is_empty()).then_some(html)
}

/// HTML to keep from a copy, or nothing when it is empty, too large or not UTF-8.
pub fn html_from_clipboard(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() > MAX_HTML_CONTENT_BYTES {
        return None;
    }
    let mut html = readable(bytes)?;
    // Some apps read HTML that names no charset as Latin-1, which garbles Japanese text.
    const UTF8: &str = "<meta charset=\"utf-8\">";
    if !html.is_ascii() && html.len() + UTF8.len() <= MAX_HTML_CONTENT_BYTES {
        let start = html.as_bytes()[..html.len().min(1024)].to_ascii_lowercase();
        if !start.windows(8).any(|word| word == b"charset=") {
            html.insert_str(0, UTF8);
        }
    }
    Some(html)
}

/// Frames HTML as the Windows clipboard format named `HTML Format`.
pub fn wrap_cf_html(fragment: &str) -> Vec<u8> {
    let header = |html: usize, start: usize, end: usize, html_end: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{html:010}\r\nEndHTML:{html_end:010}\r\n\
             StartFragment:{start:010}\r\nEndFragment:{end:010}\r\n"
        )
    };
    let before = format!("<html><body>\r\n{START_FRAGMENT}");
    let after = format!("{END_FRAGMENT}\r\n</body></html>");
    let html = header(0, 0, 0, 0).len();
    let start = html + before.len();
    let end = start + fragment.len();
    let header = header(html, start, end, end + after.len());
    format!("{header}{before}{fragment}{after}\0").into_bytes()
}

/// The copied part of a Windows `HTML Format` payload.
pub fn extract_cf_html_fragment(raw: &[u8]) -> Option<String> {
    let header = raw[..raw.len().min(4096)].split(|&b| b == b'<').next()?;
    let header = String::from_utf8_lossy(header);
    let offset = |name: &str| {
        header.lines().find_map(|line| line.trim().strip_prefix(name)?.trim().parse::<usize>().ok())
    };
    let by_offset = || raw.get(offset("StartFragment:")?..offset("EndFragment:")?);
    let by_comment = || {
        let find = |mark: &str| raw.windows(mark.len()).position(|part| part == mark.as_bytes());
        raw.get(find(START_FRAGMENT)? + START_FRAGMENT.len()..find(END_FRAGMENT)?)
    };
    let fragment = by_offset().or_else(by_comment)?;
    if fragment.len() > MAX_HTML_CONTENT_BYTES {
        return None;
    }
    let html = readable(fragment.to_vec())?;
    // Excel puts the table tag outside the fragment. Browsers drop rows that have no table.
    let first = html.trim_start().to_ascii_lowercase();
    let rows = ["<col", "<tr", "<td", "<th", "<tbody"].iter().any(|tag| first.starts_with(tag));
    Some(if rows { format!("<table>{html}</table>") } else { html })
}

/// Attributes of the tag whose name ends just before `rest`, and the text after them.
pub fn html_attributes(rest: &str) -> (Vec<(String, &str)>, &str) {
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

pub fn decode_html_entities(text: &str) -> String {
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

/// Each level copies its text once more, so tags below this depth keep only their text.
const MAX_DEPTH: usize = 32;

enum Kind {
    Heading(usize),
    Quote,
    /// The next number, or none for bullets.
    List(Option<u64>),
    Item,
    Table(Vec<Vec<String>>),
    Row(Vec<String>),
    Cell,
    /// `nested` counts open tags with the name of the one that started the block.
    Pre { language: String, nested: usize },
    Code,
    Link(String),
    Mark(&'static str),
}

/// An open tag and the Markdown inside it so far.
struct Frame<'a> {
    name: &'a str,
    kind: Kind,
    text: String,
}

#[derive(Default)]
struct Markdown<'a> {
    out: String,
    open: Vec<Frame<'a>>,
}

/// Not `char::is_whitespace`: Japanese paragraphs start with a wide space.
fn space(c: char) -> bool {
    c.is_ascii_whitespace()
}

fn one_line(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

fn blank_line(text: &mut String) {
    text.truncate(text.trim_end_matches(space).len());
    text.push_str("\n\n");
}

/// Ends a line inside `<pre>`, where each line can be a tag of its own.
fn end_line(text: &mut String) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
}

fn indent(text: &str, first: &str) -> String {
    let rest = format!("\n{}", " ".repeat(first.len()));
    format!("{first}{}", text.lines().collect::<Vec<_>>().join(&rest)).replace(&format!("{rest}\n"), "\n\n")
}

/// Backticks that nothing inside `code` can end.
fn fence(code: &str, min: usize) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(min.max(longest + 1))
}

fn has_style(attrs: &[(String, &str)], name: &str, values: &[&str]) -> bool {
    let style = attrs.iter().find(|(key, _)| key == "style").map_or("", |(_, style)| style);
    style.split(';').filter_map(|rule| rule.split_once(':')).any(|(key, value)| {
        key.trim().eq_ignore_ascii_case(name) && values.iter().any(|v| value.trim().eq_ignore_ascii_case(v))
    })
}

fn code_language(attrs: &[(String, &str)]) -> String {
    let class = attrs.iter().find(|(key, _)| key == "class").map_or("", |(_, class)| class);
    let mut names = class.split_ascii_whitespace();
    let name = names.find_map(|c| c.strip_prefix("language-").or_else(|| c.strip_prefix("lang-")));
    name.filter(|name| name.bytes().all(|b| b.is_ascii_alphanumeric() || b"+#-_.".contains(&b)))
        .unwrap_or_default()
        .to_string()
}

fn link_target(attrs: &[(String, &str)]) -> String {
    let href = attrs.iter().find(|(key, _)| key == "href").map_or("", |(_, href)| href);
    let mut target = String::new();
    for c in decode_html_entities(href).trim().chars().filter(|c| !c.is_control()) {
        match c {
            ' ' | '(' | ')' | '<' | '>' => target.push_str(&format!("%{:02X}", c as u32)),
            c => target.push(c),
        }
    }
    let lower = target.to_ascii_lowercase();
    if ["#", "javascript:", "vbscript:", "data:"].iter().any(|prefix| lower.starts_with(prefix)) {
        target.clear();
    }
    target
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "nav" | "figure"
            | "figcaption" | "address" | "dl" | "dt" | "dd" | "form" | "fieldset" | "details" | "summary"
            | "caption" | "body" | "ul" | "ol" | "li" | "blockquote" | "table" | "tr" | "pre"
            | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
    )
}

impl<'a> Markdown<'a> {
    fn text(&mut self) -> &mut String {
        self.open.last_mut().map_or(&mut self.out, |frame| &mut frame.text)
    }

    fn in_code(&self) -> bool {
        self.open.iter().any(|frame| matches!(frame.kind, Kind::Code))
    }

    fn add_text(&mut self, raw: &str) {
        let decoded = decode_html_entities(raw);
        if let Some(Frame { kind: Kind::Pre { .. }, text, .. }) = self.open.last_mut() {
            text.push_str(&decoded);
            return;
        }
        let code = self.in_code();
        let text = self.text();
        let mut chars = decoded.chars().peekable();
        while let Some(c) = chars.next() {
            if space(c) {
                if !text.ends_with(space) {
                    text.push(' ');
                }
                continue;
            }
            // Text such as `<div>` must not turn into a tag. Other punctuation stays readable.
            let tag = |next: &char| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?');
            if c == '<' && !code && chars.peek().is_some_and(tag) {
                text.push('\\');
            }
            text.push(c);
        }
    }

    fn line_break(&mut self) {
        let text = self.text();
        text.truncate(text.trim_end_matches(' ').len());
        if !text.ends_with('\n') {
            text.push_str("  \n");
        } else if !text.ends_with("\n\n") {
            text.push('\n');
        }
    }

    fn block(&mut self, block: &str, tight: bool) {
        if block.is_empty() {
            return;
        }
        let text = self.text();
        blank_line(text);
        if tight {
            text.pop();
        }
        text.push_str(block);
        text.push_str("\n\n");
    }

    /// Adds the inside of an inline tag. Its outer spaces and breaks go around the formatting.
    fn inline(&mut self, raw: &str, format: impl FnOnce(&str) -> String) {
        let body = raw.trim_start_matches(space);
        let (before, body) = (&raw[..raw.len() - body.len()], body.trim_end_matches(space));
        let after = &raw[before.len() + body.len()..];
        self.add_space(before);
        if !body.is_empty() {
            self.text().push_str(&format(body));
            self.add_space(after);
        }
    }

    fn add_space(&mut self, space: &str) {
        match space.matches('\n').count() {
            0 if space.is_empty() => {}
            0 => self.add_text(" "),
            1 => self.line_break(),
            _ => blank_line(self.text()),
        }
    }

    fn push(&mut self, name: &'a str, kind: Kind) {
        if self.open.len() < MAX_DEPTH {
            self.open.push(Frame { name, kind, text: String::new() });
        }
    }

    /// Closes the innermost open tag that `wanted` accepts, unless a `limit` is inside it.
    fn close_to(&mut self, wanted: impl Fn(&Frame) -> bool, limit: impl Fn(&Kind) -> bool) {
        let at = self.open.iter().rposition(|frame| wanted(frame) || limit(&frame.kind));
        if let Some(at) = at.filter(|&at| wanted(&self.open[at])) {
            while self.open.len() > at {
                self.close_last();
            }
        }
    }

    fn open_tag(&mut self, name: &'a str, attrs: &[(String, &str)]) {
        if let Some(Frame { name: own, kind: Kind::Pre { language, nested }, text }) = self.open.last_mut() {
            *nested += usize::from(name == *own);
            if name == "br" {
                text.push('\n');
            } else if is_block(name) {
                end_line(text);
            } else if name == "code" && language.is_empty() {
                *language = code_language(attrs);
            }
            return;
        }
        let table = |kind: &Kind| matches!(kind, Kind::Table(_));
        let mark = |mark| {
            let repeated = self.open.iter().any(|frame| matches!(frame.kind, Kind::Mark(m) if m == mark));
            Kind::Mark(if repeated || self.in_code() { "" } else { mark })
        };
        match name {
            "br" => self.line_break(),
            "hr" => self.block("---", false),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.push(name, Kind::Heading(usize::from(name.as_bytes()[1] - b'0')));
            }
            // Google Docs puts a whole document in a <b> that is not bold.
            "b" | "strong" if has_style(attrs, "font-weight", &["normal", "400"]) => {
                self.push(name, Kind::Mark(""));
            }
            "b" | "strong" => self.push(name, mark("**")),
            "i" | "em" => self.push(name, mark("*")),
            "s" | "del" | "strike" => self.push(name, mark("~~")),
            "code" if !self.in_code() => self.push(name, Kind::Code),
            "a" if !self.in_code() => self.push(name, Kind::Link(link_target(attrs))),
            "blockquote" => self.push(name, Kind::Quote),
            "ul" => self.push(name, Kind::List(None)),
            "ol" => {
                let start = attrs.iter().find(|(key, _)| key == "start");
                let start = start.and_then(|(_, value)| value.trim().parse::<u32>().ok());
                self.push(name, Kind::List(Some(start.unwrap_or(1).into())));
            }
            "li" => {
                self.close_to(
                    |frame| matches!(frame.kind, Kind::Item),
                    |kind| matches!(kind, Kind::List(_) | Kind::Cell),
                );
                self.push(name, Kind::Item);
            }
            "table" => self.push(name, Kind::Table(Vec::new())),
            "tr" => {
                self.close_to(|frame| matches!(frame.kind, Kind::Row(_)), table);
                self.open_row();
            }
            "td" | "th" => {
                self.close_to(|frame| matches!(frame.kind, Kind::Cell), table);
                self.open_row();
                self.push(name, Kind::Cell);
            }
            "pre" => self.push(name, Kind::Pre { language: code_language(attrs), nested: 0 }),
            // VS Code copies code as one of these, with a <div> for each line.
            "div" if has_style(attrs, "white-space", &["pre"]) => {
                self.push(name, Kind::Pre { language: String::new(), nested: 0 });
            }
            name if is_block(name) => blank_line(self.text()),
            _ => {}
        }
    }

    /// Cells always sit in a row, and rows in a table, also when the tags are missing.
    fn open_row(&mut self) {
        match self.open.last().map(|frame| &frame.kind) {
            Some(Kind::Row(_)) => return,
            Some(Kind::Table(_)) => {}
            _ => self.push("table", Kind::Table(Vec::new())),
        }
        self.push("tr", Kind::Row(Vec::new()));
    }

    fn close_tag(&mut self, name: &str) {
        if let Some(Frame { name: own, kind: Kind::Pre { nested, .. }, text }) = self.open.last_mut()
            && (name != *own || *nested > 0)
        {
            *nested -= usize::from(name == *own);
            if is_block(name) {
                end_line(text);
            }
            return;
        }
        let in_table = matches!(name, "td" | "th" | "tr" | "table");
        let before = self.open.len();
        self.close_to(|frame| frame.name == name, |kind| !in_table && matches!(kind, Kind::Cell));
        if self.open.len() == before && is_block(name) {
            blank_line(self.text());
        }
    }

    fn close_last(&mut self) {
        let Some(Frame { kind, text: raw, .. }) = self.open.pop() else { return };
        let body = raw.trim_matches(space);
        let parent = self.open.last_mut().map(|frame| &mut frame.kind);
        match kind {
            Kind::Mark(mark) => self.inline(&raw, |body| {
                // Markdown formatting ends with its paragraph.
                if body.contains("\n\n") { body.to_string() } else { format!("{mark}{body}{mark}") }
            }),
            Kind::Code => self.inline(&raw, |code| {
                if code.contains('\n') {
                    return code.to_string();
                }
                let fence = fence(code, 1);
                let pad = if code.starts_with('`') || code.ends_with('`') { " " } else { "" };
                format!("{fence}{pad}{code}{pad}{fence}")
            }),
            Kind::Link(target) => self.inline(&raw, |label| {
                if target.is_empty() {
                    return label.to_string();
                }
                let label = one_line(label).replace('[', "\\[").replace(']', "\\]");
                format!("[{label}]({target})")
            }),
            Kind::Heading(level) if !body.is_empty() => {
                self.block(&format!("{} {}", "#".repeat(level), one_line(body)), false);
            }
            Kind::Heading(_) => {}
            Kind::Quote if !body.is_empty() => {
                let lines: Vec<_> = body.lines().map(|line| format!("> {line}")).collect();
                self.block(&lines.join("\n").replace("> \n", ">\n"), false);
            }
            Kind::Quote => {}
            Kind::Item => {
                let marker = match parent {
                    Some(Kind::List(Some(next))) => {
                        *next += 1;
                        format!("{}. ", *next - 1)
                    }
                    _ => "- ".to_string(),
                };
                if !body.is_empty() {
                    self.block(&indent(body, &marker), true);
                }
            }
            Kind::List(_) => match parent {
                Some(Kind::Item) => self.block(body, true),
                // A list next to the item it belongs to, as Google Docs writes it.
                Some(Kind::List(number)) => {
                    let width = if number.is_some() { "   " } else { "  " };
                    let nested = indent(body, width);
                    self.block(if body.is_empty() { "" } else { &nested }, true);
                }
                _ => self.block(body, false),
            },
            Kind::Cell => {
                if let Some(Kind::Row(cells)) = parent {
                    cells.push(body.to_string());
                } else {
                    self.block(body, false);
                }
            }
            Kind::Row(cells) => {
                if let Some(Kind::Table(rows)) = parent {
                    rows.push(cells);
                }
            }
            Kind::Table(rows) => {
                self.block(body, false);
                self.table(&rows);
            }
            Kind::Pre { language, .. } => {
                let code = raw.trim_start_matches(['\r', '\n']).trim_end();
                if !code.is_empty() {
                    let fence = fence(code, 3);
                    self.block(&format!("{fence}{language}\n{code}\n{fence}"), false);
                }
            }
        }
    }

    fn table(&mut self, rows: &[Vec<String>]) {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        // Emails use tables for layout. A Markdown cell holds only one line.
        if columns < 2 || rows.iter().flatten().any(|cell| cell.contains("\n\n")) {
            for cell in rows.iter().flatten() {
                self.block(cell, false);
            }
            return;
        }
        let mut lines = Vec::with_capacity(rows.len() + 1);
        for (i, row) in rows.iter().enumerate() {
            let mut cells: Vec<_> = row.iter().map(|cell| one_line(cell).replace('|', "\\|")).collect();
            if i == 0 {
                // Only the header needs every column. Markdown fills up the rows below it.
                cells.resize(columns, String::new());
            }
            lines.push(format!("| {} |", cells.join(" | ")));
            if i == 0 {
                lines.push(format!("|{}", " --- |".repeat(columns)));
            }
        }
        self.block(&lines.join("\n"), false);
    }
}

/// Converts copied HTML to Markdown. Unknown tags keep their text, and broken HTML never fails.
pub fn html_to_markdown(html: &str) -> String {
    // ASCII case folding keeps byte offsets equal to those in `html`.
    let lower = html.to_ascii_lowercase();
    let mut out = Markdown::default();
    let mut head = true;
    let mut at = 0;
    while let Some(tag) = html[at..].find('<').map(|i| at + i) {
        out.add_text(&html[at..tag]);
        let rest = &lower[tag + 1..];
        // Where the first of `ends` stops. Without one, browsers ignore everything that follows.
        let after = |end: &str| lower[tag..].find(end).map_or(html.len(), |i| tag + i + end.len());
        if rest.starts_with("!--") {
            at = after("-->");
            continue;
        }
        if rest.starts_with(['!', '?']) {
            at = after(">");
            continue;
        }
        let closing = rest.starts_with('/');
        let name = &rest[usize::from(closing)..];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            out.add_text("<");
            at = tag + 1;
            continue;
        }
        let name = &name[..name.find(|c: char| space(c) || matches!(c, '/' | '>')).unwrap_or(name.len())];
        if closing {
            out.close_tag(name);
            at = after(">");
            continue;
        }
        let (attrs, rest) = html_attributes(&html[tag + 1 + name.len()..]);
        at = html.len() - rest.strip_prefix('>').unwrap_or(rest).len();
        match name {
            "script" | "style" | "noscript" => {
                let end = lower[at..].find(&format!("</{name}")).map_or(html.len(), |i| at + i);
                at = lower[end..].find('>').map_or(html.len(), |i| end + i + 1);
            }
            // Both `</head>` and `<body>` can be left out.
            "head" if std::mem::take(&mut head) => {
                let ends = ["</head", "<body"].iter().filter_map(|end| lower[at..].find(end));
                at += ends.min().unwrap_or(0);
            }
            _ => out.open_tag(name, &attrs),
        }
    }
    out.add_text(&html[at..]);
    while !out.open.is_empty() {
        out.close_last();
    }
    out.out.trim_matches(space).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(html: &str, markdown: &str) {
        assert_eq!(html_to_markdown(html), markdown, "{html}");
    }

    #[test]
    fn converts_inline_formatting() {
        check("<b>a</b> <strong>b</strong> <i>c</i> <em>d</em> <s>e</s> <del>f</del>", "**a** **b** *c* *d* ~~e~~ ~~f~~");
        check("<b>bold <i>both</i></b>", "**bold *both***");
        check("<b>a<b>b</b>c</b>", "**abc**");
        // Spaces inside a tag move out, or Markdown shows the asterisks.
        check("one<b> two </b>three", "one **two** three");
        check("a<b> </b>b", "a b");
        check("run <code>a  &lt;b&gt;</code>", "run `a <b>`");
        check("<code>a`b</code> <code>`</code>", "``a`b`` `` ` ``");
        check("<code><b>x</b> <a href='https://e.org'>y</a></code>", "`x y`");
        check("これは<b>重要</b>です", "これは**重要**です");
        check("\u{3000}字下げ<br>次の行", "\u{3000}字下げ  \n次の行");
    }

    #[test]
    fn converts_links() {
        check("<a href=\"https://e.org/?a=1&amp;b=2\">site</a>", "[site](https://e.org/?a=1&b=2)");
        check("<A HREF=https://e.org/a_(b)>x [1]</A>", "[x \\[1\\]](https://e.org/a_%28b%29)");
        check("<a href='https://e.org'><h3>Title</h3><p>more</p></a>next", "[### Title more](https://e.org)\n\nnext");
        for href in ["", "#top", "javascript:alert(1)", " JavaScript:alert(1)", "java\nscript:alert(1)"] {
            check(&format!("<a href=\"{href}\">text</a>"), "text");
        }
        check("a<a href='https://e.org'></a>b", "ab");
    }

    #[test]
    fn converts_blocks() {
        check("<h1>One</h1><h6>Six <b>x</b></h6><p>a</p><p>b<br>c</p><hr><div>d</div>", "# One\n\n###### Six **x**\n\na\n\nb  \nc\n\n---\n\nd");
        check("<p>a<p>b", "a\n\nb");
        check("a<br><br><br><br>b", "a  \n\nb");
        check("<blockquote><p>a</p><p>b</p><blockquote>c</blockquote></blockquote>d", "> a\n>\n> b\n>\n> > c\n\nd");
        check("<b><p>a</p><p>b</p></b>c", "a\n\nb\n\nc");
        check("<h2></h2><p> </p><blockquote></blockquote><ul><li></li></ul>x", "x");
    }

    #[test]
    fn converts_lists() {
        check(
            "<ul>\n <li>a</li>\n <li>b<ul><li>c</li></ul>tail</li>\n</ul><p>end</p>",
            "- a\n- b\n  - c\n\n  tail\n\nend",
        );
        check("<ol><li>a<li>b<ol><li>c</ol></ol>", "1. a\n2. b\n   1. c");
        check("<ol start=9><li>a</li><li><p>b</p><p>c</p></li></ol>", "9. a\n10. b\n\n    c");
        // A nested list beside its item, as Google Docs writes it.
        check("<ul><li>a</li><ul><li>b</li></ul><li>c</li></ul>", "- a\n  - b\n- c");
        check("<li>alone", "- alone");
    }

    #[test]
    fn converts_code_blocks() {
        check(
            "<pre><code class=\"hljs language-rust\">fn a() {\n    <span>b</span>(&amp;c);\n}\n</code></pre>",
            "```rust\nfn a() {\n    b(&c);\n}\n```",
        );
        check("<pre>\n  a<br>b</pre>", "```\n  a\nb\n```");
        check("<pre>```\nx</pre>", "````\n```\nx\n````");
        check("<ul><li>a<pre>x\n\ny</pre></li></ul>", "- a\n\n  ```\n  x\n\n  y\n  ```");
        check("<code><pre>a\nb</pre></code>", "```\na\nb\n```");
        // VS Code.
        check(
            "<meta charset='utf-8'><div style=\"color: #ccc;white-space: pre;\"><div><span>if a:</span></div><div>    b()</div><br><div>c</div></div><p>x</p>",
            "```\nif a:\n    b()\n\nc\n```\n\nx",
        );
    }

    #[test]
    fn converts_tables() {
        check(
            "<table><thead><tr><th>名前</th><th>A|B</th></tr></thead><tbody><tr><td>x<br>y</td><td><p><b>1</b></p></td></tr><tr><td>z</td></tr></tbody></table>after",
            "| 名前 | A\\|B |\n| --- | --- |\n| x y | **1** |\n| z |\n\nafter",
        );
        // End tags are optional, and Excel copies rows without the table.
        check("<tr><td>a<td>b<tr><td>c<td>d", "| a | b |\n| --- | --- |\n| c | d |");
        // A table used for layout.
        check("<table><tr><td><p>a</p><p>b</p></td><td>c</td></tr></table>", "a\n\nb\n\nc");
        check("<table><tr><td>only</td></tr></table>", "only");
        check("<table><tr><td>a</td><td><table><tr><td>b</td><td>c</td></tr></table></td></tr></table>", "| a | \\| b \\| c \\| \\| --- \\| --- \\| |\n| --- | --- |");
    }

    #[test]
    fn leaves_out_what_a_page_does_not_show() {
        check(
            "<!DOCTYPE html><html><HEAD><title>t</title><style>p{}</style></HEAD><body><!-- <b>no</b> --><script>if (a < b) '</p>'</script><noscript>n</noscript><style>x</style>yes</body></html>",
            "yes",
        );
        check("<head><meta charset=utf-8><body>yes", "yes");
        check("<head><p>yes", "yes");
        check("a<script>never closed", "a");
        check("a<!-- never closed", "a");
    }

    #[test]
    fn decodes_entities_without_creating_tags() {
        check("&amp; &quot;&apos;&#39;&#x3042;&#12354; a&nbsp;b &unknown; &", "& \"''ああ a b &unknown; &");
        check("use &lt;div&gt; if 1 &lt; 2 < 3", "use \\<div> if 1 < 2 < 3");
        check("&#0;&#x110000;&#xD800;", "\0&#x110000;&#xD800;");
    }

    #[test]
    fn never_fails_on_broken_html() {
        for html in [
            "", "<", "</", "<>", "</>", "<b", "<b>a", "a</b></p></td></tr></table></ul>", "<a href=\"", "<a href='日本",
            "<b><i>a</b>b</i>", "<日本>", "<p =\"<b>\">x", "<td><li></td><tr></li>", "<table>a<b>b</table>c</b>", "&#", "&#x;",
            "<pre>", "<pre></pre></pre>", "<h1><h2>a</h1>", "</li><li></ol>",
        ] {
            for end in (0..=html.len()).filter(|&end| html.is_char_boundary(end)) {
                html_to_markdown(&html[..end]);
            }
        }
        check("<b><i>a</b>b</i>", "***a***b");
    }

    #[test]
    fn hostile_input_stays_fast() {
        // Linear work finishes in well under a second even without optimization.
        let check = |html: &str| {
            let started = std::time::Instant::now();
            assert!(html_to_markdown(html).len() < 64 * html.len());
            assert!(started.elapsed().as_secs() < 2, "{:?} {}", started.elapsed(), &html[..20]);
        };
        for part in [
            "<b>", "<blockquote>a<br>", "<ul><li>a", "<table><tr><td>", "<td>", "<tr><td>a", "<head>", "<!--", "<a href=\"", "<script>",
            "</b>", "<", "</", "&", "<pre>", "`<code>`", "<p>", "<br>", "<code>a</code>", "<div style=\"white-space:pre\">",
        ] {
            check(&part.repeat(128 * 1024 / part.len()));
        }
        // One wide row must not widen every other row.
        check(&format!("<tr>{}{}", "<td>".repeat(20_000), "<tr><td>a".repeat(10_000)));
    }

    #[test]
    fn windows_html_survives_a_round_trip() {
        for html in ["<b>日本語</b> &amp; more", "a", "<!-- x --><p>x</p>\r\n"] {
            let raw = wrap_cf_html(html);
            assert_eq!(extract_cf_html_fragment(&raw).as_deref(), Some(html));
            // The memory block that Windows returns can be longer than the data.
            assert_eq!(extract_cf_html_fragment(&[raw.as_slice(), &[0; 9]].concat()).as_deref(), Some(html));
            let text = String::from_utf8(raw).unwrap();
            let offset = |name: &str| text.split_once(name).unwrap().1[..10].parse::<usize>().unwrap();
            assert!(text[offset("StartHTML:")..].starts_with("<html>"));
            assert!(text[..offset("EndHTML:")].ends_with("</html>"));
        }
    }

    #[test]
    fn windows_html_with_wrong_offsets_is_checked() {
        let body = "<html><!--StartFragment--><i>x</i><!--EndFragment--></html>";
        for header in [
            "", "StartFragment:-1\r\nEndFragment:-1\r\n", "StartFragment:9999999\r\nEndFragment:99999999\r\n",
            "StartFragment:40\r\nEndFragment:3\r\n",
        ] {
            assert_eq!(extract_cf_html_fragment(format!("{header}{body}").as_bytes()).as_deref(), Some("<i>x</i>"));
        }
        for raw in [&b""[..], b"Version:0.9", b"<b>x</b>", b"StartFragment:0\r\nEndFragment:0\r\n<b>"] {
            assert_eq!(extract_cf_html_fragment(raw), None);
        }
    }

    #[test]
    fn excel_rows_get_their_table_back() {
        let raw = wrap_cf_html("\r\n <col width=64>\r\n <tr>\r\n  <td>a</td>\r\n  <td>b</td>\r\n </tr>\r\n");
        let html = extract_cf_html_fragment(&raw).unwrap();
        assert!(html.starts_with("<table>") && html.ends_with("</table>"));
        check(&html, "| a | b |\n| --- | --- |");
    }

    #[test]
    fn copied_html_is_limited_and_names_its_charset() {
        let named = html_from_clipboard("<b>日本</b>\0\0".into()).unwrap();
        assert_eq!(named, "<meta charset=\"utf-8\"><b>日本</b>");
        let browser = "<META http-equiv='content-type' content='text/html; CHARSET=utf-8'>x";
        for html in [named.as_str(), browser] {
            assert_eq!(html_from_clipboard(html.into()).as_deref(), Some(html));
        }
        assert!(html_from_clipboard("日".repeat(400).into()).is_some());
        let sized = |len: usize| [browser.as_bytes(), &vec![b'a'; len - browser.len()]].concat();
        assert!(html_from_clipboard(sized(MAX_HTML_CONTENT_BYTES)).is_some());
        let full = "é".repeat(MAX_HTML_CONTENT_BYTES / 2);
        assert_eq!(html_from_clipboard(full.as_bytes().to_vec()).as_deref(), Some(full.as_str()));
        assert_eq!(extract_cf_html_fragment(&wrap_cf_html(&full)).as_deref(), Some(full.as_str()));
        assert!(extract_cf_html_fragment(&wrap_cf_html(&(full + "x"))).is_none());
        for bytes in [sized(MAX_HTML_CONTENT_BYTES + 1), b"\xff\xfe<\0".to_vec(), b" \n\0".to_vec(), Vec::new()] {
            assert_eq!(html_from_clipboard(bytes), None);
        }
    }
}
