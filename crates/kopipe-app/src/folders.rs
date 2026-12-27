use super::*;

/// Which snippets the tab lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FolderFilter {
    #[default]
    All,
    Folder(Ulid),
    Unfiled,
}

impl AppState {
    pub fn folder(&self, id: Ulid) -> Option<&SnippetFolder> {
        self.snippets.folders.iter().find(|folder| folder.id == id)
    }

    /// The same rule as in the store.
    pub fn folder_named(&self, name: &str) -> Option<&SnippetFolder> {
        self.snippets.folders.iter().find(|folder| folder.name.eq_ignore_ascii_case(name))
    }

    pub fn folder_of(&self, snippet: &Snippet) -> Option<&SnippetFolder> {
        self.folder(snippet.folder_id?)
    }

    /// The folder that a new snippet starts in.
    pub fn open_folder_name(&self) -> String {
        match self.folder_filter() {
            FolderFilter::Folder(id) => self.folder(id).map(|folder| folder.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub fn folder_filters(&self) -> Vec<FolderFilter> {
        if self.snippets.folders.is_empty() {
            return vec![FolderFilter::All];
        }
        let unfiled = self.snippets.snippets.iter().any(|snippet| self.folder_of(snippet).is_none());
        std::iter::once(FolderFilter::All)
            .chain(self.snippets.folders.iter().map(|folder| FolderFilter::Folder(folder.id)))
            .chain(unfiled.then_some(FolderFilter::Unfiled))
            .collect()
    }

    /// The filter in effect. One that is gone from the chips shows everything again.
    pub fn folder_filter(&self) -> FolderFilter {
        if self.folder_filters().contains(&self.folder_filter) { self.folder_filter } else { FolderFilter::All }
    }

    pub fn visible_snippets(&self) -> Vec<&Snippet> {
        let mut rows = filter_snippets(&self.snippets, &self.query, self.config.features.romaji_search);
        match self.folder_filter() {
            FolderFilter::All => {}
            FolderFilter::Folder(id) => rows.retain(|snippet| snippet.folder_id == Some(id)),
            FolderFilter::Unfiled => rows.retain(|snippet| self.folder_of(snippet).is_none()),
        }
        rows
    }
}

impl AppState {
    /// Whether the arrow keys go through the folders. They move the text cursor once there is text.
    pub fn can_step_folder(&self) -> bool {
        self.category == CategoryTab::Snippets && self.query.is_empty()
    }

    pub fn step_folder(&mut self, step: isize) {
        let filters = self.folder_filters();
        let current = filters.iter().position(|filter| *filter == self.folder_filter()).unwrap_or_default();
        let next = (current as isize + step).rem_euclid(filters.len() as isize) as usize;
        self.show_folder(filters[next]);
    }

    pub fn show_folder(&mut self, filter: FolderFilter) {
        self.folder_filter = filter;
        self.show_first_row();
    }

    /// Returns false if the store refused the change.
    pub fn edit_folders(&mut self, edit: FolderEdit) -> bool {
        let Some(bundle) = backend::edit_folders(edit) else {
            return false;
        };
        let cursor = self.visible_snippets().get(self.selected_idx).map(|snippet| snippet.id);
        self.snippets = bundle;
        if let Some(row) = self.visible_snippets().iter().position(|snippet| Some(snippet.id) == cursor) {
            self.selected_idx = row;
        }
        self.clamp_after_removal();
        true
    }
}
