use crate::model::PasteStrategy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KopipeConfig {
    pub max_history_items: usize,
    pub retention_days: u64,
    pub max_blob_bytes: usize,
    pub auto_paste_delay_ms: u64,
    pub excluded_apps: Vec<String>,
    pub terminal_apps: Vec<String>,
    pub app_paste_overrides: BTreeMap<String, PasteStrategy>,
    pub recent_file_dirs: Vec<String>,
}

impl Default for KopipeConfig {
    fn default() -> Self {
        Self {
            max_history_items: 1000,
            retention_days: 30,
            max_blob_bytes: 25 * 1024 * 1024,
            auto_paste_delay_ms: 45,
            excluded_apps: vec![
                "1password".to_string(),
                "bitwarden".to_string(),
                "keepassxc".to_string(),
                "org.keepassxc.KeePassXC".to_string(),
                "gnome-keyring".to_string(),
                "seahorse".to_string(),
            ],
            terminal_apps: vec![
                "Alacritty".to_string(),
                "com.mitchellh.ghostty".to_string(),
                "ghostty".to_string(),
                "kitty".to_string(),
                "foot".to_string(),
                "org.wezfurlong.wezterm".to_string(),
                "wezterm".to_string(),
                "WezTerm".to_string(),
                "konsole".to_string(),
                "gnome-terminal".to_string(),
            ],
            app_paste_overrides: BTreeMap::new(),
            recent_file_dirs: vec![
                "~/Downloads".to_string(),
                "~/Desktop".to_string(),
                "~/Pictures/Screenshots".to_string(),
                "~/Pictures".to_string(),
            ],
        }
    }
}

impl KopipeConfig {
    pub fn is_app_excluded(&self, app_class: &str) -> bool {
        let lower = app_class.to_lowercase();
        self.excluded_apps
            .iter()
            .any(|ex| lower == ex.to_lowercase() || lower.contains(&ex.to_lowercase()))
    }

    pub fn resolve_paste_strategy(&self, app_class: Option<&str>) -> PasteStrategy {
        let Some(class) = app_class else {
            return PasteStrategy::CtrlV;
        };
        let lower = class.to_lowercase();
        for (k, v) in &self.app_paste_overrides {
            if k.to_lowercase() == lower {
                return *v;
            }
        }
        if self
            .terminal_apps
            .iter()
            .any(|t| t.to_lowercase() == lower || lower.contains(&t.to_lowercase()))
        {
            PasteStrategy::CtrlShiftV
        } else {
            PasteStrategy::CtrlV
        }
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/kopipe");
    }
    PathBuf::from("/tmp/kopipe")
}

pub fn default_config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe/config.toml");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/kopipe/config.toml");
    }
    PathBuf::from("/tmp/kopipe-config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_terminal_vs_gui_paste_strategy() {
        let cfg = KopipeConfig::default();
        assert_eq!(
            cfg.resolve_paste_strategy(Some("com.mitchellh.ghostty")),
            PasteStrategy::CtrlShiftV
        );
        assert_eq!(
            cfg.resolve_paste_strategy(Some("Alacritty")),
            PasteStrategy::CtrlShiftV
        );
        assert_eq!(
            cfg.resolve_paste_strategy(Some("firefox")),
            PasteStrategy::CtrlV
        );
    }

    #[test]
    fn detects_excluded_password_managers() {
        let cfg = KopipeConfig::default();
        assert!(cfg.is_app_excluded("1Password"));
        assert!(cfg.is_app_excluded("org.keepassxc.KeePassXC"));
        assert!(!cfg.is_app_excluded("firefox"));
    }
}
