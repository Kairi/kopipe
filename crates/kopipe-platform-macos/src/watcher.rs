use super::*;

use kopipe_core::{
    ClipboardChange, ContentKind, PasswordManagerPolicy, classify_text, has_sensitive_mime_hint,
    html_from_clipboard,
};
use std::io::Cursor;

#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSData, NSString};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteboardTarget {
    Png,
    Tiff,
    Jpeg,
    Text,
}

enum PasteboardData {
    Image(Vec<u8>),
    Text(String),
}

fn select_pasteboard_target(types: &[String]) -> Option<PasteboardTarget> {
    if types.iter().any(|t| t == "public.png") {
        Some(PasteboardTarget::Png)
    } else if types.iter().any(|t| t == "public.tiff") {
        Some(PasteboardTarget::Tiff)
    } else if types.iter().any(|t| t == "public.jpeg") {
        Some(PasteboardTarget::Jpeg)
    } else if types.iter().any(|t| t == "public.utf8-plain-text") {
        Some(PasteboardTarget::Text)
    } else {
        None
    }
}

fn normalize_image_to_png(
    target: PasteboardTarget,
    bytes: Vec<u8>,
) -> Option<(Vec<u8>, Option<u32>, Option<u32>)> {
    if bytes.is_empty() {
        return None;
    }
    match target {
        PasteboardTarget::Png => {
            let (width, height) = imagesize::blob_size(&bytes)
                .map(|sz| (Some(sz.width as u32), Some(sz.height as u32)))
                .unwrap_or((None, None));
            Some((bytes, width, height))
        }
        PasteboardTarget::Tiff | PasteboardTarget::Jpeg => {
            let format = match target {
                PasteboardTarget::Tiff => image::ImageFormat::Tiff,
                PasteboardTarget::Jpeg => image::ImageFormat::Jpeg,
                _ => unreachable!(),
            };
            let img = image::load_from_memory_with_format(&bytes, format).ok()?;
            let width = img.width();
            let height = img.height();
            let mut png = Vec::new();
            img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                .ok()?;
            Some((png, Some(width), Some(height)))
        }
        PasteboardTarget::Text => None,
    }
}

// Inspect both the board and its items. A later item can carry a privacy
// marker even when the first item advertises only plain text.
#[cfg(target_os = "macos")]
fn native_types(board: &NSPasteboard) -> Option<Vec<String>> {
    let types = board.types()?;
    let items = board.pasteboardItems()?;
    if types.count() == 0 || items.count() == 0 {
        return None;
    }
    let mut names: Vec<_> = (0..types.count())
        .map(|i| types.objectAtIndex(i).to_string())
        .collect();
    for i in 0..items.count() {
        let types = items.objectAtIndex(i).types();
        if types.count() == 0 {
            return None;
        }
        names.extend((0..types.count()).map(|j| types.objectAtIndex(j).to_string()));
    }
    names.sort_unstable();
    names.dedup();
    Some(names)
}

#[cfg(target_os = "macos")]
fn read_native_data(board: &NSPasteboard, target: PasteboardTarget) -> Option<PasteboardData> {
    match target {
        PasteboardTarget::Png => {
            // SAFETY: immutable AppKit string constant, valid for the life of the process.
            let data = board.dataForType(unsafe { NSPasteboardTypePNG })?;
            Some(PasteboardData::Image(data.to_vec()))
        }
        PasteboardTarget::Tiff => {
            // SAFETY: immutable AppKit string constant, valid for the life of the process.
            let data = board.dataForType(unsafe { NSPasteboardTypeTIFF })?;
            Some(PasteboardData::Image(data.to_vec()))
        }
        PasteboardTarget::Jpeg => {
            let ty = NSString::from_str("public.jpeg");
            let data = board.dataForType(&ty)?;
            Some(PasteboardData::Image(data.to_vec()))
        }
        PasteboardTarget::Text => {
            // SAFETY: immutable AppKit string constant, valid for the life of the process.
            let text = board.stringForType(unsafe { NSPasteboardTypeString })?;
            Some(PasteboardData::Text(text.to_string()))
        }
    }
}

#[cfg(target_os = "macos")]
fn read_native_html(board: &NSPasteboard) -> Option<Vec<u8>> {
    // SAFETY: immutable AppKit string constant, valid for the life of the process.
    let data = board.dataForType(unsafe { NSPasteboardTypeHTML })?;
    (data.len() <= kopipe_core::MAX_HTML_CONTENT_BYTES).then(|| data.to_vec())
}

/// Offers both formats at once, which `pbcopy` can't.
#[cfg(target_os = "macos")]
pub(super) fn write_rich_text(text: &str, html: &[u8]) -> Result<()> {
    objc2::rc::autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        // SAFETY: immutable AppKit string constants, valid for the life of the process.
        let (html_type, text_type) = unsafe { (NSPasteboardTypeHTML, NSPasteboardTypeString) };
        let html_written = board.setData_forType(Some(&NSData::with_bytes(html)), html_type);
        let text_written = board.setString_forType(&NSString::from_str(text), text_type);
        anyhow::ensure!(html_written && text_written, "could not write HTML to the pasteboard");
        Ok(())
    })
}

#[cfg(target_os = "macos")]
pub fn clipboard_sequence() -> Option<isize> {
    objc2::rc::autoreleasepool(|_| {
        let count = NSPasteboard::generalPasteboard().changeCount();
        (count >= 0).then_some(count)
    })
}

#[cfg(target_os = "macos")]
pub fn run_macos_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    poller: Arc<ClipboardPoller<isize>>,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    loop {
        thread::sleep(Duration::from_millis(250));
        if poller.is_paused() {
            continue;
        }
        let Ok(cfg) = config.read().map(|guard| guard.clone()) else {
            continue;
        };
        let offer = objc2::rc::autoreleasepool(|_| {
            let board = NSPasteboard::generalPasteboard();
            read_snapshot(
                &poller,
                &cfg,
                || board.changeCount(),
                || native_types(&board),
                |target| read_native_data(&board, target),
                || read_native_html(&board),
            )
        });
        let Some((change, mut entry)) = offer else {
            continue;
        };
        entry.source = MacosWindowBackend::new(cfg.clone())
            .active_window()
            .ok()
            .flatten();
        if cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip
            && entry
                .source
                .as_ref()
                .is_some_and(|src| cfg.is_app_excluded(&src.app_class))
        {
            continue;
        }
        if change.publish(entry, &tx).is_err() {
            return Ok(());
        }
    }
}

fn read_snapshot<'a>(
    poller: &'a ClipboardPoller<isize>,
    cfg: &KopipeConfig,
    change_count: impl Fn() -> isize,
    read_types: impl Fn() -> Option<Vec<String>>,
    read_data: impl FnOnce(PasteboardTarget) -> Option<PasteboardData>,
    read_html: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<(ClipboardChange<'a, isize>, NewHistoryEntry)> {
    let change = poller.begin(|| {
        let count = change_count();
        (count >= 0).then_some(count)
    })?;
    let count = change.sequence;
    // An app can declare its types first and write the data a moment later, under the same count.
    let Some(types) = read_types() else {
        change.retry();
        return None;
    };
    let sensitive = has_sensitive_mime_hint(&types);
    if types.is_empty()
        || (sensitive && cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip)
        || !change.is_current()
        || change_count() != count
    {
        return None;
    }

    let target = select_pasteboard_target(&types)?;
    let Some(data) = read_data(target) else {
        change.retry();
        return None;
    };
    let offers_html = cfg.features.rich_text
        && target == PasteboardTarget::Text
        && types.iter().any(|t| t == "public.html");
    let html_content = offers_html.then(read_html).flatten().and_then(html_from_clipboard);
    // Owners can add types after the initial declaration. Check both the
    // offered types and ownership generation before handing data to the daemon.
    if !change.is_current() || change_count() != count {
        return None;
    }
    if read_types().as_ref() != Some(&types) {
        change.retry();
        return None;
    }

    match data {
        PasteboardData::Text(text) => {
            if text.len() > cfg.history.max_blob_bytes || text.trim().is_empty() {
                return None;
            }
            let mut mime_types = vec!["text/plain;charset=utf-8".into()];
            if html_content.is_some() {
                mime_types.push("text/html".into());
            }
            if sensitive {
                mime_types.push("application/x-password-manager-hint".into());
            }
            Some((
                change,
                NewHistoryEntry {
                    source: None,
                    kind: classify_text(&text),
                    mime_types,
                    byte_size: text.len() as u64,
                    content_hash: kopipe_core::history_text_hash(&text),
                    text_content: Some(text),
                    html_content,
                    blob_bytes: None,
                    image_width: None,
                    image_height: None,
                },
            ))
        }
        PasteboardData::Image(raw_bytes) => {
            if raw_bytes.len() > cfg.history.max_blob_bytes {
                return None;
            }
            let (png_bytes, image_width, image_height) =
                normalize_image_to_png(target, raw_bytes)?;
            if png_bytes.is_empty() || png_bytes.len() > cfg.history.max_blob_bytes {
                return None;
            }
            let hash = blake3::hash(&png_bytes).to_hex().to_string();
            let label = match (image_width, image_height) {
                (Some(w), Some(h)) => format!("Image {w}x{h} (image/png)"),
                _ => "Image (image/png)".to_string(),
            };
            let mut mime_types = vec!["image/png".into()];
            if sensitive {
                mime_types.push("application/x-password-manager-hint".into());
            }
            let byte_size = png_bytes.len() as u64;
            Some((
                change,
                NewHistoryEntry {
                    source: None,
                    kind: ContentKind::Image,
                    mime_types,
                    byte_size,
                    content_hash: hash,
                    text_content: Some(label),
                    html_content: None,
                    blob_bytes: Some(png_bytes),
                    image_width,
                    image_height,
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn plain_types() -> Option<Vec<String>> {
        Some(vec!["public.utf8-plain-text".into()])
    }

    fn text_data(s: &str) -> Option<PasteboardData> {
        Some(PasteboardData::Text(s.into()))
    }

    fn sample_image_bytes(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([20, 120, 220, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    #[test]
    fn copy_during_a_pause_between_two_polls_never_reads_the_body() {
        let cfg = KopipeConfig::default();
        let poller = ClipboardPoller::default();
        let count = Cell::new(7);
        let sequence = || Some(count.get());
        assert!(poller.begin(sequence).is_some());
        poller.pause();
        count.set(8);
        poller.resume(sequence).unwrap();
        assert!(
            read_snapshot(
                &poller,
                &cfg,
                || count.get(),
                || panic!("read types copied during pause"),
                |_| panic!("read data copied during pause"),
                || panic!("read html copied during pause")
            )
            .is_none()
        );
    }

    #[test]
    fn pause_during_type_lookup_stops_before_the_body() {
        let poller = ClipboardPoller::default();
        assert!(
            read_snapshot(
                &poller,
                &KopipeConfig::default(),
                || 1,
                || {
                    poller.pause();
                    plain_types()
                },
                |_| panic!("read data after pause"),
                || panic!("read html after pause")
            )
            .is_none()
        );
    }

    #[test]
    fn skip_never_reads_marked_text_and_quarantine_keeps_the_hint() {
        for hint in [
            "org.nspasteboard.ConcealedType",
            "org.nspasteboard.TransientType",
        ] {
            let types = || Some(vec!["public.utf8-plain-text".into(), hint.into()]);
            let mut cfg = KopipeConfig::default();
            assert!(
                read_snapshot(
                    &ClipboardPoller::default(),
                    &cfg,
                    || 1,
                    types,
                    |_| panic!("read marked text"),
                    || None
                )
                .is_none()
            );
            cfg.privacy.password_manager_policy = PasswordManagerPolicy::Quarantine;
            let (_, entry) = read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 1,
                types,
                |_| text_data("test"),
                || None,
            )
            .unwrap();
            assert!(kopipe_core::has_sensitive_mime_hint(&entry.mime_types));
        }
    }

    #[test]
    fn unreadable_or_changing_offers_are_discarded() {
        let cfg = KopipeConfig::default();
        for types in [None, Some(vec![])] {
            assert!(
                read_snapshot(
                    &ClipboardPoller::default(),
                    &cfg,
                    || 2,
                    || types.clone(),
                    |_| panic!("no types"),
                    || None
                )
                .is_none()
            );
        }
        let count = Cell::new(2);
        assert!(
            read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || count.get(),
                plain_types,
                |_| {
                    count.set(3);
                    text_data("changed")
                },
                || None
            )
            .is_none()
        );
        let done = Cell::new(false);
        assert!(
            read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 4,
                || { if done.get() { None } else { plain_types() } },
                |_| {
                    done.set(true);
                    text_data("unverified")
                },
                || None
            )
            .is_none()
        );
        assert!(
            read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 5,
                plain_types,
                |_| None,
                || None
            )
            .is_none()
        );

        // A provider may declare a concealed type after supplying the text
        // without changing the owner.
        let first = Cell::new(true);
        let late_hint = || {
            if first.replace(false) {
                plain_types()
            } else {
                Some(vec!["org.nspasteboard.ConcealedType".into()])
            }
        };
        assert!(
            read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 6,
                late_hint,
                |_| text_data("changed"),
                || None
            )
            .is_none()
        );
    }

    #[test]
    fn a_copy_read_before_its_data_arrives_is_read_again() {
        let cfg = KopipeConfig::default();
        let poller = ClipboardPoller::default();
        let read = |types: fn() -> Option<Vec<String>>, text: Option<&str>| {
            read_snapshot(&poller, &cfg, || 7, types, |_| text.map(|s| PasteboardData::Text(s.into())), || None).is_some()
        };
        assert!(!read(|| None, None));
        assert!(!read(plain_types, None));
        assert!(read(plain_types, Some("late")));
        // An unsupported type is not retried.
        let poller = ClipboardPoller::default();
        let unknown = || Some(vec!["com.example.custom".into()]);
        assert!(read_snapshot(&poller, &cfg, || 8, unknown, |_| panic!("unsupported"), || None).is_none());
        assert!(poller.begin(|| Some(8)).is_none());
    }

    #[test]
    fn captures_png_and_converts_tiff_images_to_png() {
        let cfg = KopipeConfig::default();

        // Direct PNG capture preserves bytes and reads dimensions.
        let png_bytes = sample_image_bytes(image::ImageFormat::Png);
        let (_, entry) = read_snapshot(
            &ClipboardPoller::default(),
            &cfg,
            || 10,
            || Some(vec!["public.png".into(), "public.tiff".into()]),
            |target| {
                assert_eq!(target, PasteboardTarget::Png);
                Some(PasteboardData::Image(png_bytes.clone()))
            },
            || panic!("read html for image"),
        )
        .unwrap();
        assert_eq!(entry.kind, ContentKind::Image);
        assert_eq!(entry.mime_types, ["image/png"]);
        assert_eq!((entry.image_width, entry.image_height), (Some(3), Some(2)));
        assert_eq!(entry.text_content.as_deref(), Some("Image 3x2 (image/png)"));
        assert_eq!(entry.blob_bytes.as_deref(), Some(png_bytes.as_slice()));

        // TIFF-only pasteboard offer (common in macOS screenshots/Preview) is normalized to PNG.
        let tiff_bytes = sample_image_bytes(image::ImageFormat::Tiff);
        let (_, entry) = read_snapshot(
            &ClipboardPoller::default(),
            &cfg,
            || 11,
            || Some(vec!["public.tiff".into()]),
            |target| {
                assert_eq!(target, PasteboardTarget::Tiff);
                Some(PasteboardData::Image(tiff_bytes.clone()))
            },
            || panic!("read html for image"),
        )
        .unwrap();
        assert_eq!(entry.kind, ContentKind::Image);
        assert_eq!(entry.mime_types, ["image/png"]);
        assert_eq!((entry.image_width, entry.image_height), (Some(3), Some(2)));
        let stored_png = entry.blob_bytes.as_ref().unwrap();
        assert!(stored_png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn html_is_read_next_to_text_only_when_turned_on() {
        let mut cfg = KopipeConfig::default();
        let types = || Some(vec!["public.html".into(), "public.utf8-plain-text".into()]);
        let html = "<meta charset=\"utf-8\"><b>日本語</b>";
        let read = |cfg: &KopipeConfig, html: Option<&str>| {
            let read_data = |target| match target {
                PasteboardTarget::Text => text_data("日本語"),
                _ => panic!("read an image"),
            };
            let read_html = || {
                assert!(cfg.features.rich_text, "read HTML while it is off");
                html.map(|html| html.as_bytes().to_vec())
            };
            read_snapshot(&ClipboardPoller::default(), cfg, || 1, types, read_data, read_html).unwrap().1
        };
        assert_eq!(read(&cfg, None).html_content, None);
        cfg.features.rich_text = true;
        let entry = read(&cfg, Some(html));
        assert_eq!(entry.html_content.as_deref(), Some(html));
        assert_eq!(entry.content_hash, kopipe_core::history_text_hash("日本語"));
        assert_eq!(read(&cfg, None).text_content.as_deref(), Some("日本語"));
    }

    #[test]
    fn only_changed_plain_text_is_read_and_emitted() {
        let cfg = KopipeConfig::default();
        let poller = ClipboardPoller::default();
        let (_, entry) =
            read_snapshot(&poller, &cfg, || 7, plain_types, |_| text_data("日本語\n"), || None).unwrap();
        assert_eq!(entry.text_content.as_deref(), Some("日本語\n"));
        assert_eq!(entry.mime_types, ["text/plain;charset=utf-8"]);
        assert_eq!(entry.byte_size, 10);
        assert!(
            read_snapshot(
                &poller,
                &cfg,
                || 7,
                || panic!("idle poll"),
                |_| panic!("idle data"),
                || panic!("idle html")
            )
            .is_none()
        );
    }
}
