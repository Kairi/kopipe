use super::*;
use kopipe_core::{PasteStep, expand_template, extract_custom_placeholders, join_texts};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    Clip(Arc<HistoryItem>),
    Snippet(Snippet),
    File(RecentFile),
    Command(ShellHistoryEntry),
}

impl From<Row<'_>> for Picked {
    fn from(row: Row) -> Self {
        match row {
            Row::Clip(item) => Self::Clip(Arc::new(item.clone())),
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
            || matches!(self, Self::Snippet(snippet) if snippet.is_image())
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
            Self::Clip(item) => Some(Arc::make_mut(item)),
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

/// What Enter does, see `AppState::enter`.
#[derive(Debug, PartialEq, Eq)]
pub enum Enter {
    /// It has nothing to paste, or it waits for the search.
    Nothing,
    Selection,
    Row(usize),
}

pub enum Paste {
    Sent(backend::ClipboardResult),
    /// The snippet has input fields to fill in first.
    NeedsFields(Snippet),
    Blocked(SelectionProblem),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionProblem {
    InputFields,
    /// One clipboard write cannot hold these rows together.
    Mixed,
}

impl SelectionProblem {
    pub fn message(self, t: i18n::L10n) -> &'static str {
        match self {
            Self::InputFields => t.pick(
                "Paste snippets with input fields one at a time.",
                "入力欄のあるスニペットは、1件ずつ貼り付けてください",
                "含输入字段的片段请逐个粘贴。",
                "입력란이 있는 스니펫은 하나씩 붙여넣어 주세요.",
            ),
            Self::Mixed => t.pick(
                "The clipboard cannot hold these together. Copy them one at a time.",
                "この組み合わせは一度にコピーできません。1件ずつコピーしてください",
                "剪贴板无法同时存放这些内容，请逐个复制。",
                "이 항목들은 한 번에 복사할 수 없습니다. 하나씩 복사하세요.",
            ),
        }
    }
}

pub struct PendingPaste {
    action: OnMatch,
    submitted: Instant,
    query: String,
    tab: CategoryTab,
    scope: SearchScope,
}

impl PendingPaste {
    fn new(app: &AppState, action: OnMatch) -> Self {
        Self {
            action,
            submitted: Instant::now(),
            query: app.query.clone(),
            tab: app.category,
            scope: app.scope,
        }
    }
}

impl AppState {
    /// The selection. A tab that cannot show these rows hides it, so passing
    /// through that tab on the way to another one loses nothing.
    pub fn selection(&self) -> &[Picked] {
        if self.picked.iter().all(|row| row.fits(self.category)) { &self.picked } else { &[] }
    }

    /// What a key applies to: the selection, or the row under the cursor.
    pub fn targets(&self) -> Vec<Picked> {
        if self.selection().is_empty() { self.shown_row() } else { self.selection().to_vec() }
    }

    /// The row under the cursor, for the buttons beside its preview.
    pub fn shown_row(&self) -> Vec<Picked> {
        if self.category.is_active_history() && self.history_selection_lost {
            return Vec::new();
        }
        self.row(&self.visible_rows(), self.selected_idx).map(Picked::from).into_iter().collect()
    }

    pub fn row(&self, rows: &ListRows, idx: usize) -> Option<Row<'_>> {
        match rows {
            ListRows::History(rows) => self.active_history_slice().get(*rows.get(idx)?).map(Row::Clip),
            ListRows::Snippets(rows) => self.snippets.snippets.get(*rows.get(idx)?).map(Row::Snippet),
            ListRows::Files(rows) => self.recent_files.get(*rows.get(idx)?).map(Row::File),
            ListRows::Shell(rows) => self.shell_history.get(*rows.get(idx)?).map(Row::Command),
            ListRows::Timeline(rows) => {
                let entry = rows.get(idx)?;
                match entry.source {
                    TimelineSource::Clipboard => self.items.get(entry.index).map(Row::Clip),
                    TimelineSource::Shell => self.shell_history.get(entry.index).map(Row::Command),
                }
            }
            ListRows::Secrets(_) => None,
        }
    }

    /// The position of a row in the selection, counted from 1.
    pub fn selection_number(&self, rows: &ListRows, idx: usize) -> Option<usize> {
        let row = self.row(rows, idx)?;
        self.selection().iter().position(|picked| picked.is(&row)).map(|n| n + 1)
    }

    pub fn clear_picks(&mut self) {
        self.picked.clear();
        self.join_mode = MultiJoinMode::default();
    }

    pub fn remove_pick(&mut self, index: usize) {
        self.picked.remove(index);
        if self.picked.is_empty() {
            self.join_mode = MultiJoinMode::default();
        }
    }

    pub fn can_join_text(&self) -> bool {
        let rows = self.selection();
        rows.len() >= 2 && rows.iter().all(|row| !row.is_image() && !row.is_file())
            && self.selection_problem(false).is_none()
    }

    pub fn toggle_row(&mut self, idx: usize) -> bool {
        let rows = self.visible_rows();
        let Some(row) = self.row(&rows, idx).map(Picked::from) else {
            return false;
        };
        match self.selection_number(&rows, idx) {
            Some(number) => self.remove_pick(number - 1),
            None => self.add_to_selection([row]),
        }
        self.pending_paste = None;
        self.history_selection_lost = false;
        self.move_cursor(idx);
        true
    }

    fn add_to_selection(&mut self, rows: impl IntoIterator<Item = Picked>) {
        // A hidden selection belongs to another tab. Choosing here starts a new one.
        if self.selection().is_empty() {
            self.clear_picks();
        }
        self.picked.extend(rows);
    }

    pub fn select_through(&mut self, idx: usize) {
        let rows = self.visible_rows();
        let from = self.selected_idx;
        let range: Vec<_> = if from <= idx { (from..=idx).collect() } else { (idx..=from).rev().collect() };
        let added: Vec<_> = range
            .into_iter()
            .filter(|&i| self.selection_number(&rows, i).is_none())
            .filter_map(|i| self.row(&rows, i).map(Picked::from))
            .collect();
        self.add_to_selection(added);
        self.pending_paste = None;
        self.move_cursor(idx);
        self.extending = true;
    }

    pub fn select_and_advance(&mut self) -> bool {
        let next = self.selected_idx + 1;
        let row_chosen = self.row_chosen;
        let toggled = self.toggle_row(self.selected_idx);
        if toggled && next < self.visible_len() {
            self.move_cursor(next);
        }
        // Another word of the search can follow, so Space stays what it was.
        self.row_chosen = row_chosen;
        toggled
    }

    pub fn extend_selection(&mut self, down: bool) {
        let rows = self.visible_rows();
        let current = self.selected_idx;
        let next = if down {
            current + 1
        } else {
            current.saturating_sub(1)
        };
        if self.category == CategoryTab::Secrets || current >= rows.len() || next >= rows.len() || next == current {
            return;
        }
        let last = self.selection().len();
        let back = self.extending
            && last > 1
            && self.selection_number(&rows, current) == Some(last)
            && self.selection_number(&rows, next) == Some(last - 1);
        if back {
            // Going back over the last step takes it out. One row left is no
            // longer a range, and Enter should follow the cursor again.
            if last == 2 {
                self.clear_picks();
            } else {
                self.picked.pop();
            }
            self.move_cursor(next);
            self.extending = true;
        } else {
            self.select_through(next);
        }
    }

    /// Puts the cursor on a row and drops what belonged to the previous one.
    pub fn move_cursor(&mut self, idx: usize) {
        self.anchor_history_cursor();
        self.one_hand_paste_armed = false;
        self.selected_idx = idx;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.show_cursor();
    }

    /// Selects the row under the cursor, or the best match once a search has found it.
    pub fn select_current(&mut self) {
        self.one_hand_paste_armed = false;
        if self.waiting_for_best_match() || (self.history_pending() && self.visible_len() == 0) {
            let rows = match &self.pending_paste {
                Some(PendingPaste { action: OnMatch::Select { rows, .. }, .. }) => rows + 1,
                _ => 1,
            };
            self.pending_paste = Some(PendingPaste::new(self, OnMatch::Select { rows, then_paste: None }));
            return;
        }
        self.select_and_advance();
    }

    /// Why Enter cannot send the selection as it is.
    pub fn selection_problem(&self, copy: bool) -> Option<SelectionProblem> {
        let rows = self.selection();
        if rows.len() < 2 {
            return None;
        }
        if rows.iter().any(|row| {
            matches!(row, Picked::Snippet(snippet) if !snippet.is_image() && !extract_custom_placeholders(&snippet.body).is_empty())
        }) {
            return Some(SelectionProblem::InputFields);
        }
        let one_write = !rows.iter().any(Picked::is_image)
            && (rows.iter().all(Picked::is_file) || !rows.iter().any(Picked::is_file));
        (copy && !one_write).then_some(SelectionProblem::Mixed)
    }

    /// The selection in its order. Neighbouring texts share one paste, and so do files.
    pub fn selection_steps(&self) -> Vec<PasteStep> {
        let mut steps: Vec<PasteStep> = Vec::new();
        let join = self.can_join_text();
        let mut texts = Vec::new();
        let mut has_text = false;
        let add_files = |steps: &mut Vec<PasteStep>, more: &str| match steps.last_mut() {
            Some(PasteStep::Files { uris }) => {
                uris.push_str("\r\n");
                uris.push_str(more.trim_end());
            }
            _ => steps.push(PasteStep::Files { uris: more.trim_end().to_owned() }),
        };
        let mut context = None;
        for row in self.selection() {
            let text = match row {
                Picked::Clip(item) if item.kind == ContentKind::Image => {
                    steps.push(PasteStep::Item { id: item.id, from_trash: item.deleted_at_ms.is_some() });
                    continue;
                }
                Picked::Clip(item) if item.kind == ContentKind::File => {
                    add_files(&mut steps, item.text_content.as_deref().unwrap_or_default());
                    continue;
                }
                Picked::Clip(item) => display_text(item),
                Picked::File(file) => {
                    add_files(&mut steps, &file.file_uri);
                    continue;
                }
                Picked::Command(entry) => Cow::Borrowed(entry.command.as_str()),
                Picked::Snippet(snippet) => {
                    if let Some(hash) = &snippet.image_blob_hash {
                        steps.push(PasteStep::ImageBlob { blob_hash: hash.clone() });
                        continue;
                    }
                    if snippet.body.contains("{{") {
                        let context = context.get_or_insert_with(|| self.builtin_context());
                        Cow::Owned(expand_template(&snippet.body, &BTreeMap::new(), context))
                    } else {
                        Cow::Borrowed(snippet.body.as_str())
                    }
                }
            };
            if join {
                texts.push(text);
                continue;
            }
            push_text_step(&mut steps, &text, has_text);
            has_text = true;
        }
        if join {
            let items: Vec<_> = texts.iter().map(Cow::as_ref).collect();
            steps.push(PasteStep::Text { text: join_texts(&items, self.join_mode) });
        }
        steps
    }

    pub fn selected_text(&self) -> Option<String> {
        if self.selection_problem(false).is_some() {
            return None;
        }
        let mut steps = self.selection_steps();
        match (steps.pop(), steps.is_empty()) {
            (Some(PasteStep::Text { text }), true) => Some(text),
            _ => None,
        }
    }

    // Fast Ctrl+X, Enter must not paste the earlier picks before the
    // requested row has arrived. The same cancellation rules apply to both.
    fn awaiting_pick(&mut self, strategy: PasteStrategy) -> bool {
        if let Some(PendingPaste { action: OnMatch::Select { then_paste, .. }, .. }) = &mut self.pending_paste {
            *then_paste = Some(strategy);
            return true;
        }
        false
    }

    pub fn default_copies(&self) -> bool {
        let app = self.target_window.as_ref().map(|w| w.app_class.as_str());
        self.config.effective_paste_strategy(app) == PasteStrategy::CopyOnly
    }

    pub fn copies(&self, strategy: PasteStrategy) -> bool {
        strategy == PasteStrategy::CopyOnly || (strategy == PasteStrategy::Auto && self.default_copies())
    }

    /// What Enter does now. `whole` is false while the UI shows a single row instead of the list.
    pub fn enter(&mut self, strategy: PasteStrategy, whole: bool) -> Enter {
        if self.awaiting_pick(strategy) {
            return Enter::Nothing;
        }
        self.pending_paste = None;
        if whole && !self.selection().is_empty() {
            return Enter::Selection;
        }
        let len = self.visible_len();
        if self.waiting_for_best_match() || (len == 0 && self.history_pending()) {
            self.pending_paste = Some(PendingPaste::new(self, OnMatch::Paste(strategy)));
            return Enter::Nothing;
        }
        if self.selected_idx >= len || (self.category.is_active_history() && self.history_selection_lost) {
            return Enter::Nothing;
        }
        Enter::Row(self.selected_idx)
    }

    /// The key that waited for the best match, once that match is there. A key that waited
    /// too long, or for something else than what shows now, is dropped.
    pub fn take_pending_paste(&mut self, now: Instant) -> Option<OnMatch> {
        // A query submitted during startup needs both the first read and the
        // ranked results. Keep it queued until the final read finishes.
        if self.history_pending() {
            return None;
        }
        let paste = self.pending_paste.take()?;
        let still_wanted = now.duration_since(paste.submitted) < Duration::from_secs(1)
            && paste.query == self.query
            && paste.tab == self.category
            && paste.scope == self.scope
            && self.selected_idx == 0;
        still_wanted.then_some(paste.action)
    }

    pub fn paste_index(&self, index: usize, strategy: PasteStrategy) -> Option<Paste> {
        if self.category == CategoryTab::Secrets {
            let id = self.visible_secrets().get(index)?.id;
            return Some(Paste::Sent(backend::copy_secret(id, strategy, self.target_window.clone())));
        }
        let row = self.row(&self.visible_rows(), index).map(Picked::from)?;
        Some(self.paste_row(row, strategy))
    }

    pub fn paste_row(&self, row: Picked, strategy: PasteStrategy) -> Paste {
        let target = self.target_window.clone();
        Paste::Sent(match row {
            Picked::Snippet(snippet) => {
                if !snippet.is_image() && !extract_custom_placeholders(&snippet.body).is_empty() {
                    return Paste::NeedsFields(snippet);
                }
                self.paste_snippet(&snippet, &BTreeMap::new(), strategy)
            }
            Picked::Command(entry) => backend::paste_text(entry.command, strategy, target),
            Picked::File(file) if strategy == PasteStrategy::CopyOnly => {
                backend::paste_text(file.path.to_string_lossy().to_string(), strategy, target)
            }
            Picked::File(file) => backend::paste_file_uri(file.file_uri, strategy, target),
            Picked::Clip(item) => match item.text_content.as_deref() {
                Some(raw) if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) => {
                    backend::paste_text(kopipe_core::clean_agent_prompt_text(raw), strategy, target)
                }
                _ => backend::paste_item(&item, strategy, target),
            },
        })
    }

    pub fn paste_snippet(
        &self,
        snippet: &Snippet,
        fields: &BTreeMap<String, String>,
        strategy: PasteStrategy,
    ) -> backend::ClipboardResult {
        let write = if let Some(hash) = &snippet.image_blob_hash {
            backend::paste_image_blob(hash.clone(), strategy, self.target_window.clone())
        } else {
            let expanded = expand_template(&snippet.body, fields, &self.builtin_context());
            backend::paste_text(expanded, strategy, self.target_window.clone())
        };
        if write.is_ok() {
            backend::mark_snippet_used(snippet.id);
        }
        write
    }

    pub fn paste_selection(&self, strategy: PasteStrategy) -> Paste {
        if let [row] = self.selection() {
            return self.paste_row(row.clone(), strategy);
        }
        if let Some(problem) = self.selection_problem(self.copies(strategy)) {
            return Paste::Blocked(problem);
        }
        let target = self.target_window.clone();
        // Like a single file, an explicit copy takes the paths as text.
        let paths = (strategy == PasteStrategy::CopyOnly).then(|| {
            let path = |row: &Picked| match row {
                Picked::File(file) => Some(file.path.to_string_lossy().into_owned()),
                _ => None,
            };
            self.selection().iter().map(path).collect::<Option<Vec<_>>>()
        });
        Paste::Sent(if let Some(paths) = paths.flatten() {
            backend::paste_text(paths.join("\n"), strategy, target)
        } else if let Some(text) = self.selected_text() {
            backend::paste_text(text, strategy, target)
        } else {
            backend::paste_steps(self.selection_steps(), strategy, target)
        })
    }

    /// Pins all clips among `rows`, or unpins them if all are pinned.
    pub fn toggle_pins(&mut self, rows: &[Picked]) {
        let clips = || rows.iter().filter_map(Picked::clip);
        let pin = clips().any(|item| !item.pinned);
        for item in clips().filter(|item| item.pinned != pin) {
            if let Some(pinned) = backend::toggle_pin(item.id) {
                self.patch_history_item(item.id, |row| row.pinned = pinned);
            }
        }
    }

    pub fn toggle_secret_pin(&mut self) {
        let visible = self.visible_secrets();
        let Some(id) = visible.get(self.selected_idx.min(visible.len().saturating_sub(1))).map(|secret| secret.id)
        else {
            return;
        };
        if let Some(pinned) = backend::toggle_secret_pin(id)
            && let Some(entry) = self.secrets.iter_mut().find(|secret| secret.id == id)
        {
            entry.pinned = pinned;
        }
    }
}

fn push_text_step(steps: &mut Vec<PasteStep>, text: &str, prepend_newline: bool) {
    if !matches!(steps.last(), Some(PasteStep::Text { .. })) {
        steps.push(PasteStep::Text { text: String::new() });
    }
    if let Some(PasteStep::Text { text: buffer }) = steps.last_mut() {
        if prepend_newline {
            buffer.push('\n');
        }
        buffer.push_str(text);
    }
}
