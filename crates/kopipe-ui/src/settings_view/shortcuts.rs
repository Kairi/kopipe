use super::{SettingValue, SettingsSection};
use crate::{KopipeWindow, chrome, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{Shortcut, UiKeyAction, UiKeyChord};

pub(super) const TOGGLE_CARD: usize = 0;
pub(super) const DETAILS_CARD: usize = 1;
pub(super) const FIRST_UI_KEYBIND: usize = 2;

impl KopipeWindow {
    pub(super) fn draft_shortcut(&mut self, card: usize) -> &mut Shortcut {
        let keys = &mut self.settings_draft.shortcuts;
        if card == DETAILS_CARD {
            &mut keys.toggle_details
        } else {
            &mut keys.toggle
        }
    }

    pub(crate) fn open_keybindings_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        self.settings_select_section(SettingsSection::Keybindings, cx);
        let focus = self.settings_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn shortcut_card(&self, card: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.l10n();
        let keys = &self.settings_draft.shortcuts;
        let saved = &self.app.config.shortcuts;
        let inspection = &self.shortcuts_inspection;
        let (id, title, shortcut, saved_shortcut, command, conflict) = if card == DETAILS_CARD {
            (
                "layout-key-details",
                t.toggle_details_key_title(),
                &keys.toggle_details,
                &saved.toggle_details,
                inspection.details_command.as_str(),
                inspection.toggle_details.conflict.as_deref(),
            )
        } else {
            (
                "layout-key-toggle",
                t.toggle_key_title(),
                &keys.toggle,
                &saved.toggle,
                inspection.toggle_command.as_str(),
                inspection.toggle.conflict.as_deref(),
            )
        };
        // Ignore the saved-key conflict badge once the user picks a different draft key.
        let active_conflict = conflict.filter(|_| shortcut == saved_shortcut);
        let recording = self.is_recording_shortcut(card);
        let (description, label) = if !self.manages_shortcuts {
            (t.shortcut_elsewhere(), command.to_owned())
        } else if recording {
            (t.shortcut_recording_hint(), t.press_keys().to_owned())
        } else if shortcut.is_off() {
            (t.shortcut_card_hint(), t.off_label().to_owned())
        } else if active_conflict.is_some() {
            (
                t.pick(
                    "Conflict detected with another shortcut. Press Enter to pick a different key.",
                    "別のショートカットと競合しています。Enter で別のキーを設定してください。",
                    "与其他快捷键冲突。按 Enter 重新设置。",
                    "다른 단축키와 충돌합니다. Enter를 눌러 다른 키를 지정하세요.",
                ),
                shortcut.to_string(),
            )
        } else {
            (t.shortcut_card_hint(), shortcut.to_string())
        };
        self.setting_card(
            card,
            id,
            title,
            description,
            SettingValue::Keys(label, recording),
            cx,
        )
    }

    pub(crate) fn is_recording_shortcut(&self, card: usize) -> bool {
        self.shortcut_recorder.is_some()
            && self.settings_open
            && self.settings_section == SettingsSection::Keybindings
            && self.settings_focus_idx == card
            && self.settings_query.trim().is_empty()
    }

    pub(crate) fn is_recording_ui_keybind(&self, card: usize) -> bool {
        self.shortcut_recorder.is_some()
            && self.settings_open
            && self.settings_section == SettingsSection::Keybindings
            && self.settings_focus_idx == card
            && card >= FIRST_UI_KEYBIND
            && self.settings_query.trim().is_empty()
    }

    /// Takes the next keys before any shortcut inside kopipe can use them.
    pub(super) fn record_shortcut(&mut self, card: usize, window: &Window, cx: &mut Context<Self>) {
        if !self.manages_shortcuts {
            let cmd = if card == DETAILS_CARD {
                self.shortcuts_inspection.details_command.clone()
            } else {
                self.shortcuts_inspection.toggle_command.clone()
            };
            self.onboarding_copy_command(cmd, cx);
            return;
        }
        let popup = window.window_handle();
        let listener = cx.listener(move |this, event: &KeystrokeEvent, window: &mut Window, cx| {
            if window.window_handle() != popup {
                return;
            }
            if !this.is_recording_shortcut(card) {
                this.shortcut_recorder = None;
                return;
            }
            cx.stop_propagation();
            let key = &event.keystroke;
            let m = key.modifiers;
            let plain = !(m.control || m.alt || m.shift || m.platform);
            let shortcut = match key.key.as_str() {
                "escape" if plain => None,
                "backspace" if plain => Some(Shortcut::default()),
                name => match Shortcut::new(m.platform, m.control, m.alt, m.shift, name) {
                    Ok(shortcut) => Some(shortcut),
                    Err(_) => {
                        this.settings_status = Some(this.l10n().shortcut_rejected().into());
                        cx.notify();
                        return;
                    }
                },
            };
            this.finish_recording(card, shortcut, cx);
        });
        self.settings_status = None;
        self.shortcut_recorder = Some(cx.intercept_keystrokes(listener));
        cx.notify();
    }

    /// Records a popup-internal keybinding for one of the 12 customizable `UiKeyAction`s.
    pub(super) fn record_ui_keybind(
        &mut self,
        card: usize,
        action: UiKeyAction,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let popup = window.window_handle();
        let listener = cx.listener(move |this, event: &KeystrokeEvent, window: &mut Window, cx| {
            if window.window_handle() != popup {
                return;
            }
            if !this.is_recording_ui_keybind(card) {
                this.shortcut_recorder = None;
                return;
            }
            cx.stop_propagation();
            let key = &event.keystroke;
            let m = key.modifiers;
            let plain = !(m.control || m.alt || m.shift || m.platform);
            let next_chord = match key.key.as_str() {
                "escape" if plain => {
                    this.shortcut_recorder = None;
                    this.settings_status = None;
                    cx.notify();
                    return;
                }
                "backspace" if plain => action.default_chord(),
                name => match UiKeyChord::new(m.platform, m.control, m.alt, m.shift, name) {
                    Ok(chord) => match chord.validate_for_action(action) {
                        Ok(()) => chord,
                        Err(err) => {
                            this.settings_status = Some(err.to_string());
                            cx.notify();
                            return;
                        }
                    },
                    Err(err) => {
                        this.settings_status = Some(err.to_string());
                        cx.notify();
                        return;
                    }
                },
            };
            if let Some(conflict) = this.settings_draft.keybindings.conflict_for(action, &next_chord) {
                let conflict_name = this.l10n().keybinding_action_label(conflict);
                this.settings_status = Some(format!(
                    "{next_chord} {} {conflict_name}",
                    this.l10n().pick(
                        "is already used by",
                        "は既に使用中です:",
                        "已被占用:",
                        "키가 이미 사용 중입니다:",
                    )
                ));
                cx.notify();
                return;
            }
            this.settings_draft.keybindings.set(action, next_chord);
            this.shortcut_recorder = None;
            this.settings_status = None;
            cx.notify();
        });
        self.settings_status = None;
        self.shortcut_recorder = Some(cx.intercept_keystrokes(listener));
        cx.notify();
    }

    fn finish_recording(&mut self, card: usize, shortcut: Option<Shortcut>, cx: &mut Context<Self>) {
        self.shortcut_recorder = None;
        self.settings_status = None;
        if let Some(shortcut) = shortcut {
            *self.draft_shortcut(card) = shortcut;
        }
        cx.notify();
    }

    /// Hyprland keeps the keys that already open kopipe and runs them instead.
    pub(crate) fn record_own_shortcut(&mut self, details: bool, cx: &mut Context<Self>) -> bool {
        let Some(card) = [TOGGLE_CARD, DETAILS_CARD]
            .into_iter()
            .find(|card| self.is_recording_shortcut(*card))
        else {
            return false;
        };
        let keys = &self.app.config.shortcuts;
        let pressed = if details {
            &keys.toggle_details
        } else {
            &keys.toggle
        }
        .clone();
        self.finish_recording(card, Some(pressed), cx);
        true
    }

    pub(super) fn render_settings_keybindings_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let inspection = &self.shortcuts_inspection;
        let toggle_cmd = inspection.toggle_command.clone();
        let details_cmd = inspection.details_command.clone();
        let has_conflict =
            inspection.toggle.conflict.is_some() || inspection.toggle_details.conflict.is_some();

        let desktop_banner = div()
            .id("keybindings-desktop-banner")
            .test_support()
            .flex_shrink_0()
            .v_flex()
            .gap_1p5()
            .p_3()
            .rounded_lg()
            .bg(self.surface_alpha())
            .border_1()
            .border_color(rgb(if has_conflict { p.warning() } else { p.border }))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.foreground))
                            .child(icons::icon_glyph(icons::KEYBOARD, rgb(p.accent)))
                            .child(t.desktop_shortcut_guide_title(inspection.desktop)),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(self.inner_alpha())
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .child(inspection.desktop.display_name()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(t.desktop_shortcut_guide_body(inspection.desktop)),
            )
            .when_some(inspection.toggle.conflict.clone(), |el, owner| {
                el.child(
                    div()
                        .id("keybindings-toggle-conflict")
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(rgb(p.warning()))
                        .child(icons::icon_glyph(icons::WARN, rgb(p.warning())))
                        .child(format!(
                            "{} {} {owner}",
                            self.app.config.shortcuts.toggle,
                            t.pick(
                                "is already used by",
                                "は既に使用中です:",
                                "已被占用:",
                                "키가 이미 사용 중입니다:",
                            )
                        )),
                )
            })
            .when_some(inspection.toggle_details.conflict.clone(), |el, owner| {
                el.child(
                    div()
                        .id("keybindings-details-conflict")
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(rgb(p.warning()))
                        .child(icons::icon_glyph(icons::WARN, rgb(p.warning())))
                        .child(format!(
                            "{} {} {owner}",
                            self.app.config.shortcuts.toggle_details,
                            t.pick(
                                "is already used by",
                                "は既に使用中です:",
                                "已被占用:",
                                "키가 이미 사용 중입니다:",
                            )
                        )),
                )
            })
            .when_some(inspection.note.clone(), |el, note| {
                el.child(div().text_xs().text_color(rgb(p.warning())).child(note))
            })
            .when(!self.manages_shortcuts, |el| {
                let c1 = toggle_cmd.clone();
                let c2 = details_cmd.clone();
                el.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .pt_1()
                        .child(
                            chrome::button(
                                "keybindings-copy-toggle-cmd",
                                icons::COPY,
                                &toggle_cmd,
                                None,
                                chrome::ButtonTone::Secondary,
                                p,
                            )
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.onboarding_copy_command(c1.clone(), cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            chrome::button(
                                "keybindings-copy-details-cmd",
                                icons::COPY,
                                &details_cmd,
                                None,
                                chrome::ButtonTone::Ghost,
                                p,
                            )
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.onboarding_copy_command(c2.clone(), cx);
                            }))
                            .test_support(),
                        ),
                )
            });

        let ui_header = div()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .justify_between()
            .pt_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.muted))
                    .child(t.pick(
                        "Popup shortcuts · Click or Enter to rebind, Backspace for default",
                        "ポップアップ内のキーバインド · クリック／Enter で変更、Backspace で初期値",
                        "弹窗内快捷键 · 点击或按 Enter 重新绑定，Backspace 恢复默认",
                        "팝업 단축키 · 클릭/Enter로 변경, Backspace로 기본값 복원",
                    )),
            )
            .child(
                chrome::button(
                    "keybindings-reset-defaults",
                    icons::RESTORE,
                    t.reset_keybindings_btn(),
                    None,
                    chrome::ButtonTone::Ghost,
                    p,
                )
                .text_xs()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.shortcut_recorder = None;
                    this.settings_draft.keybindings.reset_defaults();
                    this.settings_status = Some(
                        this.l10n()
                            .pick(
                                "Keybindings reset — press Ctrl+S to save",
                                "キーバインドを初期値に戻しました。Ctrl+S で保存します",
                                "快捷键已重置，按 Ctrl+S 保存",
                                "단축키가 초기화되었습니다. Ctrl+S로 저장하세요",
                            )
                            .to_owned(),
                    );
                    let focus = this.settings_focus.clone();
                    window.focus(&focus, cx);
                    cx.notify();
                }))
                .test_support(),
            );

        self.settings_cards()
            .gap_2()
            .child(desktop_banner)
            .child(self.shortcut_card(TOGGLE_CARD, cx))
            .child(self.shortcut_card(DETAILS_CARD, cx))
            .child(ui_header)
            .children(UiKeyAction::ALL.into_iter().enumerate().map(|(offset, action)| {
                let card = FIRST_UI_KEYBIND + offset;
                let recording = self.is_recording_ui_keybind(card);
                let chord = self.settings_draft.keybindings.get(action);
                let label = if recording {
                    t.press_keys().to_owned()
                } else {
                    chord.to_string()
                };
                let desc = if recording {
                    t.ui_keybind_recording_hint()
                } else {
                    t.keybinding_action_desc(action)
                };
                let id = ui_keybind_card_id(action);
                self.setting_card(
                    card,
                    id,
                    t.keybinding_action_label(action),
                    desc,
                    SettingValue::Keys(label, recording),
                    cx,
                )
            }))
            .into_any_element()
    }
}

fn ui_keybind_card_id(action: UiKeyAction) -> &'static str {
    match action {
        UiKeyAction::ToggleDetail => "kb-toggle-detail",
        UiKeyAction::SelectRow => "kb-select-row",
        UiKeyAction::TogglePin => "kb-toggle-pin",
        UiKeyAction::DeleteSelected => "kb-delete-selected",
        UiKeyAction::EditSelected => "kb-edit-selected",
        UiKeyAction::OpenReader => "kb-open-reader",
        UiKeyAction::OpenSettings => "kb-open-settings",
        UiKeyAction::OpenCommandPalette => "kb-open-command-palette",
        UiKeyAction::CycleScope => "kb-cycle-scope",
        UiKeyAction::NewItem => "kb-new-item",
        UiKeyAction::ToggleCompact => "kb-toggle-compact",
        UiKeyAction::ToggleExpandPreview => "kb-toggle-expand-preview",
    }
}
