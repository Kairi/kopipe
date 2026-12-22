use super::*;

use kopipe_core::{ClipboardChange, PasswordManagerPolicy, classify_text, has_sensitive_mime_hint};

#[cfg(target_os = "macos")]
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};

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
                || {
                    // SAFETY: immutable AppKit string constant, valid for the life of the process.
                    board
                        .stringForType(unsafe { NSPasteboardTypeString })
                        .map(|s| s.to_string())
                },
            )
        });
        let Some((change, mut entry)) = offer else {
            continue;
        };
        if !change.accept_content(&entry.content_hash) {
            continue;
        }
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
    read_text: impl FnOnce() -> Option<String>,
) -> Option<(ClipboardChange<'a, isize>, NewHistoryEntry)> {
    let change = poller.begin(|| {
        let count = change_count();
        (count >= 0).then_some(count)
    })?;
    let count = change.sequence;
    let types = read_types()?;
    let sensitive = has_sensitive_mime_hint(&types);
    if types.is_empty()
        || (sensitive && cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip)
        || !change.is_current()
        || change_count() != count
    {
        return None;
    }

    let text = read_text()?;
    // Owners can add types after the initial declaration. Check both the
    // offered types and ownership generation before handing text to the daemon.
    if text.len() > cfg.history.max_blob_bytes
        || text.trim().is_empty()
        || read_types()? != types
        || !change.is_current()
        || change_count() != count
    {
        return None;
    }
    let mut mime_types = vec!["text/plain;charset=utf-8".into()];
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
            content_hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
            text_content: Some(text),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn plain_types() -> Option<Vec<String>> {
        Some(vec!["public.utf8-plain-text".into()])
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
                || panic!("read text copied during pause")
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
                || panic!("read text after pause")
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
                    || panic!("read marked text")
                )
                .is_none()
            );
            cfg.privacy.password_manager_policy = PasswordManagerPolicy::Quarantine;
            let (_, entry) = read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 1,
                types,
                || Some("test".into()),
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
                    || panic!("no types")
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
                || {
                    count.set(3);
                    Some("changed".into())
                }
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
                || {
                    done.set(true);
                    Some("unverified".into())
                }
            )
            .is_none()
        );
        assert!(
            read_snapshot(
                &ClipboardPoller::default(),
                &cfg,
                || 5,
                plain_types,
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
                || Some("changed".into())
            )
            .is_none()
        );
    }

    #[test]
    fn only_changed_plain_text_is_read_and_emitted() {
        let cfg = KopipeConfig::default();
        let poller = ClipboardPoller::default();
        let (_, entry) =
            read_snapshot(&poller, &cfg, || 7, plain_types, || Some("日本語\n".into())).unwrap();
        assert_eq!(entry.text_content.as_deref(), Some("日本語\n"));
        assert_eq!(entry.mime_types, ["text/plain;charset=utf-8"]);
        assert_eq!(entry.byte_size, 10);
        assert!(
            read_snapshot(
                &poller,
                &cfg,
                || 7,
                || panic!("idle poll"),
                || panic!("idle text")
            )
            .is_none()
        );
    }
}
