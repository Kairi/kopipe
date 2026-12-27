use crate::ContentKind;
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::sync::Arc;
use ulid::Ulid;

pub fn bundle_get_command(id: Ulid) -> String {
    format!("kopipe bundle get {id} --json")
}

const MCP_BUNDLE_PREFIX: &str = "clipboard_get_bundle {\"id\":\"";

pub fn bundle_mcp_call(id: Ulid) -> String {
    format!("{MCP_BUNDLE_PREFIX}{id}\"}}")
}

pub fn contains_bundle_reference(text: &str) -> bool {
    ["kopipe bundle get ", MCP_BUNDLE_PREFIX].iter().any(|prefix| {
        text.match_indices(prefix).any(|(pos, _)| {
            let rest = &text[pos + prefix.len()..];
            let Some(id) = rest.get(..26) else { return false };
            !rest[26..].starts_with(|ch: char| ch.is_ascii_alphanumeric())
                && Ulid::from_string(id).is_ok_and(|v| v.to_string().eq_ignore_ascii_case(id))
        })
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleContent {
    Text { kind: ContentKind, text: String },
    Image { png: Arc<[u8]> },
}

impl BundleContent {
    pub fn from_image(bytes: &[u8]) -> Result<Self> {
        let image = decode_image(bytes, image::guess_format(bytes)?)?;
        let mut png = Vec::new();
        image.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
        Ok(Self::Image { png: png.into() })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEntry {
    pub history_id: Option<Ulid>,
    pub content: BundleContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleDraft {
    pub id: Ulid,
    pub revision: u64,
    pub name: String,
    pub tried: String,
    pub next: String,
    pub entries: Vec<BundleEntry>,
    pub share_id: Option<Ulid>,
}

impl BundleDraft {
    pub fn new(name: String) -> Self {
        Self {
            id: Ulid::new(),
            revision: 0,
            name,
            tried: String::new(),
            next: String::new(),
            entries: Vec::new(),
            share_id: None,
        }
    }

    pub fn validate_for_save(&self) -> Result<()> {
        validate(&self.name, self.entries.iter().map(|e| &e.content), None)
    }

    pub fn validate_for_share(&self, max_image_bytes: usize) -> Result<()> {
        validate(
            &self.name,
            self.entries.iter().map(|e| &e.content),
            Some(max_image_bytes),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    pub id: Ulid,
    pub revision: u64,
    pub name: String,
    pub tried: String,
    pub next: String,
    pub entry_count: usize,
    pub updated_at_ms: i64,
    pub share_id: Option<Ulid>,
}

/// A reviewed snapshot. Only its share ID crosses the agent boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedBundle {
    pub id: Ulid,
    pub name: String,
    pub tried: String,
    pub next: String,
    pub entries: Vec<BundleContent>,
}

impl SharedBundle {
    pub fn validate(&self, max_image_bytes: usize) -> Result<()> {
        validate(&self.name, self.entries.iter(), Some(max_image_bytes))
    }
}

fn validate<'a>(
    name: &str,
    entries: impl ExactSizeIterator<Item = &'a BundleContent> + Clone,
    share_limit: Option<usize>,
) -> Result<()> {
    ensure!(!name.trim().is_empty(), "Enter a bundle name");
    if let Some(mut remaining) = share_limit {
        for content in entries.clone() {
            if let BundleContent::Image { png } = content {
                remaining = remaining
                    .checked_sub(png.len())
                    .context("Bundle images exceed the configured size limit")?;
            }
        }
    }
    for content in entries {
        match content {
            BundleContent::Text { kind, .. } => {
                ensure!(*kind != ContentKind::Image, "Missing image data");
            }
            BundleContent::Image { png } => {
                decode_image(png, ImageFormat::Png).context("Invalid bundle PNG")?;
            }
        }
    }
    Ok(())
}

pub(crate) fn decode_image(bytes: &[u8], format: ImageFormat) -> Result<DynamicImage> {
    if format == ImageFormat::Png {
        ensure!(
            bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"),
            "Incomplete PNG"
        );
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    // A small compressed image can expand far beyond the sharing limit.
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_share_commands_without_hiding_ordinary_clipboard_text() {
        let id = Ulid::new();
        let command = bundle_get_command(id);
        assert!(contains_bundle_reference(&command));
        let request = bundle_mcp_call(id);
        assert!(contains_bundle_reference(&format!("{request}\r\nRead this bundle")));
        assert!(!contains_bundle_reference("clipboard_get_bundle {\"id\":\"example\"}"));
        assert!(contains_bundle_reference(&format!("  kopipe bundle get {id}\n")));
        assert!(!contains_bundle_reference("kopipe bundle get <SHARE_ID>"));
        assert!(!contains_bundle_reference("kopipe bundle get something"));
        assert!(contains_bundle_reference(&format!("See {command}")));
    }

    #[test]
    fn normalizes_non_png_images_and_checks_total_bytes_on_save_and_read() -> Result<()> {
        let mut bmp = Vec::new();
        DynamicImage::new_rgb8(2, 2).write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp)?;
        let image = BundleContent::from_image(&bmp)?;
        let BundleContent::Image { png } = &image else {
            panic!("expected image")
        };
        assert_eq!(image::guess_format(png)?, ImageFormat::Png);
        let total = 2 * png.len();
        let mut draft = BundleDraft::new("test".into());
        draft.validate_for_share(0)?;
        let empty_shared = SharedBundle {
            id: Ulid::new(),
            name: "notes only".into(),
            tried: "checked logs".into(),
            next: "fix bug".into(),
            entries: Vec::new(),
        };
        empty_shared.validate(0)?;
        draft.entries = vec![
            BundleEntry {
                history_id: None,
                content: image.clone()
            };
            2
        ];
        draft.validate_for_save()?;
        draft.validate_for_share(total)?;
        assert!(draft.validate_for_share(total - 1).is_err());
        assert!(draft.validate_for_share(0).is_err());
        draft.name = " \n ".into();
        assert!(draft.validate_for_share(total).is_err());

        let mut shared = SharedBundle {
            id: Ulid::new(),
            name: "test".into(),
            tried: String::new(),
            next: String::new(),
            entries: vec![image.clone(), image.clone()],
        };
        shared.validate(total)?;
        assert!(shared.validate(total - 1).is_err());
        shared.entries = vec![BundleContent::Image { png: bmp.into() }];
        assert!(shared.validate(usize::MAX).is_err());
        shared.entries = vec![BundleContent::Image {
            png: png[..png.len() - 1].into(),
        }];
        assert!(shared.validate(total).is_err());
        shared.entries = vec![BundleContent::Text {
            kind: ContentKind::Image,
            text: "fake".into(),
        }];
        assert!(shared.validate(total).is_err());
        assert!(BundleContent::from_image(b"garbage").is_err());
        Ok(())
    }
}
