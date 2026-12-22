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

fn cycle_usize(current: usize, choices: &[usize]) -> usize {
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    choices[(idx + 1) % choices.len()]
}

fn cycle_u64(current: u64, choices: &[u64]) -> u64 {
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    choices[(idx + 1) % choices.len()]
}

fn setting_toggle_card(
    id: impl Into<ElementId>,
    title: &str,
    description: &str,
    enabled: bool,
    focused: bool,
    t: crate::i18n::L10n,
    surface_bg: Rgba,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
    let (pill_bg, pill_fg, pill_text) = if enabled {
        (rgb(palette.accent), rgb(palette.background), t.enabled_label())
    } else {
        (rgb(palette.background), rgb(palette.muted), t.off_label())
    };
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
        .bg(if focused { hover_bg } else { surface_bg })
        .border_1()
        .border_color(if focused {
            rgb(palette.accent)
        } else {
            rgb(palette.border)
        })
        .hover(move |s| s.bg(hover_bg))
        .cursor_pointer()
        .on_click(cx.listener(on_click))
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
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(description.to_string()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .gap_1()
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(pill_bg)
                .border_1()
                .border_color(if enabled {
                    rgb(palette.accent)
                } else {
                    rgb(palette.border)
                })
                .text_color(pill_fg)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(icons::icon_glyph(
                    if enabled {
                        icons::TOGGLE_ON
                    } else {
                        icons::TOGGLE_OFF
                    },
                    pill_fg,
                ))
                .child(pill_text),
        )
}

fn setting_choice_card(
    id: impl Into<ElementId>,
    title: &str,
    description: &str,
    value_label: String,
    focused: bool,
    surface_bg: Rgba,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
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
        .bg(if focused { hover_bg } else { surface_bg })
        .border_1()
        .border_color(if focused {
            rgb(palette.accent)
        } else {
            rgb(palette.border)
        })
        .hover(move |s| s.bg(hover_bg))
        .cursor_pointer()
        .on_click(cx.listener(on_click))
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
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(description.to_string()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(rgb(palette.background))
                .border_1()
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.accent))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(value_label)
                .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent))),
        )
}

impl KopipeWindow {
    fn settings_item_count(&self) -> usize {
        match self.settings_section {
            SettingsSection::Appearance => 5,
            SettingsSection::TabsAndLayout => 2,
            SettingsSection::Features => 6,
            SettingsSection::PrivacyAndSecrets => 3,
            SettingsSection::AgentAndMcp => 5,
            SettingsSection::HistoryAndPaste => 4,
        }
    }

    pub(crate) fn settings_select_section(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(&sec) = SettingsSection::ALL.get(idx) {
            self.settings_section = sec;
            self.settings_focus_idx = 0;
            cx.notify();
        }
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
        self.settings_section = SettingsSection::ALL[next];
        self.settings_focus_idx = 0;
        cx.notify();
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
        cx.notify();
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
                self.settings_status = None;
                cx.notify();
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
                self.set_draft_window_size(nw, nh, window, cx);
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
                self.settings_status = None;
                cx.notify();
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
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::TabsAndLayout, 0) => {
                self.settings_draft.ui.position =
                    match self.settings_draft.ui.position.to_ascii_lowercase().as_str() {
                        "cursor" => "mouse".to_string(),
                        "mouse" => "center".to_string(),
                        _ => "cursor".to_string(),
                    };
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::TabsAndLayout, 1) => {
                self.settings_draft.ui.compact_mode = !self.settings_draft.ui.compact_mode;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 0) => {
                self.settings_draft.features.romaji_search =
                    !self.settings_draft.features.romaji_search;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 1) => {
                self.settings_draft.features.auto_paste = !self.settings_draft.features.auto_paste;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 2) => {
                self.settings_draft.features.shell_history =
                    !self.settings_draft.features.shell_history;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 3) => {
                self.settings_draft.features.recent_files =
                    !self.settings_draft.features.recent_files;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 4) => {
                self.settings_draft.features.color_picker =
                    !self.settings_draft.features.color_picker;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::Features, 5) => {
                self.settings_draft.features.image_editor =
                    !self.settings_draft.features.image_editor;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::PrivacyAndSecrets, 0) => {
                self.settings_draft.privacy.secret_detection =
                    !self.settings_draft.privacy.secret_detection;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::PrivacyAndSecrets, 1) => {
                self.settings_draft.privacy.password_manager_policy =
                    self.settings_draft.privacy.password_manager_policy.next();
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::PrivacyAndSecrets, 2) => {
                self.settings_draft.privacy.secret_ttl_hours = cycle_u64(
                    self.settings_draft.privacy.secret_ttl_hours,
                    &[1, 6, 24, 168, 0],
                );
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::AgentAndMcp, 0) => {
                self.settings_draft.mcp.secret_access_policy =
                    self.settings_draft.mcp.secret_access_policy.next();
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::AgentAndMcp, 1) => {
                self.settings_draft.mcp.default_read_only =
                    !self.settings_draft.mcp.default_read_only;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::AgentAndMcp, 2) => {
                self.settings_draft.agent_capture.enabled =
                    !self.settings_draft.agent_capture.enabled;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::AgentAndMcp, 3) => {
                self.settings_draft.agent_capture.copy_response_to_clipboard =
                    !self.settings_draft.agent_capture.copy_response_to_clipboard;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::AgentAndMcp, 4) => {
                self.settings_draft.agent_capture.copy_prompt_to_clipboard =
                    !self.settings_draft.agent_capture.copy_prompt_to_clipboard;
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::HistoryAndPaste, 0) => {
                self.settings_draft.paste.default_action =
                    self.settings_draft.paste.default_action.next();
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::HistoryAndPaste, 1) => {
                self.settings_draft.history.max_history_items = cycle_usize(
                    self.settings_draft.history.max_history_items,
                    &[500, 1000, 2500, 5000],
                );
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::HistoryAndPaste, 2) => {
                self.settings_draft.history.retention_days = cycle_u64(
                    self.settings_draft.history.retention_days,
                    &[7, 30, 90, 365],
                );
                self.settings_status = None;
                cx.notify();
            }
            (SettingsSection::HistoryAndPaste, 3) => {
                self.settings_draft.ui.export_dir = match self.settings_draft.ui.export_dir.as_str()
                {
                    "~/Downloads" => "~/Desktop".to_string(),
                    "~/Desktop" => "~/Documents".to_string(),
                    "~/Documents" => "~/Pictures".to_string(),
                    _ => "~/Downloads".to_string(),
                };
                self.settings_status = None;
                cx.notify();
            }
            _ => {}
        }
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

    pub(crate) fn set_draft_window_size(
        &mut self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let w = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        let h = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        self.settings_draft.ui.width = w;
        self.settings_draft.ui.height = h;
        self.settings_status = None;
        self.set_preview_window_size(w, h, window, cx);
    }

    fn settings_section_modified(&self, sec: SettingsSection) -> bool {
        let d = &self.settings_draft;
        let c = &self.config;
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
        match backend::save_and_reload_config(&self.settings_draft) {
            Ok(()) => {
                self.apply_config(self.settings_draft.clone(), window, cx);
                self.settings_status = None;
                self.show_toast("Settings saved", cx);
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
        let has_changes = self.settings_draft != self.config;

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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.settings_section = sec;
                                        this.settings_focus_idx = 0;
                                        cx.notify();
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
                    // Right detail scroll pane (strictly bounded so it scrolls instead of overflowing)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("settings-detail-scroll")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .pr_2()
                                    .child(
                                        div()
                                            .v_flex()
                                            .w_full()
                                            .gap_2p5()
                                            .pb_2()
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
                                                                icons::settings_section_icon(
                                                                    section,
                                                                ),
                                                                rgb(palette.accent),
                                                            ))
                                                            .child(t.settings_section_label(
                                                                section as usize,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(
                                                                t.settings_section_subtitle(
                                                                    section as usize,
                                                                ),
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
                                            .child(body_content),
                                    ),
                            ),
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
                                    .child("Open config.toml"),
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
                                    .on_click(cx.listener(|this, _, window, cx| {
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
                                            window,
                                            cx,
                                        );
                                        this.settings_draft = defaults;
                                        this.settings_status = Some(
                                            "Defaults loaded — click Save & Apply".to_string(),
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
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;
        let current_lang = draft.ui.language.trim().to_ascii_lowercase();
        let lang_options: [(&str, &str); 5] = [
            ("auto", "Auto (OS)"),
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
            (13.0, "13px Small"),
            (14.0, "14px Compact"),
            (16.0, "16px Default"),
            (18.0, "18px Large"),
            (20.0, "20px XL"),
        ];
        let window_size_presets: [(f32, f32, &str); 4] = [
            (820.0, 540.0, "Compact (820×540)"),
            (1060.0, 680.0, "Standard (1060×680)"),
            (1260.0, 780.0, "Wide (1260×780)"),
            (1440.0, 880.0, "Large (1440×880)"),
        ];
        let opacity_steps: [(f32, &str); 5] = [
            (1.00, "100% Solid"),
            (0.90, "90% Subtle"),
            (0.80, "80% Glass"),
            (0.70, "70% Frosted"),
            (0.60, "60% Clear"),
        ];

        div()
            .flex_shrink_0()
            .v_flex()
            .w_full()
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
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.set_draft_window_size(w, h, window, cx);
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
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let w = this.settings_draft.ui.clamped_width() - 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, window, cx);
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
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let w = this.settings_draft.ui.clamped_width() + 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, window, cx);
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
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h = this.settings_draft.ui.clamped_height() - 60.0;
                                                this.set_draft_window_size(w, h, window, cx);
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
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h = this.settings_draft.ui.clamped_height() + 60.0;
                                                this.set_draft_window_size(w, h, window, cx);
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
                                        "Window Translucency ({}%)",
                                        (current_opacity * 100.0).round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child("Adjust background opacity (pairs with Hyprland Wayland blur). Preview updates live!"),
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
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.muted))
                    .child("COLOR THEME PRESET (LIVE PREVIEW)"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .children(THEME_PRESETS.iter().copied().enumerate().map(
                        |(ti, (id, label))| {
                            let active = current_preset == id
                                || (id == "auto" && current_preset == "omarchy");
                            let sample = ThemePalette::resolve_with_preset(
                                id,
                                kopipe_platform::load_platform_theme(),
                            );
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
            "center" => "Center",
            "mouse" => "At Mouse",
            _ => "At Caret / Cursor",
        };
        div()
            .flex_shrink_0()
            .v_flex()
            .w_full()
            .gap_2()
            .child(setting_choice_card(
                "layout-position",
                "Popup Position",
                "Anchor kopipe to the corner closest to your active caret or pointer (automatically flipping bottom-to-top near the bottom edge), or center on screen.",
                pos_label.to_string(),
                self.settings_focus_idx == 0,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.ui.position =
                        match this.settings_draft.ui.position.to_ascii_lowercase().as_str() {
                            "cursor" => "mouse".to_string(),
                            "mouse" => "center".to_string(),
                            _ => "cursor".to_string(),
                        };
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "layout-compact",
                "Compact Mode (Single-Pane List)",
                "Hide the right preview pane by default for a tighter list view (toggle anytime with Ctrl+/).",
                draft.ui.compact_mode,
                self.settings_focus_idx == 1,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.ui.compact_mode = !this.settings_draft.ui.compact_mode;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .pt_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.muted))
                    .child("VISIBLE TABS — CLICK TO TOGGLE, USE ↑ / ↓ TO REORDER"),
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
                        .child("HIDDEN TABS — CLICK TO ENABLE"),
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
        let palette = &self.palette;
        let t = self.l10n();
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        div()
            .flex_shrink_0()
            .w_full()
            .v_flex()
            .gap_2()
            .child(setting_toggle_card(
                "feat-romaji",
                "CJK Romanized Search (JP / ZH / KO)",
                "Match Japanese Kanji/Kana (kensaku), Chinese Pinyin (zhongwen / zw), and Korean Hangul (hangugeo) with IME off.",
                draft.features.romaji_search,
                self.settings_focus_idx == 0,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.romaji_search =
                        !this.settings_draft.features.romaji_search;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "feat-autopaste",
                "Smart Auto-Paste",
                "Automatically paste into the previously focused window (Ctrl+Shift+V for terminals, Ctrl+V for GUI apps, Cmd+V on macOS).",
                draft.features.auto_paste,
                self.settings_focus_idx == 1,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.auto_paste =
                        !this.settings_draft.features.auto_paste;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "feat-shell",
                "Shell History Integration",
                "Index recent commands from ~/.bash_history, ~/.zsh_history, and fish_history.",
                draft.features.shell_history,
                self.settings_focus_idx == 2,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.shell_history =
                        !this.settings_draft.features.shell_history;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "feat-files",
                "Recent Files Browser",
                "Show recently modified files from Downloads, Desktop, and Pictures.",
                draft.features.recent_files,
                self.settings_focus_idx == 3,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.recent_files =
                        !this.settings_draft.features.recent_files;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "feat-color",
                "Screen Color Picker",
                "Sample screen colors and convert between HEX, RGB, HSL, and OKLCH.",
                draft.features.color_picker,
                self.settings_focus_idx == 4,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.color_picker =
                        !this.settings_draft.features.color_picker;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "feat-imgedit",
                "Inline Image Editor",
                "Crop, highlight, mosaic-redact, and resize copied images directly inside kopipe (Ctrl+E).",
                draft.features.image_editor,
                self.settings_focus_idx == 5,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.features.image_editor =
                        !this.settings_draft.features.image_editor;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_privacy_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let pw_label = match draft.privacy.password_manager_policy {
            PasswordManagerPolicy::Skip => "Skip completely",
            PasswordManagerPolicy::Quarantine => "Quarantine in Secrets",
        };
        let ttl_label = if draft.privacy.secret_ttl_hours == 0 {
            "Never expire".to_string()
        } else {
            format!("Expire after {} hours", draft.privacy.secret_ttl_hours)
        };
        div()
            .flex_shrink_0()
            .w_full()
            .v_flex()
            .gap_2()
            .child(setting_toggle_card(
                "priv-secret-detect",
                "Auto-Quarantine Secrets (API Keys & Tokens)",
                "Detect sk-, ghp_, AKIA, JWT, PEM private keys, and env secrets and isolate them in the Secrets tab.",
                draft.privacy.secret_detection,
                self.settings_focus_idx == 0,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.privacy.secret_detection =
                        !this.settings_draft.privacy.secret_detection;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_choice_card(
                "priv-pw-mgr",
                "Password Manager Copies (1Password, Bitwarden, KeePassXC)",
                "Choose whether copies from password managers are ignored completely or isolated in the Secrets Vault.",
                pw_label.to_string(),
                self.settings_focus_idx == 1,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.privacy.password_manager_policy =
                        this.settings_draft.privacy.password_manager_policy.next();
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_choice_card(
                "priv-secret-ttl",
                "Secret Auto-Expiration TTL",
                "Unpinned secrets are automatically deleted after this duration. Pinned secrets never expire.",
                ttl_label,
                self.settings_focus_idx == 2,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.privacy.secret_ttl_hours = cycle_u64(
                        this.settings_draft.privacy.secret_ttl_hours,
                        &[1, 6, 24, 168, 0],
                    );
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_agent_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let policy_label = match draft.mcp.secret_access_policy {
            SecretAccessPolicy::Ask => "Ask every time (Popup)",
            SecretAccessPolicy::AllowSession => "Allow for session",
            SecretAccessPolicy::Deny => "Always deny",
        };
        div()
            .flex_shrink_0()
            .w_full()
            .v_flex()
            .gap_2()
            .child(setting_choice_card(
                "mcp-secret-policy",
                "Agent Secret Access Permission",
                "Controls what happens when an AI agent requests a secret via `secret_get` or `kopipe secret exec`. All attempts are audit-logged.",
                policy_label.to_string(),
                self.settings_focus_idx == 0,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.mcp.secret_access_policy =
                        this.settings_draft.mcp.secret_access_policy.next();
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "mcp-readonly",
                "MCP Default Read-Only Mode",
                "Disable write tools (clipboard_write, snippet_save, snippet_delete, clipboard_pin) when running `kopipe mcp`.",
                draft.mcp.default_read_only,
                self.settings_focus_idx == 1,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.mcp.default_read_only =
                        !this.settings_draft.mcp.default_read_only;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "agent-cap-enabled",
                "Auto-Capture Agent Prompts & Responses",
                "Automatically record prompts and AI agent replies into kopipe history via `kopipe hook`.",
                draft.agent_capture.enabled,
                self.settings_focus_idx == 2,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.agent_capture.enabled =
                        !this.settings_draft.agent_capture.enabled;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "agent-cap-copy-resp",
                "Auto-Copy Agent Responses to Clipboard",
                "Copy the agent's latest reply directly to the live OS clipboard so you can paste it immediately.",
                draft.agent_capture.copy_response_to_clipboard,
                self.settings_focus_idx == 3,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.agent_capture.copy_response_to_clipboard =
                        !this.settings_draft.agent_capture.copy_response_to_clipboard;
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_toggle_card(
                "agent-cap-copy-prompt",
                "Auto-Copy Prompts to Clipboard",
                "Also copy your submitted prompts to the live OS clipboard (when off, prompts are still saved in kopipe history).",
                draft.agent_capture.copy_prompt_to_clipboard,
                self.settings_focus_idx == 4,
                t,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.agent_capture.copy_prompt_to_clipboard =
                        !this.settings_draft.agent_capture.copy_prompt_to_clipboard;
                    this.settings_status = None;
                    cx.notify();
                },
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
                            .child("CONNECTING AI CODING AGENTS"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child("CLI + Skill (zero token overhead):  npx skills add Kairi/kopipe"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!("{}   kopipe mcp --bundle-only install --target all",
                                self.l10n().pick("MCP for shared bundles", "共有バンドル専用 MCP", "仅共享上下文包的 MCP", "공유 번들 전용 MCP"))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child("Audit log:  kopipe secret audit"),
                    ),
            )
            .into_any_element()
    }

    fn render_settings_history_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let action_label = match draft.paste.default_action {
            DefaultPasteAction::Paste => "Paste into active window",
            DefaultPasteAction::CopyOnly => "Copy to clipboard only",
        };
        div()
            .flex_shrink_0()
            .w_full()
            .v_flex()
            .gap_2()
            .child(setting_choice_card(
                "paste-default-action",
                "Default Enter Key Action",
                "Choose whether pressing Enter immediately pastes into your previous app or only copies to clipboard.",
                action_label.to_string(),
                self.settings_focus_idx == 0,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.paste.default_action =
                        this.settings_draft.paste.default_action.next();
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_choice_card(
                "hist-max-items",
                "Maximum History Items",
                "Older unpinned clipboard items beyond this limit are automatically pruned.",
                format!("{} items", draft.history.max_history_items),
                self.settings_focus_idx == 1,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.history.max_history_items = cycle_usize(
                        this.settings_draft.history.max_history_items,
                        &[500, 1000, 2500, 5000],
                    );
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_choice_card(
                "hist-retention",
                "History Retention Period",
                "Unpinned items older than this number of days are automatically cleaned up.",
                format!("{} days", draft.history.retention_days),
                self.settings_focus_idx == 2,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.history.retention_days = cycle_u64(
                        this.settings_draft.history.retention_days,
                        &[7, 30, 90, 365],
                    );
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .child(setting_choice_card(
                "hist-export-dir",
                "Default File Export Folder",
                "Where Save to File (Ctrl+Shift+S) and kopipe export write files (custom path via: kopipe config set ui.export_dir <path>).",
                draft.ui.export_dir.clone(),
                self.settings_focus_idx == 3,
                surf,
                palette,
                |this, _, _, cx| {
                    this.settings_draft.ui.export_dir = match this.settings_draft.ui.export_dir.as_str() {
                        "~/Downloads" => "~/Desktop".to_string(),
                        "~/Desktop" => "~/Documents".to_string(),
                        "~/Documents" => "~/Pictures".to_string(),
                        _ => "~/Downloads".to_string(),
                    };
                    this.settings_status = None;
                    cx.notify();
                },
                cx,
            ))
            .into_any_element()
    }
}
