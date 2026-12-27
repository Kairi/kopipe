use super::*;
use std::time::Instant;

/// What a list row shows. Secrets have none, so nothing can select them.
pub enum Row<'a> {
    Clip(&'a HistoryItem),
    Snippet(&'a Snippet),
    File(&'a RecentFile),
    Command(&'a ShellHistoryEntry),
}

/// A selected row. It is a copy, so it outlives the search that found it.
#[derive(Clone)]
pub enum Picked {
    Clip(HistoryItem),
    Snippet(Snippet),
    File(RecentFile),
    Command(ShellHistoryEntry),
}

impl From<Row<'_>> for Picked {
    fn from(row: Row) -> Self {
        match row {
            Row::Clip(item) => Self::Clip(item.clone()),
            Row::Snippet(snippet) => Self::Snippet(snippet.clone()),
            Row::File(file) => Self::File(file.clone()),
            Row::Command(entry) => Self::Command(entry.clone()),
        }
    }
}

impl Picked {
    pub fn is(&self, row: &Row) -> bool {
        match (self, row) {
            (Self::Clip(a), Row::Clip(b)) => a.id == b.id,
            (Self::Snippet(a), Row::Snippet(b)) => a.id == b.id,
            (Self::File(a), Row::File(b)) => a.path == b.path,
            (Self::Command(a), Row::Command(b)) => (&a.command, &a.cwd) == (&b.command, &b.cwd),
            _ => false,
        }
    }

    pub fn fits(&self, tab: CategoryTab) -> bool {
        match self {
            Self::Clip(item) if item.deleted_at_ms.is_some() => tab == CategoryTab::Trash,
            Self::Clip(_) => tab.is_active_history() || tab == CategoryTab::Timeline,
            Self::Snippet(_) => tab == CategoryTab::Snippets,
            Self::File(_) => tab == CategoryTab::Files,
            Self::Command(_) => matches!(tab, CategoryTab::Shell | CategoryTab::Timeline),
        }
    }

    pub fn title(&self, t: i18n::L10n) -> String {
        match self {
            Self::Clip(item) => match (item.kind, item.image_width, item.image_height) {
                (ContentKind::Image, Some(w), Some(h)) => format!("{w} × {h} px"),
                (ContentKind::Image, ..) => item.kind.label().into(),
                _ => row_title(item, None, t),
            },
            Self::Snippet(snippet) => snippet.title.clone(),
            Self::File(file) => file.file_name.clone(),
            Self::Command(entry) => entry.command.replace(['\r', '\n', '\t'], " "),
        }
    }

    pub fn is_image(&self) -> bool {
        self.clip().is_some_and(|item| item.kind == ContentKind::Image)
    }

    pub fn is_file(&self) -> bool {
        matches!(self, Self::File(_)) || self.clip().is_some_and(|item| item.kind == ContentKind::File)
    }

    pub fn row(&self) -> Row<'_> {
        match self {
            Self::Clip(item) => Row::Clip(item),
            Self::Snippet(snippet) => Row::Snippet(snippet),
            Self::File(file) => Row::File(file),
            Self::Command(entry) => Row::Command(entry),
        }
    }

    pub fn clip(&self) -> Option<&HistoryItem> {
        match self {
            Self::Clip(item) => Some(item),
            _ => None,
        }
    }

    pub fn clip_mut(&mut self) -> Option<&mut HistoryItem> {
        match self {
            Self::Clip(item) => Some(item),
            _ => None,
        }
    }

    pub fn url(&self) -> Option<&str> {
        let item = self.clip().filter(|item| item.kind == ContentKind::Url)?;
        item.text_content.as_deref().map(str::trim)
    }
}

pub enum OnMatch {
    Paste(PasteStrategy),
    Select { rows: usize, then_paste: Option<PasteStrategy> },
}

pub struct PendingPaste {
    pub action: OnMatch,
    pub submitted: Instant,
    pub query: String,
    pub tab: CategoryTab,
    pub scope: SearchScope,
}

impl PendingPaste {
    pub fn new(app: &AppState, action: OnMatch) -> Self {
        Self {
            action,
            submitted: Instant::now(),
            query: app.query.clone(),
            tab: app.category,
            scope: app.scope,
        }
    }
}
