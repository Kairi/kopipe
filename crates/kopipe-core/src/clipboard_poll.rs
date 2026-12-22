use crate::NewHistoryEntry;
use anyhow::{Context, Result};
use std::sync::{Mutex, mpsc::Sender};

/// Shared by one native polling watcher and the daemon's pause/resume handlers.
/// Only sequence sampling and channel handoff are serialized with pause. Reading
/// a delayed clipboard or looking up the active window must never hold the lock.
#[derive(Default)]
pub struct ClipboardPoller<S>(Mutex<State<S>>);

#[derive(Default)]
struct State<S> {
    paused: bool,
    generation: u64,
    last_sequence: Option<S>,
    last_hash: Option<String>,
}

pub struct ClipboardChange<'a, S> {
    poller: &'a ClipboardPoller<S>,
    generation: u64,
    pub sequence: S,
}

impl<S: Copy + Eq> ClipboardPoller<S> {
    pub fn is_paused(&self) -> bool {
        self.0.lock().map_or(true, |state| state.paused)
    }

    pub fn pause(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.paused = true;
            state.generation = state.generation.wrapping_add(1);
            state.last_hash = None;
        }
    }

    pub fn resume(&self, sequence: impl FnOnce() -> Option<S>) -> Result<()> {
        let mut state = self
            .0
            .lock()
            .ok()
            .context("clipboard watcher lock poisoned")?;
        if state.paused {
            // Sample here, even if no polling tick occurred during the pause.
            // Waiting until the next tick would also discard a fresh copy.
            let baseline =
                sequence().context("clipboard sequence unavailable, recording remains paused")?;
            state.last_sequence = Some(baseline);
            state.paused = false;
        }
        Ok(())
    }

    pub fn begin(&self, sequence: impl FnOnce() -> Option<S>) -> Option<ClipboardChange<'_, S>> {
        let mut state = self.0.lock().ok()?;
        if state.paused {
            return None;
        }
        let sequence = sequence()?;
        if state.last_sequence.replace(sequence) == Some(sequence) {
            return None;
        }
        Some(ClipboardChange {
            poller: self,
            generation: state.generation,
            sequence,
        })
    }
}

impl<S> ClipboardChange<'_, S> {
    pub fn is_current(&self) -> bool {
        self.poller
            .0
            .lock()
            .is_ok_and(|state| state.generation == self.generation)
    }

    /// Deduplicate before any expensive source lookup, as on macOS.
    pub fn accept_content(&self, hash: &str) -> bool {
        if let Ok(mut state) = self.poller.0.lock()
            && state.generation == self.generation
            && state.last_hash.as_deref() != Some(hash)
        {
            state.last_hash = Some(hash.to_owned());
            return true;
        }
        false
    }

    pub fn publish(self, entry: NewHistoryEntry, tx: &Sender<NewHistoryEntry>) -> Result<()> {
        if let Ok(state) = self.poller.0.lock()
            && state.generation == self.generation
        {
            tx.send(entry)
                .map_err(|_| anyhow::anyhow!("clipboard receiver disconnected"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn entry() -> NewHistoryEntry {
        NewHistoryEntry {
            source: None,
            kind: crate::ContentKind::Text,
            mime_types: vec!["text/plain".into()],
            byte_size: 4,
            content_hash: "same".into(),
            text_content: Some("test".into()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        }
    }

    #[test]
    fn resume_preserves_the_first_new_copy_even_with_the_same_content() {
        let poller = ClipboardPoller::default();
        let accept = |sequence| {
            poller
                .begin(|| Some(sequence))
                .unwrap()
                .accept_content("same")
        };
        assert!(accept(1));
        assert!(!accept(2));
        poller.pause();
        assert!(poller.begin(|| panic!("polled during pause")).is_none());
        poller.resume(|| Some(3)).unwrap();
        poller
            .resume(|| panic!("redundant resume discarded a copy"))
            .unwrap();
        assert!(accept(4));
    }

    #[test]
    fn a_read_spanning_pause_and_resume_cannot_publish() {
        let poller = ClipboardPoller::default();
        let (tx, rx) = mpsc::channel();
        let pending = poller.begin(|| Some(7)).unwrap();
        assert!(pending.accept_content("same"));
        poller.pause();
        poller.resume(|| Some(7)).unwrap();
        assert!(!pending.is_current());
        pending.publish(entry(), &tx).unwrap();
        assert!(rx.try_recv().is_err());
        assert!(poller.begin(|| Some(7)).is_none());
        let fresh = poller.begin(|| Some(8)).unwrap();
        assert!(fresh.accept_content("same"));
        fresh.publish(entry(), &tx).unwrap();
        assert_eq!(rx.try_recv().unwrap(), entry());
    }

    #[test]
    fn unknown_resume_sequence_keeps_recording_paused() {
        let poller = ClipboardPoller::default();
        poller.pause();
        assert!(poller.resume(|| None).is_err());
        assert!(poller.is_paused());
        assert!(poller.begin(|| Some(8)).is_none());
        poller.resume(|| Some(8)).unwrap();
        assert!(!poller.is_paused());
        assert!(poller.begin(|| Some(8)).is_none());
    }
}
