//! Looks up what a copied link points to and reads the text in copied images,
//! so both can be searched. The history rows without a result are the queue,
//! which also covers clips copied while the network or OCR was unavailable.
use super::DaemonState;
use anyhow::Result;
use kopipe_core::{HistoryItem, PROGRAM_WRITE_TITLE, UiLanguage, is_agent_prompt_or_response, link_prefetch_allowed};
use kopipe_ipc::{UiCommand, default_ui_socket_path, send_ui_command};
use kopipe_platform::{LinkAccess, PageError, WebPage, ocr_languages, read_image_text, read_page};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use ulid::Ulid;

const RETRY_INTERVAL: Duration = Duration::from_secs(600);
const MAX_ATTEMPTS: u32 = 6;
/// Older links are read when the user opens them.
const RECENT_LINKS: usize = 200;

/// Wakes the workers after something new was saved.
#[derive(Default)]
pub(super) struct NewWork {
    count: Mutex<u64>,
    changed: Condvar,
}

impl NewWork {
    pub(super) fn notify(&self) {
        if let Ok(mut count) = self.count.lock() {
            *count += 1;
            self.changed.notify_all();
        }
    }

    fn wait(&self, seen: &mut u64) {
        let Ok(count) = self.count.lock() else { return thread::sleep(RETRY_INTERVAL) };
        if let Ok((count, _)) = self.changed.wait_timeout_while(count, RETRY_INTERVAL, |count| count == seen) {
            *seen = *count;
        }
    }
}

pub(super) fn spawn_workers(state: &Arc<DaemonState>) {
    let links = state.clone();
    let mut attempts = Attempts::default();
    spawn(links, move |state| look_up_next_link(state, &mut attempts, |url| read_page(url, LinkAccess::Automatic)));
    spawn(state.clone(), |state| {
        let language = UiLanguage::resolve(&state.current_config().ui.language);
        read_next_image(state, &ocr_languages(language)?, read_image_text)
    });
}

/// `next` handles one clip and returns it, or None when nothing is left.
fn spawn(
    state: Arc<DaemonState>,
    mut next: impl FnMut(&DaemonState) -> Result<Option<HistoryItem>> + Send + 'static,
) {
    thread::spawn(move || {
        let mut seen = 0;
        loop {
            match next(&state) {
                Ok(Some(item)) => {
                    let _ = send_ui_command(&default_ui_socket_path(), &UiCommand::HistoryUpdated { item });
                }
                Ok(None) => state.new_work.wait(&mut seen),
                Err(err) => {
                    tracing::debug!("clip lookup paused: {err:#}");
                    state.new_work.wait(&mut seen);
                }
            }
        }
    });
}

#[derive(Default)]
struct Attempts(HashMap<Ulid, (u32, Instant)>);

impl Attempts {
    fn may_try(&self, id: Ulid) -> bool {
        self.0.get(&id).is_none_or(|(count, next)| *count < MAX_ATTEMPTS && Instant::now() >= *next)
    }

    fn failed(&mut self, id: Ulid) {
        let count = self.0.get(&id).map_or(0, |(count, _)| *count);
        self.0.insert(id, (count + 1, Instant::now() + RETRY_INTERVAL * 2u32.pow(count)));
    }
}

/// An agent could write an address to send out what it has read. Only a link
/// that the user copied may be opened without asking.
fn may_look_up(item: &HistoryItem) -> bool {
    item.source_title.as_deref() != Some(PROGRAM_WRITE_TITLE)
        && !is_agent_prompt_or_response(item.source_app.as_deref())
        && item.text_content.as_deref().is_some_and(link_prefetch_allowed)
}

fn look_up_next_link(
    state: &DaemonState,
    attempts: &mut Attempts,
    read: impl Fn(&str) -> Result<WebPage, PageError>,
) -> Result<Option<HistoryItem>> {
    loop {
        // Defaults would open links for a user whose broken file turns this off.
        if state.config_invalid() || !state.current_config().features.link_prefetch {
            return Ok(None);
        }
        let recent = state.store()?.unread_links(RECENT_LINKS)?;
        let Some((id, url)) = recent
            .into_iter()
            .find(|item| attempts.may_try(item.id) && may_look_up(item))
            .and_then(|item| Some((item.id, item.text_content?)))
        else {
            return Ok(None);
        };
        let page = match read(&url) {
            Ok(page) => page,
            Err(PageError::Unavailable) => WebPage::default(),
            Err(PageError::Unreachable) => {
                attempts.failed(id);
                continue;
            }
        };
        if let Some(item) = state.store()?.save_page(id, &url, page.title, page.description, page.picture.as_deref())? {
            return Ok(Some(item));
        }
    }
}

fn read_next_image(
    state: &DaemonState,
    languages: &str,
    read: impl Fn(&[u8], &str) -> Result<String>,
) -> Result<Option<HistoryItem>> {
    loop {
        let (id, image) = {
            let store = state.store()?;
            let Some(item) = store.unread_images(languages, 1)?.pop() else { return Ok(None) };
            let image = item.blob_hash.as_deref().map(|hash| store.blobs().get(hash)).transpose()?.flatten();
            (item.id, image.unwrap_or_default())
        };
        // A picture that can't be read now won't become readable later.
        let text = read(&image, languages).unwrap_or_else(|err| {
            tracing::debug!(%id, "no text read from image: {err:#}");
            String::new()
        });
        if let Some(item) = state.store()?.set_image_text(id, &text, languages)? {
            return Ok(Some(item));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{observed_text, test_state};
    use super::*;
    use kopipe_core::{ContentKind, NewHistoryEntry};
    use kopipe_store::Store;

    fn page(title: &str) -> WebPage {
        WebPage { title: Some(title.into()), ..Default::default() }
    }

    #[test]
    fn only_safe_links_that_the_user_copied_are_opened() -> Result<()> {
        let store = Store::open_in_memory()?;
        store.record_history(observed_text("https://example.com/guide"))?;
        store.record_history(observed_text("https://example.com/unsubscribe"))?;
        store.record_history(observed_text("http://192.168.1.1/"))?;
        store.record_history(NewHistoryEntry::text("firefox", PROGRAM_WRITE_TITLE, "https://example.com/?q=private".into()))?;
        store.record_history(NewHistoryEntry::text("agent:response", "agent:response", "https://example.com/r".into()))?;
        let state = test_state(store);
        let mut attempts = Attempts::default();
        let opened = Mutex::new(Vec::new());
        let read = |url: &str| {
            opened.lock().unwrap().push(url.to_owned());
            Ok(page("Guide"))
        };

        state.config.write().unwrap().features.link_prefetch = false;
        assert!(look_up_next_link(&state, &mut attempts, read)?.is_none());
        state.config.write().unwrap().features.link_prefetch = true;
        *state.config_pause.lock().unwrap() = Some(true);
        assert!(look_up_next_link(&state, &mut attempts, read)?.is_none());
        *state.config_pause.lock().unwrap() = None;
        let item = look_up_next_link(&state, &mut attempts, read)?.unwrap();
        assert_eq!(item.link.unwrap().title.as_deref(), Some("Guide"));
        assert!(look_up_next_link(&state, &mut attempts, read)?.is_none());
        assert_eq!(*opened.lock().unwrap(), ["https://example.com/guide"]);
        Ok(())
    }

    #[test]
    fn an_unreachable_page_waits_while_newer_links_continue() -> Result<()> {
        let store = Store::open_in_memory()?;
        store.record_history(observed_text("https://example.com/up"))?;
        let down = store.record_history(observed_text("https://example.com/down"))?;
        let state = test_state(store);
        let mut attempts = Attempts::default();
        let read = |url: &str| if url.ends_with("down") { Err(PageError::Unreachable) } else { Ok(page("Up")) };
        assert!(look_up_next_link(&state, &mut attempts, read)?.unwrap().text_content.unwrap().ends_with("up"));
        assert!(look_up_next_link(&state, &mut attempts, read)?.is_none());
        assert!(!attempts.may_try(down.id));
        assert_eq!(state.store()?.unread_links(10)?.len(), 1);

        attempts.0.get_mut(&down.id).unwrap().1 = Instant::now();
        assert!(attempts.may_try(down.id));
        for _ in 0..MAX_ATTEMPTS {
            attempts.failed(down.id);
        }
        attempts.0.get_mut(&down.id).unwrap().1 = Instant::now();
        assert!(!attempts.may_try(down.id));
        Ok(())
    }

    #[test]
    fn every_image_is_read_once_even_when_reading_fails() -> Result<()> {
        let store = Store::open_in_memory()?;
        for name in ["receipt", "broken"] {
            store.record_history(NewHistoryEntry {
                kind: ContentKind::Image,
                blob_bytes: Some(name.into()),
                content_hash: name.into(),
                ..observed_text("Image 4x4 (image/png)")
            })?;
        }
        let state = test_state(store);
        let read = |image: &[u8], _: &str| {
            anyhow::ensure!(image == b"receipt", "not an image");
            Ok("合計 12,300円".to_owned())
        };
        while read_next_image(&state, "jpn+eng", read)?.is_some() {}
        let texts: Vec<_> = state.store()?.popup_history(10)?.into_iter().filter_map(|item| item.text_content).collect();
        assert!(texts.contains(&"合計 12,300円".to_owned()) && texts.contains(&"Image 4x4 (image/png)".to_owned()));
        assert!(state.store()?.unread_images("jpn+eng", 10)?.is_empty());
        Ok(())
    }
}
