use super::{
    APPEAR_FONT_SIZE, APPEAR_LANGUAGE, APPEAR_OPACITY, APPEAR_THEME, APPEAR_WINDOW_SIZE,
};
use crate::{KopipeWindow, hex_alpha, icons};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{THEME_PRESETS, ThemePalette};

impl KopipeWindow {
    pub(super) fn render_settings_appearance_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let os_theme = kopipe_platform::load_platform_theme();
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;
        let current_lang = draft.ui.language.trim().to_ascii_lowercase();
        let lang_options: [(&str, &str); 5] = [
            ("auto", t.pick("Auto (OS)", "自動 (OS)", "自动 (OS)", "자동 (OS)")),
            ("en", "English"),
            ("ja", "日本語"),
            ("zh", "中文"),
            ("ko", "한국어"),
        ];
        let current_preset = draft.theme.preset.to_ascii_lowercase();
        let current_opacity = draft.theme.opacity;
        let current_font_size = draft.ui.clamped_font_size();
        let current_width = draft.ui.clamped_width();
        let current_height = draft.ui.clamped_height();
        let font_size_steps: [(f32, &str); 5] = [
            (13.0, t.pick("13px Small", "13px 小", "13px 小", "13px 작게")),
            (14.0, t.pick("14px Compact", "14px やや小", "14px 紧凑", "14px 약간 작게")),
            (16.0, t.pick("16px Default", "16px 標準", "16px 默认", "16px 기본")),
            (18.0, t.pick("18px Large", "18px 大", "18px 大", "18px 크게")),
            (20.0, t.pick("20px XL", "20px 特大", "20px 特大", "20px 아주 크게")),
        ];
        let window_size_presets: [(f32, f32, &str); 4] = [
            (820.0, 540.0, t.pick("Compact (820×540)", "コンパクト (820×540)", "紧凑 (820×540)", "컴팩트 (820×540)")),
            (1060.0, 680.0, t.pick("Standard (1060×680)", "標準 (1060×680)", "标准 (1060×680)", "표준 (1060×680)")),
            (1260.0, 780.0, t.pick("Wide (1260×780)", "広め (1260×780)", "宽屏 (1260×780)", "넓게 (1260×780)")),
            (1440.0, 880.0, t.pick("Large (1440×880)", "大 (1440×880)", "大尺寸 (1440×880)", "크게 (1440×880)")),
        ];
        let opacity_steps: [(f32, &str); 5] = [
            (1.00, t.pick("100% Solid", "100% 不透明", "100% 不透明", "100% 불투명")),
            (0.90, t.pick("90% Subtle", "90% わずかに透過", "90% 微透", "90% 살짝 투명")),
            (0.80, t.pick("80% Glass", "80% ガラス", "80% 玻璃", "80% 유리")),
            (0.70, t.pick("70% Frosted", "70% すりガラス", "70% 磨砂", "70% 반투명")),
            (0.60, t.pick("60% Clear", "60% 強めに透過", "60% 高透", "60% 투명")),
        ];

        self.settings_cards()
            .gap_3()
            .child(
                div()
                    .id("appear-lang")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_LANGUAGE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_LANGUAGE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::TRANSLATE, rgb(palette.accent)))
                                    .child(t.language_title()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.language_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(lang_options.into_iter().enumerate().map(
                                |(li, (code, label))| {
                                    let active = if code == "auto" {
                                        current_lang.is_empty() || current_lang == "auto"
                                    } else {
                                        current_lang == code
                                    };
                                    self.option_pill(("lang-opt", li), label, active).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.settings_focus_idx = 0;
                                            this.settings_draft.ui.language = code.to_string();
                                            this.settings_status = None;
                                            let focus = this.settings_focus.clone();
                                            window.focus(&focus, cx);
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .id("appear-font")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_FONT_SIZE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_FONT_SIZE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::FONT_SIZE, rgb(palette.accent)))
                                    .child(format!(
                                        "{} ({}px)",
                                        t.font_size_title(),
                                        current_font_size.round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.font_size_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                self.stepper_btn("font-size-dec")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_focus_idx = 1;
                                        let next = this.settings_draft.ui.clamped_font_size() - 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::SINGLE_LINE,
                                        rgb(palette.foreground),
                                    )),
                            )
                            .children(font_size_steps.into_iter().enumerate().map(
                                |(fi, (val, label))| {
                                    let active = (current_font_size - val).abs() < 0.25;
                                    self.option_pill(("font-size-opt", fi), label, active).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.settings_focus_idx = 1;
                                            this.set_draft_font_size(val, window, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                },
                            ))
                            .child(
                                self.stepper_btn("font-size-inc")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_focus_idx = 1;
                                        let next = this.settings_draft.ui.clamped_font_size() + 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(icons::icon_glyph(icons::PLUS, rgb(palette.foreground))),
                            ),
                    ),
            )
            .child(
                div()
                    .id("appear-window-size")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_WINDOW_SIZE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_WINDOW_SIZE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::WINDOW, rgb(palette.accent)))
                                    .child(format!(
                                        "{} ({} × {})",
                                        t.window_size_title(),
                                        current_width.round() as u32,
                                        current_height.round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.window_size_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(window_size_presets.into_iter().enumerate().map(
                                |(wi, (w, h, label))| {
                                    let active = (current_width - w).abs() < 10.0
                                        && (current_height - h).abs() < 10.0;
                                    self.option_pill(("win-size-preset", wi), label, active)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_focus_idx = 2;
                                            this.set_draft_window_size(w, h, cx);
                                            cx.stop_propagation();
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("{}:", t.width_label())),
                                    )
                                    .child(
                                        self.stepper_btn("win-width-dec")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w =
                                                    this.settings_draft.ui.clamped_width() - 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("-80"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(self.inner_alpha())
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_width.round() as u32)),
                                    )
                                    .child(
                                        self.stepper_btn("win-width-inc")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w =
                                                    this.settings_draft.ui.clamped_width() + 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("+80"),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("{}:", t.height_label())),
                                    )
                                    .child(
                                        self.stepper_btn("win-height-dec")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h =
                                                    this.settings_draft.ui.clamped_height() - 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("-60"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(self.inner_alpha())
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_height.round() as u32)),
                                    )
                                    .child(
                                        self.stepper_btn("win-height-inc")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h =
                                                    this.settings_draft.ui.clamped_height() + 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("+60"),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .id("appear-opacity")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_OPACITY {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_OPACITY;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(format!(
                                        "{} ({}%)",
                                        t.pick(
                                            "Window Translucency",
                                            "ウィンドウの透過度",
                                            "窗口透明度",
                                            "창 투명도",
                                        ),
                                        (current_opacity * 100.0).round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick(
                                        "Adjust background translucency (pairs with compositor blur). Preview updates live.",
                                        "背景の透過度を調整します（OS やコンポジターのぼかしと組み合わせられます）。変更はすぐ反映されます。",
                                        "调整背景透明度（可配合系统或合成器模糊效果），修改会实时预览。",
                                        "배경 투명도를 조절합니다(OS 및 컴포지터 블러와 함께 사용 가능). 변경 사항이 바로 반영됩니다.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(opacity_steps.into_iter().enumerate().map(
                                |(oi, (val, label))| {
                                    let active = (current_opacity - val).abs() < 0.03;
                                    self.option_pill(("opacity-opt", oi), label, active).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.settings_focus_idx = 3;
                                            this.settings_draft.theme.opacity = val;
                                            this.preview_opacity = val;
                                            this.settings_status = None;
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .id("appear-theme")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_THEME {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_THEME;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.muted))
                            .child(t.pick(
                                "COLOR THEME PRESET (LIVE PREVIEW)",
                                "カラーテーマ（プレビュー付き）",
                                "配色主题预设（实时预览）",
                                "색상 테마 프리셋 (실시간 미리보기)",
                            )),
                    )
                    .children(THEME_PRESETS.iter().copied().enumerate().map(
                        |(ti, (id, label))| {
                            let active = current_preset == id
                                || (id == "auto" && current_preset == "omarchy");
                            let sample = ThemePalette::resolve_with_preset(id, os_theme.clone());
                            let id_owned = id.to_string();
                            let hover_bg = hex_alpha(palette.selection_bg, 0.45);
                            div()
                                .id(("theme-preset", ti))
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(if active {
                                    self.selection_alpha()
                                } else {
                                    self.inner_alpha()
                                })
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.opacity(0.85))
                                .border_1()
                                .border_color(if active {
                                    rgb(palette.accent)
                                } else {
                                    hex_alpha(palette.border, 0.7)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.settings_focus_idx = 4;
                                    this.settings_draft.theme.preset = id_owned.clone();
                                    this.palette = crate::popup_palette(
                                        &id_owned,
                                        kopipe_platform::load_platform_theme(),
                                        cx,
                                    );
                                    this.settings_status = None;
                                    let focus = this.settings_focus.clone();
                                    window.focus(&focus, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(rgb(sample.border))
                                                        .bg(rgb(sample.background)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .bg(rgb(sample.accent)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .bg(rgb(sample.foreground)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(if active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(rgb(palette.foreground))
                                                .child(label),
                                        ),
                                )
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.accent))
                                            .text_color(rgb(palette.background))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(icons::icon_glyph(
                                                icons::CHECK,
                                                rgb(palette.background),
                                            ))
                                            .child(t.active_label()),
                                    )
                                })
                        },
                    )),
            )
            .into_any_element()
    }
}
