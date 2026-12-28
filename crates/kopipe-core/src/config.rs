use crate::model::PasteStrategy;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const ALL_TAB_IDS: [&str; 14] = [
    "all", "pinned", "snippets", "prompts", "later", "timeline", "trash",
    "text", "images", "links", "files", "shell", "colors", "secrets",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PasswordManagerPolicy {
    #[default]
    Skip,
    Quarantine,
}

impl PasswordManagerPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Quarantine => "quarantine",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Skip => Self::Quarantine,
            Self::Quarantine => Self::Skip,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DefaultPasteAction {
    #[default]
    Paste,
    CopyOnly,
}

impl DefaultPasteAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Paste => "paste",
            Self::CopyOnly => "copy_only",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Paste => Self::CopyOnly,
            Self::CopyOnly => Self::Paste,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SecretAccessPolicy {
    #[default]
    Ask,
    AllowSession,
    Deny,
}

impl SecretAccessPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AllowSession => "allow_session",
            Self::Deny => "deny",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Ask => Self::AllowSession,
            Self::AllowSession => Self::Deny,
            Self::Deny => Self::Ask,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLanguage {
    #[default]
    En,
    Ja,
    Zh,
    Ko,
}

impl UiLanguage {
    pub fn from_code(code: &str) -> Option<Self> {
        let low = code.trim().to_ascii_lowercase();
        if low.starts_with("ja") || low == "jp" {
            Some(Self::Ja)
        } else if low.starts_with("zh") || low == "cn" {
            Some(Self::Zh)
        } else if low.starts_with("ko") || low == "kr" {
            Some(Self::Ko)
        } else if low.starts_with("en") {
            Some(Self::En)
        } else {
            None
        }
    }

    pub fn detect_system() -> Self {
        // The UI resolves "auto" repeatedly during rendering.
        static LANGUAGE: std::sync::LazyLock<UiLanguage> = std::sync::LazyLock::new(|| {
            #[cfg(any(target_os = "macos", windows))]
            let native = sys_locale::get_locales;
            #[cfg(not(any(target_os = "macos", windows)))]
            let native = std::iter::empty;

            UiLanguage::detect_with(|var| std::env::var(var).ok(), native)
        });
        *LANGUAGE
    }

    fn detect_with<I: IntoIterator<Item = String>>(
        env: impl Fn(&str) -> Option<String>,
        native: impl FnOnce() -> I,
    ) -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Some(val) = env(var)
                && let Some(lang) = Self::from_code(&val)
            {
                return lang;
            }
        }
        native()
            .into_iter()
            .find_map(|tag| {
                let code = tag.split('-').next()?;
                [Self::En, Self::Ja, Self::Zh, Self::Ko]
                    .into_iter()
                    .find(|lang| lang.code().eq_ignore_ascii_case(code))
            })
            .unwrap_or(Self::En)
    }

    pub fn resolve(setting: &str) -> Self {
        let setting = setting.trim();
        if setting.is_empty() || setting.eq_ignore_ascii_case("auto") {
            Self::detect_system()
        } else {
            Self::from_code(setting).unwrap_or(Self::En)
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
            Self::Zh => "zh",
            Self::Ko => "ko",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// UI display language: "auto", "en", "ja", "zh", or "ko".
    pub language: String,
    pub tabs: Vec<String>,
    pub default_tab: String,
    pub width: f32,
    pub height: f32,
    /// Base UI font size in pixels (12.0 ..= 22.0, default 16.0).
    pub font_size: f32,
    pub default_scope: String,
    pub compact_mode: bool,
    /// Group pins before other clips when browsing the popup without a query.
    pub pins_first: bool,
    /// Popup placement: "cursor" (text caret via AT-SPI2 with mouse fallback), "mouse", or "center".
    pub position: String,
    /// Default directory for exporting clipboard items to files (supports `~`).
    pub export_dir: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: "auto".to_string(),
            tabs: ALL_TAB_IDS.iter().map(|s| (*s).to_string()).collect(),
            default_tab: "all".to_string(),
            width: 1060.0,
            height: 680.0,
            font_size: 16.0,
            default_scope: "global".to_string(),
            compact_mode: false,
            pins_first: false,
            position: "cursor".to_string(),
            export_dir: "~/Downloads".to_string(),
        }
    }
}

impl UiConfig {
    pub const MIN_WIDTH: f32 = 640.0;
    pub const MAX_WIDTH: f32 = 1600.0;
    pub const MIN_HEIGHT: f32 = 420.0;
    pub const MAX_HEIGHT: f32 = 1200.0;
    pub const MIN_FONT_SIZE: f32 = 12.0;
    pub const MAX_FONT_SIZE: f32 = 22.0;
    pub const DEFAULT_FONT_SIZE: f32 = 16.0;

    pub fn clamped_width(&self) -> f32 {
        self.width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH)
    }

    pub fn clamped_height(&self) -> f32 {
        self.height.clamp(Self::MIN_HEIGHT, Self::MAX_HEIGHT)
    }

    pub fn clamped_font_size(&self) -> f32 {
        self.font_size.clamp(Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE)
    }

    pub fn resolved_export_dir(&self) -> PathBuf {
        let raw = self.export_dir.trim();
        let effective = if raw.is_empty() { "~/Downloads" } else { raw };
        if let Some(rest) = effective
            .strip_prefix("~/")
            .or_else(|| effective.strip_prefix("~\\"))
            && let Some(home) = user_home_dir()
        {
            return home.join(rest);
        }
        if effective == "~"
            && let Some(home) = user_home_dir()
        {
            return home;
        }
        PathBuf::from(effective)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeaturesConfig {
    pub romaji_search: bool,
    pub auto_paste: bool,
    pub shell_history: bool,
    pub recent_files: bool,
    pub color_picker: bool,
    pub image_editor: bool,
    /// Read the title and picture of a copied link in advance.
    pub link_prefetch: bool,
}

impl Default for FeaturesConfig {
    fn default() -> Self {
        Self {
            romaji_search: true,
            auto_paste: true,
            shell_history: true,
            recent_files: true,
            color_picker: true,
            image_editor: true,
            link_prefetch: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    pub max_history_items: usize,
    pub retention_days: u64,
    pub max_blob_bytes: usize,
}

impl HistoryConfig {
    pub const DEFAULT_MAX_HISTORY_ITEMS: usize = 10_000;
    pub const MAX_HISTORY_PRESETS: [usize; 4] = [5_000, 10_000, 25_000, 50_000];
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            max_history_items: Self::DEFAULT_MAX_HISTORY_ITEMS,
            retention_days: 30,
            max_blob_bytes: 25 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub excluded_apps: Vec<String>,
    pub password_manager_policy: PasswordManagerPolicy,
    pub secret_detection: bool,
    pub secret_patterns: Vec<String>,
    pub secret_ttl_hours: u64,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            excluded_apps: vec![
                "1password".to_string(),
                "bitwarden".to_string(),
                "keepassxc".to_string(),
                "org.keepassxc.KeePassXC".to_string(),
                "gnome-keyring".to_string(),
                "seahorse".to_string(),
            ],
            password_manager_policy: PasswordManagerPolicy::Skip,
            secret_detection: true,
            secret_patterns: Vec::new(),
            secret_ttl_hours: 24,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PasteConfig {
    pub default_action: DefaultPasteAction,
    pub auto_paste_delay_ms: u64,
    pub terminal_apps: Vec<String>,
    pub app_paste_overrides: BTreeMap<String, PasteStrategy>,
}

impl Default for PasteConfig {
    fn default() -> Self {
        Self {
            default_action: DefaultPasteAction::Paste,
            auto_paste_delay_ms: 45,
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
                "com.apple.Terminal".to_string(),
                "com.googlecode.iterm2".to_string(),
                "dev.warp.Warp-Stable".to_string(),
                "WindowsTerminal.exe".to_string(),
                "wezterm-gui.exe".to_string(),
                "alacritty.exe".to_string(),
                "mintty.exe".to_string(),
            ],
            app_paste_overrides: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub default_read_only: bool,
    pub secret_access_policy: SecretAccessPolicy,
    pub secret_allow_rules: Vec<String>,
    pub max_image_bytes: usize,
    /// Expose kopipe MCP over Streamable HTTP on Tailscale when daemon runs.
    /// Remote MCP never exposes secret_list or secret_get.
    pub tailscale_enabled: bool,
    /// Port for the Tailscale Streamable HTTP MCP server.
    pub tailscale_port: u16,
    /// Bind mode: "tailscale" (auto-detected Tailscale IP), "127.0.0.1", or explicit IP.
    pub tailscale_bind: String,
    /// Optional Bearer token required for remote Tailscale MCP requests.
    pub tailscale_auth_token: String,
    /// Restrict remote Tailscale MCP to read-only tools.
    pub tailscale_read_only: bool,
    /// Restrict remote Tailscale MCP to shared bundle retrieval only.
    pub tailscale_bundle_only: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            default_read_only: false,
            secret_access_policy: SecretAccessPolicy::Ask,
            secret_allow_rules: Vec::new(),
            max_image_bytes: 4 * 1024 * 1024,
            tailscale_enabled: false,
            tailscale_port: 7385,
            tailscale_bind: "tailscale".to_string(),
            tailscale_auth_token: String::new(),
            tailscale_read_only: false,
            tailscale_bundle_only: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncRole {
    #[default]
    Client,
    Hub,
}

impl SyncRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::Hub => "hub",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    /// Enable offline-first Tailscale sync (Secrets/Vault are never synced).
    pub enabled: bool,
    /// Machine role: "hub" (central sync server, e.g. Omarchy) or "client" (e.g. omatop).
    pub role: SyncRole,
    /// Hub Tailscale hostname, MagicDNS name, or host:port (used when role = "client").
    pub hub: String,
    /// Sync hub HTTP port (default 7384).
    pub port: u16,
    /// Hub bind address: "tailscale" (auto-detected Tailscale IP), "127.0.0.1", or explicit IP.
    pub bind: String,
    /// Optional shared Bearer token between hub and clients.
    pub auth_token: String,
    /// Background sync polling interval in seconds (minimum 1).
    pub interval_secs: u64,
    /// Sync clipboard history and Later notes (Secrets are always excluded).
    pub sync_history: bool,
    /// Sync snippets and snippet folders.
    pub sync_snippets: bool,
    /// Sync private bundles and shared bundle snapshots.
    pub sync_bundles: bool,
    /// Sync shell command history recorded by kopipe.
    pub sync_shell_history: bool,
    /// Automatically write newest remote clipboard item to the local OS clipboard.
    pub auto_copy_remote: bool,
    /// Maximum single image blob size eligible for sync (default 10 MiB).
    pub max_blob_bytes: usize,
    /// Maximum number of synced events retained in `sync_events` before compaction (0 = unlimited).
    pub max_sync_events: usize,
    /// Number of days to retain synced events in `sync_events` before compaction (0 = unlimited).
    pub event_retention_days: u64,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: SyncRole::Client,
            hub: String::new(),
            port: 7384,
            bind: "tailscale".to_string(),
            auth_token: String::new(),
            interval_secs: 5,
            sync_history: true,
            sync_snippets: true,
            sync_bundles: true,
            sync_shell_history: true,
            auto_copy_remote: false,
            max_blob_bytes: 10 * 1024 * 1024,
            max_sync_events: 10_000,
            event_retention_days: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourcesConfig {
    pub recent_file_dirs: Vec<String>,
    pub shell_history_limit: usize,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            recent_file_dirs: vec![
                "~/Downloads".to_string(),
                "~/Desktop".to_string(),
                "~/Pictures/Screenshots".to_string(),
                "~/Pictures".to_string(),
            ],
            shell_history_limit: 500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    /// Theme preset: "auto" (Omarchy/OS), "tokyo-night", "catppuccin-mocha", "gruvbox-dark", "nord", "light"
    pub preset: String,
    /// Window background opacity (0.55 ..= 1.0, e.g. 0.85 for translucent glass)
    pub opacity: f32,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: "auto".to_string(),
            opacity: 0.92,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentCaptureConfig {
    /// Enable automatic capturing of agent prompts & responses via `kopipe hook`
    pub enabled: bool,
    /// Record user prompts sent to agents in kopipe history
    pub capture_prompts: bool,
    /// Record agent responses in kopipe history
    pub capture_responses: bool,
    /// Also copy the agent's latest response to the live OS clipboard
    pub copy_response_to_clipboard: bool,
    /// Also copy user prompts to the live OS clipboard (default false to avoid clobbering)
    pub copy_prompt_to_clipboard: bool,
}

impl Default for AgentCaptureConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            capture_prompts: true,
            capture_responses: true,
            copy_response_to_clipboard: true,
            copy_prompt_to_clipboard: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct KopipeConfig {
    pub ui: UiConfig,
    pub theme: ThemeConfig,
    pub features: FeaturesConfig,
    pub history: HistoryConfig,
    pub privacy: PrivacyConfig,
    pub paste: PasteConfig,
    pub mcp: McpConfig,
    pub sync: SyncConfig,
    pub agent_capture: AgentCaptureConfig,
    pub sources: SourcesConfig,
}

impl KopipeConfig {
    pub fn load() -> Result<Self> {
        Self::load_from(&default_config_path())
    }

    pub fn load_or_default() -> Self {
        Self::load().unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("read kopipe config from {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("parse kopipe config TOML at {}", path.display()))?;
        cfg.migrate_legacy_tabs();
        Ok(cfg)
    }

    /// Only upgrade exact previous defaults. Keep custom order and disabled tabs.
    fn migrate_legacy_tabs(&mut self) {
        const LEGACY_14: [&str; 14] = [
            "all", "pinned", "snippets", "prompts", "later", "timeline", "text", "images", "links",
            "files", "shell", "colors", "secrets", "trash",
        ];
        const LEGACY_13: [&str; 13] = [
            "all", "pinned", "snippets", "prompts", "timeline", "text", "images", "links", "files",
            "shell", "colors", "secrets", "trash",
        ];
        const LEGACY_12: [&str; 12] = [
            "all", "pinned", "snippets", "prompts", "text", "images", "links", "files", "shell",
            "colors", "secrets", "trash",
        ];
        const LEGACY_11: [&str; 11] = [
            "all", "pinned", "snippets", "prompts", "text", "images", "links", "files", "shell",
            "colors", "secrets",
        ];
        const LEGACY_10: [&str; 10] = [
            "all", "pinned", "snippets", "text", "images", "links", "files", "shell", "colors",
            "secrets",
        ];
        let lower: Vec<String> = self
            .ui
            .tabs
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .collect();
        let lower_refs: Vec<&str> = lower.iter().map(String::as_str).collect();
        if lower_refs == LEGACY_14 || lower_refs == LEGACY_13 || lower_refs == LEGACY_12
            || lower_refs == LEGACY_11 || lower_refs == LEGACY_10 {
            self.ui.tabs = ALL_TAB_IDS.iter().map(|s| (*s).to_string()).collect();
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&default_config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create config directory {}", parent.display()))?;
        }
        let content = self.to_toml_string()?;
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.toml"),
            ulid::Ulid::new()
        );
        let tmp_path = path.with_file_name(tmp_name);
        fs::write(&tmp_path, content.as_bytes())
            .with_context(|| format!("write temporary config {}", tmp_path.display()))?;
        #[cfg(unix)]
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp_path, path)
            .with_context(|| format!("atomically replace config at {}", path.display()))?;
        Ok(())
    }

    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self).context("serialize kopipe config to TOML")
    }

    pub fn get_key(&self, key: &str) -> Result<String> {
        let value = toml::Value::try_from(self).context("convert config to TOML value")?;
        let mut current = &value;
        for part in key.split('.') {
            current = current
                .get(part)
                .with_context(|| format!("unknown config key: {key}"))?;
        }
        Ok(format_toml_value(current))
    }

    pub fn set_key(&mut self, key: &str, raw_value: &str) -> Result<()> {
        let mut root = toml::Value::try_from(&*self).context("convert config to TOML value")?;
        let parts: Vec<&str> = key.split('.').collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            bail!("invalid config key: {key}");
        }

        let mut cursor = &mut root;
        for part in &parts[..parts.len() - 1] {
            cursor = cursor
                .get_mut(*part)
                .with_context(|| format!("unknown config section in key: {key}"))?;
        }

        let leaf_key = *parts.last().unwrap();
        let existing = cursor
            .get(leaf_key)
            .with_context(|| format!("unknown config key: {key}"))?
            .clone();

        let parsed = parse_value_matching_type(raw_value, &existing)
            .with_context(|| format!("invalid value '{raw_value}' for key '{key}'"))?;

        if let Some(table) = cursor.as_table_mut() {
            table.insert(leaf_key.to_string(), parsed);
        } else {
            bail!("config path '{key}' does not point to a table");
        }

        let validated: Self = root
            .try_into()
            .with_context(|| format!("validation failed for '{key} = {raw_value}'"))?;
        *self = validated;
        Ok(())
    }

    pub fn normalized_tabs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for tab in &self.ui.tabs {
            let norm = tab.trim().to_ascii_lowercase();
            if ALL_TAB_IDS.contains(&norm.as_str()) && !out.contains(&norm) {
                if norm == "shell" && !self.features.shell_history {
                    continue;
                }
                if norm == "files" && !self.features.recent_files {
                    continue;
                }
                if norm == "colors" && !self.features.color_picker {
                    continue;
                }
                out.push(norm);
            }
        }
        if out.is_empty() {
            out.push("all".to_string());
        }
        out
    }

    pub fn is_app_excluded(&self, app_class: &str) -> bool {
        let lower = app_class.trim().to_lowercase();
        if lower.is_empty() {
            return false;
        }
        self.privacy.excluded_apps.iter().any(|ex| {
            let pat = ex.trim().to_lowercase();
            !pat.is_empty() && (lower == pat || lower.contains(&pat))
        })
    }

    pub fn resolve_paste_strategy(&self, app_class: Option<&str>) -> PasteStrategy {
        let Some(class) = app_class else {
            return PasteStrategy::CtrlV;
        };
        let lower = class.trim().to_lowercase();
        if lower.is_empty() {
            return PasteStrategy::CtrlV;
        }
        for (k, v) in &self.paste.app_paste_overrides {
            if k.trim().to_lowercase() == lower {
                return *v;
            }
        }
        let listed = self.paste.terminal_apps.iter().any(|t| {
            let pat = t.trim().to_lowercase();
            !pat.is_empty() && (pat == lower || lower.contains(&pat))
        });
        if listed || is_registered_terminal(class.trim()) {
            PasteStrategy::CtrlShiftV
        } else {
            PasteStrategy::CtrlV
        }
    }

    pub fn effective_paste_strategy(&self, app_class: Option<&str>) -> PasteStrategy {
        if !self.features.auto_paste || self.paste.default_action == DefaultPasteAction::CopyOnly {
            return PasteStrategy::CopyOnly;
        }
        self.resolve_paste_strategy(app_class)
    }
}

fn format_toml_value(val: &toml::Value) -> String {
    match val {
        toml::Value::String(s) => s.clone(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => f.to_string(),
        toml::Value::Boolean(b) => b.to_string(),
        toml::Value::Array(arr) => arr
            .iter()
            .map(format_toml_value)
            .collect::<Vec<_>>()
            .join(", "),
        toml::Value::Table(_) => toml::to_string_pretty(val).unwrap_or_else(|_| val.to_string()),
        toml::Value::Datetime(dt) => dt.to_string(),
    }
}

fn parse_value_matching_type(raw: &str, existing: &toml::Value) -> Result<toml::Value> {
    let trimmed = raw.trim();
    match existing {
        toml::Value::Boolean(_) => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(toml::Value::Boolean(true)),
            "false" | "0" | "no" | "off" => Ok(toml::Value::Boolean(false)),
            _ => bail!("expected boolean (true/false)"),
        },
        toml::Value::Integer(_) => {
            let parsed: i64 = trimmed.parse().context("expected integer")?;
            Ok(toml::Value::Integer(parsed))
        }
        toml::Value::Float(_) => {
            let parsed: f64 = trimmed.parse().context("expected number")?;
            Ok(toml::Value::Float(parsed))
        }
        toml::Value::String(_) => {
            // Strip optional surrounding quotes if user passed TOML string literal.
            let unquoted = trimmed
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(trimmed);
            Ok(toml::Value::String(unquoted.to_string()))
        }
        toml::Value::Array(_) => {
            // Accept either TOML array syntax (`["a","b"]`) or comma-separated (`a,b,c`).
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let wrapped = format!("v = {trimmed}");
                let table: toml::Table = toml::from_str(&wrapped).context("invalid TOML array")?;
                return table
                    .get("v")
                    .cloned()
                    .context("missing parsed array value");
            }
            if trimmed.is_empty() {
                return Ok(toml::Value::Array(Vec::new()));
            }
            let items = trimmed
                .split(',')
                .map(|s| toml::Value::String(s.trim().to_string()))
                .filter(|v| !v.as_str().unwrap_or("").is_empty())
                .collect();
            Ok(toml::Value::Array(items))
        }
        _ => bail!("direct CLI assignment for this table type is not supported; edit config.toml"),
    }
}

pub fn user_home_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(home));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(profile));
    }
    if let (Some(drive), Some(path)) = (
        std::env::var_os("HOMEDRIVE").filter(|s| !s.is_empty()),
        std::env::var_os("HOMEPATH").filter(|s| !s.is_empty()),
    ) {
        let mut combined = drive;
        combined.push(path);
        return Some(PathBuf::from(combined));
    }
    None
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe");
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(local).join("kopipe");
        }
        if let Some(roaming) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(roaming).join("kopipe");
        }
        if let Some(home) = user_home_dir() {
            return home.join("AppData").join("Local").join("kopipe");
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = user_home_dir() {
        return home.join("Library/Application Support/kopipe");
    }
    if let Some(home) = user_home_dir() {
        return home.join(".local/share/kopipe");
    }
    std::env::temp_dir().join("kopipe")
}

/// Linux apps say in their desktop file whether they are terminals.
/// shortcut: finds only a file named after the window class, `terminal_apps` covers other apps.
fn is_registered_terminal(class: &str) -> bool {
    // An app chooses its own class, which must not lead to another folder.
    if cfg!(not(target_os = "linux")) || class.contains('/') {
        return false;
    }
    let file = format!("{class}.desktop");
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    // The user's own file replaces the one of the system.
    let entry = default_data_dir().parent().map(Path::to_path_buf).into_iter()
        .chain(std::env::split_paths(&system))
        .find_map(|dir| fs::read_to_string(dir.join("applications").join(&file)).ok());
    entry.is_some_and(|entry| {
        entry.lines().filter_map(|line| line.split_once('=')).any(|(key, value)| {
            key.trim() == "Categories" && value.split(';').any(|category| category.trim() == "TerminalEmulator")
        })
    })
}

/// Parse the editor's arguments without invoking a shell. In particular,
/// emacsclient -a '' needs a real empty argument to start its daemon.
pub fn editor_command(default: &str) -> Result<std::process::Command> {
    let editor = ["VISUAL", "EDITOR"].into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.into());
    if Path::new(&editor).is_file() {
        return Ok(std::process::Command::new(editor));
    }
    // Windows paths use backslashes even outside quotes.
    #[cfg(windows)]
    let editor = editor.replace('\\', "\\\\");
    let words = shlex::split(&editor).context("invalid quoting in editor command")?;
    let (program, args) = words.split_first().context("empty editor command")?;
    let mut command = std::process::Command::new(program);
    command.args(args);
    Ok(command)
}

pub fn default_config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("kopipe").join("config.toml");
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(home) = user_home_dir() {
            let dot_cfg = home.join(".config").join("kopipe").join("config.toml");
            if dot_cfg.exists() {
                return dot_cfg;
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(appdata).join("kopipe").join("config.toml");
        }
    }
    if let Some(home) = user_home_dir() {
        return home.join(".config").join("kopipe").join("config.toml");
    }
    std::env::temp_dir().join("kopipe-config.toml")
}

pub fn is_agent_prompt_or_response(source_app: Option<&str>) -> bool {
    let Some(app) = source_app else {
        return false;
    };
    let lower = app.to_ascii_lowercase();
    lower.ends_with(":prompt") || lower.ends_with(":response")
}

/// Strip agent wrapper XML tags (such as `<USER_REQUEST>...</USER_REQUEST>`,
/// `<ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>`, `<system-reminder>...</system-reminder>`,
/// `<ide_opened_file>...</ide_opened_file>`, etc.) so captured prompts store and display
/// only the text the user actually typed.
pub fn clean_agent_prompt_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // 1. If wrapped in `<USER_REQUEST>...</USER_REQUEST>` (case-insensitive), extract its body directly.
    if let Some(inner) = extract_xml_tag_inner(trimmed, "user_request") {
        let cleaned = strip_known_agent_xml_blocks(&inner);
        let t = cleaned.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }

    // 2. Otherwise strip known agent metadata / IDE context XML blocks.
    let cleaned = strip_known_agent_xml_blocks(trimmed);
    let t = cleaned.trim();
    if t.is_empty() {
        trimmed.to_string()
    } else {
        t.to_string()
    }
}

fn extract_xml_tag_inner(text: &str, tag_lower: &str) -> Option<String> {
    let open = format!("<{tag_lower}>");
    let close = format!("</{tag_lower}>");
    let lower = text.to_ascii_lowercase();
    let start_tag = lower.find(&open)?;
    let content_start = start_tag + open.len();
    let content_end = lower[content_start..].find(&close)? + content_start;
    if text.is_char_boundary(content_start) && text.is_char_boundary(content_end) {
        Some(text[content_start..content_end].to_string())
    } else {
        None
    }
}

fn strip_known_agent_xml_blocks(input: &str) -> String {
    const SYSTEM_TAGS: &[&str] = &[
        "additional_metadata",
        "user_settings_change",
        "system-reminder",
        "ide_opened_file",
        "ide_selection",
        "local-command-caveat",
        "environment_details",
        "command-message",
        "command-name",
        "command-args",
    ];

    let mut current = input.to_string();
    for &tag in SYSTEM_TAGS {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        loop {
            let lower = current.to_ascii_lowercase();
            let Some(start) = lower.find(&open) else {
                break;
            };
            // Verify tag boundary (`>` or whitespace after tag name)
            let after_name = start + open.len();
            let valid_open = lower
                .as_bytes()
                .get(after_name)
                .is_some_and(|&b| b == b'>' || b.is_ascii_whitespace() || b == b'/');
            if !valid_open {
                break;
            }
            let Some(rel_end) = lower[after_name..].find(&close) else {
                break;
            };
            let end = after_name + rel_end + close.len();
            if current.is_char_boundary(start) && current.is_char_boundary(end) {
                current.replace_range(start..end, "");
            } else {
                break;
            }
        }
    }
    current
}

/// Infer a clean file extension for exported clipboard text (`json`, `md`, or `txt`).
pub fn infer_text_extension(text: &str) -> &'static str {
    let trimmed = text.trim();
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return "json";
    }
    if trimmed.lines().any(|l| {
        l.starts_with("# ") || l.starts_with("## ") || l.starts_with("```")
    }) {
        return "md";
    }
    "txt"
}

/// Write raw bytes to `<dir>/kopipe-<timestamp>.<ext>` (creating `<dir>` if needed) and return the path.
pub fn export_bytes_to_dir(dir: &Path, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    fs::create_dir_all(dir)
        .with_context(|| format!("create export directory {}", dir.display()))?;
    let clean_ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let ext = if clean_ext.is_empty() { "bin" } else { clean_ext.as_str() };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut path = dir.join(format!("kopipe-{secs}.{ext}"));
    let mut suffix = 1u32;
    while path.exists() {
        path = dir.join(format!("kopipe-{secs}-{suffix}.{ext}"));
        suffix += 1;
    }
    fs::write(&path, bytes)
        .with_context(|| format!("write exported file {}", path.display()))?;
    Ok(path)
}

/// Pretty-print a JSON string (returns Err if input is not valid JSON).
pub fn format_json_pretty(raw: &str) -> Result<String> {
    let val: serde_json::Value = serde_json::from_str(raw.trim()).context("invalid JSON")?;
    serde_json::to_string_pretty(&val).context("format JSON")
}

/// Write clipboard text to `<dir>/kopipe-<timestamp>.<json|md|txt>` and return the path.
pub fn export_text_to_dir(dir: &Path, text: &str) -> Result<PathBuf> {
    let ext = infer_text_extension(text);
    export_bytes_to_dir(dir, ext, text.as_bytes())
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
        let mut cfg = KopipeConfig::default();
        assert!(cfg.is_app_excluded("1Password"));
        assert!(cfg.is_app_excluded("org.keepassxc.KeePassXC"));
        assert!(!cfg.is_app_excluded("firefox"));

        // Blank entries must not match every app.
        cfg.privacy.excluded_apps.push(String::new());
        cfg.privacy.excluded_apps.push("   ".to_string());
        assert!(!cfg.is_app_excluded("firefox"));

        cfg.paste.terminal_apps.push(String::new());
        assert_eq!(
            cfg.resolve_paste_strategy(Some("firefox")),
            PasteStrategy::CtrlV
        );
    }

    #[test]
    fn config_roundtrip_save_load_and_key_get_set() {
        let tmp = std::env::temp_dir().join(format!("kopipe-cfg-{}.toml", ulid::Ulid::new()));
        let mut cfg = KopipeConfig::default();
        cfg.set_key("features.auto_paste", "false").unwrap();
        cfg.set_key("history.max_history_items", "2500").unwrap();
        cfg.set_key("ui.tabs", "all,snippets,secrets").unwrap();
        cfg.set_key("ui.width", "1260").unwrap();
        cfg.set_key("ui.height", "780").unwrap();
        cfg.set_key("ui.font_size", "18").unwrap();
        cfg.set_key("mcp.secret_access_policy", "deny").unwrap();
        cfg.save_to(&tmp).unwrap();

        let loaded = KopipeConfig::load_from(&tmp).unwrap();
        assert!(!loaded.features.auto_paste);
        assert_eq!(loaded.history.max_history_items, 2500);
        assert_eq!(loaded.ui.tabs, vec!["all", "snippets", "secrets"]);
        assert_eq!(loaded.ui.clamped_width(), 1260.0);
        assert_eq!(loaded.ui.clamped_height(), 780.0);
        assert_eq!(loaded.ui.clamped_font_size(), 18.0);
        assert_eq!(loaded.mcp.secret_access_policy, SecretAccessPolicy::Deny);
        assert_eq!(loaded.get_key("ui.tabs").unwrap(), "all, snippets, secrets");
        assert_eq!(
            loaded.effective_paste_strategy(Some("firefox")),
            PasteStrategy::CopyOnly
        );

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn previous_default_tabs_move_to_two_rows_but_custom_lists_are_preserved() {
        let mut cfg = KopipeConfig::default();
        let previous = [
            "all", "pinned", "snippets", "prompts", "later", "timeline", "text", "images",
            "links", "files", "shell", "colors", "secrets", "trash",
        ];
        for with_later in [true, false] {
            cfg.ui.tabs = previous.into_iter().filter(|&t| with_later || t != "later").map(String::from).collect();
            cfg.migrate_legacy_tabs();
            assert_eq!(cfg.ui.tabs, ALL_TAB_IDS);
        }
        cfg.ui.tabs = ALL_TAB_IDS.into_iter().filter(|&t| t != "later").map(String::from).collect();
        let custom = cfg.ui.tabs.clone();
        cfg.migrate_legacy_tabs();
        assert_eq!(cfg.ui.tabs, custom);
        cfg.ui.tabs = vec!["all".into(), "snippets".into()];
        cfg.migrate_legacy_tabs();
        assert_eq!(cfg.ui.tabs, ["all", "snippets"]);
    }

    #[test]
    fn migrates_legacy_default_tab_list_to_include_trash() {
        let tmp = std::env::temp_dir().join(format!("kopipe-cfg-mig-{}.toml", ulid::Ulid::new()));
        fs::write(
            &tmp,
            r#"[ui]
tabs = ["all", "pinned", "snippets", "prompts", "text", "images", "links", "files", "shell", "colors", "secrets"]
"#,
        )
        .unwrap();
        let loaded = KopipeConfig::load_from(&tmp).unwrap();
        assert!(loaded.ui.tabs.iter().any(|t| t == "trash"));
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn auto_language_uses_supported_native_preferences_without_locale_env() {
        let lang =
            UiLanguage::detect_with(|_| None, || ["fr-FR", "ja-JP", "en-US"].map(String::from));
        assert_eq!(lang, UiLanguage::Ja);
    }

    #[test]
    fn auto_language_matches_the_whole_native_language_subtag() {
        let lang = UiLanguage::detect_with(|_| None, || ["kok-IN", "zh-Hant-TW"].map(String::from));
        assert_eq!(lang, UiLanguage::Zh);
    }

    #[test]
    fn auto_language_prefers_locale_env_and_skips_native_lookup() {
        let lang = UiLanguage::detect_with(
            |var| match var {
                "LC_MESSAGES" => Some("ko_KR.UTF-8".into()),
                "LANG" => Some("en_US.UTF-8".into()),
                _ => None,
            },
            || -> Vec<String> { panic!("unnecessary native locale lookup") },
        );
        assert_eq!(lang, UiLanguage::Ko);
    }

    #[test]
    fn auto_language_defaults_to_english_without_a_supported_locale() {
        let lang = UiLanguage::detect_with(|_| None, || ["fr-FR".to_string()]);
        assert_eq!(lang, UiLanguage::En);
    }

    #[test]
    fn resolves_ui_language_codes() {
        assert_eq!(UiLanguage::resolve("en"), UiLanguage::En);
        assert_eq!(UiLanguage::resolve("ja"), UiLanguage::Ja);
        assert_eq!(UiLanguage::resolve("ja_JP.UTF-8"), UiLanguage::Ja);
        assert_eq!(UiLanguage::resolve("zh"), UiLanguage::Zh);
        assert_eq!(UiLanguage::resolve("zh_CN"), UiLanguage::Zh);
        assert_eq!(UiLanguage::resolve("ko"), UiLanguage::Ko);
        assert_eq!(UiLanguage::resolve("ko_KR.UTF-8"), UiLanguage::Ko);
    }
}
