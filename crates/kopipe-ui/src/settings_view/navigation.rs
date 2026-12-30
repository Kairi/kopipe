use super::{
    APPEAR_FONT_SIZE, APPEAR_LANGUAGE, APPEAR_OPACITY, APPEAR_THEME, APPEAR_WINDOW_SIZE,
    SettingsSection,
};
use super::history_sync::RELAY_LIMITS;
use super::shortcuts::{DETAILS_CARD, FIRST_UI_KEYBIND, TOGGLE_CARD};
use super::tabs::FIRST_TAB;
use crate::{KopipeWindow, backend};
use gpui_kit::*;
use kopipe_core::{
    ALL_TAB_IDS, DefaultPasteAction, HistoryConfig, PasswordManagerPolicy, SecretAccessPolicy,
    SyncRole, THEME_PRESETS, UiConfig, UiKeyAction, VaultKeyStorage,
};

fn cycle_step<T: Copy + PartialEq>(current: T, choices: &[T], delta: isize) -> T {
    let len = choices.len();
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    let next = if delta >= 0 {
        (idx + delta as usize) % len
    } else {
        let step = (-delta) as usize % len;
        (idx + len - step) % len
    };
    choices[next]
}

pub(super) fn step_index(idx: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    if delta >= 0 {
        (idx + delta as usize) % len
    } else {
        let step = (-delta) as usize % len;
        (idx + len - step) % len
    }
}


impl KopipeWindow {
    pub(super) fn settings_tab_lists(&self) -> (Vec<String>, Vec<String>) {
        let mut enabled: Vec<String> = self
            .settings_draft
            .ui
            .tabs
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| ALL_TAB_IDS.contains(&s.as_str()))
            .collect();
        if enabled.is_empty() {
            enabled.push("all".to_string());
        }
        let disabled: Vec<String> = ALL_TAB_IDS
            .iter()
            .filter(|id| !enabled.iter().any(|e| e == **id))
            .map(|s| (*s).to_string())
            .collect();
        (enabled, disabled)
    }


    pub(super) fn settings_item_count(&self) -> usize {
        match self.settings_section {
            SettingsSection::Appearance => 5,
            SettingsSection::TabsAndLayout => {
                let (enabled, disabled) = self.settings_tab_lists();
                FIRST_TAB + enabled.len() + disabled.len()
            }
            SettingsSection::Features => 8,
            SettingsSection::PrivacyAndSecrets => 4,
            SettingsSection::AgentAndMcp => 8,
            SettingsSection::HistoryAndPaste => 4,
            SettingsSection::Sync => 12,
            SettingsSection::Keybindings => FIRST_UI_KEYBIND + UiKeyAction::ALL.len(),
        }
    }

    pub(super) fn settings_scroll_index(&self, item_idx: usize) -> usize {
        match self.settings_section {
            SettingsSection::Sync if item_idx > 0 => item_idx + 1,
            SettingsSection::Keybindings => {
                if item_idx >= FIRST_UI_KEYBIND {
                    item_idx + 2
                } else {
                    item_idx + 1
                }
            }
            _ => item_idx,
        }
    }

    pub(crate) fn refresh_sync_dashboard(&mut self, cx: &mut Context<Self>) {
        self.sync_dashboard_loading = true;
        cx.notify();
        self.sync_dashboard_task = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async { backend::load_sync_dashboard() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sync_dashboard = Some(snapshot);
                this.sync_dashboard_loading = false;
                cx.notify();
            });
        }));
    }

    pub(crate) fn refresh_vault_key_status(&mut self, cx: &mut Context<Self>) {
        let policy = self.settings_draft.privacy.vault_key_storage;
        self.vault_key_status_task = Some(cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { backend::load_vault_key_status(policy) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.vault_key_status = Some(status);
                cx.notify();
            });
        }));
    }

    pub(crate) fn settings_select_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.settings_section = section;
        self.settings_focus_idx = 0;
        self.settings_scroll.scroll_to_item(0);
        self.sync_focus = None;
        if section == SettingsSection::Sync {
            self.refresh_sync_dashboard(cx);
            self.sync_focus_first = true;
            self.poll_sync_setup(cx);
        } else if section == SettingsSection::PrivacyAndSecrets {
            self.refresh_vault_key_status(cx);
            cx.notify();
        } else if section == SettingsSection::Keybindings {
            self.refresh_shortcuts_inspection(cx);
            cx.notify();
        } else {
            cx.notify();
        }
    }

    pub(crate) fn settings_move_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = step_index(self.settings_section as usize, SettingsSection::ALL.len(), delta);
        self.settings_select_section(SettingsSection::ALL[next], cx);
    }

    pub(crate) fn settings_move_item(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.move_sync_focus(delta) {
            cx.notify();
            return;
        }
        let len = self.settings_item_count();
        if len == 0 {
            return;
        }
        let next = step_index(self.settings_focus_idx.min(len - 1), len, delta);
        self.settings_focus_idx = next;
        self.settings_scroll
            .scroll_to_item(self.settings_scroll_index(next));
        cx.notify();
    }


    pub(crate) fn settings_activate_focused_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_section == SettingsSection::Sync
            && let Some(act) = self.focused_sync_act()
        {
            self.run_sync_act(act, cx);
            return;
        }
        let idx = self
            .settings_focus_idx
            .min(self.settings_item_count().saturating_sub(1));
        if self.settings_section == SettingsSection::TabsAndLayout && idx >= FIRST_TAB {
            let (enabled, disabled) = self.settings_tab_lists();
            let tab_pos = idx - FIRST_TAB;
            if let Some(tab_id) = enabled.get(tab_pos) {
                if self.settings_draft.ui.tabs.len() > 1 {
                    self.settings_draft
                        .ui
                        .tabs
                        .retain(|t| !t.eq_ignore_ascii_case(tab_id));
                    self.settings_status = None;
                }
            } else if let Some(tab_id) = disabled.get(tab_pos.saturating_sub(enabled.len())) {
                self.settings_draft.ui.tabs.push(tab_id.clone());
                self.settings_status = None;
            }
            cx.notify();
            return;
        }
        if self.settings_section == SettingsSection::Keybindings {
            if [TOGGLE_CARD, DETAILS_CARD].contains(&idx) {
                self.record_shortcut(idx, window, cx);
            } else if let Some(&action) = UiKeyAction::ALL.get(idx.saturating_sub(FIRST_UI_KEYBIND))
            {
                self.record_ui_keybind(idx, action, window, cx);
            }
            return;
        }
        self.settings_step_focused_item(1, window, cx);
    }

    pub(crate) fn settings_step_focused_item(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Left and right change settings, not the connection controls.
        if self.settings_section == SettingsSection::Sync && self.focused_sync_act().is_some() {
            return;
        }
        let idx = self
            .settings_focus_idx
            .min(self.settings_item_count().saturating_sub(1));
        match (self.settings_section, idx) {
            (SettingsSection::Appearance, APPEAR_LANGUAGE) => {
                let langs = ["auto", "en", "ja", "zh", "ko"];
                let cur = self.settings_draft.ui.language.trim().to_ascii_lowercase();
                let pos = langs.iter().position(|&c| c == cur).unwrap_or(0);
                self.settings_draft.ui.language =
                    langs[step_index(pos, langs.len(), delta)].to_string();
            }
            (SettingsSection::Appearance, APPEAR_FONT_SIZE) => {
                let sizes = [13.0f32, 14.0, 16.0, 18.0, 20.0];
                let cur = self.settings_draft.ui.clamped_font_size();
                let pos = sizes
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.5)
                    .unwrap_or(2);
                self.set_draft_font_size(sizes[step_index(pos, sizes.len(), delta)], window, cx);
            }
            (SettingsSection::Appearance, APPEAR_WINDOW_SIZE) => {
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
                let (nw, nh) = presets[step_index(pos, presets.len(), delta)];
                self.set_draft_window_size(nw, nh, cx);
            }
            (SettingsSection::Appearance, APPEAR_OPACITY) => {
                let steps = [1.0f32, 0.90, 0.80, 0.70, 0.60];
                let cur = self.settings_draft.theme.opacity;
                let pos = steps
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.03)
                    .unwrap_or(1);
                let next = steps[step_index(pos, steps.len(), delta)];
                self.settings_draft.theme.opacity = next;
                self.preview_opacity = next;
            }
            (SettingsSection::Appearance, APPEAR_THEME) => {
                let cur = self.settings_draft.theme.preset.to_ascii_lowercase();
                let pos = THEME_PRESETS
                    .iter()
                    .position(|(id, _)| *id == cur || (*id == "auto" && cur == "omarchy"))
                    .unwrap_or(0);
                let next_id = THEME_PRESETS[step_index(pos, THEME_PRESETS.len(), delta)]
                    .0
                    .to_string();
                self.settings_draft.theme.preset = next_id.clone();
                self.palette = crate::popup_palette(
                    &next_id,
                    kopipe_platform::load_platform_theme(),
                    cx,
                );
            }
            (SettingsSection::TabsAndLayout, 0) => {
                let positions = ["cursor", "mouse", "center"];
                let cur = self.settings_draft.ui.position.to_ascii_lowercase();
                let pos = positions.iter().position(|&p| p == cur).unwrap_or(0);
                self.settings_draft.ui.position =
                    positions[step_index(pos, positions.len(), delta)].to_string();
            }
            (SettingsSection::TabsAndLayout, 1) => {
                self.settings_draft.ui.compact_mode = !self.settings_draft.ui.compact_mode;
            }
            (SettingsSection::TabsAndLayout, 2) => {
                self.settings_draft.ui.pins_first = !self.settings_draft.ui.pins_first;
            }
            (SettingsSection::TabsAndLayout, idx) if idx >= FIRST_TAB => {
                let (enabled, _) = self.settings_tab_lists();
                let tab_pos = idx - FIRST_TAB;
                if let Some(tab_id) = enabled.get(tab_pos)
                    && let Some(pos) = self
                        .settings_draft
                        .ui
                        .tabs
                        .iter()
                        .position(|t| t.eq_ignore_ascii_case(tab_id))
                {
                    if delta < 0 && pos > 0 {
                        self.settings_draft.ui.tabs.swap(pos, pos - 1);
                        self.settings_focus_idx = idx.saturating_sub(1);
                    } else if delta > 0 && pos + 1 < self.settings_draft.ui.tabs.len() {
                        self.settings_draft.ui.tabs.swap(pos, pos + 1);
                        self.settings_focus_idx = idx + 1;
                    }
                }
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
            (SettingsSection::Features, 7) => {
                self.settings_draft.features.rich_text = !self.settings_draft.features.rich_text;
            }
            (SettingsSection::PrivacyAndSecrets, 0) => {
                self.settings_draft.privacy.secret_detection =
                    !self.settings_draft.privacy.secret_detection;
            }
            (SettingsSection::PrivacyAndSecrets, 1) => {
                self.settings_draft.privacy.password_manager_policy = cycle_step(
                    self.settings_draft.privacy.password_manager_policy,
                    &[PasswordManagerPolicy::Skip, PasswordManagerPolicy::Quarantine],
                    delta,
                );
            }
            (SettingsSection::PrivacyAndSecrets, 2) => {
                self.settings_draft.privacy.secret_ttl_hours = cycle_step(
                    self.settings_draft.privacy.secret_ttl_hours,
                    &[1, 6, 24, 168, 0],
                    delta,
                );
            }
            (SettingsSection::PrivacyAndSecrets, 3) => {
                self.settings_draft.privacy.vault_key_storage = cycle_step(
                    self.settings_draft.privacy.vault_key_storage,
                    &[
                        VaultKeyStorage::Auto,
                        VaultKeyStorage::Keyring,
                        VaultKeyStorage::File,
                    ],
                    delta,
                );
            }
            (SettingsSection::AgentAndMcp, 0) => {
                self.settings_draft.mcp.secret_access_policy = cycle_step(
                    self.settings_draft.mcp.secret_access_policy,
                    &[
                        SecretAccessPolicy::Ask,
                        SecretAccessPolicy::AllowSession,
                        SecretAccessPolicy::Deny,
                    ],
                    delta,
                );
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
            (SettingsSection::AgentAndMcp, 5) => {
                self.settings_draft.mcp.tailscale_enabled =
                    !self.settings_draft.mcp.tailscale_enabled;
            }
            (SettingsSection::AgentAndMcp, 6) => {
                self.settings_draft.mcp.tailscale_read_only =
                    !self.settings_draft.mcp.tailscale_read_only;
            }
            (SettingsSection::AgentAndMcp, 7) => {
                self.settings_draft.mcp.tailscale_bundle_only =
                    !self.settings_draft.mcp.tailscale_bundle_only;
            }
            (SettingsSection::HistoryAndPaste, 0) => {
                self.settings_draft.paste.default_action = cycle_step(
                    self.settings_draft.paste.default_action,
                    &[DefaultPasteAction::Paste, DefaultPasteAction::CopyOnly],
                    delta,
                );
            }
            (SettingsSection::HistoryAndPaste, 1) => {
                let current = self.settings_draft.history.max_history_items;
                let presets = &HistoryConfig::MAX_HISTORY_PRESETS;
                self.settings_draft.history.max_history_items = if presets.contains(&current) {
                    cycle_step(current, presets, delta)
                } else if delta >= 0 {
                    presets.iter().copied().find(|&v| v > current).unwrap_or(presets[0])
                } else {
                    presets.iter().copied().rev().find(|&v| v < current).unwrap_or(*presets.last().unwrap())
                };
            }
            (SettingsSection::HistoryAndPaste, 2) => {
                self.settings_draft.history.retention_days = cycle_step(
                    self.settings_draft.history.retention_days,
                    &[7, 30, 90, 365],
                    delta,
                );
            }
            (SettingsSection::HistoryAndPaste, 3) => {
                let dirs = ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"];
                let pos = dirs
                    .iter()
                    .position(|&d| d == self.settings_draft.ui.export_dir.as_str())
                    .unwrap_or(3);
                self.settings_draft.ui.export_dir =
                    dirs[step_index(pos, dirs.len(), delta)].to_string();
            }
            (SettingsSection::Sync, 0) => {
                self.settings_draft.sync.enabled = !self.settings_draft.sync.enabled;
            }
            (SettingsSection::Sync, 1) => {
                self.settings_draft.sync.role = cycle_step(
                    self.settings_draft.sync.role,
                    &[SyncRole::Client, SyncRole::Hub],
                    delta,
                );
            }
            (SettingsSection::Sync, 2) => {
                self.settings_draft.sync.relay_only = !self.settings_draft.sync.relay_only;
            }
            (SettingsSection::Sync, 3) => {
                self.settings_draft.sync.interval_secs = cycle_step(
                    self.settings_draft.sync.interval_secs,
                    &[5, 15, 30, 60],
                    delta,
                );
            }
            (SettingsSection::Sync, 4) => {
                self.settings_draft.sync.sync_history = !self.settings_draft.sync.sync_history;
            }
            (SettingsSection::Sync, 5) => {
                self.settings_draft.sync.sync_snippets = !self.settings_draft.sync.sync_snippets;
            }
            (SettingsSection::Sync, 6) => {
                self.settings_draft.sync.sync_bundles = !self.settings_draft.sync.sync_bundles;
            }
            (SettingsSection::Sync, 7) => {
                self.settings_draft.sync.sync_shell_history =
                    !self.settings_draft.sync.sync_shell_history;
            }
            (SettingsSection::Sync, 8) => {
                self.settings_draft.sync.auto_copy_remote =
                    !self.settings_draft.sync.auto_copy_remote;
            }
            (SettingsSection::Sync, 9) => {
                self.settings_draft.sync.event_retention_days = cycle_step(
                    self.settings_draft.sync.event_retention_days,
                    &[7, 30, 90, 0],
                    delta,
                );
            }
            (SettingsSection::Sync, 10) => {
                self.settings_draft.sync.max_sync_events = cycle_step(
                    self.settings_draft.sync.max_sync_events,
                    &[2_000, 10_000, 50_000, 0],
                    delta,
                );
            }
            (SettingsSection::Sync, 11) => {
                self.settings_draft.sync.max_relay_bytes =
                    cycle_step(self.settings_draft.sync.max_relay_bytes, &RELAY_LIMITS, delta);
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

    pub(super) fn settings_section_modified(&self, sec: SettingsSection) -> bool {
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
            SettingsSection::Sync => d.sync != c.sync,
            SettingsSection::Keybindings => {
                d.shortcuts != c.shortcuts || d.keybindings != c.keybindings
            }
        }
    }

    pub(crate) fn save_settings_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_recorder = None;
        match backend::save_and_reload_config(&self.app.config, &self.settings_draft) {
            Ok(()) => {
                self.apply_config(self.settings_draft.clone(), window, cx);
                self.settings_status = None;
                if self.settings_section == SettingsSection::Sync {
                    self.refresh_sync_dashboard(cx);
                } else if self.settings_section == SettingsSection::PrivacyAndSecrets {
                    self.refresh_vault_key_status(cx);
                } else if self.settings_section == SettingsSection::Keybindings {
                    self.refresh_shortcuts_inspection(cx);
                }
                self.show_toast(
                    self.l10n().pick(
                        "Settings saved",
                        "設定を保存しました",
                        "设置已保存",
                        "설정을 저장했습니다",
                    ),
                    cx,
                );
            }
            Err(err) => {
                self.settings_status = Some(self.config_save_failed(&err));
            }
        }
        cx.notify();
    }
}
