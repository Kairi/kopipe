use serde::{Deserialize, Serialize};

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
}
