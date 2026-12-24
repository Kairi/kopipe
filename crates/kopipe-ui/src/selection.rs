use super::*;
use std::borrow::Cow;
use std::time::{Duration, Instant};

pub(super) enum BatchPreview {
    Text { text: String, truncated: bool },
    NeedsText,
    NeedsFields,
}

enum OnMatch {
    Paste(PasteStrategy),
    TogglePick { then_paste: Option<PasteStrategy> },
}

pub(super) struct PendingPaste {
    action: OnMatch,
    submitted: Instant,
    query: String,
    tab: CategoryTab,
    scope: SearchScope,
}

impl PendingPaste {
    pub(super) fn new(view: &KopipeWindow, strategy: PasteStrategy) -> Self {
        Self::for_match(view, OnMatch::Paste(strategy))
    }

    fn for_match(view: &KopipeWindow, action: OnMatch) -> Self {
        Self {
            action,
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
    // Fast Alt+Enter, Enter must not paste the earlier picks before the
    // requested row has arrived. The same cancellation rules apply to both.
    pub(super) fn awaiting_pick(&mut self, strategy: PasteStrategy) -> bool {
        if let Some(PendingPaste {
            action: OnMatch::TogglePick { then_paste },
            ..
        }) = &mut self.pending_paste
        {
            *then_paste = Some(strategy);
            return true;
        }
        false
    }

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
        match paste.action {
            OnMatch::Paste(strategy) => self.activate_selected(strategy, window, cx),
            OnMatch::TogglePick { then_paste } => {
                if self.pick_history_row(0, cx)
                    && !self.picked_history.is_empty()
                    && let Some(strategy) = then_paste
                {
                    self.paste_batch(strategy, window, cx);
                }
            }
        }
    }

    pub(super) fn batch_active(&self) -> bool {
        !self.picked_history.is_empty() || self.multi_selected.len() > 1
    }

    pub(super) fn batch_count(&self) -> usize {
        self.picked_history.len() + self.multi_selected.len()
    }

    pub(super) fn clear_picks(&mut self, cx: &mut Context<Self>) {
        self.pending_paste = None;
        self.picked_history.clear();
        cx.notify();
    }

    pub(super) fn toggle_history_pick(
        &mut self,
        _: &ToggleHistoryPick,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.category.is_active_history()
            || self.settings_open
            || self.pending_approval.is_some()
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.image_lightbox.is_some()
            || !matches!(self.right_mode, RightPaneMode::Preview)
        {
            return;
        }
        self.sync_search_input(cx);
        self.one_hand_paste_armed = false;
        if self.waiting_for_best_match() || (self.history_pending() && self.visible_len() == 0) {
            self.pending_paste = Some(PendingPaste::for_match(
                self,
                OnMatch::TogglePick { then_paste: None },
            ));
            return;
        }
        self.pick_history_row(self.selected_idx, cx);
    }

    pub(super) fn pick_history_row(&mut self, idx: usize, cx: &mut Context<Self>) -> bool {
        if !self.category.is_active_history()
            || self.pending_approval.is_some()
            || !matches!(self.right_mode, RightPaneMode::Preview)
        {
            return false;
        }
        let rows = self.visible_history();
        let Some(&item) = rows.get(idx) else {
            return false;
        };
        let len = rows.len();
        let id = item.id;
        if self.multi_selected.is_empty() {
            if let Some(pos) = self.picked_history.iter().position(|row| row.id == id) {
                self.picked_history.remove(pos);
            } else {
                let item = item.clone();
                self.picked_history.push(item);
            }
        } else {
            // Keep an existing arrow selection when adding a distant row.
            let Some(mut picks) = self
                .multi_selected
                .iter()
                .map(|&i| rows.get(i).copied().cloned())
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            if !self.multi_selected.contains(&idx) {
                picks.push(item.clone());
            }
            self.picked_history = picks;
        }
        self.multi_selected.clear();
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.history_selection_lost = false;
        self.anchor_history_cursor();
        self.selected_idx = idx;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.scroll_selection(len);
        cx.notify();
        true
    }

    pub(super) fn paste_batch(
        &mut self,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.selected_text() {
            let write = backend::paste_text(text, strategy, self.target_window.clone());
            self.finish_paste(write, window, cx);
        } else {
            self.show_toast(self.batch_paste_hint(), cx);
        }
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
        if !self.picked_history.is_empty() {
            let rows = self.visible_history();
            let next_item = rows[next];
            let current_id = rows[current].id;
            let picked = &self.picked_history;
            if matches!(picked.as_slice(), [.., previous, last] if last.id == current_id && previous.id == next_item.id)
            {
                self.picked_history.pop();
            } else if !picked.iter().any(|row| row.id == next_item.id) {
                let item = next_item.clone();
                self.picked_history.push(item);
            }
        } else {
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
        }
        self.one_hand_paste_armed = false;
        self.selected_idx = next;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.scroll_selection(len);
        cx.notify();
    }

    pub(super) fn selection_number(&self, index: usize, id: Ulid) -> Option<usize> {
        let position = if self.picked_history.is_empty() {
            self.multi_selected.iter().position(|&i| i == index)
        } else {
            self.picked_history.iter().position(|row| row.id == id)
        };
        position.map(|n| n + 1)
    }

    pub(super) fn pick_button(&self, id: Ulid, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = self.palette.selection_bg;
        div()
            .id("history-pick")
            .test_support()
            .cursor_pointer()
            .rounded_sm()
            .p_1()
            .hover(move |s| s.bg(rgb(hover)))
            .tooltip(make_tooltip(self.l10n().pick(
                "Select across searches (Alt+Enter)",
                "検索をまたいで選択 (Alt+Enter)",
                "跨搜索选择 (Alt+Enter)",
                "검색을 바꿔도 선택 유지 (Alt+Enter)",
            )))
            .child(icons::icon_glyph(
                icons::MULTI_SELECT,
                rgb(self.palette.accent),
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(idx) = this.visible_history().iter().position(|row| row.id == id) {
                    this.pick_history_row(idx, cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }
            }))
    }

    pub(super) fn selection_bar(
        &self,
        can_paste: bool,
        tight: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let selected = t.pick("selected", "件を選択中", "项已选", "개 선택");
        let paste = if self.default_copies() {
            t.pick(
                "Copy in order",
                "番号順にコピー",
                "按编号复制",
                "번호순 복사",
            )
        } else {
            t.pick(
                "Paste in order",
                "番号順に貼る",
                "按编号粘贴",
                "번호순 붙여넣기",
            )
        };
        let clear = t.pick("Clear", "解除", "取消选择", "선택 해제");
        let clear = if !self.query.is_empty() || self.expanded_preview || self.search_help_open {
            clear.to_owned()
        } else {
            format!("{clear}  Esc")
        };
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.accent))
            .text_xs()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .text_color(rgb(p.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(icons::MULTI_SELECT, rgb(p.accent)))
                    .child(format!("{} {selected}", self.batch_count())),
            )
            .when(can_paste, |el| {
                el.child(
                    action_button(&format!("{paste}  Enter"), true, p, "selection-paste")
                        .test_support()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.batch_active() {
                                this.activate_selected(PasteStrategy::Auto, window, cx);
                            }
                        })),
                )
            })
            .child(
                action_button(&clear, false, p, "selection-clear")
                    .test_support()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.multi_selected.clear();
                        this.clear_picks(cx);
                        window.focus(&this.search_input.focus_handle(cx), cx);
                    })),
            )
            .when(self.category.can_bundle(), |el| {
                el.child(
                    action_button_with_icon(
                        icons::PACKAGE,
                        if tight { "Ctrl+B" } else { t.bundle_btn() },
                        false,
                        p,
                        "selection-bundle",
                    )
                    .test_support()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.create_bundle_action(&CreateBundle, window, cx);
                    })),
                )
            })
            .into_any_element()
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
        let scroll_id = format!("batch-{}-{}", self.selected_idx, self.batch_count());
        let (icon, title) = if self.default_copies() {
            (
                icons::COPY,
                t.pick(
                    "Copy preview",
                    "コピーする内容",
                    "复制预览",
                    "복사 미리보기",
                ),
            )
        } else {
            (
                icons::PASTE,
                t.pick(
                    "Paste preview",
                    "貼り付ける内容",
                    "粘贴预览",
                    "붙여넣기 미리보기",
                ),
            )
        };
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
                    .child(icons::icon_glyph(icon, rgb(palette.accent)))
                    .child(title),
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
                    "Preview shortened. Your selection includes the full text.",
                    "表示を省略しています。選択には全文が含まれます。",
                    "预览已缩短，选择中仍包含全文。",
                    "미리보기만 줄였습니다. 전체 텍스트가 선택되어 있습니다.",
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
            (tab, ListRows::History(_))
                if tab.is_active_history() && !self.picked_history.is_empty() =>
            {
                join_batch(self.picked_history.iter().map(paste_text_for), limit)
            }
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
