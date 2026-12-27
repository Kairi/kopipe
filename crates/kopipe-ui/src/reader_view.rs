use crate::{KopipeWindow, backend, follow_composing, highlight, icons, search_text};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{ContentKind, PasteStrategy};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReaderSource {
    Clip(ulid::Ulid),
    MaskedSecret,
    ReadOnly,
}

pub(crate) struct ReaderState {
    pub(crate) source: ReaderSource,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) text: String,
    pub(crate) lines: Vec<String>,
    pub(crate) is_code: bool,
    pub(crate) current_line: usize,
    pub(crate) wrap: bool,
    pub(crate) show_line_numbers: bool,
    pub(crate) font_size_px: f32,
    pub(crate) scroll: ScrollHandle,
    pub(crate) focus: FocusHandle,
    pub(crate) search_open: bool,
    pub(crate) search_query: String,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) match_lines: Vec<usize>,
    pub(crate) active_match: usize,
    pub(crate) _search_sub: Subscription,
}

impl ReaderState {
    fn recompute_matches(&mut self, romaji: bool, from_history: bool) {
        self.match_lines.clear();
        self.active_match = 0;
        let q = self.search_query.trim();
        if q.is_empty() {
            return;
        }
        let matcher = kopipe_core::KopipeMatcher::with_romaji(q, romaji);
        // History filters apply to the whole clip. The words can occur on
        // different lines, or partly in metadata. Follow the preview's hit.
        let start = if from_history {
            let Some(hit) = matcher.first_match_range(&self.text) else {
                self.search_query.clear();
                return;
            };
            self.text[..hit.start].bytes().filter(|&b| b == b'\n').count()
        } else {
            0
        };
        for (idx, line) in self.lines.iter().enumerate() {
            let matched = if from_history {
                matcher.first_match_range(line).is_some()
            } else {
                matcher.matches_text(line)
            };
            if matched {
                self.match_lines.push(idx);
            }
        }
        self.active_match = self.match_lines.binary_search(&start).unwrap_or(0);
        self.show_match();
    }

    fn show_match(&mut self) {
        if let Some(&line) = self.match_lines.get(self.active_match) {
            self.current_line = line;
            // Leave room for the lines following a log hit, even on the first frame.
            self.scroll.scroll_to_top_of_item(line);
        }
    }

    pub(crate) fn move_line(&mut self, delta: isize) {
        if self.lines.is_empty() {
            return;
        }
        let max_idx = self.lines.len().saturating_sub(1) as isize;
        let next = (self.current_line as isize + delta).clamp(0, max_idx) as usize;
        self.current_line = next;
        self.scroll.scroll_to_item(next);
    }

    pub(crate) fn jump_to(&mut self, line: usize) {
        if self.lines.is_empty() {
            return;
        }
        let clamped = line.min(self.lines.len().saturating_sub(1));
        self.current_line = clamped;
        self.scroll.scroll_to_item(clamped);
    }

    pub(crate) fn jump_match(&mut self, forward: bool) {
        if self.match_lines.is_empty() {
            return;
        }
        let len = self.match_lines.len();
        self.active_match = if forward {
            (self.active_match + 1) % len
        } else {
            (self.active_match + len - 1) % len
        };
        self.show_match();
    }
}

impl KopipeWindow {
    fn extract_reader_payload(&self) -> Option<(String, String, String, ReaderSource)> {
        let t = self.l10n();
        match self.app.category {
            crate::CategoryTab::Snippets => {
                let list = self.app.visible_snippets();
                let snip = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                let title = snip.title.clone();
                Some((
                    title,
                    t.pick("Snippet", "スニペット", "片段", "스니펫").to_string(),
                    snip.body.clone(),
                    ReaderSource::ReadOnly,
                ))
            }
            crate::CategoryTab::Shell => {
                let list = self.app.visible_shell_history();
                let entry = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                Some((
                    format!("{} · {}", t.pick("Shell", "シェル", "终端", "셸"), entry.shell),
                    t.pick("Command", "コマンド", "命令", "명령어").to_string(),
                    entry.command.clone(),
                    ReaderSource::ReadOnly,
                ))
            }
            crate::CategoryTab::Timeline => {
                let list = self.app.visible_timeline();
                let entry = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                Some((
                    format!("{} · {}", t.pick("Timeline", "タイムライン", "时间线", "타임라인"), entry.origin),
                    t.pick("Unified Timeline", "タイムライン", "统一时间线", "통합 타임라인").to_string(),
                    entry.text.clone(),
                    ReaderSource::ReadOnly,
                ))
            }
            crate::CategoryTab::Files => {
                let list = self.app.visible_recent_files();
                let file = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                Some((
                    file.file_name.clone(),
                    t.pick("File Path", "ファイルパス", "文件路径", "파일 경로").to_string(),
                    file.path.display().to_string(),
                    ReaderSource::ReadOnly,
                ))
            }
            crate::CategoryTab::Secrets => {
                let list = self.app.visible_secrets();
                let sec = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                Some((
                    sec.label.clone(),
                    t.pick(
                        "Secret preview", "シークレットのプレビュー", "密钥预览", "시크릿 미리보기",
                    ).into(),
                    sec.masked_preview.clone(),
                    ReaderSource::MaskedSecret,
                ))
            }
            _ => {
                let list = self.app.visible_history();
                let item = list.get(self.app.selected_idx.min(list.len().saturating_sub(1)))?;
                let text = item.text_content.clone().filter(|s| !s.is_empty())?;
                let title = item
                    .source_app
                    .clone()
                    .unwrap_or_else(|| match item.kind {
                        ContentKind::Url => t.pick("Link", "リンク", "链接", "링크").to_string(),
                        ContentKind::Color => t.pick("Color", "カラー", "颜色", "색상").to_string(),
                        ContentKind::Image => t.pick("Image OCR", "画像 OCR", "图片 OCR", "이미지 OCR").to_string(),
                        _ => t.pick("Clipboard Text", "クリップボードのテキスト", "剪贴板文本", "클립보드 텍스트").to_string(),
                    });
                let chars = text.chars().count();
                let lines = text.lines().count().max(1);
                let subtitle = match t.0 {
                    kopipe_core::UiLanguage::En => format!("{chars} chars · {lines} lines"),
                    kopipe_core::UiLanguage::Ja => format!("{chars} 文字 · {lines} 行"),
                    kopipe_core::UiLanguage::Zh => format!("{chars} 字 · {lines} 行"),
                    kopipe_core::UiLanguage::Ko => format!("{chars}자 · {lines}줄"),
                };
                let source = if item.kind == ContentKind::Image {
                    ReaderSource::ReadOnly
                } else {
                    ReaderSource::Clip(item.id)
                };
                Some((title, subtitle, text, source))
            }
        }
    }

    /// Fills the window with the selected picture, or opens the text in the reader.
    pub(crate) fn view_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, crate::RightPaneMode::Preview) && self.reader_view.is_none() {
            let rows = self.app.visible_rows();
            let idx = self.app.selected_idx.min(self.app.visible_len().saturating_sub(1));
            if let Some(path) = self.app.row(&rows, idx).and_then(|row| self.row_picture(&row)) {
                self.image_lightbox = Some(path);
                cx.notify();
                return;
            }
        }
        self.open_reader_view(window, cx);
    }

    pub(crate) fn open_reader_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reader_view.is_some() {
            self.close_reader_view(window, cx);
            return;
        }
        if self.block_list_action(cx) {
            return;
        }
        if self.revealed_secret.take().is_some() {
            self.toast = None;
        }
        let Some((title, subtitle, text, source)) = self.extract_reader_payload() else {
            self.show_toast(self.l10n().pick("No readable text selected", "読めるテキストがありません", "没有可阅读的文本", "읽을 텍스트가 없습니다"), cx);
            return;
        };

        let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }

        let t = self.l10n();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.reader_search_placeholder())
                .clean_on_escape()
        });
        let focus = cx.focus_handle();

        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.sync_reader_search(window, cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(reader) = &mut this.reader_view {
                        let reader_focus = reader.focus.clone();
                        window.focus(&reader_focus, cx);
                        cx.notify();
                    }
                }
                _ => {}
            },
        );
        let composing = follow_composing(&search_input, window, cx, |this, w, cx| this.sync_reader_search(w, cx));

        self.command_palette = None;
        self.keybind_overlay_open = false;
        self.keybind_overlay_pinned = false;
        self.settings_open = false;

        let focus_clone = focus.clone();
        let is_code = matches!(
            self.app.category,
            crate::CategoryTab::Shell | crate::CategoryTab::Snippets
        ) || highlight::looks_like_code(&text);
        let mut reader = ReaderState {
            source,
            title,
            subtitle,
            text,
            lines,
            is_code,
            current_line: 0,
            wrap: true,
            show_line_numbers: true,
            font_size_px: (self.preview_font_size - 2.0).clamp(11.0, 22.0),
            scroll: ScrollHandle::new(),
            focus,
            search_open: false,
            search_query: String::new(),
            search_input,
            match_lines: Vec::new(),
            active_match: 0,
            _search_sub: Subscription::join(search_sub, composing),
        };
        if matches!(source, ReaderSource::Clip(_)) && !self.app.query.trim().is_empty() {
            reader.search_query.clone_from(&self.app.query);
            reader.recompute_matches(self.app.config.features.romaji_search, true);
        }
        self.reader_view = Some(reader);

        window.focus(&focus_clone, cx);
        cx.notify();
    }

    fn sync_reader_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reader) = &mut self.reader_view else { return };
        let typed = search_text(&reader.search_input, &reader.search_query, window, cx);
        if reader.search_query != typed.as_ref() {
            reader.search_query = typed.to_string();
            reader.recompute_matches(self.app.config.features.romaji_search, false);
            cx.notify();
        }
    }

    pub(crate) fn close_reader_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reader_view.take().is_some() {
            window.focus(&self.search_input.focus_handle(cx), cx);
            cx.notify();
        }
    }

    pub(crate) fn handle_reader_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(reader) = &mut self.reader_view else {
            return;
        };

        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        let shift = event.keystroke.modifiers.shift;

        // If the reader search input currently has focus, only intercept Escape to close search.
        if reader.search_open && reader.search_input.focus_handle(cx).is_focused(window) {
            if key == "escape" {
                reader.search_open = false;
                let rf = reader.focus.clone();
                window.focus(&rf, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        let visible_lines = (f32::from(window.viewport_size().height) - 180.0)
            / (reader.font_size_px * 1.65).max(16.0);
        let page_lines = (visible_lines * 0.63).round().clamp(8.0, 28.0) as isize;
        let mut handled = true;
        match (key, ctrl, shift) {
            ("j", false, false) | ("down", false, false) | ("n", true, false) => {
                reader.move_line(1);
            }
            ("k", false, false) | ("up", false, false) | ("p", true, false) => {
                reader.move_line(-1);
            }
            ("space", false, false) | ("pagedown", false, false) | ("d", true, false) => {
                reader.move_line(page_lines);
            }
            ("b", false, false) | ("pageup", false, false) | ("u", true, false) => {
                reader.move_line(-page_lines);
            }
            ("g", false, false) | ("home", false, false) => {
                reader.jump_to(0);
            }
            ("g", false, true) | ("G", false, _) | ("end", false, false) => {
                let last = reader.lines.len().saturating_sub(1);
                reader.jump_to(last);
            }
            ("/", false, _) => {
                reader.search_open = true;
                // A new reader search is independent of the popup's filters.
                if reader.search_input.read(cx).value().is_empty() {
                    reader.search_query.clear();
                    reader.match_lines.clear();
                }
                let si = reader.search_input.focus_handle(cx);
                window.focus(&si, cx);
            }
            ("n", false, false) => {
                reader.jump_match(true);
            }
            ("n", false, true) | ("N", false, _) => {
                reader.jump_match(false);
            }
            ("w", false, false) => {
                reader.wrap = !reader.wrap;
            }
            ("l", false, false) => {
                reader.show_line_numbers = !reader.show_line_numbers;
            }
            ("+", false, _) | ("=", false, _) => {
                reader.font_size_px = (reader.font_size_px + 1.0).min(22.0);
            }
            ("-", false, _) => {
                reader.font_size_px = (reader.font_size_px - 1.0).max(11.0);
            }
            ("y", false, false) | ("enter", false, true) => {
                let text = reader.text.clone();
                let masked = reader.source == ReaderSource::MaskedSecret;
                let target = self.app.target_window.clone();
                let write = backend::paste_text(text, PasteStrategy::CopyOnly, target);
                let msg = if masked {
                    self.l10n().pick(
                        "Copied masked preview",
                        "伏せ字のプレビューをコピーしました",
                        "已复制掩码预览",
                        "가려진 미리 보기를 복사했습니다",
                    )
                } else {
                    self.l10n().copied_full_text()
                };
                self.show_copy_result(write, msg, cx);
            }
            ("enter", false, false) => {
                let text = reader.text.clone();
                let target = self.app.target_window.clone();
                let write = backend::paste_text(text, PasteStrategy::Auto, target);
                self.finish_paste(write, window, cx);
            }
            ("e", false, false) => {
                if let ReaderSource::Clip(id) = reader.source
                    && self.app.visible_history().get(self.app.selected_idx).is_some_and(|item| item.id == id)
                {
                    self.close_reader_view(window, cx);
                    self.edit_selected(&crate::EditSelected, window, cx);
                }
            }
            ("q", false, false) | ("escape", false, false) => {
                if reader.search_open {
                    reader.search_open = false;
                    reader.search_query.clear();
                    reader.match_lines.clear();
                } else {
                    self.close_reader_view(window, cx);
                }
            }
            _ => {
                handled = false;
            }
        }

        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(crate) fn render_reader_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let reader = self.reader_view.as_ref()?;
        let palette = &self.palette;
        let t = self.l10n();
        let total_lines = reader.lines.len().max(1);
        let digits = total_lines.to_string().len().max(4);
        let gutter_w = px((digits as f32 * 9.5 + 10.0).max(44.0));
        let narrow = f32::from(window.viewport_size().width) < self.preview_font_size * 50.;
        let current_1 = (reader.current_line + 1).min(total_lines);
        let pct = ((current_1 * 100) / total_lines).min(100);
        let wrap = reader.wrap;
        let show_ln = reader.show_line_numbers;
        let is_code = reader.is_code;
        let is_masked = reader.source == ReaderSource::MaskedSecret;
        let can_edit = matches!(reader.source, ReaderSource::Clip(id)
            if self.app.visible_history().get(self.app.selected_idx).is_some_and(|item| item.id == id));
        let copies = self.app.default_copies();
        let search_query = reader.search_query.clone();
        let font_sz = reader.font_size_px;
        let current_line = reader.current_line;
        let match_count = reader.match_lines.len();
        let active_match_1 = reader.active_match + 1;
        let match_set: std::collections::HashSet<usize> =
            reader.match_lines.iter().copied().collect();
        let active_match_line = reader.match_lines.get(reader.active_match).copied();
        let match_badge = if !reader.search_query.trim().is_empty() {
            if match_count == 0 {
                Some("0/0".to_string())
            } else {
                Some(format!("{active_match_1}/{match_count}"))
            }
        } else {
            None
        };

        let line_rows: Vec<AnyElement> = reader
            .lines
            .iter()
            .enumerate()
            .map(|(idx, line)| {
                let is_current = idx == current_line;
                let is_active_match = active_match_line == Some(idx);
                let is_match = match_set.contains(&idx);
                let row_bg = if is_active_match {
                    crate::hex_alpha(palette.accent, 0.25)
                } else if is_current {
                    crate::hex_alpha(palette.selection_bg, 0.55)
                } else if is_match {
                    crate::hex_alpha(palette.accent, 0.12)
                } else {
                    rgba(0x00000000)
                };
                div()
                    .id(("reader-line", idx))
                    .h_flex()
                    .items_start()
                    .w_full()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(row_bg)
                    .when(show_ln, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .w(gutter_w)
                                .pr_2()
                                .text_xs()
                                .text_color(if is_current {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.muted)
                                })
                                .child(format!("{:>width$}", idx + 1, width = digits)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(font_sz))
                            .line_height(px(font_sz * 1.55))
                            .text_color(rgb(palette.foreground))
                            .when(!wrap, |el| el.whitespace_nowrap())
                            .child(if line.is_empty() {
                                " ".into_any_element()
                            } else {
                                highlight::styled_text_with_romaji(
                                    line.clone(),
                                    is_code,
                                    // Building a matcher for every line makes long logs lag.
                                    if is_match { &search_query } else { "" },
                                    palette,
                                    self.app.config.features.romaji_search,
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .id("reader-view-overlay")
                .occlude()
                .track_focus(&reader.focus)
                .key_context("KopipeReaderView")
                .on_key_down(cx.listener(Self::handle_reader_key_down))
                .absolute()
                .inset_0()
                .p_3()
                .v_flex()
                .gap_2p5()
                .bg(rgb(palette.background))
                .text_color(rgb(palette.foreground))
                // Top reader header bar
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(rgb(palette.border))
                        .child(
                            div()
                                .h_flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(rgb(palette.accent))
                                        .text_color(rgb(palette.background))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .child(icons::icon_glyph(
                                            icons::READER,
                                            rgb(palette.background),
                                        ))
                                        .child(t.reader_badge()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(reader.title.clone()),
                                )
                                .when(is_masked, |el| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(crate::hex_alpha(palette.warning(), 0.16))
                                            .border_1()
                                            .border_color(crate::hex_alpha(palette.warning(), 0.5))
                                            .text_xs()
                                            .text_color(rgb(palette.warning()))
                                            .child(icons::icon_glyph(icons::SHIELD_OUTLINE, rgb(palette.warning())))
                                            .child(t.pick("Masked preview", "伏せ字プレビュー", "掩码预览", "가려진 미리보기")),
                                    )
                                })
                                .when(!narrow && !is_masked, |el| el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(reader.subtitle.clone()),
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(self.surface_alpha())
                                        .text_color(rgb(palette.accent))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("L{current_1}/{total_lines} · {pct}%")),
                                )
                                .when(!narrow, |el| {
                                    el.child(
                                        crate::chrome::button(
                                            "reader-toggle-wrap",
                                            icons::WRAP,
                                            if wrap { t.pick("Wrap", "折り返し", "换行", "줄바꿈") } else { t.pick("No wrap", "折返しなし", "不换行", "줄바꿈 없음") },
                                            Some("w"),
                                            if wrap { crate::chrome::ButtonTone::Secondary } else { crate::chrome::ButtonTone::Ghost },
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(r) = &mut this.reader_view {
                                                r.wrap = !r.wrap;
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        crate::chrome::button(
                                            "reader-toggle-lines",
                                            icons::LINE_NUM,
                                            "",
                                            Some("l"),
                                            if show_ln { crate::chrome::ButtonTone::Secondary } else { crate::chrome::ButtonTone::Ghost },
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .tooltip(crate::make_tooltip(t.pick("Line numbers (l)", "行番号 (l)", "行号 (l)", "줄 번호 (l)")))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(r) = &mut this.reader_view {
                                                r.show_line_numbers = !r.show_line_numbers;
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        crate::chrome::button(
                                            "reader-font-dec",
                                            "",
                                            "−",
                                            None,
                                            crate::chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(r) = &mut this.reader_view {
                                                r.font_size_px = (r.font_size_px - 1.0).max(11.0);
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        div()
                                            .px_1()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("{}px", font_sz as u32)),
                                    )
                                    .child(
                                        crate::chrome::button(
                                            "reader-font-inc",
                                            "",
                                            "+",
                                            None,
                                            crate::chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(r) = &mut this.reader_view {
                                                r.font_size_px = (r.font_size_px + 1.0).min(22.0);
                                                cx.notify();
                                            }
                                        })),
                                    )
                                })
                                .child(
                                    crate::chrome::button(
                                        "reader-close-btn",
                                        icons::CLOSE,
                                        t.close(),
                                        Some("q"),
                                        crate::chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .px_2()
                                    .py_0p5()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_reader_view(window, cx);
                                    }))
                                    .test_support(),
                                ),
                        ),
                )
                // Optional in-reader search bar (opened with `/`)
                .when(reader.search_open, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SEARCH, rgb(palette.accent)))
                                    .child("/"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&reader.search_input).id("reader-search-input")),
                            )
                            .when_some(match_badge, |el, badge| {
                                el.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(rgb(palette.surface))
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .child(badge),
                                )
                            })
                            .when(match_count > 1, |el| {
                                el.child(
                                    crate::chrome::button(
                                        "reader-match-prev",
                                        icons::CHEVRON_UP,
                                        "",
                                        None,
                                        crate::chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .px_1p5()
                                    .py_0p5()
                                    .tooltip(crate::make_tooltip("N"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(r) = &mut this.reader_view {
                                            r.jump_match(false);
                                            cx.notify();
                                        }
                                    })),
                                )
                                .child(
                                    crate::chrome::button(
                                        "reader-match-next",
                                        icons::CHEVRON_DOWN,
                                        "",
                                        None,
                                        crate::chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .px_1p5()
                                    .py_0p5()
                                    .tooltip(crate::make_tooltip("n"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(r) = &mut this.reader_view {
                                            r.jump_match(true);
                                            cx.notify();
                                        }
                                    })),
                                )
                            })
                            .child(
                                crate::chrome::button(
                                    "reader-search-close",
                                    icons::CLOSE,
                                    "",
                                    Some("Esc"),
                                    crate::chrome::ButtonTone::Ghost,
                                    palette,
                                )
                                .px_1p5()
                                .py_0p5()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(r) = &mut this.reader_view {
                                        r.search_open = false;
                                        let rf = r.focus.clone();
                                        window.focus(&rf, cx);
                                        cx.notify();
                                    }
                                })),
                            ),
                    )
                })
                // Scrollable reading body
                .child(
                    div()
                        .id("reader-body-scroll")
                        .track_scroll(&reader.scroll)
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .p_2()
                        .rounded_lg()
                        .bg(self.surface_alpha())
                        .border_1()
                        .border_color(rgb(palette.border))
                        .overflow_y_scroll()
                        .when(!wrap, |el| el.overflow_x_scroll())
                        .children(line_rows),
                )
                // Interactive + keyboard-discoverable footer strip
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .pt_0p5()
                        .text_xs()
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .when(match_count > 0, |el| {
                                    el.child(
                                        crate::chrome::button(
                                            "reader-footer-match",
                                            icons::SEARCH,
                                            &format!("{active_match_1}/{match_count}"),
                                            Some("n/N"),
                                            crate::chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .text_color(rgb(palette.accent))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(r) = &mut this.reader_view {
                                                r.jump_match(true);
                                                cx.notify();
                                            }
                                        })),
                                    )
                                })
                                .child(
                                    crate::chrome::button(
                                        "reader-find-btn",
                                        icons::SEARCH,
                                        t.pick("Find", "検索", "查找", "찾기"),
                                        Some("/"),
                                        crate::chrome::ButtonTone::Ghost,
                                        palette,
                                    )
                                    .px_1p5()
                                    .py_0p5()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(r) = &mut this.reader_view {
                                            r.search_open = true;
                                            let si = r.search_input.focus_handle(cx);
                                            window.focus(&si, cx);
                                            cx.notify();
                                        }
                                    })),
                                )
                                .when(can_edit, |el| {
                                    el.child(
                                        crate::chrome::button(
                                            "reader-edit-btn",
                                            icons::PENCIL,
                                            t.pick("Edit", "編集", "编辑", "편집"),
                                            Some("e"),
                                            crate::chrome::ButtonTone::Ghost,
                                            palette,
                                        )
                                        .px_1p5()
                                        .py_0p5()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_reader_view(window, cx);
                                            this.edit_selected(&crate::EditSelected, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    crate::chrome::button(
                                        "reader-copy-btn",
                                        icons::COPY,
                                        t.copy_btn(),
                                        Some("y"),
                                        crate::chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .px_2()
                                    .py_0p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let Some(r) = &this.reader_view else { return };
                                        let text = r.text.clone();
                                        let masked = r.source == ReaderSource::MaskedSecret;
                                        let target = this.app.target_window.clone();
                                        let write = backend::paste_text(text, PasteStrategy::CopyOnly, target);
                                        let msg = if masked {
                                            this.l10n().pick("Copied masked preview", "伏せ字のプレビューをコピーしました", "已复制掩码预览", "가려진 미리 보기를 복사했습니다")
                                        } else {
                                            this.l10n().copied_full_text()
                                        };
                                        this.show_copy_result(write, msg, cx);
                                    })),
                                )
                                .when(!copies, |el| {
                                    el.child(
                                        crate::chrome::button(
                                            "reader-paste-btn",
                                            icons::PASTE,
                                            t.pick("Paste", "貼り付け", "粘贴", "붙여넣기"),
                                            Some("Enter"),
                                            crate::chrome::ButtonTone::Primary,
                                            palette,
                                        )
                                        .px_2()
                                        .py_0p5()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let Some(r) = &this.reader_view else { return };
                                            let text = r.text.clone();
                                            let target = this.app.target_window.clone();
                                            let write = backend::paste_text(text, PasteStrategy::Auto, target);
                                            this.finish_paste(write, window, cx);
                                        })),
                                    )
                                }),
                        )
                        .child(
                            crate::chrome::button(
                                "reader-help-btn",
                                icons::KEYBOARD,
                                t.pick("Hold Ctrl", "Ctrl 長押し", "按住 Ctrl", "Ctrl 길게"),
                                None,
                                crate::chrome::ButtonTone::Ghost,
                                palette,
                            )
                            .px_1p5()
                            .py_0p5()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_keybind_overlay(cx))),
                        ),
                ),
        )
    }
}
