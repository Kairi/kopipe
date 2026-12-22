use super::*;
use std::borrow::Cow;
use std::time::{Duration, Instant};

pub(super) enum BatchPreview {
    Text { text: String, truncated: bool },
    NeedsText,
    NeedsFields,
}

pub(super) struct PendingPaste {
    strategy: PasteStrategy,
    submitted: Instant,
    query: String,
    tab: CategoryTab,
    scope: SearchScope,
}

impl PendingPaste {
    pub(super) fn new(view: &KopipeWindow, strategy: PasteStrategy) -> Self {
        Self {
            strategy,
            submitted: Instant::now(),
            query: view.query.clone(),
            tab: view.category,
            scope: view.scope,
        }
    }
}

impl CategoryTab {
    pub(super) fn can_extend_selection(self) -> bool {
        self.can_bundle() || self == Self::Snippets
    }

    pub(super) fn can_bundle(self) -> bool {
        self.is_active_history() || matches!(self, Self::Shell | Self::Timeline)
    }
}

impl KopipeWindow {
    pub(super) fn finish_pending_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A query submitted during startup needs both the first read and the
        // ranked results. Keep it queued until the final read finishes.
        if self.pending_paste.is_none() || self.history_pending() {
            return;
        }
        let Some(paste) = self.pending_paste.take() else {
            return;
        };
        if paste.submitted.elapsed() >= Duration::from_secs(1)
            || paste.query != self.query
            || paste.tab != self.category
            || paste.scope != self.scope
            || !window.is_window_active()
            || !self.search_input.focus_handle(cx).is_focused(window)
            || !matches!(self.right_mode, RightPaneMode::Preview)
            || self.bundle_view.is_some()
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.pending_approval.is_some()
            || self.settings_open
            || self.selected_idx != 0
            || !self.multi_selected.is_empty()
        {
            return;
        }
        self.activate_selected(paste.strategy, window, cx);
    }

    pub(super) fn extend_select_next(
        &mut self,
        _: &ExtendSelectNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_selection(true, cx);
    }

    pub(super) fn extend_select_prev(
        &mut self,
        _: &ExtendSelectPrev,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_selection(false, cx);
    }

    fn extend_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.settings_open
            || !matches!(self.right_mode, RightPaneMode::Preview)
            || !self.category.can_extend_selection()
        {
            return;
        }
        let len = self.visible_len();
        let current = self.selected_idx;
        let next = if down == self.layout_direction.is_reversed() {
            current.saturating_sub(1)
        } else {
            current + 1
        };
        if current >= len || next >= len || next == current {
            return;
        }
        self.anchor_history_cursor();
        if self.multi_selected.last() != Some(&current) {
            self.multi_selected.clear();
            self.multi_selected.push(current);
        }
        if let Some(pos) = self.multi_selected.iter().position(|idx| *idx == next) {
            self.multi_selected.truncate(pos + 1);
            if pos == 0 {
                self.multi_selected.clear();
            }
        } else {
            self.multi_selected.push(next);
        }
        self.one_hand_paste_armed = false;
        self.selected_idx = next;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.scroll_selection(len);
        cx.notify();
    }

    pub(super) fn selection_number(&self, index: usize) -> Option<usize> {
        self.multi_selected
            .iter()
            .position(|&i| i == index)
            .map(|n| n + 1)
    }

    pub(super) fn batch_paste_hint(&self) -> &'static str {
        if self.category == CategoryTab::Snippets {
            self.l10n().pick(
                "Paste snippets with input fields one at a time.",
                "入力欄のある定型文は、1件ずつ貼り付けてください",
                "含输入字段的片段请逐个粘贴。",
                "입력란이 있는 스니펫은 하나씩 붙여넣어 주세요.",
            )
        } else {
            self.l10n().pick(
                "Batch paste needs text. Use Ctrl+B to include images.",
                "まとめて貼れるのはテキストです。画像を含めるには Ctrl+B を押してください",
                "批量粘贴仅支持文本。按 Ctrl+B 可加入图片。",
                "텍스트만 함께 붙여넣을 수 있습니다. 이미지는 Ctrl+B로 묶으세요.",
            )
        }
    }

    pub(super) fn render_batch_preview(&self, preview: BatchPreview) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let BatchPreview::Text { text, truncated } = preview else {
            return div()
                .id("batch-unsupported")
                .test_support()
                .flex_1()
                .p_2()
                .text_sm()
                .text_color(rgb(palette.foreground))
                .child(self.batch_paste_hint())
                .into_any_element();
        };
        let scroll_id = format!("batch-{}-{}", self.selected_idx, self.multi_selected.len());
        div()
            .id(SharedString::from(scroll_id))
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.accent))
                    .child(icons::icon_glyph(icons::PASTE, rgb(palette.accent)))
                    .child(t.pick(
                        "Paste preview",
                        "貼り付ける内容",
                        "粘贴预览",
                        "붙여넣기 미리보기",
                    )),
            )
            .child(
                div()
                    .id("batch-text")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(self.inner_alpha())
                    .border_1()
                    .border_color(rgb(palette.border))
                    .text_color(rgb(palette.foreground))
                    .child(text),
            )
            .when(truncated, |el| {
                el.child(div().text_xs().text_color(rgb(palette.muted)).child(t.pick(
                    "Preview shortened. All text will be pasted.",
                    "表示を省略しています。貼り付けるときは全文が入ります。",
                    "预览已缩短，粘贴时会保留全文。",
                    "미리보기만 줄였습니다. 전체 텍스트가 붙여넣어집니다.",
                )))
            })
            .into_any_element()
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        if !self.category.can_bundle() && self.category != CategoryTab::Snippets {
            return None;
        }
        match self.project_batch(&self.visible_rows(), None) {
            BatchPreview::Text { text, .. } => Some(text),
            _ => None,
        }
    }

    pub(super) fn batch_preview(&self, rows: &ListRows) -> BatchPreview {
        self.project_batch(rows, Some(4096))
    }

    fn project_batch(&self, rows: &ListRows, limit: Option<usize>) -> BatchPreview {
        let selected = self.multi_selected.iter().copied();
        let joined = match (self.category, rows) {
            (tab, ListRows::History(indices)) if tab.is_active_history() => {
                let history = self.active_history_slice();
                join_batch(
                    selected.map(|i| paste_text_for(history.get(*indices.get(i)?)?)),
                    limit,
                )
            }
            (CategoryTab::Shell, ListRows::Shell(indices)) => join_batch(
                selected.map(|i| {
                    Some(Cow::Borrowed(
                        self.shell_history.get(*indices.get(i)?)?.command.as_str(),
                    ))
                }),
                limit,
            ),
            (CategoryTab::Timeline, ListRows::Timeline(entries)) => join_batch(
                selected.map(|i| {
                    let entry = entries.get(i)?;
                    match entry.history_idx {
                        Some(index) => paste_text_for(self.items.get(index)?),
                        None => Some(Cow::Borrowed(entry.text.as_str())),
                    }
                }),
                limit,
            ),
            (CategoryTab::Snippets, ListRows::Snippets(indices)) => {
                let bodies = selected
                    .map(|i| Some(self.snippets.snippets.get(*indices.get(i)?)?.body.as_str()));
                // Reject the whole selection before expanding any clipboard placeholders.
                if bodies
                    .clone()
                    .any(|body| body.is_none_or(|s| !extract_custom_placeholders(s).is_empty()))
                {
                    return BatchPreview::NeedsFields;
                }
                let mut context = None;
                join_batch(
                    bodies.map(|body| {
                        let body = body?;
                        Some(if body.contains("{{") {
                            let ctx = context.get_or_insert_with(|| self.builtin_context());
                            Cow::Owned(expand_template(body, &BTreeMap::new(), ctx))
                        } else {
                            Cow::Borrowed(body)
                        })
                    }),
                    limit,
                )
            }
            _ => return BatchPreview::NeedsText,
        };
        match joined {
            Some((text, truncated)) => BatchPreview::Text { text, truncated },
            None => BatchPreview::NeedsText,
        }
    }
}

fn paste_text_for(item: &HistoryItem) -> Option<Cow<'_, str>> {
    if item.kind == ContentKind::Image {
        return None;
    }
    item.text_content.as_ref()?;
    Some(history_preview::display_text(item))
}

fn join_batch<'a>(
    lines: impl Iterator<Item = Option<Cow<'a, str>>>,
    mut remaining: Option<usize>,
) -> Option<(String, bool)> {
    let mut text = String::new();
    let mut truncated = false;
    for (index, line) in lines.enumerate() {
        // Even after clipping, an image anywhere in the selection rules out text paste.
        let line = line?;
        let separator = if index == 0 { "" } else { "\n" };
        if let Some(left) = &mut remaining {
            for ch in separator.chars().chain(line.chars()) {
                if *left == 0 {
                    truncated = true;
                    break;
                }
                text.push(ch);
                *left -= 1;
            }
        } else {
            text.push_str(separator);
            text.push_str(&line);
        }
    }
    Some((text, truncated))
}

#[cfg(test)]
mod tests {
    use super::join_batch;
    use std::borrow::Cow;

    #[test]
    fn preview_counts_newlines_and_unicode_without_clipping_the_paste() {
        let body = "会".repeat(4094);
        let lines = [
            Some(Cow::Borrowed(body.as_str())),
            Some(Cow::Borrowed("🤝!")),
        ];
        assert_eq!(
            join_batch(lines.clone().into_iter(), Some(4096)),
            Some((format!("{body}\n🤝"), true)),
        );
        assert_eq!(
            join_batch(lines.into_iter(), None),
            Some((format!("{body}\n🤝!"), false)),
        );
    }

    #[test]
    fn exact_fit_keeps_empty_lines_and_clipping_still_rejects_invalid_rows() {
        let lines = ["", "a", ""].map(|s| Some(Cow::Borrowed(s)));
        assert_eq!(
            join_batch(lines.clone().into_iter(), Some(3)),
            Some(("\na\n".into(), false)),
        );
        assert_eq!(join_batch(lines.into_iter().chain([None]), Some(1)), None);
    }
}
