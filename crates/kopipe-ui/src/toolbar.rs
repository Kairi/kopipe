use crate::{
    KopipeWindow, NewSnippet, OpenBundles, OpenSettings, PickColor, RightPaneMode,
    ToggleCompactMode, ToggleExpandPreview, chrome, hex_alpha, icons, make_tooltip,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{CategoryTab, PromptRoleFilter};

impl KopipeWindow {
    pub(crate) fn render_search_bar(
        &self,
        simple: bool,
        visible_len: usize,
        compact_toolbar: bool,
        tight_toolbar: bool,
        hover_btn_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        if simple {
            return self.simple_search_bar(cx);
        }
        div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .h_flex()
            .items_center()
            .gap_2()
            .child(self.search_box())
            .when(!self.app.query.is_empty(), |el| {
                el.child(
                    div()
                        .id("clear-search-btn")
                        .flex_shrink_0()
                        .px_1p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.surface))
                        .hover(move |s| s.bg(hover_btn_bg))
                        .text_color(rgb(palette.muted))
                        .text_xs()
                        .cursor_pointer()
                        .tooltip(make_tooltip(self.l10n().pick(
                            "Clear search (Esc)",
                            "検索をクリア (Esc)",
                            "清空搜索 (Esc)",
                            "검색 지우기 (Esc)",
                        )))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_search_query_text(String::new(), window, cx);
                        }))
                        .child(icons::icon_glyph(icons::CLOSE, rgb(palette.muted))),
                )
            })
            .child(
                div()
                    .id("toggle-search-help-btn")
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.search_help_open {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.surface)
                    })
                    .when(!self.search_help_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.search_help_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_search_filters()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_help_open = !this.search_help_open;
                        cx.notify();
                    }))
                    .child(icons::icon_glyph(
                        icons::FILTER,
                        if self.search_help_open {
                            rgb(palette.background)
                        } else {
                            rgb(palette.muted)
                        },
                    ).text_base()),
            )
            .when(
                !matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Files | CategoryTab::Later)
                    && (self.app.category != CategoryTab::Shell || self.app.active_shell_cwd.is_some()),
                |el| el.child(self.scope_pill(compact_toolbar, tight_toolbar, cx)),
            )
            .when(self.app.category == CategoryTab::Colors, |el| {
                el.child(
                    chrome::button(
                        "pick-color-btn",
                        icons::EYEDROPPER,
                        t.pick("Pick Color", "色を取得", "取色", "색상 추출"),
                        None,
                        chrome::ButtonTone::Primary,
                        palette,
                    )
                    .px_2()
                    .py_1()
                    .text_xs()
                    .tooltip(make_tooltip(t.pick(
                        "Pick Color (Ctrl+K)", "画面の色を取得 (Ctrl+K)", "屏幕取色 (Ctrl+K)", "화면 색상 추출 (Ctrl+K)",
                    )))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pick_color_action(&PickColor, window, cx);
                    })),
                )
            })
            .when(
                matches!(
                    self.app.category,
                    CategoryTab::Snippets | CategoryTab::Later | CategoryTab::Secrets | CategoryTab::Prompts
                ) && matches!(self.right_mode, RightPaneMode::Preview),
                |el| {
                    el.child(
                        chrome::button(
                            "new-item-btn",
                            icons::PLUS,
                            t.pick("New", "新規", "新建", "새로 만들기"),
                            None,
                            chrome::ButtonTone::Primary,
                            palette,
                        )
                        .px_2()
                        .py_1()
                        .text_xs()
                        .tooltip(make_tooltip(format!(
                            "{} ({})",
                            t.pick("Create new item", "新規作成", "新建项目", "새 항목 만들기"),
                            self.key_label(kopipe_core::UiKeyAction::NewItem),
                        )))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_snippet_action(&NewSnippet, window, cx);
                        })),
                    )
                },
            )
            .when_else(self.draft_changed(cx), |el| el.child(
                div()
                    .id("draft-unsaved")
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.accent))
                    .child(t.unsaved_badge())
                    .test_support()
            ), |el| el.child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .when(tight_toolbar, |el| el.hidden())
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .opacity(0.75)
                            .child(if self.app.history_pending() {
                                format!("{visible_len} …")
                            } else if self.app.category.is_active_history() && self.app.current_search().is_some() {
                                visible_len.to_string()
                            } else {
                                format!("{visible_len}/{}", self.app.tab_item_count(self.app.category))
                            }),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(palette.border))
                            .opacity(0.6),
                    )
            ))
            .when(self.expanded_preview || (!tight_toolbar && !compact_toolbar && matches!(self.right_mode, RightPaneMode::Preview)), |el| el.child(
                div()
                    .id("toggle-expand-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.expanded_preview {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.expanded_preview { palette.accent } else { palette.border }, 0.7))
                    .when(!self.expanded_preview, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.expanded_preview {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar && !self.expanded_preview, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_expand(&self.key_label(kopipe_core::UiKeyAction::ToggleExpandPreview))))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_expand_preview(&ToggleExpandPreview, window, cx);
                    }))
                    .child(if self.expanded_preview {
                        icons::COLLAPSE
                    } else {
                        icons::EXPAND
                    }),
            ))
            .when(self.compact_mode || (!tight_toolbar && !compact_toolbar && matches!(self.right_mode, RightPaneMode::Preview)), |el| el.child(
                div()
                    .id("toggle-compact-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.compact_mode {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.compact_mode { palette.accent } else { palette.border }, 0.7))
                    .when(!self.compact_mode, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.compact_mode {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar && !self.compact_mode, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_compact(&self.key_label(kopipe_core::UiKeyAction::ToggleCompact))))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_compact_mode(&ToggleCompactMode, window, cx);
                    }))
                    .child(if self.compact_mode {
                        icons::LIST_VIEW
                    } else {
                        icons::SPLIT_PANE
                    }),
            ))
            .when(self.app.one_hand_paste_armed, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.background))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icons::icon_glyph(icons::FLASH, rgb(palette.background)))
                        .child(t.release_alt_to_paste()),
                )
            })
            .child(
                div()
                    .id("saved-bundles-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(hex_alpha(palette.border, 0.7))
                    .hover(move |s| s.bg(hover_btn_bg))
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.saved_bundles()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_bundles(&OpenBundles, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::PACKAGE, rgb(palette.muted)).text_base()).test_support(),
            )
            .child(
                div()
                    .id("open-palette-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.command_palette.is_some() {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.command_palette.is_some() { palette.accent } else { palette.border }, 0.7))
                    .when(self.command_palette.is_none(), |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.command_palette.is_some() {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_palette(&self.key_label(kopipe_core::UiKeyAction::OpenCommandPalette))))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_command_palette(window, cx);
                    }))
                    .child(icons::icon_glyph(icons::COMMAND, rgb(if self.command_palette.is_some() { palette.background } else { palette.foreground })).text_base()),
            )
            .child(
                div()
                    .id("open-keybind-help-btn")
                    .test_support()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.keybind_overlay_open {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.keybind_overlay_open { palette.accent } else { palette.border }, 0.7))
                    .when(!self.keybind_overlay_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.keybind_overlay_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_help()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_keybind_overlay(cx);
                    }))
                    .child(icons::icon_glyph(icons::KEYBOARD, rgb(if self.keybind_overlay_open { palette.background } else { palette.muted })).text_base()),
            )
            .child(
                div()
                    .id("open-settings-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.settings_open {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.settings_open { palette.accent } else { palette.border }, 0.7))
                    .when(!self.settings_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.settings_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_settings(&self.key_label(kopipe_core::UiKeyAction::OpenSettings))))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_settings(&OpenSettings, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::SETTINGS, rgb(if self.settings_open { palette.background } else { palette.muted })).text_base()),
            )
            .child(self.recording_pill(cx))
            .into_any_element()
    }

    pub(crate) fn render_search_help_bar(
        &self,
        hover_btn_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = &self.palette;
        let t = self.l10n();
        self.search_help_open.then(|| {
                let h_today = t.pick("today", "今日", "今天", "오늘");
                let h_before = t.pick("before", "以前", "之前", "이전");
                let h_dir = t.pick("directory", "フォルダー", "目录", "폴더");
                let h_len = t.pick("length", "文字数", "长度", "길이");
                let h_app = t.pick("app", "アプリ", "应用", "앱");
                let h_host = t.pick("host", "マシン", "主机", "호스트");
                let h_kind = t.pick("kind", "種類", "类型", "종류");
                let h_uses = t.pick("uses", "回数", "次数", "사용");
                let chips: Vec<(&str, &str)> = if self.app.category == CategoryTab::Shell {
                    vec![
                        ("after:today", h_today),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:30d", "30d"),
                        ("before:1d", h_before),
                        ("dir:", h_dir),
                        ("len:>20", h_len),
                    ]
                } else {
                    vec![
                        ("after:today", h_today),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:30d", "30d"),
                        ("before:1d", h_before),
                        ("app:", h_app),
                        ("host:", h_host),
                        ("kind:url", h_kind),
                        ("len:>100", h_len),
                        ("uses:>2", h_uses),
                        ("dir:", h_dir),
                    ]
                };
                div()
                    .id("search-filter-help-bar")
                    .flex_shrink_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.muted))
                            .child(t.search_filters_label()),
                    )
                    .children(chips.iter().enumerate().map(|(ci, &(token, hint))| {
                        let tok_owned = token.to_string();
                        div()
                            .id(("search-filter-chip", ci))
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(palette.background))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .hover(move |s| s.bg(hover_btn_bg))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_search_query_text(this.app.query_with_filter(&tok_owned), window, cx);
                            }))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.accent))
                                    .child(token),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.muted))
                                    .opacity(0.75)
                                    .child(hint),
                            )
                    }))
                    .into_any_element()
        })
    }

    pub(crate) fn render_shell_dir_bar(
        &self,
        hover_btn_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = &self.palette;
        let t = self.l10n();
                (self.app.category == CategoryTab::Shell).then(|| {
                    let top_dirs = self.app.top_shell_dirs(6);
                    if top_dirs.is_empty() {
                        return None;
                    }
                    let active_dir_token = self
                        .app.query
                        .split_whitespace()
                        .find_map(|tok| tok.strip_prefix("dir:").or_else(|| tok.strip_prefix("cwd:")))
                        .map(|s| s.to_ascii_lowercase());
                    Some(
                        div()
                            .id("shell-dir-filter-bar")
                            .flex_shrink_0()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .child(icons::icon_glyph(icons::FOLDER, rgb(0xE0AF68)))
                            .child(
                                div()
                                    .id("shell-dir-chip-all")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if active_dir_token.is_none() {
                                        rgb(palette.accent)
                                    } else {
                                        rgb(palette.background)
                                    })
                                    .when(active_dir_token.is_some(), |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                    .text_color(if active_dir_token.is_none() {
                                        rgb(palette.background)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_search_query_text(this.app.query_in_dir(None), window, cx);
                                    }))
                                    .child(t.all_dirs_label()),
                            )
                            .children(top_dirs.into_iter().enumerate().map(|(di, (dir, cnt))| {
                                let is_active = active_dir_token
                                    .as_deref()
                                    .is_some_and(|tok| dir.to_ascii_lowercase().contains(tok));
                                let dir_click = dir.clone();
                                div()
                                    .id(("shell-dir-chip", di))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if is_active {
                                        rgb(palette.accent)
                                    } else {
                                        rgb(palette.background)
                                    })
                                    .when(!is_active, |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                    .text_color(if is_active {
                                        rgb(palette.background)
                                    } else {
                                        rgb(palette.foreground)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if is_active {
                                            this.set_search_query_text(this.app.query_in_dir(None), window, cx);
                                        } else {
                                            this.set_search_query_text(this.app.query_in_dir(Some(&dir_click)), window, cx);
                                        }
                                    }))
                                    .child(format!("{dir} ({cnt})"))
                            }))
                            .into_any_element(),
                    )
                })
                .flatten()
    }

    pub(crate) fn render_active_filter_bar(
        &self,
        hover_btn_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = &self.palette;
            let active_filters = self.app.active_search_filter_tokens();
        (!active_filters.is_empty()).then(|| {
                div()
                    .id("active-filter-chips-bar")
                    .flex_shrink_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_0p5()
                    .children(active_filters.into_iter().enumerate().map(|(fi, tok)| {
                        let tok_remove = tok.clone();
                        div()
                            .id(("active-filter-pill", fi))
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(self.selection_alpha())
                            .border_1()
                            .border_color(rgb(palette.accent))
                            .hover(move |s| s.bg(hover_btn_bg))
                            .text_xs()
                            .text_color(rgb(palette.selection_fg))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_search_query_text(this.app.query_without_filter(&tok_remove), window, cx);
                            }))
                            .child(tok)
                            .child(icons::icon_glyph(icons::CLOSE, rgb(palette.accent)))
                    }))
                    .into_any_element()
        })
    }

    pub(crate) fn render_prompt_role_bar(
        &self,
        hover_btn_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = &self.palette;
        let t = self.l10n();
                (self.app.category == CategoryTab::Prompts).then(|| {
                    let roles = [
                        (PromptRoleFilter::All, t.pick("All", "すべて", "全部", "전체")),
                        (PromptRoleFilter::Prompts, t.pick("Prompts", "プロンプト", "提示词", "프롬프트")),
                        (PromptRoleFilter::Responses, t.pick("Responses", "応答", "回复", "응답")),
                    ];
                    div()
                        .id("prompt-role-filter-bar")
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(self.surface_alpha())
                        .border_1()
                        .border_color(rgb(palette.border))
                        .child(icons::icon_glyph(icons::SPARKLE, rgb(0xA78BFA)))
                        .children(roles.into_iter().enumerate().map(|(ri, (role, label))| {
                            let active = self.app.prompt_role_filter == role;
                            div()
                                .id(("prompt-role-chip", ri))
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(if active {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.background)
                                })
                                .when(!active, |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                .text_color(if active {
                                    rgb(palette.background)
                                } else {
                                    rgb(palette.foreground)
                                })
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.app.show_prompt_role(role);
                                    this.settle(cx);
                                }))
                                .child(label)
                        }))
                        .into_any_element()
                })
    }
}
