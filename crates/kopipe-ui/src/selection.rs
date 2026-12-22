use super::*;
use std::time::{Duration, Instant};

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
    pub(super) fn can_bundle(self) -> bool {
        self.is_active_history() || matches!(self, Self::Shell | Self::Timeline)
    }
}

impl KopipeWindow {
    pub(super) fn finish_pending_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paste) = self.pending_paste.take() else { return };
        if paste.submitted.elapsed() >= Duration::from_secs(1)
            || paste.query != self.query
            || paste.tab != self.category
            || paste.scope != self.scope
            || self.history_pending()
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
            || !(self.category.can_bundle() || self.category == CategoryTab::Snippets)
        {
            return;
        }
        let len = self.rendered_list_len();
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
        self.scroll_list_to_selected();
        cx.notify();
    }

    pub(super) fn selection_number(&self, index: usize) -> Option<usize> {
        self.multi_selected
            .iter()
            .position(|&i| i == index)
            .map(|n| n + 1)
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let selected = self.multi_selected.iter().copied();
        let lines: Vec<String> = match self.category {
            CategoryTab::Shell => {
                let rows = self.visible_shell_history();
                selected
                    .map(|i| Some(rows.get(i)?.command.clone()))
                    .collect::<Option<_>>()?
            }
            CategoryTab::Timeline => {
                let rows = self.visible_timeline();
                selected
                    .map(|i| {
                        let row = rows.get(i)?;
                        match row.history_idx {
                            Some(index) => paste_text_for(self.items.get(index)?),
                            None => Some(row.text.clone()),
                        }
                    })
                    .collect::<Option<_>>()?
            }
            CategoryTab::Snippets => {
                let rows = self.visible_snippets();
                let context = self.builtin_context();
                selected
                    .map(|i| {
                        let body = &rows.get(i)?.body;
                        if !extract_custom_placeholders(body).is_empty() {
                            return None;
                        }
                        Some(expand_template(body, &BTreeMap::new(), &context))
                    })
                    .collect::<Option<_>>()?
            }
            tab if tab.is_active_history() => {
                let rows = self.visible_history();
                selected
                    .map(|i| paste_text_for(rows.get(i)?))
                    .collect::<Option<_>>()?
            }
            _ => return None,
        };
        Some(lines.join("\n"))
    }
}

fn paste_text_for(item: &HistoryItem) -> Option<String> {
    if item.kind == ContentKind::Image {
        return None;
    }
    let raw = item.text_content.as_deref()?;
    Some(
        if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) {
            kopipe_core::clean_agent_prompt_text(raw)
        } else {
            raw.to_owned()
        },
    )
}
