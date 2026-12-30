use crate::{KopipeWindow, highlight, icons};
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl KopipeWindow {
    pub(crate) fn render_command_palette_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let pal = self.command_palette.as_ref()?;
        let palette = &self.palette;
        let t = self.l10n();
        let cmds = self.filtered_palette_commands();
        let shown_count = cmds.len();
        let total_count = if pal.folder.is_some() {
            shown_count
        } else {
            self.build_palette_commands().len()
        };
        let selected_idx = pal.selected_idx.min(shown_count.saturating_sub(1));
        let romaji = self.app.config.features.romaji_search;
        let query = pal.query.clone();
        let hover_bg = crate::hex_alpha(palette.selection_bg, 0.45);
        let duplicate_folder = pal.folder.is_some() && self.app.folder_named(pal.query.trim()).is_some();
        let rows: Vec<AnyElement> = cmds
            .into_iter()
            .enumerate()
            .map(|(idx, cmd)| {
                let is_sel = idx == selected_idx;
                let cmd_id = cmd.id;
                let is_active = self.palette_command_active(cmd_id);
                let title_el = if !query.trim().is_empty() {
                    highlight::match_text(cmd.title, &query, palette, romaji, is_sel)
                } else {
                    cmd.title.into_any_element()
                };
                div()
                    .id(("palette-cmd-row", idx))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(if is_sel {
                        self.selection_alpha()
                    } else {
                        rgba(0x00000000)
                    })
                    .when(!is_sel, |el| el.hover(move |s| s.bg(hover_bg)))
                    .border_l_2()
                    .border_color(if is_sel {
                        rgb(palette.accent)
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_palette_command(cmd_id, window, cx);
                    }))
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .text_sm()
                                    .text_color(self.choice_color(cmd_id).unwrap_or(rgb(if is_sel {
                                        palette.selection_fg
                                    } else {
                                        palette.accent
                                    })))
                                    .child(icons::palette_command_icon(cmd_id)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(if is_sel {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_sel {
                                        rgb(palette.selection_fg)
                                    } else {
                                        rgb(palette.foreground)
                                    })
                                    .child(title_el),
                            )
                            .when(is_active, |el| {
                                el.child(icons::icon_glyph(icons::CHECK, rgb(palette.accent)))
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1p5()
                            .when(!cmd.category.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(crate::hex_alpha(palette.surface, 0.85))
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(cmd.category),
                                )
                            })
                            .when(!cmd.shortcut.is_empty(), |el| {
                                el.child(crate::chrome::kbd_chip(&cmd.shortcut, false, palette))
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        let empty_rows = rows.is_empty();
        let nav_hint = if shown_count > 1 {
            "↑/↓ · Enter · Esc"
        } else {
            "Enter · Esc"
        };

        Some(
            div()
                .id("command-palette-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .pt_8()
                .px_4()
                .pb_4()
                .flex()
                .items_start()
                .justify_center()
                .bg(rgba(0x000000A8))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_command_palette(window, cx);
                }))
                .child(
                    div()
                        .id("command-palette-card")
                        .v_flex()
                        .w(px(552.0))
                        .max_w_full()
                        .max_h(px(480.0))
                        .p_3()
                        .gap_2()
                        .rounded_xl()
                        .bg(rgb(palette.background))
                        .border_1()
                        .border_color(rgb(palette.accent))
                        .shadow_lg()
                        .text_color(rgb(palette.foreground))
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(
                                            if pal.folder.is_some() { icons::FOLDER } else { icons::COMMAND },
                                            rgb(palette.accent),
                                        ))
                                        .child(match pal.folder {
                                            Some(prompt) => self.folder_prompt_title(prompt),
                                            None => t.palette_title().to_owned(),
                                        })
                                        .when(pal.folder.is_none(), |el| {
                                            el.child(
                                                div()
                                                    .font_weight(FontWeight::NORMAL)
                                                    .text_color(rgb(palette.muted))
                                                    .child(format!("{shown_count}/{total_count}")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(nav_hint),
                                ),
                        )
                        .child(
                            div()
                                .key_context("KopipePaletteInput")
                                .child(Input::new(&pal.input).id("kopipe-palette-input")),
                        )
                        .child(
                            div()
                                .id("palette-list-scroll")
                                .track_scroll(&pal.scroll)
                                .v_flex()
                                .flex_1()
                                .min_h_0()
                                .max_h(px(360.0))
                                .overflow_y_scroll()
                                .gap_0p5()
                                .when(empty_rows, |el| {
                                    el.p_4().v_flex().gap_1p5().items_center().justify_center().child(
                                        icons::icon_glyph(
                                            if duplicate_folder { icons::WARN } else { icons::SEARCH },
                                            rgb(if duplicate_folder { palette.warning() } else { palette.muted }),
                                        )
                                        .text_lg(),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(if duplicate_folder { palette.warning() } else { palette.muted }))
                                            .child(match pal.folder {
                                                Some(prompt) => self.folder_prompt_hint(prompt, &pal.query),
                                                None => t.palette_no_match(),
                                            }),
                                    )
                                    .when(pal.folder.is_none() && !pal.query.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(crate::chrome::kbd_chip("Esc", false, palette))
                                                .child(t.pick("Clear filter", "絞り込みをクリア", "清空筛选", "필터 지우기")),
                                        )
                                    })
                                })
                                .children(rows),
                        ),
                ),
        )
    }
}
