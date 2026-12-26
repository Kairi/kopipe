use anyhow::{Context as _, Result, ensure};
use kopipe_core::{
    BundleContent, BundleDraft, BundleEntry, ContentKind, HistoryItem, KopipeConfig,
    KopipeMatcher, clean_agent_prompt_text, is_agent_prompt_or_response,
};
use kopipe_platform::ShellHistoryEntry;
use kopipe_store::BlobStore;
use std::sync::Arc;
use std::collections::HashSet;
use ulid::Ulid;

use super::L10n;

#[derive(Clone)]
pub(super) enum Source {
    Clip(Arc<HistoryItem>),
    Command(ShellHistoryEntry),
}

impl Source {
    pub fn history(item: &HistoryItem) -> Self {
        Self::Clip(Arc::new(item.clone()))
    }

    pub fn id(&self) -> Option<Ulid> {
        match self {
            Self::Clip(item) => Some(item.id),
            Self::Command(_) => None,
        }
    }

    pub fn kind(&self) -> ContentKind {
        match self {
            Self::Clip(item) => item.kind,
            Self::Command(_) => ContentKind::Code,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Clip(item) => item.text_content.as_deref().unwrap_or_default(),
            Self::Command(entry) => &entry.command,
        }
    }

    pub fn app(&self) -> &str {
        match self {
            Self::Clip(item) => item.source_app.as_deref().unwrap_or_default(),
            Self::Command(entry) => &entry.shell,
        }
    }

    pub fn image_label(&self, t: L10n) -> String {
        let label = t.pick("Image", "画像", "图片", "이미지");
        if let Self::Clip(item) = self
            && let (Some(w), Some(h)) = (item.image_width, item.image_height)
        {
            return format!("{label}  {w} × {h}  ·  {}", crate::format_bytes(item.byte_size));
        }
        label.to_owned()
    }

    fn exclusion(&self, config: &KopipeConfig) -> Option<Exclusion> {
        match self {
            Self::Clip(item) if kopipe_core::has_sensitive_mime_hint(&item.mime_types) => Some(Exclusion::Sensitive),
            Self::Clip(_) if config.is_app_excluded(self.app()) => Some(Exclusion::Policy),
            Self::Command(_) if !config.features.shell_history => Some(Exclusion::Policy),
            _ if kopipe_core::contains_bundle_reference(self.text()) => Some(Exclusion::Policy),
            _ if sensitive(self.text(), config) => Some(Exclusion::Sensitive),
            _ => None,
        }
    }

    pub fn allowed(&self, config: &KopipeConfig) -> bool {
        self.exclusion(config).is_none()
    }

    pub fn same_item(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Clip(a), Self::Clip(b)) => a.id == b.id,
            (Self::Command(a), Self::Command(b)) => a.command == b.command && a.shell == b.shell && a.cwd == b.cwd,
            _ => false,
        }
    }

    fn time(&self) -> Option<i64> {
        match self {
            Self::Clip(item) => Some(item.created_at_ms),
            Self::Command(entry) => entry.timestamp_ms,
        }
    }

    fn matches(&self, matcher: &KopipeMatcher<'_>) -> bool {
        match self {
            Self::Clip(item) => matcher.matches_item(item),
            Self::Command(e) => matcher.matches_shell_entry(
                &e.command, &e.shell, e.cwd.as_deref(), e.timestamp_ms,
            ),
        }
    }

    pub fn snapshot(&self, blobs: &std::path::Path) -> Result<BundleEntry> {
        let content = match self {
            Self::Clip(item) if item.kind == ContentKind::Image => {
                let hash = item.blob_hash.as_deref().context("Missing image")?;
                ensure!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "Invalid image reference");
                let bytes = std::fs::read(BlobStore::blob_path_in(blobs, hash))?;
                BundleContent::from_image(&bytes)?
            }
            _ => {
                let text = if is_agent_prompt_or_response(Some(self.app())) {
                    clean_agent_prompt_text(self.text())
                } else {
                    self.text().to_owned()
                };
                ensure!(!text.trim().is_empty(), "Empty entry");
                BundleContent::Text { kind: self.kind(), text }
            }
        };
        Ok(BundleEntry { history_id: self.id(), content })
    }
}

enum Exclusion {
    Sensitive,
    Policy,
}

#[derive(Default)]
pub(super) struct Skipped {
    pub sensitive: usize,
    pub policy: usize,
    pub unreadable: usize,
}

impl Skipped {
    pub fn total(&self) -> usize {
        self.sensitive + self.policy + self.unreadable
    }
}

pub(super) fn prepare_selection(
    sources: &[Source], config: &KopipeConfig, blobs: &std::path::Path,
) -> (Vec<BundleEntry>, Skipped) {
    let mut entries = Vec::new();
    let mut skipped = Skipped::default();
    for source in sources {
        match source.exclusion(config) {
            Some(Exclusion::Sensitive) => skipped.sensitive += 1,
            Some(Exclusion::Policy) => skipped.policy += 1,
            None => match source.snapshot(blobs) {
                Ok(entry) => entries.push(entry),
                Err(_) => skipped.unreadable += 1,
            },
        }
    }
    (entries, skipped)
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct SecretLocations {
    pub name: bool,
    pub tried: bool,
    pub next: bool,
    pub items: Vec<usize>,
}

impl SecretLocations {
    pub fn any(&self) -> bool {
        self.name || self.tried || self.next || !self.items.is_empty()
    }

    pub fn scan(draft: &BundleDraft, config: &KopipeConfig) -> Self {
        if !config.privacy.secret_detection { return Self::default(); }
        Self {
            name: sensitive(&draft.name, config),
            tried: sensitive(&draft.tried, config),
            next: sensitive(&draft.next, config),
            items: draft.entries.iter().enumerate().filter_map(|(i, entry)| {
                let BundleContent::Text { text, .. } = &entry.content else { return None };
                sensitive(text, config).then_some(i + 1)
            }).collect(),
        }
    }

    pub fn needs_worker(draft: &BundleDraft, config: &KopipeConfig) -> bool {
        if !config.privacy.secret_detection { return false; }
        let mut remaining = 32_768 / (1 + config.privacy.secret_patterns.len());
        for len in [draft.name.len(), draft.tried.len(), draft.next.len()].into_iter()
            .chain(draft.entries.iter().map(|e| match &e.content {
                BundleContent::Text { text, .. } => text.len(),
                BundleContent::Image { .. } => 0,
            }))
        {
            let Some(left) = remaining.checked_sub(len) else { return true };
            remaining = left;
        }
        false
    }
}

fn sensitive(text: &str, config: &KopipeConfig) -> bool {
    kopipe_core::contains_secret(text, &config.privacy)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Reason {
    Path,
    AppAndTime,
    Time,
}

impl Reason {
    pub fn label(self, t: L10n) -> &'static str {
        match self {
            Self::Path => t.pick("Same file path", "同じファイルパス", "相同文件路径", "같은 파일 경로"),
            Self::AppAndTime => t.pick("Same app · within 5 min", "同じアプリ · 5分以内", "同一应用 · 5 分钟内", "같은 앱 · 5분 이내"),
            Self::Time => t.pick("Within 5 min", "5分以内", "5 分钟内", "5분 이내"),
        }
    }
}

fn file_references_in_text(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split_whitespace().filter_map(|word| {
        let mut token = word.trim_matches(|c| matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | '\'' | '"' | '\x60' | ':'));
        if token.contains("://") || !token.contains(['/', '\\']) {
            return None;
        }
        while let Some((prefix, suffix)) = token.rsplit_once(':') {
            if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_digit()) { break; }
            token = prefix;
        }
        let path = token.replace('\\', "/");
        let path = path.trim_start_matches("./");
        let (base, ext) = path.rsplit('/').next()?.rsplit_once('.')?;
        if !base.is_empty() && !ext.is_empty() && path.contains('/') {
            Some(path.to_owned())
        } else {
            None
        }
    })
}

#[derive(Default)]
struct Clues<'a> {
    paths: HashSet<String>,
    times: Vec<(i64, &'a str)>,
}

impl Clues<'_> {
    fn reason(&self, source: &Source) -> Option<Reason> {
        if !self.paths.is_empty() && file_references_in_text(source.text()).any(|path| self.paths.contains(&path)) {
            return Some(Reason::Path);
        }
        let time = source.time()?;
        let mut reason = None;
        for &(selected, app) in &self.times {
            if selected.abs_diff(time) > 5 * 60 * 1000 { continue; }
            if !app.is_empty() && app == source.app() { return Some(Reason::AppAndTime); }
            reason = Some(Reason::Time);
        }
        reason
    }
}

pub(super) struct Choice {
    pub source: Source,
    pub reason: Option<Reason>,
}

pub(super) struct Catalog {
    pub choices: Vec<Choice>,
    pub has_exclusions: bool,
}

impl Catalog {
    pub fn load(shell: Vec<ShellHistoryEntry>, config: &KopipeConfig, entries: &[BundleEntry]) -> Result<Self> {
        let history = kopipe_store::search_active_history(
            &kopipe_core::default_data_dir(), "", false, || false,
        )?;
        let total = history.len() + shell.len();
        let sources: Vec<_> = history.into_iter().map(|h| Source::Clip(Arc::new(h)))
            .chain(shell.into_iter().map(Source::Command))
            .filter(|source| source.allowed(config))
            .collect();
        let has_exclusions = sources.len() < total;
        Ok(Self { has_exclusions, ..Self::suggest(sources, entries) })
    }

    pub fn rerank(&self, entries: &[BundleEntry]) -> Self {
        let sources = self.choices.iter().map(|c| c.source.clone()).collect();
        Self { has_exclusions: self.has_exclusions, ..Self::suggest(sources, entries) }
    }

    pub fn suggest(sources: Vec<Source>, entries: &[BundleEntry]) -> Self {
        let ids: HashSet<_> = entries.iter().filter_map(|e| e.history_id).collect();
        let texts: HashSet<_> = entries.iter().filter_map(|e| match &e.content {
            BundleContent::Text { text, .. } => Some(text.as_str()),
            _ => None,
        }).collect();
        let mut clues = Clues::default();
        for text in &texts {
            clues.paths.extend(file_references_in_text(text));
        }
        for source in &sources {
            let selected = match source.id() {
                Some(id) => ids.contains(&id),
                None => texts.contains(source.text()),
            };
            if selected && let Some(time) = source.time() {
                clues.times.push((time, source.app()));
            }
        }
        let reasons: Vec<_> = sources.iter().map(|source| clues.reason(source)).collect();
        let mut choices = sources.into_iter().zip(reasons)
            .map(|(source, reason)| Choice { source, reason })
            .collect::<Vec<_>>();
        choices.sort_by_key(|c| (c.reason.map_or(usize::MAX, |r| r as usize), std::cmp::Reverse(c.source.time())));
        Self { choices, has_exclusions: false }
    }

    pub fn filter(&self, query: &str, romaji: bool, cancelled: impl Fn() -> bool) -> Vec<usize> {
        let matcher = KopipeMatcher::with_romaji(query, romaji);
        self.choices.iter().enumerate().take_while(|_| !cancelled()).filter_map(|(i, c)| {
            (matcher.is_empty() || c.source.matches(&matcher)).then_some(i)
        }).collect()
    }

    pub fn contains(entries: &[BundleEntry], source: &Source) -> bool {
        entries.iter().any(|entry| match source.id() {
            Some(id) => entry.history_id == Some(id),
            None => matches!(&entry.content, BundleContent::Text { text, .. } if text == source.text()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str, shell: &str, time: i64) -> Source {
        Source::Command(ShellHistoryEntry {
            shell: shell.into(), command: text.into(), cwd: None, frequency: 1, timestamp_ms: Some(time),
        })
    }

    #[test]
    fn file_matches_outrank_nearby_unrelated_commands_without_auto_selecting() {
        let seed = command("panic at crates/reader/src/lib.rs:9:3", "zsh", 1_000);
        let selected = vec![seed.snapshot(std::path::Path::new("")).unwrap()];
        let catalog = Catalog::suggest(vec![
            command("unrelated", "zsh", 2_000),
            command(r"cargo fmt -- crates\reader\src\lib.rs", "bash", 9_000_000),
            command("https://test.org/crates/reader/src/lib.rs", "powershell", 9_000_000),
            seed,
        ], &selected);
        let visible: Vec<_> = catalog.choices.iter()
            .filter(|c| !Catalog::contains(&selected, &c.source)).map(|c| c.reason).collect();
        assert_eq!(visible, [Some(Reason::Path), Some(Reason::AppAndTime), None]);
        assert_eq!(catalog.filter("unrelated", true, || false).len(), 1);
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn older_same_app_history_remains_searchable_but_only_paths_outlive_five_minutes() {
        let seed = command("edit src/file.rs", "bash", 0);
        let second = command("other task", "zsh", 900_000);
        let selected = [&seed, &second].map(|s| s.snapshot(std::path::Path::new("")).unwrap());
        let catalog = Catalog::suggest(vec![
            command("separate app", "bash", 910_000),
            second,
            command("oldest unrelated", "bash", 300_001),
            command("at limit", "bash", 300_000),
            command("read src/file.rs", "zsh", 12_000_000),
            seed,
        ], &selected);
        let reason = |query| catalog.choices[catalog.filter(query, false, || false)[0]].reason;
        assert_eq!(reason("oldest"), None);
        assert_eq!(reason("separate"), Some(Reason::Time));
        assert_eq!(reason("limit"), Some(Reason::AppAndTime));
        assert_eq!(reason("read"), Some(Reason::Path));
    }

    #[test]
    fn handoff_commands_and_disabled_shell_history_stay_out_of_suggestions() {
        let mut config = KopipeConfig::default();
        let command = |text: &str| command(text, "zsh", 10);
        config.features.shell_history = true;
        config.privacy.secret_detection = false;
        assert!(!command(&kopipe_core::bundle_get_command(Ulid::new())).allowed(&config));
        assert!(!command("kopipe secret add --value simple --label trip").allowed(&config));
        assert!(command("cargo test").allowed(&config));
        config.features.shell_history = false;
        assert!(!command("cargo test").allowed(&config));
    }

    #[test]
    fn skipped_materials_report_only_counts_and_reasons() {
        let mut cfg = KopipeConfig::default();
        cfg.privacy.secret_patterns.push("do-not-copy".into());
        let sources = [
            command("echo do-not-copy", "bash", 1),
            command(&kopipe_core::bundle_get_command(Ulid::new()), "bash", 2),
            command("  ", "bash", 3),
        ];
        let (entries, skipped) = prepare_selection(&sources, &cfg, std::path::Path::new(""));
        assert!(entries.is_empty());
        assert_eq!((skipped.total(), skipped.sensitive, skipped.policy, skipped.unreadable), (3, 1, 1, 1));
    }

    #[test]
    fn review_warning_locations_match_document_order_including_images() {
        let mut cfg = KopipeConfig::default();
        cfg.privacy.secret_patterns.push("do-not-copy".into());
        let mut draft = BundleDraft::new("Task do-not-copy".into());
        draft.tried = "deploy --key sk-demo-1234567890abcdef1234567890".into();
        draft.next = "next
export API_TOKEN=0123456789abcdef".into();
        let item = |text: &str| command(text, "bash", 1).snapshot(std::path::Path::new("")).unwrap();
        draft.entries = vec![
            item("safe"),
            BundleEntry { history_id: None, content: BundleContent::Image { png: Arc::from([]) } },
            item("echo do-not-copy"),
            item("safe"),
            item("export API_TOKEN=0123456789abcdef"),
        ];
        assert_eq!(SecretLocations::scan(&draft, &cfg), SecretLocations {
            name: true, tried: true, next: true, items: vec![3, 5],
        });
        cfg.privacy.secret_detection = false;
        assert!(!SecretLocations::scan(&draft, &cfg).any());
    }

    #[test]
    fn shell_candidates_exclude_secrets_without_reading_vault() {
        let config = KopipeConfig::default();
        assert!(sensitive("deploy --key sk-demo-1234567890abcdef1234567890", &config));
        assert!(sensitive("cargo test\nexport BUILD_TOKEN=abcdef123456789", &config));
        assert!(!sensitive("cargo test -p kopipe-ui", &config));
    }
}
