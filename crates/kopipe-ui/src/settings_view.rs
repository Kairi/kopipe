use crate::{KopipeWindow, backend, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{
    ALL_TAB_IDS, DefaultPasteAction, KopipeConfig, PasswordManagerPolicy, SecretAccessPolicy,
    THEME_PRESETS, ThemePalette, UiConfig,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Appearance,
    TabsAndLayout,
    Features,
    PrivacyAndSecrets,
    AgentAndMcp,
    HistoryAndPaste,
}

impl SettingsSection {
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::TabsAndLayout,
        Self::Features,
        Self::PrivacyAndSecrets,
        Self::AgentAndMcp,
        Self::HistoryAndPaste,
    ];
}

fn cycle<T: Copy + PartialEq>(current: T, choices: &[T]) -> T {
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    choices[(idx + 1) % choices.len()]
}

enum SettingValue {
    Toggle(bool),
    Choice(String),
}

impl KopipeWindow {
    fn setting_card(
        &self,
        idx: usize,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        value: SettingValue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let pill = div()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .px_2p5()
            .py_1()
            .rounded_md()
            .border_1()
            .text_xs();
        let pill = match value {
            SettingValue::Toggle(enabled) => {
                let (bg, fg, border, icon, label) = if enabled {
                    (palette.accent, palette.background, palette.accent, icons::TOGGLE_ON, self.l10n().enabled_label())
                } else {
                    (palette.background, palette.muted, palette.border, icons::TOGGLE_OFF, self.l10n().off_label())
                };
                pill.gap_1()
                    .bg(rgb(bg))
                    .border_color(rgb(border))
                    .text_color(rgb(fg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(icon, rgb(fg)))
                    .child(label)
            }
            SettingValue::Choice(label) => pill
                .gap_1p5()
                .bg(rgb(palette.background))
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.accent))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent))),
        };
        let focused = idx == self.settings_focus_idx;
        let hover_bg = crate::hex_alpha(palette.selection_bg, 0.45);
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
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings_focus_idx = idx;
                this.settings_activate_focused_item(window, cx);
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
            .child(pill)
            .into_any_element()
    }

    fn settings_item_count(&self) -> usize {
        match self.settings_section {
            SettingsSection::Appearance => 5,
            SettingsSection::TabsAndLayout => 3,
            SettingsSection::Features => 7,
            SettingsSection::PrivacyAndSecrets => 3,
            SettingsSection::AgentAndMcp => 5,
            SettingsSection::HistoryAndPaste => 4,
        }
    }

    pub(crate) fn settings_select_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.settings_section = section;
        self.settings_focus_idx = 0;
        self.settings_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub(crate) fn settings_move_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = SettingsSection::ALL.len();
        let cur = self.settings_section as usize;
        let next = if delta >= 0 {
            (cur + delta as usize) % len
        } else {
            let step = (-delta) as usize % len;
            (cur + len - step) % len
        };
        self.settings_select_section(SettingsSection::ALL[next], cx);
    }

    pub(crate) fn settings_move_item(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.settings_item_count();
        if len == 0 {
            return;
        }
        let cur = self.settings_focus_idx.min(len - 1);
        let next = if delta >= 0 {
            (cur + delta as usize) % len
        } else {
            let step = (-delta) as usize % len;
            (cur + len - step) % len
        };
        self.settings_focus_idx = next;
        self.settings_scroll.scroll_to_item(next);
        cx.notify();
    }

    /// The scrolling part of a section. Its first children are the cards that the arrow keys
    /// reach, in the same order.
    fn settings_cards(&self) -> impl ParentElement + Styled + IntoElement + use<> {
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

    pub(crate) fn settings_activate_focused_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self
            .settings_focus_idx
            .min(self.settings_item_count().saturating_sub(1));
        match (self.settings_section, idx) {
            (SettingsSection::Appearance, 0) => {
                let langs = ["auto", "en", "ja", "zh", "ko"];
                let cur = self.settings_draft.ui.language.trim().to_ascii_lowercase();
                let pos = langs.iter().position(|&c| c == cur).unwrap_or(0);
                self.settings_draft.ui.language = langs[(pos + 1) % langs.len()].to_string();
            }
            (SettingsSection::Appearance, 1) => {
                let sizes = [13.0f32, 14.0, 16.0, 18.0, 20.0];
                let cur = self.settings_draft.ui.clamped_font_size();
                let pos = sizes
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.5)
                    .unwrap_or(2);
                self.set_draft_font_size(sizes[(pos + 1) % sizes.len()], window, cx);
            }
            (SettingsSection::Appearance, 2) => {
                let presets = [
                    (820.0f32, 540.0f32),
                    (1060.0, 680.0),
                    (1260.0, 780.0),
                    (1440.0, 880.0),
                ];
                let cw = self.settings_draft.ui.clamped_width();
                let ch = self.settings_draft.ui.clamped_height();
                let pos = presets
                    .iter()
                    .position(|&(w, h)| (w - cw).abs() < 15.0 && (h - ch).abs() < 15.0)
                    .unwrap_or(1);
                let (nw, nh) = presets[(pos + 1) % presets.len()];
                self.set_draft_window_size(nw, nh, cx);
            }
            (SettingsSection::Appearance, 3) => {
                let steps = [1.0f32, 0.90, 0.80, 0.70, 0.60];
                let cur = self.settings_draft.theme.opacity;
                let pos = steps
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.03)
                    .unwrap_or(1);
                let next = steps[(pos + 1) % steps.len()];
                self.settings_draft.theme.opacity = next;
                self.preview_opacity = next;
            }
            (SettingsSection::Appearance, 4) => {
                let cur = self.settings_draft.theme.preset.to_ascii_lowercase();
                let pos = THEME_PRESETS
                    .iter()
                    .position(|(id, _)| *id == cur || (*id == "auto" && cur == "omarchy"))
                    .unwrap_or(0);
                let next_id = THEME_PRESETS[(pos + 1) % THEME_PRESETS.len()].0.to_string();
                self.settings_draft.theme.preset = next_id.clone();
                self.palette = crate::popup_palette(
                    &next_id,
                    kopipe_platform::load_platform_theme(),
                    cx,
                );
            }
            (SettingsSection::TabsAndLayout, 0) => {
                self.settings_draft.ui.position =
                    match self.settings_draft.ui.position.to_ascii_lowercase().as_str() {
                        "cursor" => "mouse".to_string(),
                        "mouse" => "center".to_string(),
                        _ => "cursor".to_string(),
                    };
            }
            (SettingsSection::TabsAndLayout, 1) => {
                self.settings_draft.ui.compact_mode = !self.settings_draft.ui.compact_mode;
            }
            (SettingsSection::TabsAndLayout, 2) => {
                self.settings_draft.ui.pins_first = !self.settings_draft.ui.pins_first;
            }
            (SettingsSection::Features, 0) => {
                self.settings_draft.features.romaji_search =
                    !self.settings_draft.features.romaji_search;
            }
            (SettingsSection::Features, 1) => {
                self.settings_draft.features.auto_paste = !self.settings_draft.features.auto_paste;
            }
            (SettingsSection::Features, 2) => {
                self.settings_draft.features.shell_history =
                    !self.settings_draft.features.shell_history;
            }
            (SettingsSection::Features, 3) => {
                self.settings_draft.features.recent_files =
                    !self.settings_draft.features.recent_files;
            }
            (SettingsSection::Features, 4) => {
                self.settings_draft.features.color_picker =
                    !self.settings_draft.features.color_picker;
            }
            (SettingsSection::Features, 5) => {
                self.settings_draft.features.image_editor =
                    !self.settings_draft.features.image_editor;
            }
            (SettingsSection::Features, 6) => {
                self.settings_draft.features.link_prefetch =
                    !self.settings_draft.features.link_prefetch;
            }
            (SettingsSection::PrivacyAndSecrets, 0) => {
                self.settings_draft.privacy.secret_detection =
                    !self.settings_draft.privacy.secret_detection;
            }
            (SettingsSection::PrivacyAndSecrets, 1) => {
                self.settings_draft.privacy.password_manager_policy =
                    self.settings_draft.privacy.password_manager_policy.next();
            }
            (SettingsSection::PrivacyAndSecrets, 2) => {
                self.settings_draft.privacy.secret_ttl_hours = cycle(
                    self.settings_draft.privacy.secret_ttl_hours,
                    &[1, 6, 24, 168, 0],
                );
            }
            (SettingsSection::AgentAndMcp, 0) => {
                self.settings_draft.mcp.secret_access_policy =
                    self.settings_draft.mcp.secret_access_policy.next();
            }
            (SettingsSection::AgentAndMcp, 1) => {
                self.settings_draft.mcp.default_read_only =
                    !self.settings_draft.mcp.default_read_only;
            }
            (SettingsSection::AgentAndMcp, 2) => {
                self.settings_draft.agent_capture.enabled =
                    !self.settings_draft.agent_capture.enabled;
            }
            (SettingsSection::AgentAndMcp, 3) => {
                self.settings_draft.agent_capture.copy_response_to_clipboard =
                    !self.settings_draft.agent_capture.copy_response_to_clipboard;
            }
            (SettingsSection::AgentAndMcp, 4) => {
                self.settings_draft.agent_capture.copy_prompt_to_clipboard =
                    !self.settings_draft.agent_capture.copy_prompt_to_clipboard;
            }
            (SettingsSection::HistoryAndPaste, 0) => {
                self.settings_draft.paste.default_action =
                    self.settings_draft.paste.default_action.next();
            }
            (SettingsSection::HistoryAndPaste, 1) => {
                self.settings_draft.history.max_history_items = cycle(
                    self.settings_draft.history.max_history_items,
                    &[500, 1000, 2500, 5000],
                );
            }
            (SettingsSection::HistoryAndPaste, 2) => {
                self.settings_draft.history.retention_days = cycle(
                    self.settings_draft.history.retention_days,
                    &[7, 30, 90, 365],
                );
            }
            (SettingsSection::HistoryAndPaste, 3) => {
                self.settings_draft.ui.export_dir = match self.settings_draft.ui.export_dir.as_str()
                {
                    "~/Downloads" => "~/Desktop".to_string(),
                    "~/Desktop" => "~/Documents".to_string(),
                    "~/Documents" => "~/Pictures".to_string(),
                    _ => "~/Downloads".to_string(),
                };
            }
            _ => {}
        }
        self.settings_status = None;
        cx.notify();
    }

    pub(crate) fn set_draft_font_size(
        &mut self,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
        self.settings_draft.ui.font_size = clamped;
        self.settings_status = None;
        self.set_preview_font_size(clamped, window, cx);
    }

    pub(crate) fn set_draft_window_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        let w = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        let h = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        self.settings_draft.ui.width = w;
        self.settings_draft.ui.height = h;
        self.settings_status = None;
        self.set_preview_window_size(w, h, cx);
    }

    fn settings_section_modified(&self, sec: SettingsSection) -> bool {
        let d = &self.settings_draft;
        let c = &self.app.config;
        match sec {
            SettingsSection::Appearance => {
                d.ui.language != c.ui.language
                    || (d.ui.font_size - c.ui.font_size).abs() > 0.1
                    || (d.ui.width - c.ui.width).abs() > 1.0
                    || (d.ui.height - c.ui.height).abs() > 1.0
                    || (d.theme.opacity - c.theme.opacity).abs() > 0.01
                    || d.theme.preset != c.theme.preset
            }
            SettingsSection::TabsAndLayout => {
                d.ui.tabs != c.ui.tabs
                    || d.ui.default_tab != c.ui.default_tab
                    || d.ui.position != c.ui.position
                    || d.ui.compact_mode != c.ui.compact_mode
                    || d.ui.pins_first != c.ui.pins_first
            }
            SettingsSection::Features => d.features != c.features,
            SettingsSection::PrivacyAndSecrets => d.privacy != c.privacy,
            SettingsSection::AgentAndMcp => {
                d.mcp != c.mcp || d.agent_capture != c.agent_capture
            }
            SettingsSection::HistoryAndPaste => {
                d.paste != c.paste
                    || d.history != c.history
                    || d.ui.export_dir != c.ui.export_dir
            }
        }
    }

    pub(crate) fn save_settings_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match backend::save_and_reload_config(&self.app.config, &self.settings_draft) {
            Ok(()) => {
                self.apply_config(self.settings_draft.clone(), window, cx);
                self.settings_status = None;
                self.show_toast(self.l10n().pick("Settings saved", "設定を保存しました", "设置已保存", "설정을 저장했습니다"), cx);
            }
            Err(err) => {
                self.settings_status = Some(self.config_save_failed(&err));
            }
        }
        cx.notify();
    }

    pub(crate) fn render_settings_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let section = self.settings_section;
        let has_changes = self.settings_draft != self.app.config;

        let body_content = match section {
            SettingsSection::Appearance => self.render_settings_appearance_section(cx),
            SettingsSection::TabsAndLayout => self.render_settings_tabs_section(cx),
            SettingsSection::Features => self.render_settings_features_section(cx),
            SettingsSection::PrivacyAndSecrets => self.render_settings_privacy_section(cx),
            SettingsSection::AgentAndMcp => self.render_settings_agent_section(cx),
            SettingsSection::HistoryAndPaste => self.render_settings_history_section(cx),
        };

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .gap_3()
            // Top bar
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::SETTINGS, rgb(palette.accent)))
                                    .child(t.settings_title()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(kopipe_core::default_config_path().display().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .when(has_changes && self.settings_status.is_none(), |el| {
                                el.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(palette.surface))
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .child(t.unsaved_changes()),
                                )
                            })
                            .when_some(self.settings_status.clone(), |el, msg| {
                                el.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(palette.surface))
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .child(msg),
                                )
                            }),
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
                            .w(px((195.0 * (self.preview_font_size / 16.0)).clamp(175.0, 250.0)))
                            .h_full()
                            .gap_1()
                            .p_1p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .children(SettingsSection::ALL.iter().copied().map(|sec| {
                                let active = sec == section;
                                let hover_bg = crate::hex_alpha(palette.selection_bg, 0.45);
                                div()
                                    .id(("settings-nav", sec as usize))
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .bg(if active {
                                        self.selection_alpha()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
                                    .border_l_2()
                                    .border_color(if active {
                                        rgb(palette.accent)
                                    } else {
                                        rgb(palette.surface)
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
                                    .on_click(cx.listener(move |this, _, _, cx| this.settings_select_section(sec, cx)))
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
                                            .child(t.settings_section_label(sec as usize)),
                                    )
                                    .child(
                                        div()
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
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .opacity(0.45)
                                                    .child(format!("{}", sec as usize + 1)),
                                            ),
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
                            .child(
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
                                            .child(t.settings_section_subtitle(section as usize)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.accent))
                                            .opacity(0.85)
                                            .child(t.settings_kbd_hint()),
                                    ),
                            )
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
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("settings-open-file")
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.foreground))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_, _, _, _| {
                                        backend::open_config_file();
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::FILE_EDIT,
                                        rgb(palette.foreground),
                                    ))
                                    .child(t.pick("Open config.toml", "config.toml を開く", "打开 config.toml", "config.toml 열기")),
                            )
                            .child(
                                div()
                                    .id("settings-reset")
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.muted))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let defaults = KopipeConfig::default();
                                        this.preview_opacity = defaults.theme.opacity.clamp(0.55, 1.0);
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
                                            t.pick("Defaults loaded — click Save & Apply", "初期設定を読み込みました。保存して適用してください", "已载入默认设置，请点击保存并应用", "기본값을 불러왔습니다. 저장 및 적용을 누르세요").to_string(),
                                        );
                                        cx.notify();
                                    }))
                                    .child(icons::icon_glyph(icons::RESTORE, rgb(palette.muted)))
                                    .child(t.reset_defaults()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("settings-cancel")
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.muted))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_settings_discard_preview(window, cx);
                                    }))
                                    .child(icons::icon_glyph(icons::CLOSE, rgb(palette.muted)))
                                    .child(format!("{} (Esc)", t.close())),
                            )
                            .child(
                                div()
                                    .id("settings-save")
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.accent))
                                    .text_color(rgb(palette.background))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_settings_draft(window, cx);
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::CHECK,
                                        rgb(palette.background),
                                    ))
                                    .child(t.save_and_apply()),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_settings_appearance_section(&self, cx: &mut Context<Self>) -> AnyElement {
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
            // Language selector card (EN / JA / ZH / KO + Auto)
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == 0 {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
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
                                    .child(icons::icon_glyph(
                                        icons::TRANSLATE,
                                        rgb(palette.accent),
                                    ))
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
                                    div()
                                        .id(("lang-opt", li))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if active {
                                            rgb(palette.accent)
                                        } else {
                                            rgb(palette.background)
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_draft.ui.language = code.to_string();
                                            cx.notify();
                                        }))
                                        .child(label)
                                },
                            )),
                    ),
            )
            // Font size selector card (live preview)
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == 1 {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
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
                                    .child(icons::icon_glyph(
                                        icons::FONT_SIZE,
                                        rgb(palette.accent),
                                    ))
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
                                div()
                                    .id("font-size-dec")
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.foreground))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let next = this.settings_draft.ui.clamped_font_size() - 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::SINGLE_LINE,
                                        rgb(palette.foreground),
                                    )),
                            )
                            .children(font_size_steps.into_iter().enumerate().map(
                                |(fi, (val, label))| {
                                    let active = (current_font_size - val).abs() < 0.25;
                                    div()
                                        .id(("font-size-opt", fi))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if active {
                                            rgb(palette.accent)
                                        } else {
                                            rgb(palette.background)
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
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.set_draft_font_size(val, window, cx);
                                        }))
                                        .child(label)
                                },
                            ))
                            .child(
                                div()
                                    .id("font-size-inc")
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.foreground))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let next = this.settings_draft.ui.clamped_font_size() + 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::PLUS,
                                        rgb(palette.foreground),
                                    )),
                            ),
                    ),
            )
            // UI Window size selector card (live preview)
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == 2 {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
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
                                    .child(icons::icon_glyph(
                                        icons::WINDOW,
                                        rgb(palette.accent),
                                    ))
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
                                    div()
                                        .id(("win-size-preset", wi))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if active {
                                            rgb(palette.accent)
                                        } else {
                                            rgb(palette.background)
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_draft_window_size(w, h, cx);
                                        }))
                                        .child(label)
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
                                        div()
                                            .id("win-width-dec")
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .text_color(rgb(palette.foreground))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let w = this.settings_draft.ui.clamped_width() - 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
                                            }))
                                            .child("-80"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.background))
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_width.round() as u32)),
                                    )
                                    .child(
                                        div()
                                            .id("win-width-inc")
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .text_color(rgb(palette.foreground))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let w = this.settings_draft.ui.clamped_width() + 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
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
                                        div()
                                            .id("win-height-dec")
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .text_color(rgb(palette.foreground))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h = this.settings_draft.ui.clamped_height() - 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                            }))
                                            .child("-60"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.background))
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_height.round() as u32)),
                                    )
                                    .child(
                                        div()
                                            .id("win-height-inc")
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .text_color(rgb(palette.foreground))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h = this.settings_draft.ui.clamped_height() + 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                            }))
                                            .child("+60"),
                                    ),
                            ),
                    ),
            )
            // Opacity selector card
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == 3 {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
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
                                        t.pick("Window Translucency", "ウィンドウの透過度", "窗口透明度", "창 투명도"),
                                        (current_opacity * 100.0).round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick(
                                        "Adjust background opacity (pairs with Hyprland Wayland blur). Preview updates live!",
                                        "背景の透過度を調整します（Hyprland の Wayland ぼかしと組み合わせられます）。変更はすぐ反映されます。",
                                        "调整背景不透明度（可配合 Hyprland Wayland 模糊效果），修改会实时预览。",
                                        "배경 투명도를 조절합니다(Hyprland Wayland 블러와 함께 사용 가능). 변경 사항이 바로 반영됩니다.",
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
                                    div()
                                        .id(("opacity-opt", oi))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if active {
                                            rgb(palette.accent)
                                        } else {
                                            rgb(palette.background)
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_draft.theme.opacity = val;
                                            this.preview_opacity = val;
                                            this.settings_status = None;
                                            cx.notify();
                                        }))
                                        .child(label)
                                },
                            )),
                    ),
            )
            // Theme presets grid
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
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
                            let hover_bg = crate::hex_alpha(palette.selection_bg, 0.45);
                            div()
                                .id(("theme-preset", ti))
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(self.surface_alpha())
                                .hover(move |s| s.bg(hover_bg))
                                .border_1()
                                .border_color(if active || self.settings_focus_idx == 4 {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.border)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings_draft.theme.preset = id_owned.clone();
                                    this.palette = crate::popup_palette(
                                        &id_owned,
                                        kopipe_platform::load_platform_theme(),
                                        cx,
                                    );
                                    this.settings_status = None;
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

    fn render_settings_tabs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;

        let mut enabled_tabs: Vec<String> = draft
            .ui
            .tabs
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| ALL_TAB_IDS.contains(&s.as_str()))
            .collect();
        let disabled_tabs: Vec<String> = ALL_TAB_IDS
            .iter()
            .filter(|id| !enabled_tabs.iter().any(|e| e == **id))
            .map(|s| (*s).to_string())
            .collect();
        if enabled_tabs.is_empty() {
            enabled_tabs.push("all".to_string());
        }
        let enabled_count = enabled_tabs.len();

        let surf = self.surface_alpha();
        let pos_label = match draft.ui.position.to_ascii_lowercase().as_str() {
            "center" => t.pick("Center", "中央", "居中", "중앙"),
            "mouse" => t.pick("At mouse", "マウス位置", "鼠标位置", "마우스 위치"),
            _ => t.pick("At caret", "カーソル位置", "光标位置", "커서 위치"),
        };
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "layout-position",
                t.pick("Popup position", "表示位置", "弹窗位置", "팝업 위치"),
                t.pick(
                    "Follow the caret or mouse when the popup fits. Otherwise, center it on screen.",
                    "画面内に収まるときだけカーソルやマウスに追従し、はみ出す場合は中央に表示します。",
                    "有足够空间时跟随光标或鼠标，否则居中显示。",
                    "공간이 충분할 때만 커서나 마우스를 따라갑니다. 화면을 벗어나면 중앙에 표시합니다.",
                ),
                SettingValue::Choice(pos_label.to_string()),
                cx,
            ))
            .child(self.setting_card(
                1,
                "layout-compact",
                t.pick(
                    "Compact Mode (Single-Pane List)",
                    "コンパクト表示（1ペイン一覧）",
                    "紧凑模式（单栏列表）",
                    "컴팩트 모드 (단일 목록)",
                ),
                t.pick(
                    "Hide the right preview pane by default for a tighter list view (toggle anytime with Ctrl+/).",
                    "既定で右側のプレビュー欄を隠し、一覧をすっきり表示します（Ctrl+/ でいつでも切り替えられます）。",
                    "默认隐藏右侧预览栏以获得更紧凑的列表（随时可按 Ctrl+/ 切换）。",
                    "기본으로 오른쪽 미리보기를 숨겨 목록을 간결하게 표시합니다(Ctrl+/ 로 언제든 전환 가능).",
                ),
                SettingValue::Toggle(draft.ui.compact_mode),
                cx,
            ))
            .child(self.setting_card(
                2,
                "layout-pins-first",
                t.pick("Show pinned clips first", "ピン留めを先頭に表示", "置顶内容优先显示", "고정 항목 먼저 표시"),
                t.pick(
                    "With no search, put pins above recent clips. Turn off to sort by last use.",
                    "未検索時にピン留めを先頭にまとめます。オフにすると最後に使った順に並びます。",
                    "未搜索时将置顶内容排在最近使用的内容前。关闭后按最后使用时间排序。",
                    "검색하지 않을 때 고정 항목을 먼저 표시합니다. 끄면 최근 사용순으로 정렬합니다.",
                ),
                SettingValue::Toggle(draft.ui.pins_first),
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .pt_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.muted))
                    .child(t.pick(
                        "Visible tabs · Click to hide, ↑ / ↓ to reorder",
                        "表示するタブ　クリックで非表示、↑ / ↓ で並べ替え",
                        "可见标签页 · 点击隐藏，↑ / ↓ 调整顺序",
                        "표시할 탭 · 클릭하여 숨기기, ↑ / ↓ 로 순서 변경",
                    )),
            )
            .children(enabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let tab_for_toggle = tab_id.clone();
                let tab_for_up = tab_id.clone();
                let tab_for_down = tab_id.clone();
                let can_up = idx > 0;
                let can_down = idx + 1 < enabled_count;
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .id(("tab-toggle-on", idx))
                            .h_flex()
                            .items_center()
                            .gap_2p5()
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.settings_draft.ui.tabs.len() > 1 {
                                    this.settings_draft
                                        .ui
                                        .tabs
                                        .retain(|t| !t.eq_ignore_ascii_case(&tab_for_toggle));
                                    this.settings_status = None;
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.accent))
                                    .text_color(rgb(palette.background))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("ON"),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .child(icons::icon_glyph(
                                                icons::category_icon_by_id(tab_id),
                                                rgb(palette.accent),
                                            ))
                                            .child(t.tab_label(tab_id)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(t.tab_description(tab_id)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .id(("tab-up", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_up {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .text_xs()
                                    .when(can_up, |el| {
                                        el.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_up)
                                                    })
                                                    && pos > 0
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos - 1);
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                    })
                                    .child(icons::CHEVRON_UP),
                            )
                            .child(
                                div()
                                    .id(("tab-down", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_down {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .text_xs()
                                    .when(can_down, |el| {
                                        el.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_down)
                                                    })
                                                    && pos + 1 < this.settings_draft.ui.tabs.len()
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos + 1);
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                    })
                                    .child(icons::CHEVRON_DOWN),
                            ),
                    )
            }))
            .when(!disabled_tabs.is_empty(), |el| {
                el.child(
                    div()
                        .pt_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.muted))
                        .child(t.pick(
                            "Hidden tabs · Click to show",
                            "非表示のタブ　クリックで表示",
                            "隐藏的标签页 · 点击显示",
                            "숨긴 탭 · 클릭하여 표시",
                        )),
                )
            })
            .children(disabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let tab_for_enable = tab_id.clone();
                div()
                    .id(("tab-toggle-off", idx))
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_draft.ui.tabs.push(tab_for_enable.clone());
                        this.settings_status = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(palette.background))
                            .text_color(rgb(palette.muted))
                            .text_xs()
                            .child("OFF"),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.muted))
                                    .child(icons::icon_glyph(
                                        icons::category_icon_by_id(tab_id),
                                        rgb(palette.muted),
                                    ))
                                    .child(t.tab_label(tab_id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.tab_description(tab_id)),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_settings_features_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "feat-romaji",
                t.pick(
                    "CJK Romanized Search (JP / ZH / KO)",
                    "日本語・中国語・韓国語の読み・ローマ字検索",
                    "中日韩拼音与罗马字搜索 (JP / ZH / KO)",
                    "한중일 로마자·발음 검색 (JP / ZH / KO)",
                ),
                t.pick(
                    "Match Japanese Romaji & Yomigana (kensaku / ほぞん), Chinese Zhuyin & Pinyin (ㄓㄨㄥ / zhongwen / zw), and Korean romanization & keys (hangugeo / gksrnr).",
                    "日本語のローマ字と読み（kensaku / ほぞん）、中国語の注音とピンイン（ㄓㄨㄥ / zhongwen / zw）、韓国語のローマ字とキー入力（hangugeo / gksrnr）で検索できます。",
                    "支持日语罗马字与假名读音（kensaku / ほぞん）、中文注音与拼音（ㄓㄨㄥ / zhongwen / zw）以及韩语罗马字与键位（hangugeo / gksrnr）。",
                    "일본어 로마자·읽기(kensaku / ほぞん), 중국어 주음·병음(ㄓㄨㄥ / zhongwen / zw), 한국어 로마자·두벌식 키 입력(hangugeo / gksrnr)으로 검색합니다.",
                ),
                SettingValue::Toggle(draft.features.romaji_search),
                cx,
            ))
            .child(self.setting_card(
                1,
                "feat-autopaste",
                t.pick(
                    "Smart Auto-Paste",
                    "自動貼り付け",
                    "智能自动粘贴",
                    "스마트 자동 붙여넣기",
                ),
                t.pick(
                    "Automatically paste into the previously focused window (Ctrl+Shift+V for terminals, Ctrl+V for GUI apps, Cmd+V on macOS).",
                    "直前に開いていたウィンドウへ自動で貼り付けます（端末は Ctrl+Shift+V、GUI アプリは Ctrl+V、macOS は Cmd+V）。",
                    "自动粘贴到之前所在的窗口（终端用 Ctrl+Shift+V，图形应用用 Ctrl+V，macOS 用 Cmd+V）。",
                    "직전에 사용하던 창에 자동으로 붙여넣습니다(터미널은 Ctrl+Shift+V, GUI 앱은 Ctrl+V, macOS는 Cmd+V).",
                ),
                SettingValue::Toggle(draft.features.auto_paste),
                cx,
            ))
            .child(self.setting_card(
                2,
                "feat-shell",
                t.pick(
                    "Shell History Integration",
                    "シェル履歴の連携",
                    "终端历史记录集成",
                    "셸 기록 연동",
                ),
                t.pick(
                    "Index recent commands from ~/.bash_history, ~/.zsh_history, and fish_history.",
                    "~/.bash_history、~/.zsh_history、fish_history から最近のコマンドを読み込みます。",
                    "从 ~/.bash_history、~/.zsh_history 和 fish_history 索引最近执行过的命令。",
                    "~/.bash_history, ~/.zsh_history, fish_history에서 최근 명령어를 불러옵니다.",
                ),
                SettingValue::Toggle(draft.features.shell_history),
                cx,
            ))
            .child(self.setting_card(
                3,
                "feat-files",
                t.pick(
                    "Recent Files Browser",
                    "最近のファイル一覧",
                    "最近文件浏览",
                    "최근 파일 탐색",
                ),
                t.pick(
                    "Show recently modified files from Downloads, Desktop, and Pictures.",
                    "Downloads・Desktop・Pictures で最近更新されたファイルを表示します。",
                    "显示 Downloads、Desktop 和 Pictures 中最近修改的文件。",
                    "Downloads, Desktop, Pictures에서 최근 수정된 파일을 표시합니다.",
                ),
                SettingValue::Toggle(draft.features.recent_files),
                cx,
            ))
            .child(self.setting_card(
                4,
                "feat-color",
                t.pick(
                    "Screen Color Picker",
                    "画面カラーピッカー",
                    "屏幕取色器",
                    "화면 색상 추출기",
                ),
                t.pick(
                    "Sample screen colors and convert between HEX, RGB, HSL, and OKLCH.",
                    "画面の色を取得し、HEX・RGB・HSL・OKLCH の形式に変換して貼れます。",
                    "拾取屏幕颜色并在 HEX、RGB、HSL 和 OKLCH 之间转换。",
                    "화면의 색상을 추출해 HEX, RGB, HSL, OKLCH 형식으로 변환합니다.",
                ),
                SettingValue::Toggle(draft.features.color_picker),
                cx,
            ))
            .child(self.setting_card(
                5,
                "feat-imgedit",
                t.pick(
                    "Inline Image Editor",
                    "アプリ内画像エディター",
                    "内置图片编辑器",
                    "내장 이미지 편집기",
                ),
                t.pick(
                    "Crop, highlight, mosaic-redact, and resize copied images directly inside kopipe (Ctrl+E).",
                    "コピーした画像を kopipe の中で切り抜き・ハイライト・モザイク・サイズ変更できます（Ctrl+E）。",
                    "在 kopipe 内直接裁剪、高亮、打码并调整所复制图片的尺寸（Ctrl+E）。",
                    "복사한 이미지를 kopipe 안에서 바로 자르기, 강조, 모자이크, 크기 조절할 수 있습니다(Ctrl+E).",
                ),
                SettingValue::Toggle(draft.features.image_editor),
                cx,
            ))
            .child(self.setting_card(
                6,
                "feat-links",
                t.pick(
                    "Look Up Copied Links",
                    "リンク先の情報を自動で取得",
                    "自动获取链接信息",
                    "링크 정보 자동으로 가져오기",
                ),
                t.pick(
                    "Read the title, description, and picture of a copied link for the list and search. Local addresses and links for signing in or unsubscribing stay unopened.",
                    "コピーしたリンクのタイトル・説明・画像を取得し、一覧と検索に使います。社内や自宅のアドレスと、ログインや配信停止などのリンクは開きません。",
                    "获取所复制链接的标题、说明和图片，用于列表和搜索。不会打开本地地址以及登录、退订等链接。",
                    "복사한 링크의 제목, 설명, 이미지를 가져와 목록과 검색에 사용합니다. 내부 주소와 로그인·수신 거부 링크는 열지 않습니다.",
                ),
                SettingValue::Toggle(draft.features.link_prefetch),
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_privacy_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        let pw_label = match draft.privacy.password_manager_policy {
            PasswordManagerPolicy::Skip => t.pick(
                "Skip completely",
                "記録しない",
                "完全跳过",
                "완전히 건너뛰기",
            ),
            PasswordManagerPolicy::Quarantine => t.pick(
                "Quarantine in Secrets",
                "シークレットへ隔離",
                "隔离到密钥中",
                "시크릿에 격리",
            ),
        };
        let ttl_label = if draft.privacy.secret_ttl_hours == 0 {
            t.pick("Never expire", "期限なし", "永不过期", "만료 없음").to_string()
        } else {
            let hours = draft.privacy.secret_ttl_hours;
            match t.0 {
                kopipe_core::UiLanguage::En => format!("Expire after {hours} hours"),
                kopipe_core::UiLanguage::Ja => format!("{hours} 時間後に期限切れ"),
                kopipe_core::UiLanguage::Zh => format!("{hours} 小时后过期"),
                kopipe_core::UiLanguage::Ko => format!("{hours}시간 후 만료"),
            }
        };
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "priv-secret-detect",
                t.pick(
                    "Auto-Quarantine Secrets (API Keys & Tokens)",
                    "API キー・トークンの自動隔離",
                    "自动隔离密钥（API 密钥与令牌）",
                    "시크릿 자동 격리 (API 키 및 토큰)",
                ),
                t.pick(
                    "Detect sk-, ghp_, AKIA, JWT, PEM private keys, and env secrets and isolate them in the Keyring tab.",
                    "sk-・ghp_・AKIA・JWT・PEM 秘密鍵・環境変数の機密値を検出し、シークレットタブへ分けて保管します。",
                    "检测 sk-、ghp_、AKIA、JWT、PEM 私钥和环境变量密钥，并隔离到密钥标签页。",
                    "sk-, ghp_, AKIA, JWT, PEM 개인 키와 환경 변수 시크릿을 감지해 시크릿 탭에 격리합니다.",
                ),
                SettingValue::Toggle(draft.privacy.secret_detection),
                cx,
            ))
            .child(self.setting_card(
                1,
                "priv-pw-mgr",
                t.pick(
                    "Password Manager Copies (1Password, Bitwarden, KeePassXC)",
                    "パスワード管理アプリからのコピー（1Password・Bitwarden・KeePassXC）",
                    "密码管理器复制内容（1Password、Bitwarden、KeePassXC）",
                    "비밀번호 관리자 복사 항목 (1Password, Bitwarden, KeePassXC)",
                ),
                t.pick(
                    "Choose whether copies from password managers are ignored completely or isolated in the Secrets Vault.",
                    "パスワード管理アプリからコピーした内容を記録しないか、シークレットへ隔離するかを選びます。",
                    "选择将来自密码管理器的复制内容完全忽略，还是隔离保存到密钥保险库。",
                    "비밀번호 관리자에서 복사한 내용을 완전히 무시할지, 시크릿에 격리할지 선택합니다.",
                ),
                SettingValue::Choice(pw_label.to_string()),
                cx,
            ))
            .child(self.setting_card(
                2,
                "priv-secret-ttl",
                t.pick(
                    "Secret Auto-Expiration TTL",
                    "シークレットの有効期限",
                    "密钥自动过期时间",
                    "시크릿 자동 만료 시간",
                ),
                t.pick(
                    "Unpinned secrets are automatically deleted after this duration. Pinned secrets never expire.",
                    "ピン留めしていないシークレットは、この時間が過ぎると自動で削除されます。ピン留めした項目は期限切れになりません。",
                    "未置顶的密钥会在达到此时长后自动删除；已置顶的密钥永不过期。",
                    "고정하지 않은 시크릿은 이 시간이 지나면 자동으로 삭제됩니다. 고정한 항목은 만료되지 않습니다.",
                ),
                SettingValue::Choice(ttl_label),
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_agent_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let t = self.l10n();
        let policy_label = match draft.mcp.secret_access_policy {
            SecretAccessPolicy::Ask => t.pick(
                "Ask every time (Popup)",
                "毎回確認する（ポップアップ）",
                "每次询问（弹窗）",
                "매번 묻기 (팝업)",
            ),
            SecretAccessPolicy::AllowSession => t.pick(
                "Allow for session",
                "セッション中は許可",
                "本次会话允许",
                "세션 동안 허용",
            ),
            SecretAccessPolicy::Deny => t.pick(
                "Always deny",
                "常に拒否",
                "始终拒绝",
                "항상 거부",
            ),
        };
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "mcp-secret-policy",
                t.pick(
                    "Agent Secret Access Permission",
                    "エージェントのシークレット利用許可",
                    "AI 助手密钥访问权限",
                    "에이전트 시크릿 접근 권한",
                ),
                t.pick(
                    "Controls what happens when an AI agent requests a secret via `secret_get` or `kopipe secret exec`. All attempts are audit-logged.",
                    "AI エージェントが `secret_get` や `kopipe secret exec` でシークレットを要求したときの動作を選びます。要求はすべて監査ログに記録されます。",
                    "控制 AI 助手通过 `secret_get` 或 `kopipe secret exec` 请求密钥时的处理方式。所有请求都会记录到审计日志。",
                    "AI 에이전트가 `secret_get` 또는 `kopipe secret exec`로 시크릿을 요청할 때의 동작을 설정합니다. 모든 시도는 감사 로그에 기록됩니다.",
                ),
                SettingValue::Choice(policy_label.to_string()),
                cx,
            ))
            .child(self.setting_card(
                1,
                "mcp-readonly",
                t.pick(
                    "MCP Default Read-Only Mode",
                    "MCP の既定を読み取り専用にする",
                    "MCP 默认只读模式",
                    "MCP 기본 읽기 전용 모드",
                ),
                t.pick(
                    "Disable write tools (clipboard_write, snippet_save, snippet_delete, clipboard_pin) when running `kopipe mcp`.",
                    "`kopipe mcp` の実行時に書き込みツール（clipboard_write・snippet_save・snippet_delete・clipboard_pin）を無効にします。",
                    "运行 `kopipe mcp` 时禁用写入工具（clipboard_write、snippet_save、snippet_delete、clipboard_pin）。",
                    "`kopipe mcp` 실행 시 쓰기 도구(clipboard_write, snippet_save, snippet_delete, clipboard_pin)를 비활성화합니다.",
                ),
                SettingValue::Toggle(draft.mcp.default_read_only),
                cx,
            ))
            .child(self.setting_card(
                2,
                "agent-cap-enabled",
                t.pick(
                    "Auto-Capture Agent Prompts & Responses",
                    "エージェントのプロンプトと応答を自動記録",
                    "自动记录 AI 助手提示词与回复",
                    "에이전트 프롬프트 및 응답 자동 기록",
                ),
                t.pick(
                    "Automatically record prompts and AI agent replies into kopipe history via `kopipe hook`.",
                    "`kopipe hook` 経由でプロンプトと AI エージェントの応答を kopipe の履歴へ自動で記録します。",
                    "通过 `kopipe hook` 自动将提示词和 AI 助手回复记录到 kopipe 历史。",
                    "`kopipe hook`를 통해 프롬프트와 AI 에이전트 응답을 kopipe 기록에 자동으로 저장합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.enabled),
                cx,
            ))
            .child(self.setting_card(
                3,
                "agent-cap-copy-resp",
                t.pick(
                    "Auto-Copy Agent Responses to Clipboard",
                    "エージェントの応答をクリップボードへ自動コピー",
                    "自动将 AI 助手回复复制到剪贴板",
                    "에이전트 응답을 클립보드에 자동 복사",
                ),
                t.pick(
                    "Copy the agent's latest reply directly to the live OS clipboard so you can paste it immediately.",
                    "エージェントの最新の応答を OS のクリップボードへ自動でコピーし、すぐ貼り付けられるようにします。",
                    "将 AI 助手的最新回复直接复制到系统剪贴板，方便立即粘贴。",
                    "에이전트의 최신 응답을 바로 붙여넣을 수 있도록 OS 클립보드에 자동으로 복사합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_response_to_clipboard),
                cx,
            ))
            .child(self.setting_card(
                4,
                "agent-cap-copy-prompt",
                t.pick(
                    "Auto-Copy Prompts to Clipboard",
                    "プロンプトをクリップボードへ自動コピー",
                    "自动将提示词复制到剪贴板",
                    "프롬프트를 클립보드에 자동 복사",
                ),
                t.pick(
                    "Also copy your submitted prompts to the live OS clipboard (when off, prompts are still saved in kopipe history).",
                    "送信したプロンプトも OS のクリップボードへコピーします（オフでも kopipe の履歴には保存されます）。",
                    "也将提交的提示词复制到系统剪贴板（关闭时仍会保存在 kopipe 历史中）。",
                    "입력한 프롬프트도 OS 클립보드에 복사합니다(꺼도 kopipe 기록에는 저장됩니다).",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_prompt_to_clipboard),
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
                            .child(icons::icon_glyph(icons::ROBOT, rgb(palette.accent)))
                            .child(t.pick(
                                "CONNECTING AI CODING AGENTS",
                                "AI コーディングエージェントとの連携",
                                "连接 AI 编程助手",
                                "AI 코딩 에이전트 연결",
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!(
                                "{}:  npx skills add Kairi/kopipe",
                                t.pick(
                                    "CLI + Skill (zero token overhead)",
                                    "CLI + Skill（トークン消費なし）",
                                    "CLI + Skill（无额外令牌开销）",
                                    "CLI + Skill (토큰 오버헤드 없음)",
                                )
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!("{}   kopipe mcp --bundle-only install --target all",
                                t.pick("MCP for shared bundles", "共有バンドル専用 MCP", "仅共享上下文包的 MCP", "공유 번들 전용 MCP"))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!(
                                "{}:  kopipe secret audit",
                                t.pick("Audit log", "監査ログ", "审计日志", "감사 로그")
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_settings_history_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        let action_label = match draft.paste.default_action {
            DefaultPasteAction::Paste => t.pick(
                "Paste into active window",
                "直前のウィンドウに貼り付け",
                "粘贴到当前窗口",
                "활성 창에 붙여넣기",
            ),
            DefaultPasteAction::CopyOnly => t.pick(
                "Copy to clipboard only",
                "クリップボードにコピーのみ",
                "仅复制到剪贴板",
                "클립보드에 복사만",
            ),
        };
        let max_items = draft.history.max_history_items;
        let max_items_label = match t.0 {
            kopipe_core::UiLanguage::En => format!("{max_items} items"),
            kopipe_core::UiLanguage::Ja => format!("{max_items} 件"),
            kopipe_core::UiLanguage::Zh => format!("{max_items} 条"),
            kopipe_core::UiLanguage::Ko => format!("{max_items}개"),
        };
        let retention_days = draft.history.retention_days;
        let retention_label = match t.0 {
            kopipe_core::UiLanguage::En => format!("{retention_days} days"),
            kopipe_core::UiLanguage::Ja => format!("{retention_days} 日"),
            kopipe_core::UiLanguage::Zh => format!("{retention_days} 天"),
            kopipe_core::UiLanguage::Ko => format!("{retention_days}일"),
        };
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "paste-default-action",
                t.pick(
                    "Default Enter Key Action",
                    "Enter キーの既定動作",
                    "Enter 键默认行为",
                    "Enter 키 기본 동작",
                ),
                t.pick(
                    "Choose whether pressing Enter immediately pastes into your previous app or only copies to clipboard.",
                    "Enter を押したとき直前のアプリへすぐ貼り付けるか、クリップボードにコピーするだけにするかを選びます。",
                    "选择按 Enter 时是立即粘贴到之前的应用程序，还是仅复制到剪贴板。",
                    "Enter를 눌렀을 때 이전 앱에 바로 붙여넣을지, 클립보드에 복사만 할지 선택합니다.",
                ),
                SettingValue::Choice(action_label.to_string()),
                cx,
            ))
            .child(self.setting_card(
                1,
                "hist-max-items",
                t.pick(
                    "Maximum History Items",
                    "履歴の最大保存件数",
                    "最大历史记录数",
                    "최대 기록 수",
                ),
                t.pick(
                    "Move older unpinned clips to Bin. This limit does not affect notes in Later.",
                    "上限を超えた、ピン留めしていない履歴をゴミ箱へ移します。「後で貼る」の文章は対象外です。",
                    "将超出上限的未置顶记录移至回收站。不影响「稍后粘贴」中的内容。",
                    "한도를 넘은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글에는 적용되지 않습니다.",
                ),
                SettingValue::Choice(max_items_label),
                cx,
            ))
            .child(self.setting_card(
                2,
                "hist-retention",
                t.pick(
                    "History Retention Period",
                    "履歴の保持期間",
                    "历史保留期限",
                    "기록 보관 기간",
                ),
                t.pick(
                    "Move unpinned clips to Bin after this many days of inactivity. Notes in Later are kept.",
                    "ピン留めせず、指定した日数使わなかった履歴をゴミ箱へ移します。「後で貼る」の文章は残ります。",
                    "在指定天数未使用后，将未置顶记录移至回收站。「稍后粘贴」中的内容会保留。",
                    "지정한 일수 동안 사용하지 않은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글은 유지됩니다.",
                ),
                SettingValue::Choice(retention_label),
                cx,
            ))
            .child(self.setting_card(
                3,
                "hist-export-dir",
                t.pick(
                    "Default File Export Folder",
                    "ファイル保存先の既定フォルダー",
                    "默认文件导出文件夹",
                    "기본 파일 저장 폴더",
                ),
                t.pick(
                    "Where Save to File (Ctrl+Shift+S) and kopipe export write files (custom path via: kopipe config set ui.export_dir <path>).",
                    "ファイル保存（Ctrl+Shift+S）や kopipe export の出力先です（任意のパスは kopipe config set ui.export_dir <path> で指定できます）。",
                    "保存为文件（Ctrl+Shift+S）与 kopipe export 的输出目录（自定义路径请运行 kopipe config set ui.export_dir <path>）。",
                    "파일 저장(Ctrl+Shift+S)과 kopipe export의 저장 경로입니다(사용자 지정 경로: kopipe config set ui.export_dir <path>).",
                ),
                SettingValue::Choice(draft.ui.export_dir.clone()),
                cx,
            ))
            .into_any_element()
    }
}
