use super::*;

/// The size of the simple window, unless the configured size is smaller.
pub(super) fn window_size(font_size: f32, (width, height): (f32, f32)) -> (f32, f32) {
    (width.min(font_size * 40.), height.min(font_size * 32.))
}

/// Centers the simple window along one axis. The window grows from the same edge, so it
/// starts earlier if the full size would otherwise leave the display.
pub(super) fn centered_start(display: f32, size: f32, full: f32) -> f32 {
    ((display - size) / 2.).min(display - full - 8.).max(0.)
}

/// The selection colours of the themes barely differ from the background.
pub(super) fn selected_row_bg(selection: Rgba, palette: &ThemePalette) -> Rgba {
    selection.blend(hex_alpha(palette.accent, 0.20))
}

impl KopipeWindow {
    /// Whether the simple window is showing. It holds recent copies only, so
    /// everything else takes the detailed window.
    pub(super) fn is_simple(&self) -> bool {
        self.simple
            && self.app.category == CategoryTab::All
            && matches!(self.right_mode, RightPaneMode::Preview)
            && !self.settings_open
            && self.onboarding.is_none()
            && self.bundle_view.is_none()
            && self.reader_view.is_none()
            && self.image_lightbox.is_none()
            && self.pending_approval.is_none()
    }

    pub(super) fn view_size(&self) -> (f32, f32) {
        let full = (self.preview_width, self.preview_height);
        if self.is_simple() { window_size(self.preview_font_size, full) } else { full }
    }

    /// Gives the window the size of the view it shows.
    /// When the compositor applies the resize asynchronously (Wayland/Hyprland/X11),
    /// record `pending_resize` so intermediate frames at the old geometry stay concealed
    /// instead of flashing a crushed layout.
    pub(super) fn fit_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = self.view_size();
        if self.fitted_size == size {
            return;
        }
        self.fitted_size = size;
        let target = self.resize_popup(size.0, size.1, window, cx);
        let bounds = window.bounds().size;
        let current = (f32::from(bounds.width), f32::from(bounds.height));
        let now = cx.background_executor().now();
        let pending = motion::PendingResize {
            target,
            requested_at: now,
        };
        if pending.is_settled(current) {
            self.pending_resize = None;
            // The rows of the two views differ in height.
            self.virtual_list.reset(0);
            self.scroll_list_to_selected();
        } else {
            self.pending_resize = Some(pending);
            self.view_switched_at = None;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(motion::RESIZE_SETTLE_TIMEOUT)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.pending_resize.is_some() {
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
        }
    }

    pub(super) fn toggle_detail(&mut self, _: &ToggleDetail, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::Explore {
                state.toggle_details_preview();
                cx.notify();
            } else {
                cx.propagate();
            }
            return;
        }
        self.sync_search_input(window, cx);
        let is_space_binding = self.app.config.keybindings.toggle_detail
            == kopipe_core::UiKeyAction::ToggleDetail.default_chord();
        if !self.is_browsing() || (is_space_binding && self.space_is_text(cx)) {
            cx.propagate();
        } else {
            self.switch_view(cx);
        }
    }

    /// While someone types a search, Space is part of it. Once they move to a row, or
    /// before they type, it switches the view.
    fn space_is_text(&self, cx: &App) -> bool {
        !self.is_browsing() || self.search_input.read(cx).is_composing() || self.app.is_typing_search()
    }

    /// The key that switches between the two views, and what it does now.
    pub(super) fn view_key(&self) -> (String, &'static str) {
        let t = self.l10n();
        let custom = self.app.config.keybindings.toggle_detail
            != kopipe_core::UiKeyAction::ToggleDetail.default_chord();
        let key = if custom {
            self.key_label(kopipe_core::UiKeyAction::ToggleDetail)
        } else if self.is_simple() {
            "Tab".to_owned()
        } else if self.app.is_typing_search() {
            "↓ Space".to_owned()
        } else {
            "Space".to_owned()
        };
        let label = if self.is_simple() {
            t.pick("Show details", "詳細画面を開く", "打开详细视图", "자세히 보기")
        } else {
            t.pick("Back to the simple window", "シンプルな画面に戻る", "返回简洁窗口", "간단한 창으로 돌아가기")
        };
        (key, label)
    }

    /// Input methods type a space themselves instead of passing the key on.
    pub(super) fn switched_by_typed_space(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.app.config.keybindings.toggle_detail
            != kopipe_core::UiKeyAction::ToggleDetail.default_chord()
        {
            return false;
        }
        let text = self.search_input.read(cx).value();
        if !matches!(text.strip_prefix(self.app.query.as_str()), Some(" " | "\u{3000}")) || self.space_is_text(cx) {
            return false;
        }
        let query = self.app.query.clone();
        self.search_input.update(cx, |input, cx| input.set_value(query, window, cx));
        self.switch_view(cx);
        true
    }

    pub(super) fn switch_view(&mut self, cx: &mut Context<Self>) {
        self.simple = !self.is_simple();
        self.view_switched_at = Some(cx.background_executor().now());
        if self.simple {
            self.search_help_open = false;
            self.expanded_preview = false;
        }
        if self.simple {
            self.app.show_history();
        }
        self.settle(cx);
    }

    pub(super) fn search_box(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .key_context("KopipeSearchInput")
            .child(
                Input::new(&self.search_input)
                    .id("kopipe-search-input")
                    .aria_label(self.l10n().tab_label(self.app.category.as_str()))
                    .when(self.is_simple(), |input| input.appearance(false).large()),
            )
    }

    pub(super) fn scope_pill(&self, short: bool, icon_only: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let t = self.l10n();
        let global = self.app.scope == SearchScope::Global;
        let shell = self.app.category == CategoryTab::Shell;
        let color = rgb(if global { p.muted } else { p.accent });
        let hover = hex_alpha(p.selection_bg, 0.60);
        let active_bg = hex_alpha(p.selection_bg, 0.90);
        let icon = match self.app.scope {
            SearchScope::Global => icons::GLOBE,
            SearchScope::CurrentApp if shell => icons::FOLDER,
            SearchScope::CurrentApp => icons::WINDOW,
        };
        let label = match self.app.scope {
            SearchScope::Global if shell => t.all_dirs_label().to_string(),
            SearchScope::CurrentApp if shell => match self.app.active_shell_cwd.as_deref() {
                Some(dir) => format!("Dir ({})", shorten_display_dir(dir)),
                None => "Dir".to_string(),
            },
            scope => {
                let app = self.app.target_window.as_ref().map(|w| w.app_class.as_str()).filter(|app| !app.is_empty());
                scope.label_l10n(app, t, short)
            }
        };
        div()
            .id("scope-pill")
            .test_support()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(self.surface_alpha())
            .border_1()
            .border_color(hex_alpha(if global { p.border } else { p.accent }, 0.75))
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(active_bg))
            .text_color(color)
            .text_xs()
            .cursor_pointer()
            .tooltip(make_tooltip(t.tip_scope(&self.key_label(kopipe_core::UiKeyAction::CycleScope))))
            .on_click(cx.listener(|this, _, _, cx| {
                this.app.show_scope(this.app.scope.next());
                this.settle(cx);
            }))
            .child(icons::icon_glyph(icon, color))
            .when(!icon_only, |el| el.child(label))
    }

    pub(super) fn recording_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let t = self.l10n();
        let hover = hex_alpha(p.selection_bg, 0.60);
        let active_bg = hex_alpha(p.selection_bg, 0.90);
        let (icon, dot, text) = match self.daemon_status {
            DaemonStatus::Live => (icons::DOT_SOLID, rgb(p.success()), rgb(p.accent)),
            DaemonStatus::Paused => (icons::INCOGNITO, rgb(p.warning()), rgb(p.muted)),
            DaemonStatus::Offline => (icons::PLUG_OFF, rgb(p.muted), rgb(p.muted)),
            DaemonStatus::Failed(_) => (icons::PLUG_OFF, rgb(p.warning()), rgb(p.warning())),
        };
        div()
            .id("daemon-status-pill")
            .test_support()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(self.surface_alpha())
            .border_1()
            .border_color(hex_alpha(p.border, 0.7))
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(active_bg))
            .text_color(text)
            .text_xs()
            .cursor_pointer()
            .tooltip(make_tooltip(match self.daemon_status {
                DaemonStatus::Offline => t.start_recording(),
                DaemonStatus::Failed(error) => t.recorder_hint(error),
                _ => t.tip_daemon_status(),
            }))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_recording(cx)))
            .child(icons::icon_glyph(icon, dot))
            .child(t.recording_status(self.daemon_status))
    }

    pub(super) fn simple_search_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let hover = hex_alpha(p.selection_bg, 0.60);
        let active_bg = hex_alpha(p.selection_bg, 0.90);
        let saved_above = self.app.has_saved_above() && self.app.visible_len() > 0;
        div()
            .id("simple-search")
            .test_support()
            .flex_shrink_0()
            .w_full()
            .h_flex()
            .items_center()
            .gap_1()
            .px_1p5()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(icons::icon_glyph(icons::SEARCH, rgb(p.foreground)).text_xl())
            .child(self.search_box())
            .when(saved_above, |el| {
                el.child(
                    div()
                        .id("saved-above-peek")
                        .test_support()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(self.surface_alpha())
                        .border_1()
                        .border_color(hex_alpha(p.border, 0.7))
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(active_bg))
                        .text_xs()
                        .text_color(rgb(p.muted))
                        .cursor_pointer()
                        .tooltip(make_tooltip(t.pick(
                            "Press ↑ from the top row to bring out Later & Favorites",
                            "先頭行から ↑ を押すと「後で貼る」とお気に入りを引き出せます",
                            "在首行按 ↑ 可呼出稍后粘贴与收藏",
                            "첫 줄에서 ↑를 누르면 나중에 붙여넣기와 즐겨찾기가 나타납니다",
                        )))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.app.selected_idx = 0;
                            if this.app.show_saved_above() {
                                this.settle(cx);
                            }
                            window.focus(&this.search_input.focus_handle(cx), cx);
                        }))
                        .child(chrome::kbd_chip("↑", false, p))
                        .child(t.pick("Saved", "保存済み", "已保存", "보관함")),
                )
            })
            .when(self.app.scope != SearchScope::Global, |el| el.child(self.scope_pill(false, false, cx)))
            .when(self.daemon_status != DaemonStatus::Live, |el| el.child(self.recording_pill(cx)))
            .into_any_element()
    }

    pub(super) fn can_edit_selected(&self) -> bool {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return false;
        }
        if self.app.category == CategoryTab::Files {
            let visible = self.app.visible_recent_files();
            return visible
                .get(self.app.selected_idx.min(visible.len().saturating_sub(1)))
                .is_some_and(|file| {
                    file.is_image && self.app.config.features.image_editor && file.path.is_file()
                });
        }
        if !self.app.category.is_active_history() {
            return false;
        }
        let visible = self.app.visible_history();
        visible
            .get(self.app.selected_idx.min(visible.len().saturating_sub(1)))
            .is_some_and(|item| {
                if item.kind == ContentKind::Image {
                    self.app.config.features.image_editor && self.image_preview_path(item).is_some()
                } else {
                    item.text_content.is_some()
                }
            })
    }

    pub(super) fn key_hints(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let simple = self.is_simple();
        let is_link = self.selected_link().is_some();
        let is_trash = self.app.category == CategoryTab::Trash;
        let can_edit = !is_trash && self.can_edit_selected();
        let hover = hex_alpha(p.selection_bg, 0.55);
        let hint = |key: &str, label, id, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            selection::key_button(key, label, false, p, id)
                .test_support()
                .on_click(cx.listener(move |this, _, window, cx| {
                    run(this, window, cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }))
        };
        let edit_key = self.key_label(kopipe_core::UiKeyAction::EditSelected);
        let select_key = self.key_label(kopipe_core::UiKeyAction::SelectRow);
        let delete_key = self.key_label(kopipe_core::UiKeyAction::DeleteSelected);
        let detail_key = self.view_key().0;
        div()
            .id("key-hints")
            .test_support()
            .h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_1p5()
            .text_xs()
            .when(self.app.one_hand_paste_armed, |el| {
                el.text_color(rgb(p.foreground)).child(t.pick(
                    "Release the keys to paste. Esc cancels.",
                    "キーを離すと貼り付け、Esc で中止",
                    "松开按键即可粘贴，按 Esc 取消",
                    "키를 떼면 붙여넣고 Esc로 취소합니다",
                ))
            })
            .when(!self.app.one_hand_paste_armed && self.app.visible_len() > 0, |el| {
                let paste = if self.app.default_copies() {
                    t.copy_btn()
                } else {
                    t.paste_label()
                };
                el.child(hint("Enter", paste, "hint-paste", |this, window, cx| {
                    this.activate_selected(PasteStrategy::Auto, window, cx);
                }))
                .when(is_trash, |el| {
                    el.child(hint(
                        "Ctrl+Enter",
                        t.restore_label(),
                        "hint-restore",
                        |this, window, cx| {
                            this.confirm_edit_paste(&ConfirmEditPaste, window, cx);
                        },
                    ))
                    .child(hint(
                        &delete_key,
                        t.delete_forever_btn(),
                        "hint-purge",
                        |this, window, cx| {
                            this.delete_selected(&DeleteSelected, window, cx);
                        },
                    ))
                })
                .when(can_edit, |el| {
                    el.child(
                        selection::key_button(
                            &edit_key,
                            t.edit_label(),
                            false,
                            p,
                            "hint-edit",
                        )
                        .test_support()
                        .tooltip(make_tooltip(t.cmd_edit_inline()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.edit_selected(&EditSelected, window, cx);
                        })),
                    )
                })
                .when(!is_trash && self.can_select(), |el| {
                    el.child(hint(&select_key, t.pick("Select", "選択", "选择", "선택"), "hint-select", |this, window, cx| {
                        this.select_current(window, cx);
                    }))
                })
            })
            .when(is_link && !is_trash && !self.app.one_hand_paste_armed, |el| {
                let open_label = if simple {
                    t.pick("Open", "開く", "打开", "열기")
                } else {
                    t.open_in_browser()
                };
                el.child(
                    hint("Ctrl+O", open_label, "hint-open-link", |this, window, cx| {
                        this.open_selected_url(&OpenSelectedUrl, window, cx);
                    })
                    .tooltip(make_tooltip(t.open_in_browser())),
                )
            })
            .when(!self.app.one_hand_paste_armed && !is_trash && (self.app.visible_len() > 0 || self.app.query.trim().is_empty()), |el| {
                let details = if simple {
                    t.pick("Details", "詳細", "详情", "자세히")
                } else {
                    t.pick("Simple window", "シンプルな画面", "简洁窗口", "간단한 창")
                };
                el.child(hint(&detail_key, details, "hint-details", |this, _, cx| this.switch_view(cx)))
            })
            .child(div().flex_1())
            .when(!self.app.one_hand_paste_armed, |el| {
                let label = if is_link {
                    t.pick("Keys", "キー", "按键", "키")
                } else if simple && can_edit {
                    t.hold_ctrl()
                } else {
                    t.pick(
                        "Hold Ctrl for all keys",
                        "Ctrl 長押しでキー一覧",
                        "按住 Ctrl 查看全部快捷键",
                        "Ctrl을 길게 눌러 모든 키 보기",
                    )
                };
                el.child(
                    div()
                        .id("hint-all-keys")
                        .test_support()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .hover(move |s| s.bg(hover))
                        .cursor_pointer()
                        .text_color(rgb(p.muted))
                        .tooltip(make_tooltip(t.tip_help()))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_keybind_overlay(cx)))
                        .child(icons::icon_glyph(icons::KEYBOARD, rgb(p.muted)))
                        .child(div().truncate().child(label)),
                )
            })
            .into_any_element()
    }
}
