use super::*;
use std::borrow::Cow;

/// Byte offsets into the cleaned text. Only visible rows need a title.
pub(super) type HitOffsets = HashMap<Ulid, usize>;

pub(super) fn search_hits(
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

pub(super) fn row_title(item: &HistoryItem, offset: Option<usize>, t: i18n::L10n) -> String {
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

pub(super) fn display_text(item: &HistoryItem) -> Cow<'_, str> {
    let raw = item.text_content.as_deref().unwrap_or_default();
    if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) {
        Cow::Owned(kopipe_core::clean_agent_prompt_text(raw))
    } else {
        Cow::Borrowed(raw)
    }
}

pub(super) fn excerpt(text: &str, offset: usize, before: usize, limit: usize) -> String {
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

pub(super) struct TextPreview {
    key: (Ulid, i64, usize),
    pub(super) text: SharedString,
    pub(super) ranges: Vec<std::ops::Range<usize>>,
    pub(super) scroll_id: SharedString,
    pub(super) syntax: bool,
    query: String,
    romaji: bool,
    pub(super) line_count: usize,
    pub(super) char_count: usize,
    pub(super) clipped: bool,
}

impl KopipeWindow {
    fn history_hit(&self, item: &HistoryItem) -> Option<usize> {
        if !self.category.is_active_history() {
            return None;
        }
        self.current_search()?.hits.get(&item.id).copied()
    }

    pub(super) fn history_row_title(&self, item: &HistoryItem) -> String {
        row_title(item, self.history_hit(item), self.l10n())
    }

    /// A few results leave room under the list for the part of the clip that its row cannot show.
    pub(super) fn simple_preview(&self, item: &HistoryItem) -> Option<AnyElement> {
        if self.visible_len() > 4 {
            return None;
        }
        let body = if let Some(hash) = item.blob_hash.as_deref().filter(|_| item.kind == ContentKind::Image) {
            let path = self.blob_path_for(hash);
            path.exists().then(|| img(path).size_full().object_fit(ObjectFit::Contain).into_any_element())?
        } else {
            let text = display_text(item);
            if item.kind == ContentKind::Color || text.trim().chars().count() <= 50 && text.trim().lines().count() < 2 {
                return None;
            }
            let shown = excerpt(&text, self.history_hit(item).unwrap_or_default(), 40, 600);
            highlight::styled_text_with_romaji(
                shown, false, &self.query, &self.palette, self.config.features.romaji_search,
            )
        };
        Some(
            div()
                .id("simple-preview")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .mx_1()
                .my_2()
                .p_3()
                .rounded_md()
                .bg(rgb(self.palette.surface))
                .text_sm()
                .text_color(rgb(self.palette.foreground))
                .child(body)
                .into_any_element(),
        )
    }

    pub(super) fn prepare_text_preview(&mut self, index: Option<usize>) {
        let Some(item) = index
            .and_then(|index| self.active_history_slice().get(index))
            .filter(|item| item.kind != ContentKind::Image)
        else {
            self.text_preview = None;
            return;
        };
        let offset = self.history_hit(item).unwrap_or_default();
        let key = (item.id, item.updated_at_ms, offset);
        let romaji = self.config.features.romaji_search;
        if self
            .text_preview
            .as_ref()
            .is_some_and(|preview| preview.key == key)
        {
            let preview = self.text_preview.as_mut().unwrap();
            if preview.query != self.query || preview.romaji != romaji {
                preview.query.clone_from(&self.query);
                preview.romaji = romaji;
                preview.ranges = highlight::query_ranges(&preview.text, &self.query, romaji);
            }
            return;
        }
        let text = display_text(item);
        let char_count = text.chars().count();
        let line_count = text.lines().count().max(1);
        let clipped = char_count > 4000 || offset > 80;
        let text = if clipped {
            excerpt(&text, offset, 80, 4000)
        } else {
            text.into_owned()
        };
        self.text_preview = Some(TextPreview {
            key,
            ranges: highlight::query_ranges(&text, &self.query, romaji),
            syntax: item.kind == ContentKind::Code || highlight::looks_like_code(&text),
            scroll_id: format!("text-preview-{}-{offset}", item.id).into(),
            query: self.query.clone(),
            romaji,
            text: text.into(),
            line_count,
            char_count,
            clipped,
        });
    }

    /// Actions operate on the exact original item, never on the displayed excerpt.
    pub(super) fn history_action_text(&self, id: Ulid) -> Option<Cow<'_, str>> {
        self.active_history_slice()
            .iter()
            .find(|row| row.id == id)
            .map(display_text)
    }
}
