use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryTab {
    All,
    Pinned,
    Snippets,
    Prompts,
    Later,
    Timeline,
    Text,
    Images,
    Links,
    Files,
    Shell,
    Colors,
    Secrets,
    Trash,
}

impl CategoryTab {
    pub const ALL: [CategoryTab; 14] = [
        Self::All,
        Self::Pinned,
        Self::Snippets,
        Self::Prompts,
        Self::Later,
        Self::Timeline,
        Self::Trash,
        Self::Text,
        Self::Images,
        Self::Links,
        Self::Files,
        Self::Shell,
        Self::Colors,
        Self::Secrets,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pinned => "pinned",
            Self::Snippets => "snippets",
            Self::Prompts => "prompts",
            Self::Later => "later",
            Self::Timeline => "timeline",
            Self::Text => "text",
            Self::Images => "images",
            Self::Links => "links",
            Self::Files => "files",
            Self::Shell => "shell",
            Self::Colors => "colors",
            Self::Secrets => "secrets",
            Self::Trash => "trash",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        Self::ALL.into_iter()
            .find(|tab| tab.as_str().eq_ignore_ascii_case(s))
            .unwrap_or(Self::All)
    }

    pub fn visible_tabs_from_config(config: &KopipeConfig) -> Vec<Self> {
        config.normalized_tabs().iter().map(|id| Self::from_str_name(id)).collect()
    }

    pub fn next_in(self, tabs: &[Self]) -> Self {
        if tabs.is_empty() {
            return self;
        }
        let idx = tabs.iter().position(|&c| c == self).unwrap_or(0);
        tabs[(idx + 1) % tabs.len()]
    }

    pub fn prev_in(self, tabs: &[Self]) -> Self {
        if tabs.is_empty() {
            return self;
        }
        let idx = tabs.iter().position(|&c| c == self).unwrap_or(0);
        tabs[(idx + tabs.len() - 1) % tabs.len()]
    }

    pub fn matches_history(self, item: &HistoryItem) -> bool {
        if item.paste_later && !matches!(self, Self::Later | Self::Pinned | Self::All | Self::Trash) {
            return false;
        }
        match self {
            Self::All => true,
            Self::Later => item.paste_later,
            Self::Pinned => item.pinned,
            Self::Snippets | Self::Files | Self::Shell | Self::Secrets | Self::Timeline => false,
            Self::Prompts => kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()),
            Self::Text => {
                matches!(item.kind, ContentKind::Text | ContentKind::Code)
                    && !kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref())
            }
            Self::Images => item.kind == ContentKind::Image,
            Self::Links => item.kind == ContentKind::Url,
            Self::Colors => item.kind == ContentKind::Color,
            Self::Trash => true,
        }
    }

    pub fn is_active_history(self) -> bool {
        matches!(
            self,
            Self::All
                | Self::Later
                | Self::Pinned
                | Self::Prompts
                | Self::Text
                | Self::Images
                | Self::Links
                | Self::Colors
        )
    }

    pub fn can_bundle(self) -> bool {
        self.is_active_history() || matches!(self, Self::Shell | Self::Timeline)
    }

    pub fn english_label(self) -> &'static str {
        i18n::L10n(kopipe_core::UiLanguage::En).tab_label(self.as_str())
    }

    pub fn mnemonic(self) -> (&'static str, &'static str) {
        match self {
            Self::All => ("alt-h", "Alt+H"),
            Self::Pinned => ("alt-f", "Alt+F"),
            Self::Snippets => ("alt-s", "Alt+S"),
            Self::Prompts => ("alt-a", "Alt+A"),
            Self::Later => ("alt-l", "Alt+L"),
            Self::Timeline => ("alt-e", "Alt+E"),
            Self::Trash => ("alt-b", "Alt+B"),
            Self::Text => ("alt-t", "Alt+T"),
            Self::Images => ("alt-i", "Alt+I"),
            Self::Links => ("alt-u", "Alt+U"),
            Self::Files => ("alt-r", "Alt+R"),
            Self::Shell => ("alt-c", "Alt+C"),
            Self::Colors => ("alt-p", "Alt+P"),
            Self::Secrets => ("alt-k", "Alt+K"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Global,
    CurrentApp,
}

impl SearchScope {
    pub fn next(self) -> Self {
        match self {
            Self::Global => Self::CurrentApp,
            Self::CurrentApp => Self::Global,
        }
    }

    pub fn label_l10n(self, app_class: Option<&str>, t: i18n::L10n, short: bool) -> String {
        match (self, short) {
            (Self::Global, false) => t.scope_global().to_string(),
            (Self::Global, true) => t.scope_global_short().to_string(),
            (Self::CurrentApp, false) => {
                format!("{} ({})", t.scope_app_prefix(), app_class.unwrap_or("any"))
            }
            (Self::CurrentApp, true) => t.scope_app_short().to_string(),
        }
    }
}

impl AppState {
    pub fn show_tab(&mut self, tab: CategoryTab) {
        self.category = tab;
        self.show_first_row();
    }

    /// Goes to the next tab, or to the previous one, and around at the ends.
    pub fn step_tab(&mut self, forward: bool) {
        let tabs = self.visible_tabs();
        self.show_tab(if forward { self.category.next_in(&tabs) } else { self.category.prev_in(&tabs) });
    }

    /// Goes to History and stays on the same copy if it is there too.
    pub fn show_history(&mut self) {
        if self.category == CategoryTab::All {
            return;
        }
        let cursor = self.history_cursor();
        self.category = CategoryTab::All;
        self.reset_search_selection();
        self.refresh_history_search();
        self.selected_idx =
            self.visible_history().iter().position(|item| Some(item.id) == cursor).unwrap_or_default();
        self.row_chosen = true;
    }

    pub fn show_scope(&mut self, scope: SearchScope) {
        self.scope = scope;
        self.show_first_row();
    }

    pub fn show_prompt_role(&mut self, role: PromptRoleFilter) {
        self.prompt_role_filter = role;
        self.show_first_row();
    }

    /// Starts over at the first row of what the tab, the scope or a filter lists now.
    pub(crate) fn show_first_row(&mut self) {
        self.reset_search_selection();
        self.refresh_history_search();
        self.show_cursor();
    }
}
