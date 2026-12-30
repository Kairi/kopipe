use super::*;
use kopipe_core::CustomPlaceholder;

/// Where an open form goes back to, once its text may be lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Preview,
    Tab(CategoryTab),
    History,
    Snippet,
    Secret,
    PasteOnce,
    Close,
}

/// What an open form is for. The UI owns the text while someone types.
#[derive(Debug, Clone)]
pub enum DraftKind {
    Text,
    Clip { id: Ulid, saved_hash: String },
    Picture,
    Snippet { id: Option<Ulid> },
    Secret,
    Fields { snippet: Snippet, placeholders: Vec<CustomPlaceholder>, strategy: PasteStrategy },
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub kind: DraftKind,
    /// The text of each input as the form opened, so an undo back to it needs no confirmation.
    pub initial: Vec<String>,
}

impl Draft {
    pub fn new(kind: DraftKind, initial: Vec<String>) -> Self {
        Self { kind, initial }
    }

    pub fn changed<T: PartialEq<str>>(&self, now: &[T]) -> bool {
        self.initial.iter().zip(now).any(|(initial, now)| *now != **initial)
    }
}

/// A form that cannot be saved as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Title,
    Body,
    Label,
    Value,
}

/// The list row of something just saved. Without one, the query hides it.
pub type SavedRow = Option<usize>;

impl AppState {
    /// Opens a form. Nothing may paste behind it.
    pub fn open_draft(&mut self, tab: CategoryTab, draft: Draft) {
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        if self.category != tab {
            self.category = tab;
            self.selected_idx = 0;
            self.show_cursor();
        }
        self.draft = Some(draft);
    }

    pub fn close_draft(&mut self) {
        self.draft = None;
        self.leaving = None;
    }

    /// Whether the form must ask before it goes to `destination`. It asks only once.
    pub fn must_ask(&mut self, destination: Destination, changed: bool) -> bool {
        if self.leaving.is_some() {
            return true;
        }
        if changed {
            self.one_hand_paste_armed = false;
            self.pending_paste = None;
            self.leaving = Some(destination);
        }
        changed
    }

    pub fn new_text_source(&self) -> &'static str {
        if self.category == CategoryTab::Prompts { "agent:prompt" } else { "kopipe-ui" }
    }

    pub fn save_text(&mut self, body: String) -> Result<SavedRow, backend::HistorySaveError> {
        let source_app = self.new_text_source();
        let (item, _) = backend::add_history_text(body, source_app)?;
        let id = item.id;
        if item.paste_later {
            self.category = CategoryTab::Later;
        }
        if self.category == CategoryTab::Prompts && !self.prompt_role_matches(&item) {
            self.prompt_role_filter = PromptRoleFilter::All;
        }
        if self.history_app_filter().is_some_and(|app| !app.eq_ignore_ascii_case(source_app)) {
            self.scope = SearchScope::Global;
        }
        self.items.retain(|i| i.id != id);
        self.items.insert(0, item);
        self.order_recent_history();
        // Discard the previous result set before locating the new ID. A late
        // full scan must follow this choice even if an older pin outranks it.
        self.history_search = None;
        self.refresh_history_search();
        let row = self.visible_history().iter().position(|row| row.id == id);
        self.select_saved_row(row);
        Ok(row)
    }

    /// Saves the clip that the draft edits.
    pub fn save_edit(&mut self, text: String) -> Result<(), backend::HistorySaveError> {
        let Some(Draft { kind: DraftKind::Clip { id, saved_hash }, initial }) = &mut self.draft else {
            return Err(backend::HistorySaveError::Unavailable);
        };
        let updated = backend::update_history_text(*id, text.clone(), saved_hash)?;
        // The save is done. Esc must not ask to discard it.
        *initial = vec![text];
        saved_hash.clone_from(&updated.content_hash);
        self.patch_history_item(updated.id, |item| item.clone_from(&updated));
        Ok(())
    }

    pub fn editing_snippet_id(&self) -> Option<Ulid> {
        match &self.draft.as_ref()?.kind {
            DraftKind::Snippet { id } => *id,
            _ => None,
        }
    }

    pub fn save_snippet(
        &mut self, folder: &str, title: &str, body: &str, shortcut_keyword: Option<String>,
    ) -> Result<Option<SavedRow>, Missing> {
        self.save_snippet_with_image(folder, title, body, shortcut_keyword, None)
    }

    pub fn save_snippet_with_image(
        &mut self,
        folder: &str,
        title: &str,
        body: &str,
        shortcut_keyword: Option<String>,
        image_blob_hash: Option<String>,
    ) -> Result<Option<SavedRow>, Missing> {
        if title.trim().is_empty() {
            return Err(Missing::Title);
        }
        if image_blob_hash.is_none() && body.trim().is_empty() {
            return Err(Missing::Body);
        }
        let folder = (!folder.trim().is_empty()).then(|| folder.trim().to_string());
        let keyword = shortcut_keyword.as_deref().and_then(kopipe_core::snippet_keyword).map(str::to_owned);
        let Some(saved) = backend::upsert_snippet_with_image(
            self.editing_snippet_id(), folder, title.trim().to_string(), body.to_string(), keyword, image_blob_hash,
        ) else {
            return Ok(None);
        };
        self.category = CategoryTab::Snippets;
        self.snippets = backend::reload_snippets();
        // A new snippet can rank below the popup's visible rows by use count.
        let id = saved.id;
        self.snippets.snippets.retain(|snippet| snippet.id != id);
        self.snippets.snippets.insert(0, saved);
        let find = |app: &Self| app.visible_snippets().iter().position(|s| s.id == id);
        let row = find(self).or_else(|| {
            self.folder_filter = FolderFilter::All;
            find(self)
        });
        self.select_saved_row(row);
        Ok(Some(row))
    }

    pub fn save_secret(&mut self, label: &str, value: &str) -> Result<Option<SavedRow>, Missing> {
        if label.trim().is_empty() {
            return Err(Missing::Label);
        }
        if value.trim().is_empty() {
            return Err(Missing::Value);
        }
        let Some(secret) = backend::add_secret(label.trim().to_string(), value.to_string()) else {
            return Ok(None);
        };
        let id = secret.id;
        self.secrets.retain(|s| s.id != id);
        self.secrets.insert(0, secret);
        let row = self.visible_secrets().iter().position(|s| s.id == id);
        self.select_saved_row(row);
        Ok(Some(row))
    }

    fn select_saved_row(&mut self, row: SavedRow) {
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.history_selection_lost = false;
        self.clear_picks();
        if let Some(row) = row {
            self.selected_idx = row;
            self.anchor_history_cursor();
            self.show_cursor();
        }
    }
}
