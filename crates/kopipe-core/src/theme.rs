use serde::{Deserialize, Serialize};

pub const THEME_PRESETS: [(&str, &str); 6] = [
    ("auto", "Auto (Omarchy / OS)"),
    ("tokyo-night", "Tokyo Night"),
    ("catppuccin-mocha", "Catppuccin Mocha"),
    ("gruvbox-dark", "Gruvbox Dark"),
    ("nord", "Nord"),
    ("light", "Light"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePalette {
    pub name: String,
    pub background: u32,
    pub surface: u32,
    pub foreground: u32,
    pub muted: u32,
    pub accent: u32,
    pub border: u32,
    pub selection_bg: u32,
    pub selection_fg: u32,
}

impl ThemePalette {
    pub fn default_dark() -> Self {
        Self {
            name: "kopipe-dark".to_string(),
            background: 0x1e1e2e,
            surface: 0x262638,
            foreground: 0xcdd6f4,
            muted: 0x9399b2,
            accent: 0x89b4fa,
            border: 0x45475a,
            selection_bg: 0x313244,
            selection_fg: 0xcdd6f4,
        }
    }

    pub fn from_preset(preset: &str) -> Option<Self> {
        match preset.trim().to_ascii_lowercase().as_str() {
            "tokyo-night" | "tokyonight" => Some(Self {
                name: "Tokyo Night".to_string(),
                background: 0x1a1b26,
                surface: 0x24283b,
                foreground: 0xc0caf5,
                muted: 0x7982a9,
                accent: 0x7aa2f7,
                border: 0x3b4261,
                selection_bg: 0x2f3549,
                selection_fg: 0xe0e8ff,
            }),
            "catppuccin-mocha" | "catppuccin" => Some(Self::default_dark()),
            "gruvbox-dark" | "gruvbox" => Some(Self {
                name: "Gruvbox Dark".to_string(),
                background: 0x282828,
                surface: 0x32302f,
                foreground: 0xebdbb2,
                muted: 0xa89984,
                accent: 0xfe8019,
                border: 0x504945,
                selection_bg: 0x3c3836,
                selection_fg: 0xfbf1c7,
            }),
            "nord" => Some(Self {
                name: "Nord".to_string(),
                background: 0x2e3440,
                surface: 0x3b4252,
                foreground: 0xeceff4,
                muted: 0x9aa7bd,
                accent: 0x88c0d0,
                border: 0x4c566a,
                selection_bg: 0x434c5e,
                selection_fg: 0xeceff4,
            }),
            "light" => Some(Self {
                name: "Light".to_string(),
                background: 0xf5f5f7,
                surface: 0xffffff,
                foreground: 0x1d1d1f,
                muted: 0x6e6e73,
                accent: 0x0071e3,
                border: 0xd2d2d7,
                selection_bg: 0xe8f0fe,
                selection_fg: 0x1d1d1f,
            }),
            _ => None,
        }
    }

    pub fn resolve_with_preset(preset: &str, platform_default: Self) -> Self {
        Self::from_preset(preset).unwrap_or(platform_default)
    }

    pub fn is_light(&self) -> bool {
        let r = (self.background >> 16) & 0xFF;
        let g = (self.background >> 8) & 0xFF;
        let b = self.background & 0xFF;
        (r * 299 + g * 587 + b * 114) / 1000 >= 128
    }

    pub fn danger(&self) -> u32 {
        if self.is_light() { 0xD93025 } else { 0xF38BA8 }
    }

    pub fn warning(&self) -> u32 {
        if self.is_light() { 0xB45309 } else { 0xF59E0B }
    }

    pub fn success(&self) -> u32 {
        if self.is_light() { 0x15803D } else { 0x34D399 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_presets_keep_distinct_roles_and_luminance() {
        for &(id, _) in &THEME_PRESETS {
            if id == "auto" {
                continue;
            }
            let palette = ThemePalette::from_preset(id).expect("preset must resolve");
            assert_ne!(palette.muted, palette.accent, "{id} muted must differ from accent");
            assert_ne!(palette.foreground, palette.background, "{id} fg must differ from bg");
            assert_eq!(palette.is_light(), id == "light", "{id} luminance");
        }
    }
}
