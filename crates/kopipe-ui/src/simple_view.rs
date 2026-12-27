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

pub(super) fn is_saved(item: &HistoryItem) -> bool {
    item.paste_later || item.pinned
}

impl KopipeWindow {
    /// Of these rows, favorites and then Later, each with the last used one nearest to the newest copy.
    pub(super) fn saved_indices(&self, rows: &[usize]) -> Vec<usize> {
        let source = self.active_history_slice();
        let mut saved: Vec<usize> = rows.iter().rev().copied().filter(|&i| is_saved(&source[i])).collect();
        saved.sort_by_key(|&i| source[i].paste_later);
        saved
    }

    /// Whether going past the newest copy brings out Later and the favorites.
    pub(super) fn has_saved_above(&self) -> bool {
        self.is_simple()
            && !self.saved_above
            && !self.history_pending()
            && self.query.trim().is_empty()
            && self.items.iter().any(is_saved)
    }

    /// Puts Later and the favorites before the newest copy and goes to the nearest one.
    pub(super) fn show_saved_above(&mut self, cx: &mut Context<Self>) -> bool {
        if self.selected_idx != 0 || !self.has_saved_above() {
            return false;
        }
        let current = self.history_cursor();
        self.saved_above = true;
        // The newest copy can be a favorite itself.
        let nearest = self
            .visible_history()
            .iter()
            .enumerate()
            .take_while(|(_, item)| is_saved(item))
            .filter(|(_, item)| Some(item.id) != current)
            .last()
            .map(|(idx, _)| idx);
        let Some(nearest) = nearest else {
            self.saved_above = false;
            return false;
        };
        self.anchor_history_cursor();
        self.color_adjust = (0.0, 0.0, 0.0);
        // Show some of the saved rows further on too, with their headings.
        self.selected_idx = nearest.saturating_sub(5);
        self.scroll_list_to_selected();
        self.selected_idx = nearest;
        cx.notify();
        true
    }

    /// Whether the simple window is showing. It holds recent copies only, so
    /// everything else takes the detailed window.
    pub(super) fn is_simple(&self) -> bool {
        self.simple
            && self.category == CategoryTab::All
            && matches!(self.right_mode, RightPaneMode::Preview)
            && !self.settings_open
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
    pub(super) fn fit_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = self.view_size();
        if self.fitted_size == size {
            return;
        }
        self.fitted_size = size;
        self.resize_popup(size.0, size.1, window, cx);
        // The rows of the two views differ in height.
        self.virtual_list.reset(0);
        self.scroll_list_to_selected();
    }

    pub(super) fn toggle_detail(&mut self, _: &ToggleDetail, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_search_input(window, cx);
        if self.space_is_text(cx) {
            cx.propagate();
        } else {
            self.switch_view(cx);
        }
    }

    /// While someone types a search, Space is part of it. Once they move to a row, or
    /// before they type, it switches the view.
    fn space_is_text(&self, cx: &App) -> bool {
        !self.is_browsing() || self.search_input.read(cx).is_composing() || self.is_typing_search()
    }

    fn is_typing_search(&self) -> bool {
        !self.row_chosen && !self.query.trim().is_empty()
    }

    /// The key that switches between the two views, and what it does now.
    pub(super) fn view_key(&self) -> (&'static str, &'static str) {
        let t = self.l10n();
        let key = if self.is_typing_search() { "↓ Space" } else { "Space" };
        let label = if self.is_simple() {
            t.pick("Show details", "詳細画面を開く", "打开详细视图", "자세히 보기")
        } else {
            t.pick("Back to the simple window", "シンプルな画面に戻る", "返回简洁窗口", "간단한 창으로 돌아가기")
        };
        (key, label)
    }

    /// Input methods type a space themselves instead of passing the key on.
    pub(super) fn switched_by_typed_space(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.search_input.read(cx).value();
        if !matches!(text.strip_prefix(self.query.as_str()), Some(" " | "\u{3000}")) || self.space_is_text(cx) {
            return false;
        }
        let query = self.query.clone();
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
        if self.simple && self.category != CategoryTab::All {
            let cursor = self.history_cursor();
            self.category = CategoryTab::All;
            self.reset_search_selection();
            self.refresh_history_search(cx);
            self.selected_idx =
                self.visible_history().iter().position(|item| Some(item.id) == cursor).unwrap_or_default();
            self.row_chosen = true;
        }
        cx.notify();
    }

    pub(super) fn search_box(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .key_context("KopipeSearchInput")
            .child(
                Input::new(&self.search_input)
                    .id("kopipe-search-input")
                    .aria_label(self.l10n().tab_label(self.category.as_str()))
                    .when(self.is_simple(), |input| input.appearance(false).large()),
            )
    }

    pub(super) fn scope_pill(&self, short: bool, icon_only: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let t = self.l10n();
        let global = self.scope == SearchScope::Global;
        let shell = self.category == CategoryTab::Shell;
        let color = rgb(if global { p.muted } else { p.accent });
        let hover = hex_alpha(p.selection_bg, 0.60);
        let icon = match self.scope {
            SearchScope::Global => icons::GLOBE,
            SearchScope::CurrentApp if shell => icons::FOLDER,
            SearchScope::CurrentApp => icons::WINDOW,
        };
        let label = match self.scope {
            SearchScope::Global if shell => t.all_dirs_label().to_string(),
            SearchScope::CurrentApp if shell => match self.active_shell_cwd.as_deref() {
                Some(dir) => format!("Dir ({})", shorten_display_dir(dir)),
                None => "Dir".to_string(),
            },
            scope => {
                let app = self.target_window.as_ref().map(|w| w.app_class.as_str()).filter(|app| !app.is_empty());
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
            .bg(rgb(p.surface))
            .hover(move |s| s.bg(hover))
            .text_color(color)
            .text_xs()
            .cursor_pointer()
            .tooltip(make_tooltip(t.tip_scope()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.scope = this.scope.next();
                this.reset_search_selection();
                this.scroll_list_to_selected();
                cx.notify();
            }))
            .child(icons::icon_glyph(icon, color))
            .when(!icon_only, |el| el.child(label))
    }

    pub(super) fn recording_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let t = self.l10n();
        let hover = hex_alpha(p.selection_bg, 0.60);
        let (icon, dot, text) = match self.daemon_status {
            DaemonStatus::Live => (icons::DOT_SOLID, rgb(0x34D399), rgb(p.accent)),
            DaemonStatus::Paused => (icons::INCOGNITO, rgb(0xF59E0B), rgb(p.muted)),
            DaemonStatus::Offline => (icons::PLUG_OFF, rgb(p.muted), rgb(p.muted)),
            DaemonStatus::Failed(_) => (icons::PLUG_OFF, rgb(0xF59E0B), rgb(0xF59E0B)),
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
            .bg(rgb(p.surface))
            .hover(move |s| s.bg(hover))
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

    /// The search and, only when they matter, the app filter and the recorder's state.
    pub(super) fn simple_search_bar(&self, cx: &mut Context<Self>) -> AnyElement {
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
            .border_color(rgb(self.palette.border))
            .child(icons::icon_glyph(icons::SEARCH, rgb(self.palette.foreground)).text_xl())
            .child(self.search_box())
            .when(self.scope != SearchScope::Global, |el| el.child(self.scope_pill(false, false, cx)))
            .when(self.daemon_status != DaemonStatus::Live, |el| el.child(self.recording_pill(cx)))
            .into_any_element()
    }

    pub(super) fn key_hints(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let is_link = self.selected_link().is_some();
        let hint = |key, label, id, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            selection::key_button(key, label, false, p, id)
                .test_support()
                .on_click(cx.listener(move |this, _, window, cx| {
                    run(this, window, cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }))
        };
        div()
            .id("key-hints")
            .test_support()
            .h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_1p5()
            .text_xs()
            .when(self.one_hand_paste_armed, |el| {
                el.text_color(rgb(p.foreground)).child(t.pick(
                    "Release the keys to paste. Esc cancels.",
                    "キーを離すと貼り付け、Esc で中止",
                    "松开按键即可粘贴，按 Esc 取消",
                    "키를 떼면 붙여넣고 Esc로 취소합니다",
                ))
            })
            .when(!self.one_hand_paste_armed && self.visible_len() > 0, |el| {
                let paste = if self.default_copies() {
                    t.copy_btn()
                } else {
                    t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                };
                el.child(hint("Enter", paste, "hint-paste", |this, window, cx| {
                    this.activate_selected(PasteStrategy::Auto, window, cx);
                }))
                .when(self.can_select(), |el| {
                    el.child(hint("Ctrl+X", t.pick("Select", "選択", "选择", "선택"), "hint-select", |this, window, cx| {
                        this.select_current(window, cx);
                    }))
                })
            })
            .when(is_link && !self.one_hand_paste_armed, |el| {
                el.child(hint("Ctrl+O", t.open_in_browser(), "hint-open-link", |this, window, cx| {
                    this.open_selected_url(&OpenSelectedUrl, window, cx);
                }))
            })
            .when(!self.one_hand_paste_armed && (self.visible_len() > 0 || self.query.trim().is_empty()), |el| {
                let details = if self.is_simple() {
                    t.pick("Details", "詳細", "详情", "자세히")
                } else {
                    t.pick("Simple window", "シンプルな画面", "简洁窗口", "간단한 창")
                };
                el.child(hint(self.view_key().0, details, "hint-details", |this, _, cx| this.switch_view(cx)))
            })
            .child(div().flex_1())
            .when(!is_link && !self.one_hand_paste_armed, |el| {
                el.child(div().truncate().text_color(rgb(p.muted)).child(t.pick(
                    "Hold Ctrl for all keys",
                    "Ctrl 長押しでキー一覧",
                    "按住 Ctrl 查看全部快捷键",
                    "Ctrl을 길게 눌러 모든 키 보기",
                )))
            })
            .into_any_element()
    }
}
