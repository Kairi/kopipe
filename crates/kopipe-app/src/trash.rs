use super::*;
use std::sync::{Arc, Weak};

pub enum Load {
    Idle,
    Loading(Arc<()>),
    Ready,
    Failed,
}

impl AppState {
    // Before the snapshot loads, trashed_items only holds local moves for Undo.
    // Never expose a partial list whose selection could shift on completion.
    pub fn trash_rows(&self) -> &[HistoryItem] {
        match self.trash_load {
            Load::Ready => &self.trashed_items,
            _ => &[],
        }
    }

    pub fn refresh_trash(&mut self) {
        if self.category != CategoryTab::Trash {
            self.cancel_trash_load();
            return;
        }
        if !self.history_loaded || !matches!(self.trash_load, Load::Idle) {
            return;
        }
        let token = Arc::new(());
        self.work.push(Work::Trash(Arc::downgrade(&token)));
        self.trash_load = Load::Loading(token);
    }

    pub fn finish_trash(&mut self, request: &Weak<()>, rows: anyhow::Result<Vec<HistoryItem>>) {
        // A strong count of zero means that something cancelled this load.
        if request.strong_count() == 0 {
            return;
        }
        if self.category != CategoryTab::Trash {
            self.cancel_trash_load();
            return;
        }
        match rows {
            Ok(rows) => {
                self.trashed_items = rows;
                self.trash_load = Load::Ready;
                self.show_cursor();
            }
            Err(_) => self.trash_load = Load::Failed,
        }
    }

    pub fn cancel_trash_load(&mut self) {
        if !matches!(self.trash_load, Load::Ready) {
            self.trash_load = Load::Idle;
        }
    }
}

/// Reads the Bin. Stops early once nothing waits for the result.
pub fn load_trash(request: &Weak<()>) -> anyhow::Result<Vec<HistoryItem>> {
    kopipe_store::load_trashed_history(&kopipe_core::default_data_dir(), || request.strong_count() == 0)
}

/// What Ctrl+Z takes back while its notice shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undo {
    Trash(Vec<Ulid>),
    Folder(Ulid),
}

impl AppState {
    /// Moves the clips that the store lets go of, and returns them. The others stay.
    pub fn move_to_trash(&mut self, rows: &[Picked]) -> Vec<Ulid> {
        let mut gone: Vec<HistoryItem> = rows.iter().filter_map(Picked::clip).cloned().collect();
        gone.retain(|item| backend::delete_history_item(item.id));
        let ids: Vec<Ulid> = gone.iter().map(|item| item.id).collect();
        if ids.is_empty() {
            return ids;
        }
        self.keep_cursor_without(&ids);
        self.items.retain(|item| !ids.contains(&item.id));
        if let Some(search) = self.history_search.as_mut() {
            search.rows.retain(|item| !ids.contains(&item.id));
        }
        self.drop_picks(&ids);
        self.one_hand_paste_armed = false;
        self.cancel_trash_load();
        let now = now_ms();
        for mut item in gone {
            item.deleted_at_ms = Some(now);
            self.trashed_items.insert(0, item);
        }
        self.history_changed();
        self.clamp_after_removal();
        ids
    }

    /// Restores what is still in the Bin. Returns how many came back, out of how many.
    pub fn restore_trashed(&mut self, mut ids: Vec<Ulid>) -> (usize, usize) {
        ids.retain(|id| self.trashed_items.iter().any(|item| item.id == *id));
        let total = ids.len();
        ids.retain(|&id| backend::restore_history_item(id));
        if ids.is_empty() {
            return (0, total);
        }
        self.cancel_trash_load();
        // Undo can restore a visible row above a different selection.
        let cursor = self.history_cursor();
        if self.category == CategoryTab::Trash {
            self.keep_cursor_without(&ids);
        }
        let now = now_ms();
        for mut item in self.trashed_items.extract_if(.., |item| ids.contains(&item.id)) {
            item.deleted_at_ms = None;
            item.last_used_at_ms = now;
            self.items.insert(0, item);
        }
        self.order_recent_history();
        self.drop_picks(&ids);
        self.history_changed();
        self.restore_history_cursor(cursor);
        self.clamp_after_removal();
        (ids.len(), total)
    }

    /// Deletes clips in the Bin, or snippets, for good. Returns how many are gone.
    pub fn purge_rows(&mut self, rows: &[Picked]) -> usize {
        let purge = |row: &Picked| match row {
            Picked::Clip(item) => backend::purge_history_item(item.id).then_some(item.id),
            Picked::Snippet(snippet) => backend::delete_snippet(snippet.id).then_some(snippet.id),
            _ => None,
        };
        let gone: Vec<Ulid> = rows.iter().filter_map(purge).collect();
        self.keep_cursor_without(&gone);
        self.trashed_items.retain(|item| !gone.contains(&item.id));
        self.snippets.snippets.retain(|item| !gone.contains(&item.id));
        self.drop_picks(&gone);
        self.after_purge(gone.len())
    }

    pub fn purge_secret(&mut self, id: Ulid) -> usize {
        let done = backend::delete_secret(id);
        if done {
            self.secrets.retain(|item| item.id != id);
        }
        self.after_purge(done.into())
    }

    fn after_purge(&mut self, done: usize) -> usize {
        if done > 0 {
            self.one_hand_paste_armed = false;
            self.clamp_after_removal();
        }
        done
    }
}
