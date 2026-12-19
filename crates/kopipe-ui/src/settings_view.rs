use crate::{KopipeWindow, backend};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{ALL_TAB_IDS, KopipeConfig};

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
        "text" => "Text",
        "images" => "Images",
        "links" => "Links",
        "files" => "Files",
        "shell" => "Shell",
        "colors" => "Colors",
        "secrets" => "Secrets",
        _ => "Tab",
    }
}

fn toggle_pill(
    id: impl Into<ElementId>,
    label: &str,
    enabled: bool,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
    let (bg, fg, state_text) = if enabled {
        (rgb(palette.accent), rgb(palette.background), "ON")
    } else {
        (rgb(palette.surface), rgb(palette.muted), "OFF")
    };
    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2p5()
        .py_1p5()
        .rounded_md()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .cursor_pointer()
        .on_click(cx.listener(on_click))
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.foreground))
                .child(label.to_string()),
        )
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(bg)
                .text_color(fg)
                .text_xs()
                .child(state_text),
        )
}

fn cycle_pill(
    id: impl Into<ElementId>,
    label: &str,
    value: String,
    palette: &kopipe_core::ThemePalette,
    on_click: impl Fn(&mut KopipeWindow, &ClickEvent, &mut Window, &mut Context<KopipeWindow>) + 'static,
    cx: &mut Context<KopipeWindow>,
) -> impl IntoElement {
    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2p5()
        .py_1p5()
        .rounded_md()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .cursor_pointer()
        .on_click(cx.listener(on_click))
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.foreground))
                .child(label.to_string()),
        )
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded_sm()
                .bg(rgb(palette.background))
                .text_color(rgb(palette.accent))
                .text_xs()
                .child(value),
        )
}

impl KopipeWindow {
    pub(crate) fn render_settings_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let draft = &self.settings_draft;

        // Build ordered list: enabled tabs in draft order, then disabled tabs.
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
        let ttl_label = if draft.privacy.secret_ttl_hours == 0 {
            "Never".to_string()
        } else {
            format!("{}h", draft.privacy.secret_ttl_hours)
        };

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            // Settings header
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.foreground))
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(kopipe_core::default_config_path().display().to_string()),
                            ),
                    )
                    .when_some(self.settings_status.clone(), |el, msg| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.accent))
                                .child(msg),
                        )
                    }),
            )
            // Scrollable two-column body
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    // Left column: Tabs (Visibility & Order)
                    .child(
                        div()
                            .id("settings-tabs-col")
                            .v_flex()
                            .w(px(330.0))
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_1p5()
                            .p_2p5()
                            .rounded_lg()
                            .bg(rgb(palette.background))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.muted))
                                    .child("TABS (TOGGLE & REORDER)"),
                            )
                            .children(enabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                                let tab_for_toggle = tab_id.clone();
                                let tab_for_up = tab_id.clone();
                                let tab_for_down = tab_id.clone();
                                let can_up = idx > 0;
                                let can_down = idx + 1 < enabled_count;
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .child(
                                        div()
                                            .id(("tab-toggle-on", idx))
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .flex_1()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.settings_draft.ui.tabs.len() > 1 {
                                                    this.settings_draft.ui.tabs.retain(|t| {
                                                        !t.eq_ignore_ascii_case(&tab_for_toggle)
                                                    });
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(rgb(palette.accent))
                                                    .text_color(rgb(palette.background))
                                                    .text_xs()
                                                    .child("ON"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.foreground))
                                                    .child(tab_display_label(tab_id)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id(("tab-up", idx))
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(rgb(palette.background))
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
                                                                        t.eq_ignore_ascii_case(
                                                                            &tab_for_up,
                                                                        )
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
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(rgb(palette.background))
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
                                                                        t.eq_ignore_ascii_case(
                                                                            &tab_for_down,
                                                                        )
                                                                    })
                                                                    && pos + 1
                                                                        < this
                                                                            .settings_draft
                                                                            .ui
                                                                            .tabs
                                                                            .len()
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
                            .children(disabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                                let tab_for_enable = tab_id.clone();
                                div()
                                    .id(("tab-toggle-off", idx))
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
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
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.background))
                                            .text_color(rgb(palette.muted))
                                            .text_xs()
                                            .child("OFF"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(tab_display_label(tab_id)),
                                    )
                            })),
                    )
                    // Right column: Features, Privacy/MCP, History/Paste
                    .child(
                        div()
                            .id("settings-options-col")
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_2()
                            .p_2p5()
                            .rounded_lg()
                            .bg(rgb(palette.background))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.muted))
                                    .child("FEATURES"),
                            )
                            .child(toggle_pill(
                                "feat-romaji",
                                "Romaji → Japanese Search",
                                draft.features.romaji_search,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.romaji_search =
                                        !this.settings_draft.features.romaji_search;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "feat-autopaste",
                                "Smart Auto-Paste",
                                draft.features.auto_paste,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.auto_paste =
                                        !this.settings_draft.features.auto_paste;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "feat-shell",
                                "Shell History Tab",
                                draft.features.shell_history,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.shell_history =
                                        !this.settings_draft.features.shell_history;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "feat-files",
                                "Recent Files Tab",
                                draft.features.recent_files,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.recent_files =
                                        !this.settings_draft.features.recent_files;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "feat-color",
                                "Color Picker",
                                draft.features.color_picker,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.color_picker =
                                        !this.settings_draft.features.color_picker;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "feat-imgedit",
                                "Inline Image Editor",
                                draft.features.image_editor,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.features.image_editor =
                                        !this.settings_draft.features.image_editor;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .pt_1()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.muted))
                                    .child("PRIVACY & AGENT (MCP)"),
                            )
                            .child(toggle_pill(
                                "priv-secret-detect",
                                "Auto-Detect Secrets (API Keys / Tokens)",
                                draft.privacy.secret_detection,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.privacy.secret_detection =
                                        !this.settings_draft.privacy.secret_detection;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(cycle_pill(
                                "priv-pw-mgr",
                                "Password Manager Policy",
                                draft.privacy.password_manager_policy.as_str().to_string(),
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.privacy.password_manager_policy =
                                        this.settings_draft.privacy.password_manager_policy.next();
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(cycle_pill(
                                "priv-secret-ttl",
                                "Secret Auto-Expire TTL",
                                ttl_label,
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
                            .child(cycle_pill(
                                "mcp-secret-policy",
                                "MCP Secret Access Policy",
                                draft.mcp.secret_access_policy.as_str().to_string(),
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.mcp.secret_access_policy =
                                        this.settings_draft.mcp.secret_access_policy.next();
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(toggle_pill(
                                "mcp-readonly",
                                "MCP Default Read-Only",
                                draft.mcp.default_read_only,
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.mcp.default_read_only =
                                        !this.settings_draft.mcp.default_read_only;
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .pt_1()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.muted))
                                    .child("HISTORY & PASTE"),
                            )
                            .child(cycle_pill(
                                "hist-max-items",
                                "Max History Items",
                                draft.history.max_history_items.to_string(),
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
                            .child(cycle_pill(
                                "hist-retention",
                                "Retention Days",
                                format!("{}d", draft.history.retention_days),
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
                            .child(cycle_pill(
                                "paste-default-action",
                                "Enter Default Action",
                                draft.paste.default_action.as_str().to_string(),
                                palette,
                                |this, _, _, cx| {
                                    this.settings_draft.paste.default_action =
                                        this.settings_draft.paste.default_action.next();
                                    this.settings_status = None;
                                    cx.notify();
                                },
                                cx,
                            )),
                    ),
            )
            // Footer actions
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("settings-open-file")
                                    .px_2p5()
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
                                    .px_2p5()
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
                                        this.settings_status =
                                            Some("Draft reset (click Save & Apply)".to_string());
                                        cx.notify();
                                    }))
                                    .child("Reset Defaults"),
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
                                    .text_color(rgb(palette.muted))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_open = false;
                                        this.settings_status = None;
                                        cx.notify();
                                    }))
                                    .child("Back (Esc)"),
                            )
                            .child(
                                div()
                                    .id("settings-save")
                                    .px_3()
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
                                            }
                                            Err(err) => {
                                                this.settings_status =
                                                    Some(format!("Save failed: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child("Save & Apply"),
                            ),
                    ),
            )
            .into_any_element()
    }
}
