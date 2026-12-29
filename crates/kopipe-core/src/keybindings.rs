use crate::shortcut::{NAMED_KEYS, canonical_key};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A validated key chord for popup-internal UI actions (such as `Ctrl+X`, `Ctrl+E`, or `Space`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UiKeyChord {
    logo: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

impl UiKeyChord {
    pub fn new(logo: bool, ctrl: bool, alt: bool, shift: bool, key: &str) -> Result<Self> {
        let key = canonical_key(key)
            .with_context(|| format!("The key '{key}' cannot be used in a UI keybinding"))?;
        let function_key = key.len() > 1 && key.starts_with('F');
        let has_primary_mod = logo || ctrl || alt;

        if !has_primary_mod {
            let allowed_unmodified =
                (!shift && key == "Space") || function_key;
            ensure!(
                allowed_unmodified,
                "Add Ctrl, Alt, or Super to '{key}' (only Space and F1–F24 work without modifiers)"
            );
        }

        let chord = Self {
            logo,
            ctrl,
            alt,
            shift,
            key,
        };
        if let Some(reason) = chord.reserved_reason() {
            bail!("{chord} is reserved: {reason}");
        }
        Ok(chord)
    }

    pub fn logo(&self) -> bool {
        self.logo
    }

    pub fn ctrl(&self) -> bool {
        self.ctrl
    }

    pub fn alt(&self) -> bool {
        self.alt
    }

    pub fn shift(&self) -> bool {
        self.shift
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn is_plain_space(&self) -> bool {
        !self.logo && !self.ctrl && !self.alt && !self.shift && self.key == "Space"
    }

    /// Ensures this chord is safe for `action` (plain `Space` is restricted to `ToggleDetail`
    /// because only `ToggleDetail` yields `Space` while typing or composing in search).
    pub fn validate_for_action(&self, action: UiKeyAction) -> Result<()> {
        if self.is_plain_space() && action != UiKeyAction::ToggleDetail {
            bail!(
                "Plain Space can only be assigned to keybindings.toggle_detail (other actions would block typing spaces in search)"
            );
        }
        Ok(())
    }

    /// Formats the chord for GPUI `KeyBinding::new` (e.g. `ctrl-shift-p`, `space`, `ctrl-,`).
    pub fn to_gpui_keystroke(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("ctrl".to_owned());
        }
        if self.alt {
            parts.push("alt".to_owned());
        }
        if self.shift {
            parts.push("shift".to_owned());
        }
        if self.logo {
            parts.push("super".to_owned());
        }
        let key_part = NAMED_KEYS
            .iter()
            .find(|(name, ..)| *name == self.key)
            .map_or_else(
                || self.key.to_ascii_lowercase(),
                |(_, _, ui)| (*ui).to_owned(),
            );
        parts.push(key_part);
        parts.join("-")
    }

    /// Returns why a chord cannot be assigned to a customizable browsing action.
    fn reserved_reason(&self) -> Option<&'static str> {
        let k = self.key.as_str();
        if matches!(k, "Escape") {
            return Some("used to close or cancel");
        }
        if matches!(k, "Backspace" | "Delete") {
            return Some("used to edit text");
        }
        if matches!(k, "Tab" | "Enter" | "Up" | "Down" | "Left" | "Right" | "PageUp" | "PageDown" | "Home" | "End")
            && !self.logo
            && !(self.ctrl && self.alt)
        {
            return Some("used for navigation, pasting, or switching tabs");
        }
        // Only-Ctrl core input, navigation, tab-jump, and fixed popup shortcuts
        if self.ctrl && !self.alt && !self.logo && !self.shift {
            if matches!(k, "A" | "C" | "V" | "N" | "P" | "Z") {
                return Some("used for search editing, navigation, or undo");
            }
            if matches!(k, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8") {
                return Some("used to jump to tabs and settings sections");
            }
            if matches!(k, "B" | "I" | "K" | "M" | "O" | "T" | "Space") {
                return Some("used by a fixed kopipe popup shortcut");
            }
        }
        // Ctrl+Shift tab jumps, clipboard paste/copy, destructive confirmations, and fixed popup shortcuts
        if self.ctrl && self.shift && !self.alt && !self.logo {
            if matches!(k, "1" | "2" | "3" | "4" | "5" | "6" | "7") {
                return Some("used to jump to bottom-row tabs");
            }
            if matches!(k, "C" | "V") {
                return Some("used for clipboard copy or paste in text fields");
            }
            if k == "D" {
                return Some("used to confirm discard or permanent deletion");
            }
            if matches!(k, "B" | "E" | "L" | "O" | "S") {
                return Some("used by a fixed kopipe popup shortcut");
            }
        }
        // Super/Cmd editing and window shortcuts (macOS Cmd+A/C/V/X/Z/Q/W, Cmd+Shift+Z)
        if self.logo && !self.ctrl && !self.alt {
            if !self.shift && matches!(k, "A" | "C" | "V" | "X" | "Z" | "Q" | "W") {
                return Some("used for system or macOS text-editing shortcuts");
            }
            if self.shift && k == "Z" {
                return Some("used for macOS redo");
            }
        }
        // Alt quick-paste, one-hand cycle, and 14 tab mnemonics
        if self.alt && !self.ctrl && !self.logo && !self.shift {
            if matches!(k, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") {
                return Some("used for quick paste by number");
            }
            if matches!(
                k,
                "V" | "H" | "F" | "S" | "A" | "L" | "E" | "B" | "T" | "I" | "U" | "R" | "C" | "P" | "K"
            ) {
                return Some("used for tab mnemonics or one-hand paste");
            }
        }
        None
    }
}

impl fmt::Display for UiKeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.logo, "Super"),
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

impl FromStr for UiKeyChord {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let trimmed = text.trim();
        ensure!(!trimmed.is_empty(), "UI keybinding cannot be empty");
        let mut names: Vec<_> = trimmed.split('+').map(str::trim).collect();
        let key = names.pop().unwrap_or_default();
        let (mut logo, mut ctrl, mut alt, mut shift) = (false, false, false, false);
        for name in names {
            match name.to_ascii_lowercase().as_str() {
                "super" | "win" | "cmd" | "meta" => logo = true,
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ => bail!(
                    "Write the keybinding like Ctrl+E or Space. '{name}' is not Super, Ctrl, Alt, or Shift"
                ),
            }
        }
        Self::new(logo, ctrl, alt, shift, key)
    }
}

impl TryFrom<String> for UiKeyChord {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<UiKeyChord> for String {
    fn from(chord: UiKeyChord) -> Self {
        chord.to_string()
    }
}

/// The 12 core popup actions whose keybindings can be customized in `[keybindings]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiKeyAction {
    ToggleDetail,
    SelectRow,
    TogglePin,
    DeleteSelected,
    EditSelected,
    OpenReader,
    OpenSettings,
    OpenCommandPalette,
    CycleScope,
    NewItem,
    ToggleCompact,
    ToggleExpandPreview,
}

impl UiKeyAction {
    pub const ALL: [Self; 12] = [
        Self::ToggleDetail,
        Self::SelectRow,
        Self::TogglePin,
        Self::DeleteSelected,
        Self::EditSelected,
        Self::OpenReader,
        Self::OpenSettings,
        Self::OpenCommandPalette,
        Self::CycleScope,
        Self::NewItem,
        Self::ToggleCompact,
        Self::ToggleExpandPreview,
    ];

    pub fn config_field(self) -> &'static str {
        match self {
            Self::ToggleDetail => "toggle_detail",
            Self::SelectRow => "select_row",
            Self::TogglePin => "toggle_pin",
            Self::DeleteSelected => "delete_selected",
            Self::EditSelected => "edit_selected",
            Self::OpenReader => "open_reader",
            Self::OpenSettings => "open_settings",
            Self::OpenCommandPalette => "open_command_palette",
            Self::CycleScope => "cycle_scope",
            Self::NewItem => "new_item",
            Self::ToggleCompact => "toggle_compact",
            Self::ToggleExpandPreview => "toggle_expand_preview",
        }
    }

    pub fn default_chord(self) -> UiKeyChord {
        let make = |ctrl, shift, key: &str| UiKeyChord {
            logo: false,
            ctrl,
            alt: false,
            shift,
            key: key.to_owned(),
        };
        match self {
            Self::ToggleDetail => make(false, false, "Space"),
            Self::SelectRow => make(true, false, "X"),
            Self::TogglePin => make(true, false, "S"),
            Self::DeleteSelected => make(true, false, "D"),
            Self::EditSelected => make(true, false, "E"),
            Self::OpenReader => make(true, false, "R"),
            Self::OpenSettings => make(true, false, ","),
            Self::OpenCommandPalette => make(true, true, "P"),
            Self::CycleScope => make(true, false, "F"),
            Self::NewItem => make(true, true, "A"),
            Self::ToggleCompact => make(true, false, "/"),
            Self::ToggleExpandPreview => make(true, false, "L"),
        }
    }
}

/// Customizable popup-internal keybindings stored under `[keybindings]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiKeybindingsConfig {
    pub toggle_detail: UiKeyChord,
    pub select_row: UiKeyChord,
    pub toggle_pin: UiKeyChord,
    pub delete_selected: UiKeyChord,
    pub edit_selected: UiKeyChord,
    pub open_reader: UiKeyChord,
    pub open_settings: UiKeyChord,
    pub open_command_palette: UiKeyChord,
    pub cycle_scope: UiKeyChord,
    pub new_item: UiKeyChord,
    pub toggle_compact: UiKeyChord,
    pub toggle_expand_preview: UiKeyChord,
}

impl Default for UiKeybindingsConfig {
    fn default() -> Self {
        Self {
            toggle_detail: UiKeyAction::ToggleDetail.default_chord(),
            select_row: UiKeyAction::SelectRow.default_chord(),
            toggle_pin: UiKeyAction::TogglePin.default_chord(),
            delete_selected: UiKeyAction::DeleteSelected.default_chord(),
            edit_selected: UiKeyAction::EditSelected.default_chord(),
            open_reader: UiKeyAction::OpenReader.default_chord(),
            open_settings: UiKeyAction::OpenSettings.default_chord(),
            open_command_palette: UiKeyAction::OpenCommandPalette.default_chord(),
            cycle_scope: UiKeyAction::CycleScope.default_chord(),
            new_item: UiKeyAction::NewItem.default_chord(),
            toggle_compact: UiKeyAction::ToggleCompact.default_chord(),
            toggle_expand_preview: UiKeyAction::ToggleExpandPreview.default_chord(),
        }
    }
}

impl UiKeybindingsConfig {
    pub fn get(&self, action: UiKeyAction) -> &UiKeyChord {
        match action {
            UiKeyAction::ToggleDetail => &self.toggle_detail,
            UiKeyAction::SelectRow => &self.select_row,
            UiKeyAction::TogglePin => &self.toggle_pin,
            UiKeyAction::DeleteSelected => &self.delete_selected,
            UiKeyAction::EditSelected => &self.edit_selected,
            UiKeyAction::OpenReader => &self.open_reader,
            UiKeyAction::OpenSettings => &self.open_settings,
            UiKeyAction::OpenCommandPalette => &self.open_command_palette,
            UiKeyAction::CycleScope => &self.cycle_scope,
            UiKeyAction::NewItem => &self.new_item,
            UiKeyAction::ToggleCompact => &self.toggle_compact,
            UiKeyAction::ToggleExpandPreview => &self.toggle_expand_preview,
        }
    }

    pub fn get_mut(&mut self, action: UiKeyAction) -> &mut UiKeyChord {
        match action {
            UiKeyAction::ToggleDetail => &mut self.toggle_detail,
            UiKeyAction::SelectRow => &mut self.select_row,
            UiKeyAction::TogglePin => &mut self.toggle_pin,
            UiKeyAction::DeleteSelected => &mut self.delete_selected,
            UiKeyAction::EditSelected => &mut self.edit_selected,
            UiKeyAction::OpenReader => &mut self.open_reader,
            UiKeyAction::OpenSettings => &mut self.open_settings,
            UiKeyAction::OpenCommandPalette => &mut self.open_command_palette,
            UiKeyAction::CycleScope => &mut self.cycle_scope,
            UiKeyAction::NewItem => &mut self.new_item,
            UiKeyAction::ToggleCompact => &mut self.toggle_compact,
            UiKeyAction::ToggleExpandPreview => &mut self.toggle_expand_preview,
        }
    }

    pub fn set(&mut self, action: UiKeyAction, chord: UiKeyChord) {
        *self.get_mut(action) = chord;
    }

    /// Returns another customizable action that already uses `chord`, if any.
    pub fn conflict_for(&self, action: UiKeyAction, chord: &UiKeyChord) -> Option<UiKeyAction> {
        UiKeyAction::ALL
            .into_iter()
            .find(|&other| other != action && self.get(other) == chord)
    }

    /// Validates that each chord is valid for its action and no two actions share a chord.
    pub fn validate(&self) -> Result<()> {
        for (idx, &action) in UiKeyAction::ALL.iter().enumerate() {
            let chord = self.get(action);
            chord.validate_for_action(action)?;
            for &other in &UiKeyAction::ALL[idx + 1..] {
                if self.get(other) == chord {
                    bail!(
                        "{chord} is assigned to both keybindings.{} and keybindings.{}",
                        action.config_field(),
                        other.config_field()
                    );
                }
            }
        }
        Ok(())
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KopipeConfig;

    #[test]
    fn defaults_are_valid_unique_and_match_expected_gpui_keystrokes() {
        let cfg = UiKeybindingsConfig::default();
        cfg.validate().unwrap();
        let expected = [
            (UiKeyAction::ToggleDetail, "Space", "space"),
            (UiKeyAction::SelectRow, "Ctrl+X", "ctrl-x"),
            (UiKeyAction::TogglePin, "Ctrl+S", "ctrl-s"),
            (UiKeyAction::DeleteSelected, "Ctrl+D", "ctrl-d"),
            (UiKeyAction::EditSelected, "Ctrl+E", "ctrl-e"),
            (UiKeyAction::OpenReader, "Ctrl+R", "ctrl-r"),
            (UiKeyAction::OpenSettings, "Ctrl+,", "ctrl-,"),
            (UiKeyAction::OpenCommandPalette, "Ctrl+Shift+P", "ctrl-shift-p"),
            (UiKeyAction::CycleScope, "Ctrl+F", "ctrl-f"),
            (UiKeyAction::NewItem, "Ctrl+Shift+A", "ctrl-shift-a"),
            (UiKeyAction::ToggleCompact, "Ctrl+/", "ctrl-/"),
            (UiKeyAction::ToggleExpandPreview, "Ctrl+L", "ctrl-l"),
        ];
        for (action, display, gpui) in expected {
            let chord = cfg.get(action);
            assert_eq!(chord.to_string(), display);
            assert_eq!(chord.to_gpui_keystroke(), gpui);
            assert_eq!(display.parse::<UiKeyChord>().unwrap(), *chord);
        }
    }

    #[test]
    fn rejects_plain_text_and_reserved_chords() {
        for bad in [
            "",
            "a",
            "Shift+A",
            "Escape",
            "Enter",
            "Shift+Enter",
            "Tab",
            "Up",
            "Ctrl+A",
            "Ctrl+C",
            "Ctrl+V",
            "Ctrl+N",
            "Ctrl+P",
            "Ctrl+Z",
            "Ctrl+1",
            "Ctrl+8",
            "Ctrl+B",
            "Ctrl+I",
            "Ctrl+K",
            "Ctrl+M",
            "Ctrl+O",
            "Ctrl+T",
            "Ctrl+Space",
            "Ctrl+Shift+1",
            "Ctrl+Shift+D",
            "Ctrl+Shift+B",
            "Ctrl+Shift+C",
            "Ctrl+Shift+E",
            "Ctrl+Shift+L",
            "Ctrl+Shift+O",
            "Ctrl+Shift+S",
            "Ctrl+Shift+V",
            "Super+A",
            "Super+C",
            "Super+V",
            "Super+X",
            "Super+Z",
            "Super+Q",
            "Super+W",
            "Super+Shift+Z",
            "Ctrl+Backspace",
            "Alt+Backspace",
            "Ctrl+Delete",
            "Alt+1",
            "Alt+V",
            "Alt+H",
            "Alt+L",
        ] {
            assert!(
                bad.parse::<UiKeyChord>().is_err(),
                "expected '{bad}' to be rejected"
            );
        }
        for good in ["Space", "F2", "Ctrl+G", "Ctrl+Shift+K", "Alt+Shift+E", "Super+K", "Ctrl+;"] {
            assert!(
                good.parse::<UiKeyChord>().is_ok(),
                "expected '{good}' to be accepted"
            );
        }
    }

    #[test]
    fn detects_conflicts_and_roundtrips_through_kopipe_config() {
        let mut cfg = KopipeConfig::default();
        cfg.set_key("keybindings.edit_selected", "Ctrl+G").unwrap();
        assert_eq!(cfg.get_key("keybindings.edit_selected").unwrap(), "Ctrl+G");
        // Duplicate with TogglePin (`Ctrl+S`) must fail without mutating config.
        let snapshot = cfg.clone();
        assert!(cfg.set_key("keybindings.edit_selected", "Ctrl+S").is_err());
        assert_eq!(cfg, snapshot);

        let serialized = cfg.to_toml_string().unwrap();
        let reloaded: KopipeConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(reloaded.keybindings.edit_selected.to_string(), "Ctrl+G");
        // Plain Space cannot be assigned to non-ToggleDetail actions even after ToggleDetail moves.
        let mut space_cfg = KopipeConfig::default();
        space_cfg.set_key("keybindings.toggle_detail", "F9").unwrap();
        assert!(space_cfg.set_key("keybindings.delete_selected", "Space").is_err());

        // Legacy configs without [keybindings] load defaults seamlessly.
        let legacy: KopipeConfig = toml::from_str("[ui]\ncompact_mode = true\n").unwrap();
        assert_eq!(legacy.keybindings, UiKeybindingsConfig::default());
    }
}
