mod agent_mcp;
mod appearance;
mod catalog;
mod controls;
mod features_privacy;
mod history_sync;
mod navigation;
mod shortcuts;
mod sync_setup;
mod sync_status;
mod tabs;

pub(crate) use sync_setup::SyncAct;

use crate::{KopipeWindow, backend, chrome, hex_alpha, icons};
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::KopipeConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Appearance,
    TabsAndLayout,
    Features,
    PrivacyAndSecrets,
    AgentAndMcp,
    HistoryAndPaste,
    Sync,
    Keybindings,
}

impl SettingsSection {
    pub const ALL: [Self; 8] = [
        Self::Appearance,
        Self::TabsAndLayout,
        Self::Features,
        Self::PrivacyAndSecrets,
        Self::AgentAndMcp,
        Self::HistoryAndPaste,
        Self::Sync,
        Self::Keybindings,
    ];
}


pub(super) enum SettingValue {
    Toggle(bool),
    Choice(String),
    /// A key combination, highlighted while kopipe waits for a new one.
    Keys(String, bool),
    Segmented {
        options: Vec<(&'static str, bool)>,
        on_pick: fn(&mut KopipeWindow, usize),
    },
}


pub(super) const APPEAR_LANGUAGE: usize = 0;
pub(super) const APPEAR_FONT_SIZE: usize = 1;
pub(super) const APPEAR_WINDOW_SIZE: usize = 2;
pub(super) const APPEAR_OPACITY: usize = 3;
pub(super) const APPEAR_THEME: usize = 4;


impl KopipeWindow {
    pub(crate) fn render_settings_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let section = self.settings_section;
        let has_changes = self.settings_draft != self.app.config;
        let searching = !self.settings_query.trim().is_empty();
        let config_path = kopipe_core::default_config_path().display().to_string();

        let body_content = if searching {
            self.render_settings_search_results(cx)
        } else {
            match section {
                SettingsSection::Appearance => self.render_settings_appearance_section(cx),
                SettingsSection::TabsAndLayout => self.render_settings_tabs_section(cx),
                SettingsSection::Features => self.render_settings_features_section(cx),
                SettingsSection::PrivacyAndSecrets => self.render_settings_privacy_section(cx),
                SettingsSection::AgentAndMcp => self.render_settings_agent_section(cx),
                SettingsSection::HistoryAndPaste => self.render_settings_history_section(cx),
                SettingsSection::Sync => self.render_settings_sync_section(cx),
                SettingsSection::Keybindings => self.render_settings_keybindings_section(cx),
            }
        };

        div()
            .id("kopipe-settings-view")
            .key_context("KopipeSettings")
            .track_focus(&self.settings_focus)
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.foreground))
                            .child(icons::icon_glyph(icons::SETTINGS, rgb(palette.accent)))
                            .child(t.settings_title()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .when(has_changes && self.settings_status.is_none(), |el| {
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(hex_alpha(palette.accent, 0.14))
                                        .border_1()
                                        .border_color(hex_alpha(palette.accent, 0.45))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.accent))
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(rgb(palette.accent)),
                                        )
                                        .child(t.unsaved_changes()),
                                )
                            })
                            .when_some(self.settings_status.clone(), |el, msg| {
                                el.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(self.surface_alpha())
                                        .border_1()
                                        .border_color(hex_alpha(palette.accent, 0.45))
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .child(msg),
                                )
                            })
                            .child(
                                div()
                                    .key_context("KopipeSettingsSearch")
                                    .w(px(250.0))
                                    .child(
                                        Input::new(&self.settings_search_input)
                                            .id("settings-search-input")
                                            .small()
                                            .cleanable(true),
                                    ),
                            ),
                    ),
            )
            // Sidebar + Section content
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .gap_4()
                    // Left section navigation
                    .child(
                        div()
                            .flex_shrink_0()
                            .v_flex()
                            .w(px(
                                (226.0 * (self.preview_font_size / 16.0)).clamp(204.0, 290.0),
                            ))
                            .h_full()
                            .gap_1()
                            .p_1p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .children(SettingsSection::ALL.iter().copied().map(|sec| {
                                let active = !searching && sec == section;
                                let hover_bg = hex_alpha(palette.selection_bg, 0.45);
                                let key_label = format!("^{}", sec as usize + 1);
                                div()
                                    .id(("settings-nav", sec as usize))
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .px_2()
                                    .py_2()
                                    .rounded_md()
                                    .bg(if active {
                                        self.selection_alpha()
                                    } else {
                                        rgba(0)
                                    })
                                    .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
                                    .active(|s| s.opacity(0.8))
                                    .border_l_2()
                                    .border_color(if active {
                                        rgb(palette.accent)
                                    } else {
                                        rgba(0)
                                    })
                                    .text_sm()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        rgb(palette.selection_fg)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.settings_clear_search(window, cx);
                                        this.settings_select_section(sec, cx);
                                        let focus = this.settings_focus.clone();
                                        window.focus(&focus, cx);
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(icons::icon_glyph(
                                                icons::settings_section_icon(sec),
                                                if active {
                                                    rgb(palette.accent)
                                                } else {
                                                    rgb(palette.muted)
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(t.settings_section_label(sec as usize)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .when(self.settings_section_modified(sec), |el| {
                                                el.child(
                                                    div()
                                                        .w(px(6.0))
                                                        .h(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(palette.accent)),
                                                )
                                            })
                                            .child(chrome::kbd_chip(&key_label, false, palette)),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .gap_2p5()
                            .when(!searching, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .v_flex()
                                        .gap_0p5()
                                        .pb_1()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.foreground))
                                                .child(icons::icon_glyph(
                                                    icons::settings_section_icon(section),
                                                    rgb(palette.accent),
                                                ))
                                                .child(t.settings_section_label(section as usize)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(
                                                    t.settings_section_subtitle(section as usize),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.accent))
                                                .opacity(0.85)
                                                .child(t.settings_kbd_hint()),
                                        ),
                                )
                            })
                            .child(body_content),
                    ),
            )
            // Bottom action bar
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(palette.border))
                    .text_xs()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                chrome::button(
                                    "settings-open-file",
                                    icons::FILE_EDIT,
                                    t.pick(
                                        "Open config.toml",
                                        "config.toml を開く",
                                        "打开 config.toml",
                                        "config.toml 열기",
                                    ),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(config_path.clone())
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(|_, _, _, _| {
                                    backend::open_config_file();
                                })),
                            )
                            .child(
                                chrome::button(
                                    "settings-open-tutorial",
                                    icons::SPARKLE,
                                    t.pick("Tutorial", "チュートリアル", "教程", "튜토리얼"),
                                    None,
                                    chrome::ButtonTone::Ghost,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_onboarding(window, cx);
                                }))
                                .test_support(),
                            )
                            .child(
                                chrome::button(
                                    "settings-reset",
                                    icons::RESTORE,
                                    t.reset_defaults(),
                                    None,
                                    chrome::ButtonTone::Ghost,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let defaults = KopipeConfig::default();
                                    this.preview_opacity =
                                        defaults.theme.opacity.clamp(0.55, 1.0);
                                    this.palette = crate::popup_palette(
                                        &defaults.theme.preset,
                                        kopipe_platform::load_platform_theme(),
                                        cx,
                                    );
                                    this.set_preview_font_size(
                                        defaults.ui.clamped_font_size(),
                                        window,
                                        cx,
                                    );
                                    this.set_preview_window_size(
                                        defaults.ui.clamped_width(),
                                        defaults.ui.clamped_height(),
                                        cx,
                                    );
                                    this.settings_draft = defaults;
                                    this.settings_status = Some(
                                        t.pick(
                                            "Defaults loaded — press Ctrl+S to save",
                                            "初期設定を読み込みました。Ctrl+S で保存して適用します",
                                            "已载入默认设置，按 Ctrl+S 保存并应用",
                                            "기본값을 불러왔습니다. Ctrl+S로 저장 및 적용하세요",
                                        )
                                        .to_string(),
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                chrome::button(
                                    "settings-cancel",
                                    icons::CLOSE,
                                    t.close(),
                                    Some("Esc"),
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_settings_discard_preview(window, cx);
                                })),
                            )
                            .child(
                                chrome::button(
                                    "settings-save",
                                    icons::CHECK,
                                    t.save_and_apply(),
                                    Some("Ctrl+S"),
                                    chrome::ButtonTone::Primary,
                                    palette,
                                )
                                .text_xs()
                                .when(!has_changes, |el| el.opacity(0.85))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_settings_draft(window, cx);
                                })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
