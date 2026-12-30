use crate::{
    CopyOnlySelected, CycleScope, DeleteSelected, EditSelected, GrabScreenText, KopipeWindow,
    NewSnippet, NextCategory, OneHandCycle, OpenSelectedUrl, OpenSettings, PasteSelected,
    PickColor, PlaceholderField, PrevCategory, Quit, RightPaneMode, SaveForm, SelectNext,
    SelectPrev, ToggleCompactMode, ToggleExpandPreview, TogglePin, UndoDelete,
    apply_font_size_to_window, backend, done_of, emacs, fit_popup_size_to_display, popup_palette,
    search_text, trash,
};
use gpui_kit::component::input::Escape as InputEscape;
use gpui_kit::*;
use kopipe_app::{CategoryTab, Destination, Enter, Paste, Picked, Undo};
use kopipe_core::{KopipeConfig, PasteStrategy, UiConfig};
use std::path::PathBuf;
use ulid::Ulid;

impl KopipeWindow {
    pub(crate) fn toggle_compact_mode(
        &mut self,
        _: &ToggleCompactMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_browsing() {
            return;
        }
        self.simple = false;
        self.compact_mode = !self.compact_mode;
        if self.compact_mode {
            self.expanded_preview = false;
        }
        let label = if self.compact_mode {
            self.l10n().pick("Compact mode ON", "コンパクト表示 ON", "紧凑模式已开启", "컴팩트 모드 켜짐")
        } else {
            self.l10n().pick("2-pane mode ON", "2ペイン表示 ON", "双栏模式已开启", "2단 보기 켜짐")
        };
        self.show_toast(label, cx);
    }

    pub(crate) fn toggle_expand_preview(
        &mut self,
        _: &ToggleExpandPreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_browsing() {
            return;
        }
        self.simple = false;
        self.expanded_preview = !self.expanded_preview;
        if self.expanded_preview {
            self.compact_mode = false;
        }
        self.show_toast(
            if self.expanded_preview {
                self.l10n().pick("Expanded preview ON", "プレビューを広げました", "已展开预览", "미리 보기를 넓혔습니다")
            } else {
                self.l10n().pick("2-pane mode ON", "2ペイン表示にしました", "已切换为双栏", "2단 보기로 바꿨습니다")
            },
            cx,
        );
    }

    pub(crate) fn open_selected_url(
        &mut self,
        _: &OpenSelectedUrl,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open
            || self.onboarding.is_some()
            || self.command_palette.is_some()
            || self.pending_discard.is_some()
            || self.pending_purge.is_some()
            || self.bundle_view.is_some()
            || self.insert_picker.is_some()
            || !matches!(self.right_mode, RightPaneMode::Preview)
        {
            return;
        }
        self.open_links(&self.targets(), cx);
    }

    pub(crate) fn open_links(&mut self, rows: &[Picked], cx: &mut Context<Self>) {
        let urls: Vec<_> = rows.iter().filter_map(|row| row.url().map(str::to_owned)).collect();
        if !urls.is_empty() {
            backend::open_urls(urls);
            self.show_toast(self.l10n().pick("Opened URL in browser", "ブラウザで開きました", "已在浏览器中打开", "브라우저에서 열었습니다"), cx);
        }
    }

    pub(crate) fn set_preview_font_size(
        &mut self,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
        self.preview_font_size = clamped;
        apply_font_size_to_window(clamped, window, cx);
        cx.notify();
    }

    pub(crate) fn resize_popup(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &App,
    ) -> (f32, f32) {
        let (w, h) = if let Some(pos) = self.placement {
            let target = pos.resized(width, height);
            if kopipe_platform::move_popup(target) {
                (target.width, target.height)
            } else {
                // Windows and layer surfaces keep their top left corner until the next open.
                pos.fit_resize(width, height)
            }
        } else {
            let display = window.display(cx).map(|d| d.visible_bounds().size);
            fit_popup_size_to_display(width, height, display)
        };
        window.resize(size(px(w), px(h)));
        (w, h)
    }

    pub(crate) fn set_preview_window_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        self.preview_width = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        self.preview_height = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        cx.notify();
    }

    pub(crate) fn scan_commands(config: &KopipeConfig, cx: &mut Context<Self>) -> Option<Task<()>> {
        let limit = config.sources.shell_history_limit;
        config.features.shell_history.then(|| {
            cx.spawn(async move |this, cx| {
                let commands = cx
                    .background_executor()
                    .spawn(async move { kopipe_platform::scan_shell_history(limit) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.app.load_commands(commands);
                    this.run_work(cx);
                    cx.notify();
                });
            })
        })
    }

    pub(crate) fn apply_config(
        &mut self,
        cfg: KopipeConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saving also makes the daemon send the same settings back. Keep what was changed since.
        let edited = self.settings_open && self.settings_draft != self.app.config && self.settings_draft != cfg;
        if edited && cfg == self.app.config {
            return;
        }
        // Connecting a computer changes only the sync settings. Keep the other unsaved edits.
        let only_sync = KopipeConfig { sync: self.app.config.sync.clone(), ..cfg.clone() };
        if edited && only_sync == self.app.config {
            self.settings_draft.sync = cfg.sync.clone();
            self.app.apply_config(cfg);
            return;
        }
        if edited {
            self.settings_status = Some(self.l10n().pick(
                "config.toml changed. Showing the settings from the file.",
                "config.toml が変更されたため、ファイルの設定を表示しています。",
                "config.toml 已更改，正在显示文件中的设置。",
                "config.toml이 변경되어 파일의 설정을 표시합니다.",
            ).into());
        }
        self.compact_mode = cfg.ui.compact_mode;
        self.preview_opacity = cfg.theme.opacity.clamp(0.55, 1.0);
        self.preview_font_size = cfg.ui.clamped_font_size();
        self.preview_width = cfg.ui.clamped_width();
        self.preview_height = cfg.ui.clamped_height();
        apply_font_size_to_window(self.preview_font_size, window, cx);
        self.palette = popup_palette(&cfg.theme.preset, kopipe_platform::load_platform_theme(), cx);
        crate::keybindings::sync_ui_keybindings(&cfg.keybindings, cx);
        if self.app.apply_config(cfg.clone()) {
            self.shell_scan = Self::scan_commands(&cfg, cx);
        }
        self.settings_draft = cfg;
        if let Some(bundle) = &self.bundle_view {
            bundle.update(cx, |bundle, cx| bundle.reload_config(self, cx));
        }
        self.run_work(cx);
    }

    pub(crate) fn close_settings_discard_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_open = false;
        self.shortcut_recorder = None;
        self.settings_status = None;
        self.settings_clear_search(window, cx);
        self.preview_opacity = self.app.config.theme.opacity.clamp(0.55, 1.0);
        self.preview_font_size = self.app.config.ui.clamped_font_size();
        self.preview_width = self.app.config.ui.clamped_width();
        self.preview_height = self.app.config.ui.clamped_height();
        apply_font_size_to_window(self.preview_font_size, window, cx);
        self.palette = popup_palette(&self.app.config.theme.preset, kopipe_platform::load_platform_theme(), cx);
        let search_focus = self.search_input.focus_handle(cx);
        window.focus(&search_focus, cx);
        cx.notify();
    }

    pub(crate) fn toggle_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings_discard_preview(window, cx);
        } else {
            if self.pending_discard.is_some()
                || self.pending_purge.is_some()
                || self.insert_picker.is_some()
                || self.bundle_view.is_some()
                || !matches!(self.right_mode, RightPaneMode::Preview)
            {
                return;
            }
            if self.onboarding.is_some() {
                self.leave_onboarding(true, false, window, cx);
            }
            self.command_palette = None;
            self.reader_view = None;
            self.image_lightbox = None;
            self.search_help_open = false;
            self.settings_draft = self.app.config.clone();
            self.settings_open = true;
            self.settings_status = None;
            self.settings_clear_search(window, cx);
            self.settings_select_section(self.settings_section, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn finish_paste(
        &mut self,
        write: backend::ClipboardResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = match write {
            Ok(local) => local,
            Err(err) => return self.show_toast(self.l10n().clipboard_error(err), cx),
        };
        self.app.clear_picks();
        if self.reader_view.is_some() {
            self.close_reader_view(window, cx);
        }
        let Some(shortcut) = local else {
            return self.close_popup(window, cx);
        };

        // A standalone UI sends its own paste key. Remove the popup first so
        // the target can regain focus and keep a one-shot process alive until
        // the platform has checked that target and sent the key.
        let quit_after_paste = !self.resident;
        if quit_after_paste {
            cx.set_quit_mode(QuitMode::Explicit);
        }
        self.release_focus_guard();
        window.remove_window();
        cx.spawn(async move |_, cx| {
            cx.background_executor().spawn(async move { shortcut.send() }).await;
            if quit_after_paste {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }

    pub(crate) fn show_copy_result(
        &mut self,
        write: backend::ClipboardResult,
        success: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        match write {
            Ok(_) => self.show_toast(success, cx),
            Err(err) => self.show_toast(self.l10n().clipboard_error(err), cx),
        }
    }

    pub(crate) fn release_focus_guard(&self) {
        #[cfg(not(test))]
        if self.hyprland_click_focus {
            kopipe_platform::release_hyprland_popup();
        }
    }

    pub(crate) fn close_popup(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_focus_guard();
        emacs::clear_kill_buffer(cx);
        if self.resident {
            window.remove_window();
        } else {
            cx.quit();
        }
    }

    pub(crate) fn focused_editor_field(&self, window: &Window, cx: &App) -> Option<(emacs::EditorField, bool)> {
        match &self.right_mode {
            RightPaneMode::Preview => None,
            RightPaneMode::InlineTextEdit { editor }
                if editor.focus_handle(cx).is_focused(window) =>
            {
                Some((emacs::EditorField::Textarea(editor.clone()), false))
            }
            RightPaneMode::InlineImageEdit(state) => state
                .text_input
                .as_ref()
                .filter(|input| input.focus_handle(cx).is_focused(window))
                .map(|input| (emacs::EditorField::Input(input.clone()), false)),
            RightPaneMode::SnippetVariableForm { fields, .. } => fields.iter().find_map(|field| {
                let PlaceholderField::Text(input) = field else {
                    return None;
                };
                input
                    .focus_handle(cx)
                    .is_focused(window)
                    .then(|| (emacs::EditorField::Input(input.clone()), false))
            }),
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
                keyword_input,
                ..
            } => {
                if folder_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(folder_input.clone()), false))
                } else if title_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(title_input.clone()), false))
                } else if keyword_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(keyword_input.clone()), false))
                } else if body_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Textarea(body_input.clone()), false))
                } else {
                    None
                }
            }
            RightPaneMode::NewHistoryForm { body_input }
                if body_input.focus_handle(cx).is_focused(window) =>
            {
                Some((emacs::EditorField::Textarea(body_input.clone()), false))
            }
            RightPaneMode::NewSecretForm {
                label_input,
                value_input,
            } => {
                if label_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(label_input.clone()), false))
                } else if value_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(value_input.clone()), true))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(crate) fn decide_approval(&mut self, decision: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &self.pending_approval else { return };
        if backend::submit_secret_approval(prompt.request_id.clone(), decision).is_err() {
            let message = self.l10n().pick(
                "Could not send your decision. Please try again.",
                "回答を送信できませんでした。もう一度お試しください",
                "无法发送你的决定，请重试",
                "응답을 보내지 못했습니다. 다시 시도하세요",
            );
            return self.show_toast(message, cx);
        }
        let close = prompt.close_after && matches!(self.right_mode, RightPaneMode::Preview);
        self.pending_approval = None;
        if close {
            self.close_popup(window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn list_scroll_child_index(&self, logical_idx: usize, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        // Child 0 is the selection bar.
        Some(logical_idx.min(len - 1) + 1)
    }

    pub(crate) fn scroll_list_to_selected(&self) {
        self.scroll_list_to(self.app.selected_idx);
    }

    pub(crate) fn scroll_list_to(&self, idx: usize) {
        let len = self.app.visible_len();
        if len > kopipe_app::STATIC_ROWS {
            self.sync_virtual_list(idx, len);
        } else if let Some(child_idx) = self.list_scroll_child_index(idx, len) {
            self.list_scroll.scroll_to_item(child_idx);
        }
    }

    /// Paste what the state decided on, or show why it cannot.
    pub(crate) fn finish(&mut self, paste: Paste, strategy: PasteStrategy, window: &mut Window, cx: &mut Context<Self>) {
        match paste {
            Paste::Sent(write) => self.finish_paste(write, window, cx),
            Paste::NeedsFields(snippet) => self.ask_snippet_fields(snippet, strategy, window, cx),
            Paste::Blocked(problem) => self.show_toast(problem.message(self.l10n()), cx),
        }
    }

    pub(crate) fn quick_paste(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing()
            && !self.app.history_pending() && self.selection().is_empty()
        {
            self.activate_index(index, PasteStrategy::Auto, window, cx);
        }
    }

    pub(crate) fn click_row(
        &mut self,
        idx: usize,
        activate: bool,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers();
        let toggle = modifiers.control
            || (cfg!(target_os = "macos") && modifiers.platform)
            || !self.selection().is_empty();
        if !self.can_select() || !(toggle || modifiers.shift) {
            self.move_cursor(idx, cx);
            if activate {
                self.activate_index(idx, PasteStrategy::Auto, window, cx);
            }
            return;
        }
        if modifiers.shift {
            self.select_through(idx, cx);
        } else {
            self.toggle_row(idx, cx);
        }
        window.focus(&self.search_input.focus_handle(cx), cx);
    }

    pub(crate) fn activate_index(
        &mut self,
        index: usize,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.block_list_action(cx)
            && let Some(paste) = self.app.paste_index(index, strategy)
        {
            self.finish(paste, strategy, window, cx);
        }
    }

    // A popup shortcut can arrive before the input's Change notification.
    // Apply the edit once so that notification won't cancel the queued paste.
    pub(crate) fn sync_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = search_text(&self.search_input, &self.app.query, window, cx);
        if self.app.query != text.as_ref() {
            self.app.set_query(text.to_string());
            self.settle(cx);
        }
    }

    pub(crate) fn set_search_query_text(
        &mut self,
        new_query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.set_query(new_query.clone());
        self.search_input.update(cx, |input, cx| {
            input.set_value(new_query, window, cx);
        });
        window.focus(&self.search_input.focus_handle(cx), cx);
        self.settle(cx);
    }

    pub(crate) fn switch_to_tab(&mut self, tab: CategoryTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app.visible_tabs().contains(&tab) {
            return;
        }
        if self.ask_discard(Destination::Tab(tab), window, cx) {
            return;
        }
        self.simple = false;
        self.app.show_tab(tab);
        self.settle(cx);
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.exit_right_mode(window, cx);
        }
    }

    pub(crate) fn save_current_to_file(&mut self, cx: &mut Context<Self>) {
        if self.settings_open || self.onboarding.is_some() {
            return;
        }
        self.save_to_file(&self.targets(), cx);
    }

    pub(crate) fn save_to_file(&mut self, rows: &[Picked], cx: &mut Context<Self>) {
        let dir = self.app.config.ui.resolved_export_dir();
        let saved = match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                kopipe_core::export_text_to_dir(&dir, &editor.read(cx).value()).map(|path| vec![path])
            }
            RightPaneMode::InlineImageEdit(state) => state.export_to_dir(&dir).map(|path| vec![path]),
            _ => rows.iter().filter_map(|row| self.export_row(row, &dir)).collect::<anyhow::Result<Vec<_>>>(),
        };
        let t = self.l10n();
        match saved {
            Ok(paths) => {
                let place = match paths.as_slice() {
                    [] => return,
                    [path] => path.as_path(),
                    _ => dir.as_path(),
                };
                let display = place.display().to_string();
                let short = if let Some(home) = kopipe_core::user_home_dir()
                    && let Some(rest) = display.strip_prefix(&home.display().to_string())
                {
                    format!("~{rest}")
                } else {
                    display
                };
                let message = format!("{} {short}", t.pick("Saved to", "保存しました:", "已保存到", "저장 위치:"));
                self.show_toast(done_of(&message, paths.len(), paths.len()), cx);
            }
            Err(err) => {
                self.show_toast(format!("{}: {err}", t.pick("Export failed", "保存できませんでした", "导出失败", "내보내지 못했습니다")), cx);
            }
        }
    }

    pub(crate) fn export_row(&self, row: &Picked, dir: &std::path::Path) -> Option<anyhow::Result<PathBuf>> {
        let item = match row {
            Picked::Clip(item) => item,
            Picked::Snippet(snippet) => {
                if let Some(hash) = snippet.image_blob_hash.as_deref() {
                    let bytes = std::fs::read(self.blob_path_for(hash)).map_err(Into::into);
                    return Some(bytes.and_then(|bytes| kopipe_core::export_bytes_to_dir(dir, "png", &bytes)));
                }
                return Some(kopipe_core::export_text_to_dir(dir, &snippet.body));
            }
            Picked::Command(entry) => return Some(kopipe_core::export_text_to_dir(dir, &entry.command)),
            Picked::File(_) => return None,
        };
        let Some(hash) = item.blob_hash.as_deref() else {
            return Some(kopipe_core::export_text_to_dir(dir, item.text_content.as_deref().unwrap_or("")));
        };
        let ext = if item.mime_types.iter().any(|m| m.contains("jpeg")) {
            "jpg"
        } else if item.mime_types.iter().any(|m| m.contains("webp")) {
            "webp"
        } else {
            "png"
        };
        let bytes = std::fs::read(self.blob_path_for(hash)).map_err(Into::into);
        Some(bytes.and_then(|bytes| kopipe_core::export_bytes_to_dir(dir, ext, &bytes)))
    }

    pub(crate) fn activate_selected(
        &mut self,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_list_action(cx) {
            return;
        }
        match self.app.enter(strategy, !self.shows_one_row()) {
            Enter::Nothing => {}
            Enter::Selection => self.finish(self.app.paste_selection(strategy), strategy, window, cx),
            Enter::Row(index) => self.activate_index(index, strategy, window, cx),
        }
    }

    pub(crate) fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(1, cx);
            return;
        }
        if let Some(reader) = &mut self.reader_view {
            reader.move_line(1);
            cx.notify();
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_move_search(1, cx);
            } else {
                self.settings_move_item(1, cx);
            }
            return;
        }
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::Setup {
                state.step_setup_focus(1);
            } else {
                let lang = kopipe_core::UiLanguage::resolve(&self.app.config.ui.language);
                let romaji = self.app.config.features.romaji_search;
                state.move_cursor(1, lang, romaji);
            }
            cx.notify();
            return;
        }
        if !self.is_browsing() {
            return;
        }
        self.move_selection(1, cx);
    }

    pub(crate) fn move_page(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(if step > 0 { 8 } else { -8 }, cx);
        } else if self.is_browsing() {
            self.app.move_page(step);
            self.settle(cx);
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(-1, cx);
            return;
        }
        if let Some(reader) = &mut self.reader_view {
            reader.move_line(-1);
            cx.notify();
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_move_search(-1, cx);
            } else {
                self.settings_move_item(-1, cx);
            }
            return;
        }
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::Setup {
                state.step_setup_focus(-1);
            } else {
                let lang = kopipe_core::UiLanguage::resolve(&self.app.config.ui.language);
                let romaji = self.app.config.features.romaji_search;
                state.move_cursor(-1, lang, romaji);
            }
            cx.notify();
            return;
        }
        if !self.is_browsing() {
            return;
        }
        self.move_selection(-1, cx);
    }

    pub(crate) fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        self.app.move_selection(step, self.is_simple());
        self.settle(cx);
    }

    pub(crate) fn next_category(&mut self, _: &NextCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_clear_search(window, cx);
            self.settings_move_section(1, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
            return;
        }
        if let Some(state) = &mut self.onboarding {
            match state.step {
                kopipe_app::OnboardingStep::Setup => {
                    state.step_setup_focus(1);
                    cx.notify();
                }
                kopipe_app::OnboardingStep::Explore => {
                    state.toggle_details_preview();
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(false, window, cx);
            return;
        }
        if !self.is_covered() {
            if self.is_simple() {
                self.switch_view(cx);
                return;
            }
            self.simple = false;
            self.app.step_tab(true);
            self.settle(cx);
        }
    }

    pub(crate) fn prev_category(&mut self, _: &PrevCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_clear_search(window, cx);
            self.settings_move_section(-1, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
            return;
        }
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::Setup {
                state.step_setup_focus(-1);
                cx.notify();
            } else {
                self.onboarding_step_back(window, cx);
            }
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(true, window, cx);
            return;
        }
        if !self.is_covered() {
            self.simple = false;
            self.app.step_tab(false);
            self.settle(cx);
        }
    }

    pub(crate) fn cycle_scope(&mut self, _: &CycleScope, _window: &mut Window, cx: &mut Context<Self>) {
        if self.app.category == CategoryTab::Later || !self.is_browsing() {
            return;
        }
        self.app.show_scope(self.app.scope.next());
        self.settle(cx);
    }

    pub(crate) fn save_form(&mut self, _: &SaveForm, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.save_settings_draft(window, cx);
            return;
        }
        if self.onboarding.is_some() {
            return;
        }
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { .. } => {
                self.save_inline_text_edit(true, window, cx);
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                let write = backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.app.target_window.clone(),
                    true,
                );
                self.finish_paste(write, window, cx);
            }
            RightPaneMode::NewSnippetForm { .. } => {
                self.save_new_snippet_form(window, cx);
            }
            RightPaneMode::NewHistoryForm { .. } => {
                self.save_new_history_form(window, cx);
            }
            RightPaneMode::NewSecretForm { .. } => {
                self.save_new_secret_form(window, cx);
            }
            RightPaneMode::SnippetVariableForm { .. } => {
                self.submit_snippet_form(window, cx);
            }
            RightPaneMode::Preview => {}
        }
    }

    pub(crate) fn toggle_pin(&mut self, _: &TogglePin, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open
            || self.onboarding.is_some()
            || self.pending_approval.is_some()
            || self.command_palette.is_some()
            || self.pending_discard.is_some()
            || self.pending_purge.is_some()
            || self.bundle_view.is_some()
            || self.insert_picker.is_some()
            || !matches!(self.right_mode, RightPaneMode::Preview)
        {
            return;
        }
        match self.app.category {
            CategoryTab::Trash => return,
            CategoryTab::Secrets => self.app.toggle_secret_pin(),
            _ => self.app.toggle_pins(&self.targets()),
        }
        self.settle(cx);
    }

    pub(crate) fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.right_mode, RightPaneMode::Preview)
            || self.pending_approval.is_some()
            || self.settings_open
            || self.onboarding.is_some()
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.image_lightbox.is_some()
            || self.pending_purge.is_some()
        {
            return;
        }
        if self.app.category == CategoryTab::Secrets {
            if let Some(secret) = self.app.visible_secrets().get(self.app.selected_idx) {
                let target = trash::PurgeTarget::Secret {
                    id: secret.id,
                    label: secret.label.clone(),
                };
                self.ask_purge(target, window, cx);
            }
            return;
        }
        let mut rows = self.targets();
        if matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Trash) {
            if !rows.is_empty() {
                self.ask_purge(trash::PurgeTarget::Rows(rows), window, cx);
            }
            return;
        }
        rows.retain(|row| row.clip().is_some());
        if !rows.is_empty() {
            self.move_to_trash(rows, cx);
        }
    }

    pub(crate) fn move_to_trash(&mut self, rows: Vec<Picked>, cx: &mut Context<Self>) {
        let t = self.l10n();
        let ids = self.app.move_to_trash(&rows);
        if ids.is_empty() {
            self.show_toast(t.pick(
                "Could not move to Bin", "ゴミ箱に移動できませんでした",
                "无法移至回收站", "휴지통으로 이동하지 못했습니다",
            ), cx);
            return;
        }
        let done = t.pick("Moved to Bin", "ゴミ箱に移動しました", "已移至回收站", "휴지통으로 이동했습니다");
        self.show_toast_with_undo(done_of(done, ids.len(), rows.len()), Some(Undo::Trash(ids)), cx);
        self.settle(cx);
    }

    pub(crate) fn restore_trashed(&mut self, ids: Vec<Ulid>, cx: &mut Context<Self>) {
        let t = self.l10n();
        match self.app.restore_trashed(ids) {
            (0, 0) => {}
            (0, _) => {
                let msg = t.pick("Could not restore", "復元できませんでした", "无法恢复", "복원하지 못했습니다");
                self.show_toast_with_undo(msg.into(), self.undo.clone(), cx);
            }
            (restored, total) => {
                let done = t.pick("Restored from Bin", "復元しました", "已从回收站恢复", "휴지통에서 복원했습니다");
                self.show_toast(done_of(done, restored, total), cx);
                self.settle(cx);
            }
        }
    }

    pub(crate) fn edit_selected(&mut self, _: &EditSelected, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            self.open_inline_edit(window, cx);
        }
    }

    pub(crate) fn new_snippet_action(&mut self, _: &NewSnippet, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            match self.app.category {
                CategoryTab::Snippets => self.open_new_snippet_form(window, cx),
                CategoryTab::Secrets => self.open_new_secret_form(window, cx),
                _ => self.open_new_history_form(window, cx),
            }
        }
    }

    pub(crate) fn pick_color_action(&mut self, _: &PickColor, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            backend::spawn_color_picker_and_reopen();
            self.close_popup(window, cx);
        }
    }

    pub(crate) fn grab_screen_text_action(
        &mut self,
        _: &GrabScreenText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_browsing() {
            backend::spawn_unselectable_text_grabber();
            self.close_popup(window, cx);
        }
    }

    pub(crate) fn one_hand_cycle(&mut self, _: &OneHandCycle, _window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_rows(1, cx);
    }

    pub(crate) fn cycle_rows(&mut self, step: isize, cx: &mut Context<Self>) {
        if !self.is_browsing() {
            return;
        }
        self.app.cycle_rows(step);
        self.settle(cx);
    }



    pub(crate) fn paste_selected(&mut self, _: &PasteSelected, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.execute_selected_palette_command(window, cx);
            return;
        }
        if let Some(reader) = &self.reader_view {
            if reader.search_open && reader.search_input.focus_handle(cx).is_focused(window) {
                let rf = reader.focus.clone();
                window.focus(&rf, cx);
                cx.notify();
                return;
            }
            let text = reader.text.clone();
            let target = self.app.target_window.clone();
            let write = backend::paste_text(text, PasteStrategy::Auto, target);
            self.finish_paste(write, window, cx);
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_jump_selected_search(window, cx);
            } else {
                self.settings_activate_focused_item(window, cx);
            }
            return;
        }
        if self.onboarding.is_some() {
            self.onboarding_handle_enter(window, cx);
            return;
        }
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.sync_search_input(window, cx);
            self.activate_selected(PasteStrategy::Auto, window, cx);
        }
    }

    pub(crate) fn copy_only_selected(
        &mut self,
        _: &CopyOnlySelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_palette.is_some() {
            return;
        }
        if self.reader_view.is_some() {
            self.copy_reader_text(cx);
            return;
        }
        if self.is_browsing() {
            self.sync_search_input(window, cx);
            self.activate_selected(PasteStrategy::CopyOnly, window, cx);
        }
    }

    pub(crate) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keybind_overlay_open {
            self.close_keybind_help(cx);
        } else if self.image_lightbox.is_some() {
            self.image_lightbox = None;
            window.focus(&self.search_input.focus_handle(cx), cx);
            cx.notify();
        } else if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
        } else if let Some(reader) = &mut self.reader_view {
            if reader.search_open {
                reader.search_open = false;
                let rf = reader.focus.clone();
                window.focus(&rf, cx);
                cx.notify();
            } else {
                self.close_reader_view(window, cx);
            }
        } else if self.onboarding.is_some() {
            self.finish_onboarding(window, cx);
        } else if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_clear_search(window, cx);
                let focus = self.settings_focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            } else if self.settings_search_input.focus_handle(cx).is_focused(window) {
                let focus = self.settings_focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            } else {
                self.close_settings_discard_preview(window, cx);
            }
        } else if self.search_help_open {
            self.search_help_open = false;
            cx.notify();
        } else if self.expanded_preview {
            self.expanded_preview = false;
            cx.notify();
        } else if let RightPaneMode::InlineImageEdit(st) = &self.right_mode
            && st.text_input_focused(window, cx)
        {
            window.focus(&self.image_focus, cx);
            cx.notify();
        } else if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.cancel_form(window, cx);
        } else if !self.app.query.trim().is_empty() {
            // The next search often adds to the same selection.
            self.set_search_query_text(String::new(), window, cx);
        } else if !self.selection().is_empty() {
            self.clear_selection(cx);
        } else {
            self.close_popup(window, cx);
        }
    }

    pub(crate) fn undo_last_delete(&mut self, _: &UndoDelete, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_browsing() {
            return;
        }
        match self.undo.clone() {
            Some(Undo::Trash(ids)) => self.restore_trashed(ids, cx),
            Some(Undo::Folder(id)) => self.restore_folder(id, cx),
            None => {}
        }
    }

    pub(crate) fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_escape(window, cx);
    }

    pub(crate) fn quit_on_input_escape(
        &mut self,
        _: &InputEscape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_escape(window, cx);
    }
}
