use super::*;

impl KopipeWindow {
    pub(super) fn render_keybind_overlay(
        &self,
        help: Help,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = &self.palette;
        let t = self.l10n();
        let width = f32::from(window.viewport_size().width).min(920.) / self.preview_font_size;
        let wide = width >= 50.;
        let close = if self.keybind_overlay_pinned { t.help_close_pinned() } else { t.help_close_release() };
        let header = div()
            .flex_shrink_0()
            .h_flex()
            .flex_wrap()
            .justify_between()
            .gap_1()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(help.context.icon, rgb(p.accent)))
                    .child(help.context.title)
                    .when(width >= 39., |el| el.child(div().text_xs().text_color(rgb(p.muted)).child(t.help_title()))),
            )
            .child(div().text_xs().text_color(rgb(p.muted)).child(close));
        let body = div()
            .v_flex()
            .w_full()
            .gap_2()
            .child(context_panel(help.context.rows, help.note, p, wide))
            .when(!help.tabs.is_empty(), |el| el.child(tab_keys(help.tabs, help.context.title, p, width)))
            .when(!help.sections.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .when(!wide, |el| el.flex_col())
                        .items_start()
                        .gap_2()
                        .children(help.sections.into_iter().map(|section| section_panel(section, p, wide))),
                )
            });
        let card = div()
            .id("keybind-help-card")
            .test_support()
            .v_flex()
            .w_full()
            .max_w(px(920.))
            .max_h_full()
            .min_h_0()
            .overflow_hidden()
            .p_3()
            .gap_2()
            .rounded_xl()
            .bg(rgb(p.background))
            .border_1()
            .border_color(rgb(p.border))
            .text_color(rgb(p.foreground))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(
                div()
                    .id("keybind-help-scroll")
                    .track_scroll(&self.help_scroll)
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(body),
            );
        div()
            .id("keybind-help-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .p_2()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgba(0x000000B8))
            .on_click(cx.listener(|this, _, _, cx| this.close_keybind_help(cx)))
            .child(card)
    }
}

fn context_panel(rows: Vec<Row>, note: Option<&'static str>, p: &ThemePalette, wide: bool) -> impl IntoElement {
    div()
        .id("keybind-help-context")
        .test_support()
        .flex_shrink_0()
        .v_flex()
        .p_2()
        .gap_1p5()
        .rounded_lg()
        .bg(rgb(p.surface))
        .border_1()
        .border_color(rgb(p.accent))
        .when_some(note, |el, note| el.child(div().text_sm().text_color(rgb(p.accent)).child(note)))
        .children(rows.chunks(if wide { 2 } else { 1 }).map(|row| {
            div().h_flex().items_start().gap_3().children(row.iter().map(|&entry| help_row(entry, p, true)))
        }))
}

fn tab_keys(tabs: Vec<TabKey>, current: &str, p: &ThemePalette, width: f32) -> impl IntoElement {
    let columns = if width >= 56. { 7 } else if width >= 40. { 4 } else { 2 };
    div()
        .id("keybind-help-tabs")
        .test_support()
        .flex_shrink_0()
        .grid()
        .grid_cols(columns)
        .gap_1()
        .text_xs()
        .p_2()
        .rounded_lg()
        .bg(rgb(p.surface))
        .children(tabs.into_iter().map(|TabKey { number, initial, label }| {
            div()
                .v_flex()
                .items_center()
                .min_w_0()
                .when(label == current, |el| el.text_color(rgb(p.accent)).font_weight(FontWeight::SEMIBOLD))
                .child(label)
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_x_1()
                        .text_size(rems(0.65))
                        .text_color(rgb(p.muted))
                        .child(number)
                        .child(initial),
                )
        }))
}

fn section_panel(section: Section, p: &ThemePalette, wide: bool) -> Div {
    div()
        .v_flex()
        .when(wide, |el| el.flex_1())
        .when(!wide, |el| el.w_full())
        .min_w_0()
        .p_2()
        .gap_1p5()
        .rounded_lg()
        .bg(rgb(p.surface))
        .child(
            div()
                .h_flex()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.accent))
                .child(icons::icon_glyph(section.icon, rgb(p.accent)))
                .child(section.title),
        )
        .children(section.rows.into_iter().map(|row| help_row(row, p, false)))
}

fn help_row((key, description): Row, p: &ThemePalette, primary: bool) -> Div {
    div()
        .h_flex()
        .items_center()
        .when(primary, |el| el.flex_1())
        .min_w_0()
        .gap_2()
        .text_xs()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .bg(rgb(p.background))
                .border_1()
                .border_color(rgb(p.border))
                .font_weight(FontWeight::SEMIBOLD)
                .child(key),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(primary, |el| el.text_sm())
                .when(!primary, |el| el.text_color(rgb(p.muted)))
                .child(description),
        )
}
