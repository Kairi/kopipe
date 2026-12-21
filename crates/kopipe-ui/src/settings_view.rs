use crate::{KopipeWindow, backend};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{
    ALL_TAB_IDS, DefaultPasteAction, KopipeConfig, PasswordManagerPolicy, SecretAccessPolicy,
    THEME_PRESETS, ThemePalette,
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

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => "Choose a color theme preset and background translucency (blur/opacity).",
            Self::TabsAndLayout => "Choose which tabs appear, their order, and window layout.",
            Self::Features => "Turn individual kopipe capabilities on or off.",
            Self::PrivacyAndSecrets => "Control how API keys, tokens, and password managers are handled.",
            Self::AgentAndMcp => "Configure how AI coding agents access your clipboard and secrets.",
            Self::HistoryAndPaste => "Adjust history retention limits and default Enter behavior.",
        }
    }
}

fn cycle_usize(current: usize, choices: &[usize]) -> usize {
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    choices[(idx + 1) % choices.len()]
}

fn cycle_u64(current: u64, choices: &[u64]) -> u64 {
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    choices[(idx + 1) % choices.len()]
}

fn tab_display_label(id: &str) -> &'static str {
    match id {
        "all" => "All",
        "pinned" => "Pinned",
        "snippets" => "Snippets",
        "prompts" => "Prompts",
        "timeline" => "Timeline",
        "text" => "Text",
        "images" => "Images",
        "links" => "Links",
        "files" => "Files",
        "shell" => "Shell History",
        "colors" => "Colors",
        "secrets" => "Secrets Vault",
        "trash" => "Trash",
        _ => "Tab",
    }
}

fn tab_description(id: &str) -> &'static str {
    match id {
        "all" => "Unified timeline of all non-secret clipboard items",
        "pinned" => "Favorite items that never expire",
        "snippets" => "Reusable templates with {{variables}}",
        "prompts" => "Captured AI agent prompts & responses",
        "timeline" => "Unified chronological timeline of clipboard, prompts, and shell commands",
        "text" => "Plain text and code snippets",
        "images" => "Screenshots and copied images",
        "links" => "URLs and web links",
        "files" => "Recent files from Downloads, Desktop, and Pictures",
        "shell" => "Recent commands from bash, zsh, and fish",
        "colors" => "Sampled colors with HEX / RGB / HSL / OKLCH",
        "secrets" => "Isolated API keys and tokens (masked by default)",
        "trash" => "Soft-deleted history items (excluded from normal search)",
        _ => "",
    }
}

fn setting_toggle_card(
    id: impl Into<ElementId>,
    title: &str,
    description: &str,
    enabled: bool,
    surface_bg: Rgba,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
    let (pill_bg, pill_fg, pill_text) = if enabled {
        (rgb(palette.accent), rgb(palette.background), "Enabled")
    } else {
        (rgb(palette.background), rgb(palette.muted), "Off")
    };
    div()
        .id(id)
        .flex_shrink_0()
        .w_full()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(surface_bg)
        .border_1()
        .border_color(rgb(palette.border))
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
                .child(pill_text),
        )
}

fn setting_choice_card(
    id: impl Into<ElementId>,
    title: &str,
    description: &str,
    value_label: String,
    surface_bg: Rgba,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .w_full()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(surface_bg)
        .border_1()
        .border_color(rgb(palette.border))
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
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(rgb(palette.background))
                .border_1()
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.accent))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(format!("{value_label} ↻")),
        )
}

impl KopipeWindow {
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
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.foreground))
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
                            .w(px(195.0))
                            .h_full()
                            .gap_1()
                            .p_1p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .children(SettingsSection::ALL.iter().copied().map(|sec| {
                                let active = sec == section;
                                div()
                                    .id(("settings-nav", sec as usize))
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .bg(if active {
                                        self.selection_alpha()
                                    } else {
                                        rgba(0x00000000)
                                    })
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
                                        cx.notify();
                                    }))
                                    .child(t.settings_section_label(sec as usize))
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
                                                            .text_base()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(palette.foreground))
                                                            .child(t.settings_section_label(section as usize)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(section.subtitle()),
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
                                    .child("Open config.toml"),
                            )
                            .child(
                                div()
                                    .id("settings-reset")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.muted))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_draft = KopipeConfig::default();
                                        this.settings_status = Some(
                                            "Defaults loaded — click Save & Apply".to_string(),
                                        );
                                        cx.notify();
                                    }))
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
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(rgb(palette.muted))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_settings_discard_preview(cx);
                                    }))
                                    .child(format!("{} (Esc)", t.close())),
                            )
                            .child(
                                div()
                                    .id("settings-save")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(palette.accent))
                                    .text_color(rgb(palette.background))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match backend::save_and_reload_config(&this.settings_draft)
                                        {
                                            Ok(()) => {
                                                this.apply_config(this.settings_draft.clone());
                                                this.settings_status =
                                                    Some("Saved & applied!".to_string());
                                                this.show_toast("Settings saved", cx);
                                            }
                                            Err(err) => {
                                                this.settings_status =
                                                    Some(format!("Save failed: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    }))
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
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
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
                    .border_color(rgb(palette.border))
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
                                .border_1()
                                .border_color(if active {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.border)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings_draft.theme.preset = id_owned.clone();
                                    this.palette = ThemePalette::resolve_with_preset(
                                        &id_owned,
                                        kopipe_platform::load_platform_theme(),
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
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.accent))
                                            .text_color(rgb(palette.background))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Active"),
                                    )
                                })
                        },
                    )),
            )
            .into_any_element()
    }

    fn render_settings_tabs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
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
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .child(tab_display_label(tab_id)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(tab_description(tab_id)),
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
                                    .child("↑"),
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
                                    .child("↓"),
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
                                    .text_sm()
                                    .text_color(rgb(palette.muted))
                                    .child(tab_display_label(tab_id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(tab_description(tab_id)),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_settings_features_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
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
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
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
                            .child("MCP Server (Claude / Antigravity / Cursor / Codex):  kopipe mcp install --target all"),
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
