use super::ReaderSource;
use crate::{KopipeWindow, backend, highlight, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::PasteStrategy;

impl KopipeWindow {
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
                                        .test_support()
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
                                        .test_support()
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
                                        .test_support()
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
                                        .test_support()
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
                                        this.copy_reader_text(cx);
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
