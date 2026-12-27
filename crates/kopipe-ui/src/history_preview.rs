use super::*;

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
    pub(super) fn history_row_title(&self, item: &HistoryItem) -> String {
        row_title(item, self.app.history_hit(item), self.l10n())
    }

    /// A few results leave room under the list for the part of the clip that its row cannot show.
    pub(super) fn simple_preview(&self, item: &HistoryItem) -> Option<AnyElement> {
        if self.app.visible_len() > 4 {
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
            let shown = excerpt(&text, self.app.history_hit(item).unwrap_or_default(), 40, 600);
            highlight::styled_text_with_romaji(
                shown, false, &self.app.query, &self.palette, self.app.config.features.romaji_search,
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
            .and_then(|index| self.app.active_history_slice().get(index))
            .filter(|item| item.kind != ContentKind::Image)
        else {
            self.text_preview = None;
            return;
        };
        let offset = self.app.history_hit(item).unwrap_or_default();
        let key = (item.id, item.updated_at_ms, offset);
        let romaji = self.app.config.features.romaji_search;
        if self
            .text_preview
            .as_ref()
            .is_some_and(|preview| preview.key == key)
        {
            let preview = self.text_preview.as_mut().unwrap();
            if preview.query != self.app.query || preview.romaji != romaji {
                preview.query.clone_from(&self.app.query);
                preview.romaji = romaji;
                preview.ranges = highlight::query_ranges(&preview.text, &self.app.query, romaji);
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
            ranges: highlight::query_ranges(&text, &self.app.query, romaji),
            syntax: item.kind == ContentKind::Code || highlight::looks_like_code(&text),
            scroll_id: format!("text-preview-{}-{offset}", item.id).into(),
            query: self.app.query.clone(),
            romaji,
            text: text.into(),
            line_count,
            char_count,
            clipped,
        });
    }

}
