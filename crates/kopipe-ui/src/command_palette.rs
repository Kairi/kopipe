mod catalog;
mod render;

use crate::backend;
use crate::folders::{FolderPrompt, FolderStep};
use crate::{CategoryTab, KopipeWindow, follow_composing, search_text};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use kopipe_core::{ContentKind, KopipeConfig, PasteStrategy, TextTransform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteCommandId {
    OpenReaderView,
    PasteSelected,
    PasteRichHtml,
    PasteAsMarkdown,
    CopyOnlySelected,
    TransformSelected(TextTransform),
    SelectRow,
    EditSelected,
    OpenExternalEditor,
    SaveToFile,
    TogglePin,
    DeleteSelected,
    OpenSelectedUrl,
    PreviewLink,
    NewHistoryRecord,
    NewSnippet,
    NewSecret,
    CreateAgentBundle,
    OpenBundles,
    PromotePrompt,
    GrabScreenText,
    PickColor,
    ToggleDetail,
    ToggleCompactMode,
    ToggleExpandPreview,
    CycleScope,
    ToggleIncognito,
    SyncNow,
    OpenSettings,
    OpenKeybindings,
    OpenOnboarding,
    OpenKeyboardGuide,
    AdjustFontSize(i8),
    ResetFontSize,
    SetWindowSize(u16, u16),
    SwitchTab(CategoryTab),
    SetLanguage(&'static str),
    Folder(FolderStep),
}

#[derive(Debug, Clone)]
pub(crate) struct PaletteCommand {
    pub(crate) id: PaletteCommandId,
    pub(crate) category: &'static str,
    pub(crate) title: String,
    pub(crate) keywords: &'static str,
    pub(crate) shortcut: std::borrow::Cow<'static, str>,
}

pub(crate) struct CommandPaletteState {
    restore: FocusHandle,
    /// Asks for a folder instead of a command.
    folder: Option<FolderPrompt>,
    pub(crate) input: Entity<InputState>,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) scroll: ScrollHandle,
    pub(crate) _sub: Subscription,
}

impl CommandPaletteState {
    pub(crate) fn folder_prompt(&self) -> Option<FolderPrompt> {
        self.folder
    }
}

impl KopipeWindow {
    pub(crate) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
        } else if self.pending_discard.is_none()
            && self.pending_purge.is_none()
            && self.insert_picker.is_none()
            && self.bundle_view.is_none()
            && self.onboarding.is_none()
        {
            self.open_palette(None, String::new(), window, cx);
        }
    }

    pub(crate) fn open_palette(
        &mut self,
        folder: Option<FolderPrompt>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.l10n();
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(text.clone());
            match folder {
                Some(_) => input.placeholder(t.pick("Folder name", "フォルダー名", "文件夹名称", "폴더 이름")),
                None => input.placeholder(t.palette_placeholder()).clean_on_escape(),
            }
        });

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.sync_palette_query(window, cx),
                InputEvent::PressEnter { .. } => {
                    this.execute_selected_palette_command(window, cx);
                }
                _ => {}
            },
        );
        let composing = follow_composing(&input, window, cx, |this, w, cx| this.sync_palette_query(w, cx));

        self.keybind_overlay_open = false;
        self.keybind_overlay_pinned = false;

        let fh = input.focus_handle(cx);
        self.command_palette = Some(CommandPaletteState {
            restore: window.focused(cx).unwrap_or_else(|| self.search_input.focus_handle(cx)),
            folder,
            input: input.clone(),
            query: text,
            selected_idx: 0,
            scroll: ScrollHandle::new(),
            _sub: Subscription::join(sub, composing),
        });
        window.focus(&fh, cx);
        input.update(cx, |input, cx| input.select_all(window, cx));
        cx.notify();
    }

    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.command_palette.take() {
            window.focus(&palette.restore, cx);
            cx.notify();
        }
    }

    pub(crate) fn move_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.filtered_palette_commands().len();
        if len == 0 {
            return;
        }
        if let Some(pal) = &mut self.command_palette {
            let next = if delta >= 0 {
                (pal.selected_idx + delta as usize) % len
            } else {
                let step = (-delta) as usize % len;
                (pal.selected_idx + len - step) % len
            };
            pal.selected_idx = next;
            pal.scroll.scroll_to_item(next);
            cx.notify();
        }
    }

    fn sync_palette_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pal) = &mut self.command_palette else { return };
        let typed = search_text(&pal.input, &pal.query, window, cx);
        if pal.query != typed.as_ref() {
            pal.query = typed.to_string();
            pal.selected_idx = 0;
            pal.scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    pub(crate) fn execute_selected_palette_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // InputEvent::Change may still be queued after fast typing.
        self.sync_palette_query(window, cx);
        let Some(pal) = &self.command_palette else { return };
        let idx = pal.selected_idx;
        let cmds = self.filtered_palette_commands();
        if let Some(cmd) = cmds.get(idx) {
            let id = cmd.id;
            self.execute_palette_command(id, window, cx);
        }
    }

    fn transform_source(&self) -> Option<std::borrow::Cow<'_, str>> {
        let item = match self.selection() {
            [row] => row.clip()?,
            [] if !self.app.history_selection_lost && !self.app.waiting_for_best_match() => {
                let kopipe_app::Row::Clip(item) = self.app.row(&self.app.visible_rows(), self.app.selected_idx)? else {
                    return None;
                };
                item
            }
            _ => return None,
        };
        matches!(item.kind, ContentKind::Text | ContentKind::Url | ContentKind::Code)
            .then(|| kopipe_app::display_text(item))
    }

    pub(crate) fn paste_transform(
        &mut self,
        transform: TextTransform,
        preview_id: Option<ulid::Ulid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_browsing() {
            return;
        }
        let source = match preview_id {
            Some(id) => self.app.history_action_text(id),
            None => self.transform_source(),
        };
        let Some(source) = source else { return };
        let Ok(text) = transform.apply(&source) else {
            return self.show_toast(self.l10n().pick(
                "Could not transform text", "テキストを変換できません", "无法转换文本", "텍스트를 변환할 수 없습니다",
            ), cx);
        };
        let write = backend::paste_text(text, PasteStrategy::Auto, self.app.target_window.clone());
        self.finish_paste(write, window, cx);
    }

    pub(crate) fn execute_palette_command(
        &mut self,
        id: PaletteCommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.command_palette.as_ref().map(|p| p.query.trim().to_owned()).unwrap_or_default();
        self.close_command_palette(window, cx);
        if !matches!(id, PaletteCommandId::Folder(_)) {
            self.recent_palette_commands.retain(|r| *r != id);
            self.recent_palette_commands.insert(0, id);
            self.recent_palette_commands.truncate(6);
        }

        match id {
            PaletteCommandId::Folder(step) => self.run_folder_step(step, typed, window, cx),
            PaletteCommandId::OpenReaderView if self.app.category == CategoryTab::Files => self.view_selected(window, cx),
            // For a copied picture this opens the text that was read in it.
            PaletteCommandId::OpenReaderView => self.open_reader_view(window, cx),
            PaletteCommandId::PasteSelected => {
                self.activate_selected(PasteStrategy::Auto, window, cx);
            }
            PaletteCommandId::PasteRichHtml => self.paste_rich_html(window, cx),
            PaletteCommandId::PasteAsMarkdown => self.paste_as_markdown(window, cx),
            PaletteCommandId::CopyOnlySelected => {
                self.activate_selected(PasteStrategy::CopyOnly, window, cx);
            }
            PaletteCommandId::TransformSelected(transform) => self.paste_transform(transform, None, window, cx),
            PaletteCommandId::SelectRow => self.select_current(window, cx),
            PaletteCommandId::EditSelected => {
                self.edit_selected(&crate::EditSelected, window, cx);
            }
            PaletteCommandId::OpenExternalEditor => {
                self.open_in_external_editor(window, cx);
            }
            PaletteCommandId::SaveToFile => {
                self.save_current_to_file(cx);
            }
            PaletteCommandId::TogglePin => {
                self.toggle_pin(&crate::TogglePin, window, cx);
            }
            PaletteCommandId::DeleteSelected => {
                self.delete_selected(&crate::DeleteSelected, window, cx);
            }
            PaletteCommandId::OpenSelectedUrl => {
                self.open_selected_url(&crate::OpenSelectedUrl, window, cx);
            }
            PaletteCommandId::PreviewLink => {
                self.preview_link(&crate::PreviewLink, window, cx);
            }
            PaletteCommandId::NewHistoryRecord => {
                self.open_new_history_form(window, cx);
            }
            PaletteCommandId::NewSnippet => {
                self.open_new_snippet_form(window, cx);
            }
            PaletteCommandId::NewSecret => {
                self.open_new_secret_form(window, cx);
            }
            PaletteCommandId::CreateAgentBundle => {
                self.create_bundle_action(&crate::CreateBundle, window, cx);
            }
            PaletteCommandId::OpenBundles => {
                self.open_bundles(&crate::OpenBundles, window, cx);
            }
            PaletteCommandId::PromotePrompt => {
                self.promote_prompt_action(&crate::PromotePrompt, window, cx);
            }
            PaletteCommandId::GrabScreenText => {
                self.grab_screen_text_action(&crate::GrabScreenText, window, cx);
            }
            PaletteCommandId::PickColor => {
                self.pick_color_action(&crate::PickColor, window, cx);
            }
            PaletteCommandId::ToggleDetail => self.switch_view(cx),
            PaletteCommandId::ToggleCompactMode => {
                self.toggle_compact_mode(&crate::ToggleCompactMode, window, cx);
            }
            PaletteCommandId::ToggleExpandPreview => {
                self.toggle_expand_preview(&crate::ToggleExpandPreview, window, cx);
            }
            PaletteCommandId::CycleScope => {
                self.cycle_scope(&crate::CycleScope, window, cx);
            }
            PaletteCommandId::ToggleIncognito => self.toggle_recording(cx),
            PaletteCommandId::SyncNow => self.trigger_sync_now_action(cx),
            PaletteCommandId::OpenSettings => {
                self.toggle_settings(&crate::OpenSettings, window, cx);
            }
            PaletteCommandId::OpenKeybindings => {
                self.open_keybindings_settings(window, cx);
            }
            PaletteCommandId::OpenOnboarding => {
                self.open_onboarding(window, cx);
            }
            PaletteCommandId::OpenKeyboardGuide => {
                self.toggle_keybind_overlay(cx);
            }
            PaletteCommandId::AdjustFontSize(delta) => {
                let next = (self.app.config.ui.clamped_font_size() + delta as f32).clamp(
                    kopipe_core::UiConfig::MIN_FONT_SIZE,
                    kopipe_core::UiConfig::MAX_FONT_SIZE,
                );
                let saved = self.edit_config(|cfg| cfg.ui.font_size = next);
                self.set_preview_font_size(next, window, cx);
                self.toast_saved(saved, format!("{}: {}px", self.l10n().font_size_title(), next.round() as u32), cx);
            }
            PaletteCommandId::ResetFontSize => {
                let default_sz = kopipe_core::UiConfig::DEFAULT_FONT_SIZE;
                let saved = self.edit_config(|cfg| cfg.ui.font_size = default_sz);
                self.set_preview_font_size(default_sz, window, cx);
                self.toast_saved(saved, format!("{}: {}px", self.l10n().font_size_title(), default_sz as u32), cx);
            }
            PaletteCommandId::SetWindowSize(w, h) => {
                let wf = w as f32;
                let hf = h as f32;
                let saved = self.edit_config(|cfg| (cfg.ui.width, cfg.ui.height) = (wf, hf));
                self.set_preview_window_size(wf, hf, cx);
                self.toast_saved(saved, format!("{}: {w}×{h}", self.l10n().window_size_title()), cx);
            }
            PaletteCommandId::SwitchTab(tab) => {
                self.settings_open = false;
                self.reader_view = None;
                self.switch_to_tab(tab, window, cx);
            }
            PaletteCommandId::SetLanguage(code) => {
                let saved = self.edit_config(|cfg| cfg.ui.language = code.to_string());
                self.toast_saved(saved, format!("{}: {code}", self.l10n().language_title()), cx);
            }
        }
    }

    pub(crate) fn trigger_sync_now_action(&mut self, cx: &mut Context<Self>) {
        let t = self.l10n();
        self.show_toast(
            t.pick(
                "Syncing via Tailscale...",
                "Tailscale 経由で同期中...",
                "正在通过 Tailscale 同步...",
                "Tailscale로 동기화 중...",
            ),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    let sync_res = backend::trigger_sync_now();
                    let refreshed = if sync_res.is_ok() {
                        Some(backend::load_initial_data())
                    } else {
                        None
                    };
                    (sync_res, refreshed)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let t = this.l10n();
                match result {
                    (Ok(summary), refreshed) => {
                        if let Some(data) = refreshed {
                            this.daemon_status = data.status;
                            this.app.load_history(data.hostname, data.items, data.snippets);
                            this.refresh_history_search(cx);
                            this.scroll_list_to_selected();
                        }
                        let msg = match t.0 {
                            kopipe_core::UiLanguage::En => format!(
                                "Synced with {} (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Ja => format!(
                                "{} と同期しました (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Zh => format!(
                                "已与 {} 同步 (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Ko => format!(
                                "{} 동기화 완료 (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                        };
                        this.show_toast(msg, cx);
                        if this.settings_open
                            && this.settings_section == crate::settings_view::SettingsSection::Sync
                        {
                            this.refresh_sync_dashboard(cx);
                        }
                    }
                    (Err(err), _) => {
                        let prefix = t.pick(
                            "Sync failed",
                            "同期に失敗しました",
                            "同步失败",
                            "동기화 실패",
                        );
                        this.show_toast(format!("{prefix}: {err}"), cx);
                        if this.settings_open
                            && this.settings_section == crate::settings_view::SettingsSection::Sync
                        {
                            this.refresh_sync_dashboard(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn edit_config(&mut self, edit: impl Fn(&mut KopipeConfig)) -> anyhow::Result<()> {
        let mut config = self.app.config.clone();
        edit(&mut config);
        backend::save_and_reload_config(&self.app.config, &config)?;
        self.app.config = config;
        edit(&mut self.settings_draft);
        Ok(())
    }

    fn toast_saved(&mut self, saved: anyhow::Result<()>, done: String, cx: &mut Context<Self>) {
        let message = match saved {
            Ok(()) => done,
            Err(err) => self.config_save_failed(&err),
        };
        self.show_toast(message, cx);
    }

    pub(crate) fn config_save_failed(&self, err: &anyhow::Error) -> String {
        format!("{}: {err}", self.l10n().pick("Settings not saved", "設定を保存できません", "设置未保存", "설정을 저장하지 못했습니다"))
    }

}
