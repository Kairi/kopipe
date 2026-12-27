use super::*;
use std::borrow::Cow;

/// Byte offsets into the cleaned text. Only visible rows need a title.
pub type HitOffsets = HashMap<Ulid, usize>;

pub fn compact_preview(item: &HistoryItem) -> String {
    let raw = if item.text_content.is_some() {
        display_text(item)
    } else {
        std::borrow::Cow::Borrowed("[binary]")
    };
    if item.kind == ContentKind::Url {
        return compact_url(&raw);
    }
    let mut chars = raw.trim_start().chars();
    let start: String = chars.by_ref().take(100).collect();
    let mut out = start.split_whitespace().collect::<Vec<_>>().join(" ");
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

pub fn is_structured_filter_token(tok: &str) -> bool {
    let low = tok.to_ascii_lowercase();
    for prefix in [
        "after:", "before:", "app:", "host:", "kind:", "dir:", "cwd:", "len:", "uses:",
    ] {
        if let Some(rest) = low.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return true;
        }
    }
    false
}

/// Returns the originating hostname when a clip came from another machine.
pub fn remote_hostname<'a>(item: &'a HistoryItem, local_hostname: &str) -> Option<&'a str> {
    let host = item.hostname.trim();
    let local = local_hostname.trim();
    if host.is_empty() || local.is_empty() || host.eq_ignore_ascii_case(local) {
        None
    } else {
        Some(host)
    }
}

/// The address of a link whose row shows the title of its page instead.
pub fn address_under_title(item: &HistoryItem) -> Option<String> {
    item.link_title()?;
    item.text_content.as_deref().map(compact_url)
}

pub fn row_metadata(item: &HistoryItem, t: i18n::L10n) -> String {
    if item.paste_later {
        return t.tab_label("later").into();
    }
    let app = item.source_app.as_deref().map(|app| source_name(app, t)).unwrap_or_default();
    let detail = address_under_title(item).or_else(|| {
        item.source_title.as_deref().filter(|title| {
            item.kind == ContentKind::Url && !title.trim().is_empty() && !item.written_by_program()
        })
        .map(Into::into)
    });
    match detail {
        Some(detail) if app.is_empty() => detail,
        Some(detail) => format!("{app} · {detail}"),
        None => app,
    }
}

/// The names that kopipe itself records, in words that a reader knows. Empty if the app is not known.
pub fn source_name(app: &str, t: i18n::L10n) -> String {
    if let Some((agent, role)) = app.rsplit_once(':') {
        let role = match role.to_ascii_lowercase().as_str() {
            "prompt" => t.pick(" prompt", " への指示", " 提示词", " 프롬프트"),
            "response" => t.pick(" reply", " の回答", " 回复", " 답변"),
            _ => return app.into(),
        };
        return format!("{agent}{role}");
    }
    match app {
        "unknown" | "clipboard" => "",
        "mcp-agent" => t.pick("AI agent", "AI エージェント", "AI 智能体", "AI 에이전트"),
        "kopipe-ui" => "kopipe",
        "kopipe-cli" => t.pick("kopipe command", "kopipe コマンド", "kopipe 命令", "kopipe 명령"),
        _ => app,
    }
    .into()
}

pub fn compact_url(url: &str) -> String {
    let raw = url.trim().split_once("://").map_or(url.trim(), |(_, s)| s);
    let host = raw.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or(host);
    let tail = &raw[raw.find(['/', '?', '#']).unwrap_or(raw.len())..];
    let mut label: String = host.chars().take(80).collect();
    if label.len() < host.len() {
        label.push('…');
    }
    let room = 128usize.saturating_sub(label.chars().count());
    if let Some((start, _)) = tail.char_indices().rev().nth(room) {
        label.push('…');
        label.push_str(&tail[start..]);
    } else {
        label.push_str(tail);
    }
    label
}

pub fn search_hits(
    rows: &[HistoryItem],
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> HitOffsets {
    if query.trim().is_empty() {
        return HashMap::new();
    }
    let matcher = KopipeMatcher::with_romaji(query, romaji);
    let mut hits = HashMap::new();
    for item in rows {
        if cancelled() {
            break;
        }
        if !matches!(item.kind, ContentKind::Text | ContentKind::Code | ContentKind::Image)
            || item.text_content.as_ref().is_none_or(|s| s.len() <= 42)
        {
            continue;
        }
        let text = display_text(item);
        if let Some(range) = matcher.first_match_range(&text)
            && (range.start > 12 || text[..range.start].contains('\n'))
        {
            hits.insert(item.id, range.start);
        }
    }
    hits
}

pub fn row_title(item: &HistoryItem, offset: Option<usize>, t: i18n::L10n) -> String {
    if item.kind == ContentKind::Image && item.image_text().is_none() {
        let name = t.pick("Image", "画像", "图片", "이미지");
        return match (item.image_width, item.image_height) {
            (Some(w), Some(h)) => format!("{name} {w}×{h}"),
            _ => name.into(),
        };
    }
    match offset {
        Some(offset) => excerpt(&display_text(item), offset, 12, 100).replace(['\r', '\n', '\t'], " "),
        None => item.link_title().map_or_else(|| compact_preview(item), str::to_owned),
    }
}

pub fn display_text(item: &HistoryItem) -> Cow<'_, str> {
    let raw = item.text_content.as_deref().unwrap_or_default();
    if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) {
        Cow::Owned(kopipe_core::clean_agent_prompt_text(raw))
    } else {
        Cow::Borrowed(raw)
    }
}

pub fn excerpt(text: &str, offset: usize, before: usize, limit: usize) -> String {
    let start = text
        .get(..offset)
        .and_then(|prefix| {
            prefix
                .char_indices()
                .rev()
                .take(before)
                .take_while(|&(_, c)| c != '\n')
                .last()
        })
        .map_or(offset, |(i, _)| i);
    let start = if text.is_char_boundary(start) {
        start
    } else {
        0
    };
    let mut chars = text[start..].chars();
    let mut snippet = String::new();
    if start != 0 {
        snippet.push('…');
    }
    snippet.extend(chars.by_ref().take(limit));
    if chars.next().is_some() {
        snippet.push('…');
    }
    snippet
}

impl AppState {
    pub fn history_hit(&self, item: &HistoryItem) -> Option<usize> {
        if !self.category.is_active_history() {
            return None;
        }
        self.current_search()?.hits.get(&item.id).copied()
    }

    /// Actions operate on the exact original item, never on the displayed excerpt.
    pub fn history_action_text(&self, id: Ulid) -> Option<Cow<'_, str>> {
        self.active_history_slice()
            .iter()
            .find(|row| row.id == id)
            .map(display_text)
    }
}
