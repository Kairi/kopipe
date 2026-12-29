use super::{SettingValue, SettingsSection};
use crate::KopipeWindow;
use gpui_kit::*;
use kopipe_core::Shortcut;

pub(super) const TOGGLE_CARD: usize = 3;
pub(super) const DETAILS_CARD: usize = 4;
pub(super) const FIRST_TAB: usize = 5;

impl KopipeWindow {
    pub(super) fn draft_shortcut(&mut self, card: usize) -> &mut Shortcut {
        let keys = &mut self.settings_draft.shortcuts;
        if card == DETAILS_CARD { &mut keys.toggle_details } else { &mut keys.toggle }
    }

    pub(super) fn shortcut_card(&self, card: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.l10n();
        let keys = &self.settings_draft.shortcuts;
        let (id, title, shortcut, command) = if card == DETAILS_CARD {
            ("layout-key-details", t.toggle_details_key_title(), &keys.toggle_details, "kopipe toggle --details")
        } else {
            ("layout-key-toggle", t.toggle_key_title(), &keys.toggle, "kopipe toggle")
        };
        let recording = self.is_recording_shortcut(card);
        let (description, label) = if !self.manages_shortcuts {
            (t.shortcut_elsewhere(), command.to_owned())
        } else if recording {
            (t.shortcut_recording_hint(), t.press_keys().to_owned())
        } else if shortcut.is_off() {
            (t.shortcut_card_hint(), t.off_label().to_owned())
        } else {
            (t.shortcut_card_hint(), shortcut.to_string())
        };
        self.setting_card(card, id, title, description, SettingValue::Keys(label, recording), cx)
    }

    pub(crate) fn is_recording_shortcut(&self, card: usize) -> bool {
        self.shortcut_recorder.is_some()
            && self.settings_open
            && self.settings_section == SettingsSection::TabsAndLayout
            && self.settings_focus_idx == card
            && self.settings_query.trim().is_empty()
    }

    /// Takes the next keys before any shortcut inside kopipe can use them.
    pub(super) fn record_shortcut(&mut self, card: usize, window: &Window, cx: &mut Context<Self>) {
        if !self.manages_shortcuts {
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
        let Some(card) = [TOGGLE_CARD, DETAILS_CARD].into_iter().find(|card| self.is_recording_shortcut(*card)) else {
            return false;
        };
        let keys = &self.app.config.shortcuts;
        let pressed = if details { &keys.toggle_details } else { &keys.toggle }.clone();
        self.finish_recording(card, Some(pressed), cx);
        true
    }
}
