use super::*;
use std::borrow::Cow;

/// Byte offsets refer to the same cleaned text used by both previews.
/// Generate them once on the search worker, never in a row renderer.
pub(super) struct Hit {
    offset: usize,
    title: String,
}

pub(super) fn search_hits(
    rows: &[HistoryItem],
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> HashMap<Ulid, Hit> {
    let matcher = KopipeMatcher::with_romaji(query, romaji);
    let mut hits = HashMap::new();
    for item in rows {
        if cancelled() {
            break;
        }
        if !matches!(item.kind, ContentKind::Text | ContentKind::Code)
            || item.text_content.as_ref().is_none_or(|s| s.len() <= 42)
        {
            continue;
        }
        let text = display_text(item);
        if let Some(range) = matcher.first_match_range(&text) {
            let offset = range.start;
            let title = excerpt(&text, offset, 12, 42).replace(['\r', '\n', '\t'], " ");
            hits.insert(item.id, Hit { offset, title });
        }
    }
    hits
}

pub(super) fn display_text(item: &HistoryItem) -> Cow<'_, str> {
    let raw = item.text_content.as_deref().unwrap_or_default();
    if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) {
        Cow::Owned(kopipe_core::clean_agent_prompt_text(raw))
    } else {
        Cow::Borrowed(raw)
    }
}

fn excerpt(text: &str, offset: usize, before: usize, limit: usize) -> String {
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
    fn history_hit(&self, item: &HistoryItem) -> Option<&Hit> {
        if !self.category.is_active_history() {
            return None;
        }
        self.current_search()?.hits.get(&item.id)
    }

    pub(super) fn history_row_title(&self, item: &HistoryItem) -> String {
        self.history_hit(item)
            .map_or_else(|| compact_preview(item), |hit| hit.title.clone())
    }

    pub(super) fn prepare_text_preview(&mut self, index: Option<usize>) {
        let Some(item) = index
            .and_then(|index| self.active_history_slice().get(index))
            .filter(|item| item.kind != ContentKind::Image)
        else {
            self.text_preview = None;
            return;
        };
        let offset = self.history_hit(item).map_or(0, |hit| hit.offset);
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
