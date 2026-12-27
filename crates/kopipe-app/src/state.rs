use super::*;
use std::sync::Weak;

/// What the popup shows and what the keys act on, without the window that draws it.
///
/// The UI calls its methods, then runs what `work` asks for and shows the row in `scroll`.
pub struct AppState {
    pub config: KopipeConfig,
    /// The app that was in front when the popup opened.
    pub target_window: Option<WindowContext>,
    pub active_shell_cwd: Option<String>,
    pub hostname: String,
    pub layout_direction: PopupLayoutDirection,

    pub query: String,
    pub category: CategoryTab,
    pub scope: SearchScope,
    pub prompt_role_filter: PromptRoleFilter,
    pub folder_filter: FolderFilter,

    pub items: Vec<HistoryItem>,
    pub history_loaded: bool,
    pub history_search: Option<HistorySearch>,
    pub trash_load: Load,
    pub trashed_items: Vec<HistoryItem>,
    pub snippets: SnippetBundle,
    pub recent_files: Vec<RecentFile>,
    pub files_loaded: bool,
    pub shell_history: Vec<ShellHistoryEntry>,
    pub shell_loaded: bool,
    pub secrets: Vec<SecretSummary>,
    pub secrets_loaded: bool,

    pub selected_idx: usize,
    /// The row under the cursor disappeared, so no key may act on the one that took its place.
    pub history_selection_lost: bool,
    /// The cursor was moved since the last change of the query.
    pub row_chosen: bool,
    /// Saved copies stand before the newest one, see `show_saved_above`.
    pub saved_above: bool,
    pub picked: Vec<Picked>,
    /// Shift selected the last rows, so going back takes them out again.
    pub extending: bool,
    pub color_adjust: (f64, f64, f64),

    pub pending_paste: Option<PendingPaste>,
    /// The row under the cursor is pasted once the modifier keys are up.
    pub one_hand_paste_armed: bool,
    /// Steps taken before there were rows to step through.
    pub steps_before_load: isize,

    /// The form that is open, and where it goes if its text may be lost.
    pub draft: Option<Draft>,
    pub leaving: Option<Destination>,

    pub work: Vec<Work>,
    /// A row that the list must bring into view, because the cursor or the rows moved.
    pub scroll: Option<usize>,
}

/// A read that must not hold up the window. The UI calls `run` in the background and
/// gives the result back. Nothing is left to do once the request is gone.
pub enum Work {
    Search(SearchRequest),
    Trash(Weak<()>),
}

impl AppState {
    pub fn new(
        config: KopipeConfig,
        target_window: Option<WindowContext>,
        active_shell_cwd: Option<String>,
        tab: CategoryTab,
        layout_direction: PopupLayoutDirection,
    ) -> Self {
        let tabs = CategoryTab::visible_tabs_from_config(&config);
        let scope = match config.ui.default_scope.to_ascii_lowercase().as_str() {
            "app" | "current_app" => SearchScope::CurrentApp,
            _ => SearchScope::Global,
        };
        Self {
            target_window,
            active_shell_cwd,
            hostname: String::new(),
            layout_direction,
            query: String::new(),
            category: if tabs.contains(&tab) { tab } else { tabs[0] },
            scope,
            prompt_role_filter: PromptRoleFilter::All,
            folder_filter: FolderFilter::All,
            items: Vec::new(),
            history_loaded: false,
            history_search: None,
            trash_load: Load::Idle,
            trashed_items: Vec::new(),
            snippets: SnippetBundle { folders: Vec::new(), snippets: Vec::new() },
            recent_files: Vec::new(),
            files_loaded: false,
            shell_history: Vec::new(),
            shell_loaded: !config.features.shell_history,
            secrets: Vec::new(),
            secrets_loaded: false,
            selected_idx: 0,
            history_selection_lost: false,
            row_chosen: false,
            saved_above: false,
            picked: Vec::new(),
            extending: false,
            color_adjust: (0.0, 0.0, 0.0),
            pending_paste: None,
            one_hand_paste_armed: false,
            steps_before_load: 0,
            draft: None,
            leaving: None,
            work: Vec::new(),
            scroll: None,
            config,
        }
    }

    /// Takes the first read of the store. Someone can save a row before it finishes.
    pub fn load_history(&mut self, hostname: String, items: Vec<HistoryItem>, snippets: SnippetBundle) {
        self.hostname = hostname;
        let saved_while_loading = !self.items.is_empty();
        merge_initial_rows(&mut self.items, items, |item| item.id);
        if saved_while_loading {
            self.update_pin_order();
        } else {
            self.order_recent_history();
        }
        // A save during startup has already loaded a newer list.
        if self.snippets.snippets.is_empty() {
            self.snippets = snippets;
        }
        self.history_loaded = true;
        self.show_cursor();
    }

    /// Takes what was copied after the popup opened with an empty history.
    pub fn load_first_copies(&mut self, items: Vec<HistoryItem>) {
        // A draft may be open, or a new entry saved, while the read is in flight.
        if self.items.iter().all(|item| item.paste_later) && !items.is_empty() {
            merge_initial_rows(&mut self.items, items, |item| item.id);
            self.order_recent_history();
            self.history_changed();
        }
    }

    pub fn load_files(&mut self, files: Vec<RecentFile>) {
        self.recent_files = files;
        self.files_loaded = true;
        if self.category == CategoryTab::Files {
            self.show_cursor();
        }
    }

    pub fn load_commands(&mut self, commands: Vec<ShellHistoryEntry>) {
        self.shell_history = commands;
        self.shell_loaded = true;
        if matches!(self.category, CategoryTab::Shell | CategoryTab::Timeline) {
            self.show_cursor();
        }
    }

    pub fn load_secrets(&mut self, secrets: Vec<SecretSummary>) {
        merge_initial_rows(&mut self.secrets, secrets, |secret| secret.id);
        self.secrets_loaded = true;
        if self.category == CategoryTab::Secrets {
            self.show_cursor();
        }
    }

    /// Takes new settings. Returns whether the command history must be read again.
    pub fn apply_config(&mut self, config: KopipeConfig) -> bool {
        let old = std::mem::replace(&mut self.config, config);
        if old.features.romaji_search != self.config.features.romaji_search {
            self.reset_search_selection();
        }
        let read_commands = old.features.shell_history != self.config.features.shell_history
            || old.sources.shell_history_limit != self.config.sources.shell_history_limit
            || !self.config.features.shell_history && !self.shell_history.is_empty();
        if read_commands {
            self.shell_history.clear();
            self.shell_loaded = !self.config.features.shell_history;
            if matches!(self.category, CategoryTab::Shell | CategoryTab::Timeline) {
                self.reset_search_selection();
            }
        }
        if old.ui.pins_first != self.config.ui.pins_first {
            self.update_pin_order();
        }
        let visible = CategoryTab::visible_tabs_from_config(&self.config);
        if !visible.contains(&self.category) {
            self.show_tab(visible[0]);
        }
        read_commands
    }
}
