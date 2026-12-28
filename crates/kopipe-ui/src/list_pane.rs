use crate::{
    KopipeWindow, RightPaneMode, chrome, date_bucket, date_bucket_label, format_bytes, hex_alpha,
    highlight, icons, pin_icon, render_date_separator,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Edges, *};
use kopipe_app::{ListRows, TimelineSource, is_saved};
use kopipe_core::{ContentKind, parse_color};
use kopipe_platform::shorten_display_dir;

impl KopipeWindow {
    pub(crate) fn build_left_rows(
        &mut self,
        rows: ListRows,
        now: i64,
        alt_held: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let visible_len = rows.len();
        let selected_idx = self.app.selected_idx.min(visible_len.saturating_sub(1));
        let simple = self.is_simple();
        let selecting =
            !self.selection().is_empty() && matches!(self.right_mode, RightPaneMode::Preview);
        let hover_row_bg = hex_alpha(self.palette.selection_bg, 0.42);
        let is_reversed = self.app.layout_direction.is_reversed();
        let use_virtual_list = visible_len > kopipe_app::STATIC_ROWS;
        let t = self.l10n();
        let offset = kopipe_core::local_utc_offset_ms();
        let date_of = move |ts: i64| date_bucket(now + offset, ts + offset);
        let show_dates = visible_len > 1 && (!simple || self.app.query.trim().is_empty()) && match &rows {
            ListRows::History(indices) => {
                let source = self.app.active_history_slice();
                let first = date_of(source[indices[0]].last_used_at_ms);
                self.app.saved_above || indices.iter().skip(1).any(|&i| date_of(source[i].last_used_at_ms) != first)
            }
            ListRows::Timeline(entries) => {
                let first = date_of(entries[0].timestamp_ms);
                entries.iter().skip(1).any(|e| date_of(e.timestamp_ms) != first)
            }
            _ => false,
        };
        let render_row = move |this: &Self, idx: usize, cx: &Context<Self>| {
            let palette = &this.palette;
            let number = this.selection_number(&rows, idx);
            let is_selected = idx == selected_idx;
            let row_bg = match number {
                Some(_) if !is_selected => hover_row_bg,
                // The list paints the selected row's background, see `SelectionBar`.
                _ => transparent_black().into(),
            };
            let mark = |borders: Edges<Pixels>, radius: f32| {
                is_selected.then(|| this.selection_bar.mark(borders, rems(radius)))
            };
            let quick_num_badge = |idx: usize| {
                (alt_held && idx < 9 && !selecting).then(|| {
                    let key = if cfg!(target_os = "macos") {
                        format!("⌥{}", idx + 1)
                    } else {
                        format!("Alt+{}", idx + 1)
                    };
                    chrome::kbd_chip(&key, false, palette)
                        .id(("row-number", idx))
                        .test_support()
                })
            };
            let romaji = this.app.config.features.romaji_search;
            let row_fg = rgb(if is_selected { palette.selection_fg } else { palette.foreground });
            match &rows {
                ListRows::Snippets(indices) => {
                    let Some(snip) = this.app.snippets.snippets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let body_preview = snip.body.replace(['\n', '\r', '\t'], " ");
                    let snip_title_el = highlight::match_text(
                        snip.title.clone(),
                        &this.app.query,
                        palette,
                        romaji,
                        is_selected,
                    );
                    let body_el = if snip.is_image() && snip.body.trim().is_empty() {
                        this.l10n()
                            .pick("Image snippet", "画像スニペット", "图片片段", "이미지 스니펫")
                            .into_any_element()
                    } else {
                        highlight::match_text(body_preview, &this.app.query, palette, romaji, false)
                    };
                    div()
                        .id(("snip-row", idx))
                        .test_support()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .child(icons::icon_glyph(
                                            if snip.is_image() { icons::IMAGE } else { icons::SNIPPET },
                                            rgb(palette.accent),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(snip_title_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .children(this.folder_tag(snip))
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(body_el),
                        )
                        .into_any_element()
                }
                ListRows::Files(indices) => {
                    let Some(file) = this.app.recent_files.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let meta = format!(
                        "{} · {} · {}",
                        file.folder_label,
                        format_bytes(file.byte_size),
                        this.l10n().relative_time(now, file.modified_ms),
                    );
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image, palette);
                    let file_thumb = (file.is_image && file.path.exists()).then(|| file.path.clone());
                    let ext_badge = file
                        .file_name
                        .rsplit('.')
                        .next()
                        .filter(|e| *e != file.file_name && e.len() <= 5)
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| if file.is_image { "IMG" } else { "FILE" }.to_string());
                    let file_name_el = highlight::match_text(
                        file.file_name.clone(),
                        &this.app.query,
                        palette,
                        romaji,
                        is_selected,
                    );
                    div()
                        .id(("file-row", idx))
                        .map(|el| this.drag_row(el, &rows, idx, cx))
                        .test_support()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .children(file_thumb.clone().map(|p| {
                                            div()
                                                .flex_shrink_0()
                                                .w(px(30.0))
                                                .h(px(20.0))
                                                .rounded_sm()
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(rgb(palette.border))
                                                .child(
                                                    img(p)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                )
                                        }))
                                        .when(file_thumb.is_none(), |el| {
                                            el.child(icons::icon_glyph(f_icon, f_icon_color))
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(file_name_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .bg(this.inner_alpha())
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ext_badge),
                                        )
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Timeline(timeline) => {
                    let entry = &timeline[idx];
                    let bucket = date_of(entry.timestamp_ms);
                    let first_visual = if is_reversed { idx + 1 == visible_len } else { idx == 0 };
                    let sep_label = if show_dates {
                        let neighbor_bucket = if is_reversed {
                            (idx + 1 < visible_len)
                                .then(|| date_of(timeline[idx + 1].timestamp_ms))
                        } else {
                            (idx > 0).then(|| date_of(timeline[idx - 1].timestamp_ms))
                        };
                        (neighbor_bucket != Some(bucket)).then(|| date_bucket_label(bucket, t))
                    } else {
                        None
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, t.pick("Copy", "コピー", "复制", "복사"), rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, t.pick("Command", "コマンド", "命令", "명령"), rgb(palette.success())),
                    };
                    let preview = entry.text.lines().next().unwrap_or("").trim().to_string();
                    let preview_el = highlight::match_text(preview, &this.app.query, palette, romaji, is_selected);
                    let meta = format!(
                        "{} · {}",
                        entry.origin,
                        this.l10n().relative_time(now, entry.timestamp_ms)
                    );
                    div()
                        .id(("timeline-row", idx))
                        .flex_shrink_0()
                        .w_full()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, first_visual, palette))
                        })
                        .child(
                            div()
                                .id(("timeline-row-body", idx))
                                .map(|el| this.drag_row(el, &rows, idx, cx))
                                .test_support()
                                .v_flex()
                                .gap_1()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .relative()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_l_2()
                                .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    this.click_row(idx, ev.click_count() >= 2, ev, window, cx);
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .children(this.select_mark(number))
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(this.inner_alpha())
                                                .text_xs()
                                                .text_color(badge_color)
                                                .child(icons::icon_glyph(badge_icon, badge_color))
                                                .child(badge),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(preview_el),
                                        )
                                        .children(quick_num_badge(idx)),
                                )
                                .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta)),
                        )
                        .into_any_element()
                }
                ListRows::Secrets(indices) => {
                    let Some(sec) = this.app.secrets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let detector = if sec.detector == "manual" {
                        t.pick("Manual", "手動", "手动", "직접 추가")
                    } else {
                        &sec.detector
                    };
                    let meta = format!("{detector} · {}", sec.masked_preview);
                    let sec_label_el = highlight::match_literal(
                        sec.label.clone(),
                        &this.app.query,
                        palette,
                        is_selected,
                    );
                    div()
                        .id(("secret-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .text_sm()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                        .child(icons::icon_glyph(
                                            icons::KEY,
                                            rgb(palette.accent),
                                        ))
                                        .child(div().flex_1().min_w_0().truncate().child(sec_label_el)),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .when(sec.pinned, |el| el.child(pin_icon(rgb(palette.accent))))
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Shell(indices) => {
                    let Some(entry) = this.app.shell_history.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let single_line = entry.command.replace(['\n', '\r', '\t'], " ").trim().to_string();
                    let when = entry
                        .timestamp_ms
                        .map(|ts| this.l10n().relative_time(now, ts))
                        .unwrap_or_else(|| "-".to_string());
                    let meta = match entry.cwd.as_deref() {
                        Some(cwd) => format!(
                            "{} · {} · {}x · {}",
                            shorten_display_dir(cwd),
                            entry.shell,
                            entry.frequency,
                            when
                        ),
                        None => format!("{} · {}x · {}", entry.shell, entry.frequency, when),
                    };
                    let cmd_el = highlight::match_text(single_line, &this.app.query, palette, romaji, is_selected);
                    div()
                        .id(("shell-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .child(icons::icon_glyph(
                                            icons::TERMINAL,
                                            rgb(palette.success()),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(cmd_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(entry.shell.clone()),
                                        )
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::History(history_indices) => {
                    let source = this.app.active_history_slice();
                    let Some(item) = source.get(history_indices[idx]) else {
                        return div().into_any_element();
                    };
                    let heading = |idx: usize| {
                        let item = &source[history_indices[idx]];
                        if this.app.saved_above && is_saved(item) {
                            t.tab_label(if item.paste_later { "later" } else { "pinned" })
                        } else {
                            date_bucket_label(date_of(item.last_used_at_ms), t)
                        }
                    };
                    let first_visual = if is_reversed { idx + 1 == visible_len } else { idx == 0 };
                    let sep_label = show_dates.then(|| heading(idx)).filter(|label| {
                        let above = if is_reversed { Some(idx + 1).filter(|i| *i < visible_len) } else { idx.checked_sub(1) };
                        above.map_or(!simple || this.app.saved_above, |above| heading(above) != *label)
                    });
                    let title = this.history_row_title(item);
                    let title_el = if !this.app.query.trim().is_empty() {
                        highlight::styled_text_with_romaji(
                            title, false, &this.app.query, palette, this.app.config.features.romaji_search,
                        )
                    } else {
                        title.into_any_element()
                    };
                    let color_dot = if item.kind == ContentKind::Color {
                        item.text_content
                            .as_deref()
                            .and_then(parse_color)
                            .map(|c| c.to_u32_rgb())
                    } else {
                        None
                    };
                    let thumb_path = if item.kind == ContentKind::Image {
                        item.blob_hash
                            .as_deref()
                            .map(|h| this.blob_path_for(h))
                            .filter(|p| p.exists())
                    } else {
                        None
                    };
                    let is_prompt =
                        kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref());
                    let (kind_icon, kind_color) = if is_prompt {
                        (icons::SPARKLE, rgb(if palette.is_light() { 0x6D28D9 } else { 0xA78BFA }))
                    } else {
                        (
                            icons::content_kind_icon(item.kind),
                            icons::content_kind_color(item.kind, palette),
                        )
                    };
                    let item_id = item.id;
                    let address = kopipe_app::address_under_title(item).filter(|_| simple).map(|address| {
                        highlight::styled_text_with_romaji(
                            address, false, &this.app.query, palette, this.app.config.features.romaji_search,
                        )
                    });
                    let show_number = alt_held && idx < 9 && !this.app.history_pending() && !selecting;
                    let remote_host = kopipe_app::remote_hostname(item, &this.app.hostname)
                        .map(|h| format!("@{h}"));
                    let ago = || {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(if is_selected { palette.selection_fg } else { palette.muted }))
                            .child(t.relative_time(now, item.last_used_at_ms))
                    };
                    // Icons and colours share one column, so that the titles start at the same place.
                    let lead = rems(1.5);
                    let (thumb_w, thumb_h) = if simple { (64., 40.) } else { (48., 30.) };
                    div()
                        .id(("history-row", idx))
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, first_visual, palette))
                        })
                        .child(
                            div()
                                .id(("history-row-body", idx))
                                .map(|el| this.drag_row(el, &rows, idx, cx))
                                .test_support()
                                .w_full()
                                .min_w_0()
                                .v_flex()
                                .gap_0p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .relative()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_1()
                                .border_l_2()
                                .children(mark(Edges { left: px(2.), ..Edges::all(px(1.)) }, 0.375))
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                    let Some(idx) = this.app.visible_history().iter().position(|row| row.id == item_id) else {
                                        return;
                                    };
                                    this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .text_base()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .children(this.select_mark(number))
                                                .children(color_dot.map(|hex| {
                                                    div().flex().flex_shrink_0().justify_center().w(lead).child(
                                                        div()
                                                            .size(rems(1.1))
                                                            .rounded_full()
                                                            .border_1()
                                                            .border_color(rgb(palette.border))
                                                            .bg(rgb(hex)),
                                                    )
                                                }))
                                                .children(thumb_path.clone().map(|p| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .w(px(thumb_w))
                                                        .h(px(thumb_h))
                                                        .rounded_sm()
                                                        .overflow_hidden()
                                                        .border_1()
                                                        .border_color(rgb(palette.border))
                                                        .child(
                                                            img(p)
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover),
                                                        )
                                                }))
                                                .when(
                                                    color_dot.is_none() && thumb_path.is_none(),
                                                    |el| {
                                                        el.child(
                                                            div()
                                                                .flex()
                                                                .flex_shrink_0()
                                                                .items_center()
                                                                .justify_center()
                                                                .size(lead)
                                                                .text_color(kind_color)
                                                                .text_lg()
                                                                .child(kind_icon),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .when(address.is_none(), |el| el.flex_1())
                                                        .min_w_0()
                                                        .truncate()
                                                        .when(item.kind == ContentKind::Url && item.link_title().is_none(), |el| el.text_ellipsis_middle())
                                                        .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                        .child(title_el),
                                                )
                                                .children(address.map(|address| {
                                                    div()
                                                        .flex_1()
                                                        .min_w(rems(5.))
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(rgb(palette.muted))
                                                        .child(address)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1p5()
                                                .when(item.pinned, |el| {
                                                    el.child(pin_icon(rgb(palette.accent)))
                                                })
                                                .when_some(remote_host, |el, host| {
                                                    el.child(
                                                        div()
                                                            .id(("row-remote-host", idx))
                                                            .test_support()
                                                            .flex_shrink_0()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(hex_alpha(palette.border, 0.35))
                                                            .text_xs()
                                                            .text_color(rgb(if is_selected {
                                                                palette.selection_fg
                                                            } else {
                                                                palette.muted
                                                            }))
                                                            .max_w(px(110.0))
                                                            .truncate()
                                                            .child(host),
                                                    )
                                                })
                                                .when(!show_number, |el| el.child(ago()))
                                                .when(show_number, |el| {
                                                    let key = if cfg!(target_os = "macos") {
                                                        format!("⌥{}", idx + 1)
                                                    } else {
                                                        format!("Alt+{}", idx + 1)
                                                    };
                                                    el.child(
                                                        chrome::kbd_chip(&key, false, palette)
                                                            .id(("row-number", idx))
                                                            .test_support(),
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .into_any_element()
                }
            }
        };
        let logical_index = move |visual| if is_reversed { visible_len - 1 - visual } else { visual };
        let left_rows: Vec<AnyElement> = if use_virtual_list {
            if self.virtual_list.item_count() != visible_len {
                self.sync_virtual_list(self.app.selected_idx, visible_len);
            }
            let render = cx.processor(move |this, visual: usize, _, cx| {
                render_row(this, logical_index(visual), cx)
            });
            vec![gpui_kit::list(self.virtual_list.clone(), render).size_full().into_any_element()]
        } else {
            (0..visible_len).map(|i| render_row(self, logical_index(i), cx)).collect()
        };
        left_rows
    }
}
