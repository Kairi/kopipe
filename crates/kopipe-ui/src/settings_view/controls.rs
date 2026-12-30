use super::SettingValue;
use crate::{KopipeWindow, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl KopipeWindow {
    pub(super) fn setting_card(
        &self,
        idx: usize,
        id: &'static str,
        title: &'static str,
        description: impl Into<SharedString>,
        value: SettingValue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let description: SharedString = description.into();
        let palette = &self.palette;
        let focused = idx == self.settings_focus_idx && self.focused_sync_act().is_none();
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let inner_bg = self.inner_alpha();
        let pill_hover = hex_alpha(palette.selection_bg, 0.6);

        let control: AnyElement = match value {
            SettingValue::Toggle(enabled) => {
                let (bg, fg, border, icon, label) = if enabled {
                    (
                        palette.accent,
                        palette.background,
                        palette.accent,
                        icons::TOGGLE_ON,
                        self.l10n().enabled_label(),
                    )
                } else {
                    (
                        palette.background,
                        palette.muted,
                        palette.border,
                        icons::TOGGLE_OFF,
                        self.l10n().off_label(),
                    )
                };
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .bg(rgb(bg))
                    .border_color(rgb(border))
                    .text_color(rgb(fg))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(icon, rgb(fg)))
                    .child(label)
                    .into_any_element()
            }
            SettingValue::Choice(label) => div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_md()
                .border_1()
                .bg(inner_bg)
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.accent))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                .into_any_element(),
            SettingValue::Keys(label, recording) => div()
                .flex_shrink_0()
                .px_2p5()
                .py_1()
                .rounded_md()
                .border_1()
                .bg(if recording { rgb(palette.accent) } else { inner_bg })
                .border_color(rgb(if recording { palette.accent } else { palette.border }))
                .text_color(rgb(if recording { palette.background } else { palette.accent }))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .into_any_element(),
            SettingValue::Segmented { options, on_pick } => {
                let accent = palette.accent;
                let bg_on_accent = palette.background;
                let fg_muted = palette.muted;
                let fg_norm = palette.foreground;
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_0p5()
                    .p_0p5()
                    .rounded_md()
                    .bg(inner_bg)
                    .border_1()
                    .border_color(hex_alpha(palette.border, 0.8))
                    .children(options.into_iter().enumerate().map(|(oi, (label, active))| {
                        div()
                            .id((id, oi))
                            .test_support()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .text_xs()
                            .whitespace_nowrap()
                            .bg(if active {
                                rgb(accent)
                            } else {
                                rgba(0)
                            })
                            .text_color(if active {
                                rgb(bg_on_accent)
                            } else {
                                rgb(fg_muted)
                            })
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .cursor_pointer()
                            .when(!active, |el| {
                                el.hover(move |s| s.bg(pill_hover).text_color(rgb(fg_norm)))
                            })
                            .active(|s| s.opacity(0.78))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.settings_focus_idx = idx;
                this.sync_focus = None;
                                on_pick(this, oi);
                                this.settings_status = None;
                                let focus = this.settings_focus.clone();
                                window.focus(&focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(label)
                    }))
                    .into_any_element()
            }
        };

        div()
            .id(id)
            .test_support()
            .flex_shrink_0()
            .w_full()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(if focused { hover_bg } else { self.surface_alpha() })
            .border_1()
            .border_color(if focused {
                rgb(palette.accent)
            } else {
                rgb(palette.border)
            })
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.92))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings_focus_idx = idx;
                this.sync_focus = None;
                this.settings_activate_focused_item(window, cx);
                let focus = this.settings_focus.clone();
                window.focus(&focus, cx);
            }))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.foreground))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(description),
                    ),
            )
            .child(control)
            .into_any_element()
    }

    pub(super) fn settings_cards(&self) -> impl ParentElement + Styled + IntoElement + use<> {
        div()
            .id("settings-cards")
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .pr_2()
            .pb_2()
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .test_support()
    }

    pub(super) fn option_pill(
        &self,
        id: (&'static str, usize),
        label: &'static str,
        active: bool,
    ) -> Stateful<Div> {
        let palette = &self.palette;
        let hover_bg = hex_alpha(palette.selection_bg, 0.5);
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(if active {
                rgb(palette.accent)
            } else {
                self.inner_alpha()
            })
            .border_1()
            .border_color(if active {
                rgb(palette.accent)
            } else {
                rgb(palette.border)
            })
            .text_color(if active {
                rgb(palette.background)
            } else {
                rgb(palette.foreground)
            })
            .text_xs()
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .cursor_pointer()
            .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
            .when(active, |el| el.hover(|s| s.opacity(0.92)))
            .active(|s| s.opacity(0.78))
            .child(label)
    }

    pub(super) fn stepper_btn(&self, id: &'static str) -> Stateful<Div> {
        let palette = &self.palette;
        let hover_bg = hex_alpha(palette.selection_bg, 0.5);
        div()
            .id(id)
            .h_flex()
            .items_center()
            .justify_center()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(self.inner_alpha())
            .border_1()
            .border_color(rgb(palette.border))
            .text_color(rgb(palette.foreground))
            .text_xs()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.78))
    }
}
