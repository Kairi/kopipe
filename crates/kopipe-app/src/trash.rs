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
