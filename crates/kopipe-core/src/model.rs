use crate::LinkInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    Text,
    Url,
    Code,
    Image,
    File,
    Color,
}

impl ContentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Url => "url",
            Self::Code => "code",
            Self::Image => "image",
            Self::File => "file",
            Self::Color => "color",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "url" => Self::Url,
            "code" => Self::Code,
            "image" => Self::Image,
            "file" => Self::File,
            "color" => Self::Color,
            _ => Self::Text,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Url => "URL",
            Self::Code => "Code",
            Self::Image => "Image",
            Self::File => "File",
            Self::Color => "Color",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryQuery {
    pub query: String,
    pub pinned_only: bool,
    pub kind: Option<ContentKind>,
    pub source_app: Option<String>,
    pub host_id: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewHistoryEntry {
    pub source: Option<WindowContext>,
    pub kind: ContentKind,
    pub mime_types: Vec<String>,
    pub text_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_content: Option<String>,
    pub blob_bytes: Option<Vec<u8>>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub content_hash: String,
    pub byte_size: u64,
}

/// Window title recorded for text that a program put on the clipboard.
pub const PROGRAM_WRITE_TITLE: &str = "MCP Write";

impl HistoryItem {
    /// Whether an agent or another program wrote this, rather than the user copying it.
    pub fn written_by_program(&self) -> bool {
        self.source_title.as_deref() == Some(PROGRAM_WRITE_TITLE)
            || crate::is_agent_prompt_or_response(self.source_app.as_deref())
    }
}

impl NewHistoryEntry {
    /// Text that kopipe wrote itself, rather than observed on the clipboard.
    pub fn text(app: impl Into<String>, title: &str, text: String) -> Self {
        Self {
            source: Some(WindowContext {
                address: None,
                app_class: app.into(),
                title: title.to_string(),
            }),
            kind: classify_text(&text),
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            content_hash: history_text_hash(&text),
            byte_size: text.len() as u64,
            text_content: Some(text),
            html_content: None,
            blob_bytes: None,
            image_width: None,
            image_height: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsSummary {
    pub total_items: u64,
    pub pinned_items: u64,
    pub total_blob_bytes: u64,
    pub sync_record_count: u64,
    pub top_apps: Vec<(String, u64)>,
}

/// A curated bundle of clipboard/context items shared with AI agents via MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBundle {
    pub id: Ulid,
    pub name: String,
    pub item_ids: Vec<Ulid>,
    pub combined_text: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowContext {
    pub address: Option<String>,
    pub app_class: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub id: Ulid,
    #[serde(default)]
    pub paste_later: bool,
    pub host_id: String,
    pub hostname: String,
    pub source_app: Option<String>,
    pub source_title: Option<String>,
    pub kind: ContentKind,
    pub mime_types: Vec<String>,
    pub text_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_content: Option<String>,
    pub blob_hash: Option<String>,
    pub byte_size: u64,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub content_hash: String,
    pub pinned: bool,
    pub use_count: u64,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
    pub updated_at_ms: i64,
    pub deleted_at_ms: Option<i64>,
    /// What the page behind a link says. None until kopipe has read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkInfo>,
}

impl HistoryItem {
    /// Text read from an image. Until then the text holds a label such as
    /// `Image 640x480 (image/png)`.
    pub fn image_text(&self) -> Option<&str> {
        let text = self.text_content.as_deref().map(str::trim)?;
        let label = (text.starts_with("Image ") || text.starts_with("Edited Image "))
            && text.ends_with(')')
            && text.contains("(image/")
            && !text.contains('\n');
        (self.kind == ContentKind::Image && !label && !text.is_empty()).then_some(text)
    }

    pub fn link_title(&self) -> Option<&str> {
        self.link.as_ref()?.title.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetFolder {
    pub id: Ulid,
    pub name: String,
    pub sort_order: i32,
    pub updated_at_ms: i64,
    pub deleted_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FolderEdit {
    Create { name: String },
    Rename { id: Ulid, name: String },
    /// Its snippets stay, without a folder.
    Delete { id: Ulid },
    /// Undoes a deletion.
    Restore { id: Ulid },
    /// A name that doesn't exist yet makes a new folder. None takes them out.
    Move { snippets: Vec<Ulid>, folder: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: Ulid,
    pub folder_id: Option<Ulid>,
    pub title: String,
    pub body: String,
    pub shortcut_keyword: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_blob_hash: Option<String>,
    pub use_count: u64,
    pub updated_at_ms: i64,
    pub deleted_at_ms: Option<i64>,
}

impl Snippet {
    pub fn is_image(&self) -> bool {
        self.image_blob_hash.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardOffer {
    pub mime_types: Vec<String>,
    pub source: Option<WindowContext>,
    pub observed_at_ms: i64,
}

pub fn has_sensitive_mime_hint(mime_types: &[String]) -> bool {
    mime_types.iter().any(|mime| {
        mime.eq_ignore_ascii_case("x-kde-passwordManagerHint")
            || mime.eq_ignore_ascii_case("application/x-password-manager-hint")
            || mime.eq_ignore_ascii_case("org.nspasteboard.ConcealedType")
            || mime.eq_ignore_ascii_case("org.nspasteboard.TransientType")
    })
}

impl ClipboardOffer {
    /// Returns true if the clipboard offer carries a standard password manager hint.
    pub fn is_sensitive_hint(&self) -> bool {
        has_sensitive_mime_hint(&self.mime_types)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPayload {
    pub entries: BTreeMap<String, Vec<u8>>,
}

impl ClipboardPayload {
    pub fn text(text: impl Into<String>) -> Self {
        let mut entries = BTreeMap::new();
        entries.insert(
            "text/plain;charset=utf-8".to_string(),
            text.into().into_bytes(),
        );
        Self { entries }
    }

    pub fn rich_text(plain: impl Into<String>, html: impl Into<String>) -> Self {
        let mut payload = Self::text(plain);
        payload.entries.insert("text/html".into(), html.into().into_bytes());
        payload
    }

    /// File URIs, one per line.
    pub fn files(uris: impl Into<String>) -> Self {
        Self { entries: BTreeMap::from([("text/uri-list".to_string(), uris.into().into_bytes())]) }
    }

    pub fn content_hash(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        for (mime, bytes) in &self.entries {
            hasher.update(mime.as_bytes());
            hasher.update(&[0]);
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        hasher.finalize().to_hex().to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteStrategy {
    Auto,
    CtrlV,
    CtrlShiftV,
    CopyOnly,
}

/// One of several pastes for a selection that a single clipboard write cannot hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PasteStep {
    Text { text: String },
    RichText { plain: String, html: String },
    /// File URIs, one per line.
    Files { uris: String },
    Item { id: Ulid, from_trash: bool },
    ImageBlob { blob_hash: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorValue {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorValue {
    pub fn to_hex(&self) -> String {
        if self.a == u8::MAX {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// History and clipboard echoes identify plain text by its exact UTF-8 bytes.
pub fn history_text_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

pub fn classify_text(text: &str) -> ContentKind {
    let trimmed = text.trim();
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return ContentKind::Url;
    }
    if crate::color::parse_color(trimmed).is_some() {
        return ContentKind::Color;
    }
    if looks_like_code(trimmed) {
        return ContentKind::Code;
    }
    ContentKind::Text
}

/// Require syntax around ambiguous words such as "from", "use" and "let".
pub fn looks_like_code(text: &str) -> bool {
    let text = text.trim();
    if (text.starts_with('{') && text.ends_with('}'))
        || (text.starts_with('[') && text.ends_with(']'))
    {
        return serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok();
    }
    text.lines().take(8).any(|line| {
        let line = line.trim();
        if line.starts_with("#!/")
            || line == "Traceback (most recent call last):"
            || line.starts_with("panicked at ")
            || (line.starts_with("thread '") && line.contains(" panicked"))
            || line.starts_with("diff --git ")
            || line.starts_with("@@ -")
        {
            return true;
        }
        if line.starts_with("export {") || line.starts_with("export default ") {
            return true;
        }
        let line = line.strip_prefix("pub ").or_else(|| line.strip_prefix("export ")).unwrap_or(line);
        let line = line.strip_prefix("async ").unwrap_or(line);
        let Some((keyword, rest)) = line.split_once(' ') else { return false };
        let rest = rest.trim_start();
        let single_word = !rest.contains(char::is_whitespace);
        let module_name = |name: &str| {
            !name.is_empty()
                && !matches!(name, "the" | "our" | "my" | "your")
                && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        };
        match keyword {
            "fn" | "function" | "func" | "def" => rest.contains('('),
            "struct" | "enum" | "impl" | "interface" => rest.contains('{') || single_word,
            "class" => rest.contains('{') || (rest.ends_with(':') && (single_word || rest.contains('('))),
            "use" => rest.contains("::") || (single_word && rest.ends_with(';')),
            "let" | "const" | "var" => rest.contains('=') || (single_word && rest.ends_with(';')),
            "from" => rest.split_once(" import ").is_some_and(|(module, _)| module_name(module)),
            "import" => rest.starts_with(['"', '\'', '('])
                || rest.split_once(" from ").is_some_and(|(_, path)| path.starts_with(['"', '\'']))
                || rest.split(',').all(|part| {
                    let module = part.split_once(" as ").map_or(part, |(name, _)| name);
                    module_name(module.trim())
                }),
            "package" => rest == "main" || (single_word && rest.ends_with(';')) || text.contains("\nfunc "),
            "SELECT" => rest.starts_with(['*', '\'', '"']) || rest.starts_with(|c: char| c.is_ascii_digit())
                || rest.contains(" FROM ") || rest.contains('(') || rest.ends_with(';'),
            "INSERT" => rest.starts_with("INTO "),
            "UPDATE" => rest.contains(" SET "),
            "DELETE" => rest.starts_with("FROM "),
            "CREATE" => ["TABLE ", "INDEX ", "VIEW ", "DATABASE "].iter().any(|k| rest.starts_with(k)),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_macos_pasteboard_privacy_types_without_treating_all_text_as_private() {
        for hint in [
            "org.nspasteboard.ConcealedType",
            "org.nspasteboard.TransientType",
            "ORG.NSPASTEBOARD.CONCEALEDTYPE",
        ] {
            assert!(has_sensitive_mime_hint(&[
                "public.utf8-plain-text".into(),
                hint.into(),
            ]));
        }
        assert!(!has_sensitive_mime_hint(&[
            "public.utf8-plain-text".into(),
            "org.nspasteboard.source".into(),
        ]));
    }

    #[test]
    fn sensitive_hint_is_detected() {
        let offer = ClipboardOffer {
            mime_types: vec![
                "text/plain".to_string(),
                "x-kde-passwordManagerHint".to_string(),
            ],
            source: None,
            observed_at_ms: 0,
        };
        assert!(offer.is_sensitive_hint());
    }

    #[test]
    fn classify_url_and_color_and_text() {
        assert_eq!(classify_text("https://atuin.sh/"), ContentKind::Url);
        assert_eq!(classify_text("#1E1E2E"), ContentKind::Color);
        assert_eq!(classify_text("hello world"), ContentKind::Text);
        assert_eq!(
            classify_text("https://example.com with notes"),
            ContentKind::Text
        );
    }

    #[test]
    fn code_requires_more_than_a_keyword_in_prose() {
        for text in [
            r#"{"message":"hello"}"#, "[1, 2]", "pub fn greet() {}", "use std::io;",
            "export const x = 1", "function greet() {}", "interface A { x: string }",
            "export default function hello() {}", "export { greet };", "pub async fn run() {}",
            "thread 'main' (42) panicked at src/main.rs:1", "class User:",
            "package main", "func main() {}", "import os", "import sys, os", "import x from 'y'", "from a import b", "def f():",
            "SELECT x FROM t", "INSERT INTO t VALUES (1)", "#!/bin/sh\necho hi",
            "Traceback (most recent call last):\n  File x", "thread 'main' panicked at x.rs:3",
            "panicked at src/main.rs:5", "diff --git a/a b/a", "@@ -1,2 +1,2 @@",
        ] {
            assert_eq!(classify_text(text), ContentKind::Code, "{text}");
        }
        for text in [
            "from the team", "let us know;", "use the new address;", "import the files",
            "class starts here:", "export the report", "from the import desk", "import contacts from email",
            "class starts at noon", "package delivered", "UPDATE the schedule", "SELECT a date",
            "I panicked at first", "from alice@example.org", "fn@example.org", "[note: call me]",
            "https://example.org/?q=code", "#002244", "rgb(10, 20, 30)",
        ] {
            assert!(!looks_like_code(text), "{text}");
            assert_ne!(classify_text(text), ContentKind::Code, "{text}");
        }
    }

    #[test]
    fn payload_hash_is_deterministic() {
        let a = ClipboardPayload::text("kopipe");
        let b = ClipboardPayload::text("kopipe");
        let c = ClipboardPayload::text("other");
        assert_eq!(a.content_hash(), b.content_hash());
        assert_ne!(a.content_hash(), c.content_hash());
    }
}
