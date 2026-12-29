use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Keys with a name of their own: as shown, as Hyprland/Sway writes it and as GPUI reports it.
pub(crate) const NAMED_KEYS: [(&str, &str, &str); 28] = [
    ("Space", "space", "space"),
    ("Tab", "Tab", "tab"),
    ("Enter", "Return", "enter"),
    ("Backspace", "BackSpace", "backspace"),
    ("Insert", "Insert", "insert"),
    ("Delete", "Delete", "delete"),
    ("Home", "Home", "home"),
    ("End", "End", "end"),
    ("PageUp", "Page_Up", "pageup"),
    ("PageDown", "Page_Down", "pagedown"),
    ("Left", "Left", "left"),
    ("Right", "Right", "right"),
    ("Up", "Up", "up"),
    ("Down", "Down", "down"),
    ("Print", "Print", "print"),
    ("Pause", "Pause", "pause"),
    ("Menu", "Menu", "menu"),
    (",", "comma", ","),
    (".", "period", "."),
    ("/", "slash", "/"),
    (";", "semicolon", ";"),
    ("'", "apostrophe", "'"),
    ("[", "bracketleft", "["),
    ("]", "bracketright", "]"),
    ("\\", "backslash", "\\"),
    ("-", "minus", "-"),
    ("=", "equal", "="),
    ("`", "grave", "`"),
];

/// Desktop environment detected for global shortcut setup and guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopKind {
    Hyprland,
    Sway,
    Gnome,
    Kde,
    LinuxOther,
    MacOs,
    Windows,
}

impl DesktopKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Hyprland => "Hyprland",
            Self::Sway => "Sway",
            Self::Gnome => "GNOME",
            Self::Kde => "KDE Plasma",
            Self::LinuxOther => "Linux",
            Self::MacOs => "macOS",
            Self::Windows => "Windows",
        }
    }
}

/// Live registration and conflict state for one global shortcut slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcutSlotStatus {
    pub bound: bool,
    pub conflict: Option<String>,
}

/// Cross-platform inspection of global launch shortcuts (`toggle` and `toggle_details`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalShortcutsInspection {
    pub desktop: DesktopKind,
    pub manages_shortcuts: bool,
    pub toggle: ShortcutSlotStatus,
    pub toggle_details: ShortcutSlotStatus,
    /// Copyable command or config snippet for opening the simple window.
    pub toggle_command: String,
    /// Copyable command or config snippet for opening the detailed window.
    pub details_command: String,
    /// Optional platform-specific diagnostic note (e.g. symlink config or macOS Accessibility).
    pub note: Option<String>,
}

/// A system-wide key combination such as `Super+Ctrl+V`. The default has no key and is off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Shortcut {
    logo: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

impl Shortcut {
    pub fn new(logo: bool, ctrl: bool, alt: bool, shift: bool, key: &str) -> Result<Self> {
        let key = canonical_key(key).with_context(|| format!("The key '{key}' cannot be used in a shortcut"))?;
        let function_key = key.len() > 1 && key.starts_with('F');
        ensure!(logo || ctrl || alt || function_key, "Add Super, Ctrl or Alt to {key}");
        let only_ctrl = ctrl && !logo && !alt && !shift;
        ensure!(
            !(only_ctrl && matches!(key.as_str(), "C" | "V" | "X")),
            "Ctrl+{key} would stop copy and paste in every app"
        );
        Ok(Self { logo, ctrl, alt, shift, key })
    }

    pub fn is_off(&self) -> bool {
        self.key.is_empty()
    }

    /// The modifier names in capitals, as Hyprland expects them.
    pub fn hypr_mods(&self) -> Vec<&'static str> {
        [(self.logo, "SUPER"), (self.ctrl, "CTRL"), (self.alt, "ALT"), (self.shift, "SHIFT")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect()
    }

    pub fn hypr_key(&self) -> &str {
        NAMED_KEYS.iter().find(|(name, ..)| *name == self.key).map_or(&self.key, |(_, hypr, _)| hypr)
    }

    /// Formats the shortcut in Sway `bindsym` notation (e.g. `Mod4+Control+v`, `Mod4+Shift+space`).
    pub fn sway_keys(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if self.logo {
            parts.push("Mod4".to_owned());
        }
        if self.ctrl {
            parts.push("Control".to_owned());
        }
        if self.alt {
            parts.push("Mod1".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        let key_part = if let Some((_, sway, _)) = NAMED_KEYS.iter().find(|(name, ..)| *name == self.key) {
            (*sway).to_owned()
        } else if self.key.len() == 1 && self.key.as_bytes()[0].is_ascii_alphabetic() {
            self.key.to_ascii_lowercase()
        } else {
            self.key.clone()
        };
        parts.push(key_part);
        parts.join("+")
    }
}

pub(crate) fn canonical_key(key: &str) -> Option<String> {
    let named = NAMED_KEYS.iter().find(|(name, hypr, ui)| {
        [name, hypr, ui].iter().any(|known| known.eq_ignore_ascii_case(key))
    });
    if let Some((name, ..)) = named {
        return Some((*name).to_owned());
    }
    let upper = key.to_ascii_uppercase();
    let single = upper.len() == 1 && upper.as_bytes()[0].is_ascii_alphanumeric();
    let function = upper.strip_prefix('F').is_some_and(|n| (1..=24).any(|i| n == i.to_string()));
    (single || function).then_some(upper)
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.logo, "Super"), (self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift")] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

impl FromStr for Shortcut {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut names: Vec<_> = text.split('+').map(str::trim).collect();
        let key = names.pop().unwrap_or_default();
        let (mut logo, mut ctrl, mut alt, mut shift) = (false, false, false, false);
        for name in names {
            match name.to_ascii_lowercase().as_str() {
                "super" | "win" | "cmd" | "meta" => logo = true,
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ => bail!("Write the shortcut like Super+Ctrl+V. '{name}' is not Super, Ctrl, Alt or Shift"),
            }
        }
        Self::new(logo, ctrl, alt, shift, key)
    }
}

impl TryFrom<String> for Shortcut {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<Shortcut> for String {
    fn from(shortcut: Shortcut) -> Self {
        shortcut.to_string()
    }
}

/// The keys that open kopipe from any app. `kopipe setup` and Settings write them to Hyprland.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    /// Opens the simple window (`kopipe toggle`). Empty for no shortcut.
    pub toggle: Shortcut,
    /// Opens the detailed window (`kopipe toggle --details`). Empty for no shortcut.
    pub toggle_details: Shortcut,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        let keys = |shift| Shortcut { logo: true, ctrl: true, alt: false, shift, key: "V".to_owned() };
        Self { toggle: keys(false), toggle_details: keys(true) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KopipeConfig;

    #[test]
    fn shortcuts_read_common_spellings_and_reject_unusable_keys() {
        for (text, shown, hypr) in [
            ("ctrl + super+v", "Super+Ctrl+V", "V"),
            ("Win+Shift+space", "Super+Shift+Space", "space"),
            ("alt+pageup", "Alt+PageUp", "Page_Up"),
            ("Super+comma", "Super+,", "comma"),
            ("f12", "F12", "F12"),
            ("Ctrl+Shift+V", "Ctrl+Shift+V", "V"),
        ] {
            let key: Shortcut = text.parse().unwrap();
            assert_eq!((key.to_string().as_str(), key.hypr_key()), (shown, hypr));
            assert_eq!(shown.parse::<Shortcut>().unwrap(), key);
        }
        for text in ["V", "Shift+V", "Ctrl+V", "Super+", "Super+Ctrl", "Hyper+V", "Super+あ", "Super+F25", "Super+\""] {
            assert!(text.parse::<Shortcut>().is_err(), "{text}");
        }
    }

    #[test]
    fn shortcuts_format_for_sway_bindsym() {
        for (input, sway) in [
            ("Super+Ctrl+V", "Mod4+Control+v"),
            ("Super+Ctrl+Shift+V", "Mod4+Control+Shift+v"),
            ("Super+Shift+Space", "Mod4+Shift+space"),
            ("Alt+PageUp", "Mod1+Page_Up"),
            ("Super+,", "Mod4+comma"),
            ("F12", "F12"),
        ] {
            let key: Shortcut = input.parse().unwrap();
            assert_eq!(key.sway_keys(), sway, "{input}");
        }
    }

    #[test]
    fn an_empty_shortcut_stays_off_after_saving_and_a_bad_one_changes_nothing() {
        let mut config = KopipeConfig::default();
        config.set_key("shortcuts.toggle_details", "").unwrap();
        config.set_key("shortcuts.toggle", "super+space").unwrap();
        let config: KopipeConfig = toml::from_str(&config.to_toml_string().unwrap()).unwrap();
        assert!(config.shortcuts.toggle_details.is_off());
        assert_eq!(config.get_key("shortcuts.toggle").unwrap(), "Super+Space");
        let mut same = config.clone();
        assert!(same.set_key("shortcuts.toggle", "V").is_err());
        assert_eq!(same, config);
        assert_eq!(toml::from_str::<KopipeConfig>("").unwrap().shortcuts, ShortcutsConfig::default());
    }
}
