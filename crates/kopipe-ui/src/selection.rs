use super::*;
use kopipe_core::PasteStep;
use std::time::{Duration, Instant};

/// What a list row shows. Secrets have none, so nothing can select them.
pub(super) enum Row<'a> {
    Clip(&'a HistoryItem),
    Snippet(&'a Snippet),
    File(&'a RecentFile),
    Command(&'a ShellHistoryEntry),
}

/// A selected row. It is a copy, so it outlives the search that found it.
#[derive(Clone)]
pub(super) enum Picked {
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
    pub(super) fn is(&self, row: &Row) -> bool {
        match (self, row) {
            (Self::Clip(a), Row::Clip(b)) => a.id == b.id,
            (Self::Snippet(a), Row::Snippet(b)) => a.id == b.id,
            (Self::File(a), Row::File(b)) => a.path == b.path,
            (Self::Command(a), Row::Command(b)) => (&a.command, &a.cwd) == (&b.command, &b.cwd),
            _ => false,
        }
    }

    fn fits(&self, tab: CategoryTab) -> bool {
        match self {
            Self::Clip(item) if item.deleted_at_ms.is_some() => tab == CategoryTab::Trash,
            Self::Clip(_) => tab.is_active_history() || tab == CategoryTab::Timeline,
            Self::Snippet(_) => tab == CategoryTab::Snippets,
            Self::File(_) => tab == CategoryTab::Files,
            Self::Command(_) => matches!(tab, CategoryTab::Shell | CategoryTab::Timeline),
        }
    }

    pub(super) fn title(&self, t: i18n::L10n) -> String {
        match self {
            Self::Clip(item) => match (item.kind, item.image_width, item.image_height) {
                (ContentKind::Image, Some(w), Some(h)) => format!("{w} × {h} px"),
                (ContentKind::Image, ..) => item.kind.label().into(),
                _ => history_preview::row_title(item, None, t),
            },
            Self::Snippet(snippet) => snippet.title.clone(),
            Self::File(file) => file.file_name.clone(),
            Self::Command(entry) => entry.command.replace(['\r', '\n', '\t'], " "),
        }
    }

    fn icon(&self, palette: &ThemePalette) -> (&'static str, Rgba) {
        match self {
            Self::Clip(item) => (icons::content_kind_icon(item.kind), icons::content_kind_color(item.kind, palette)),
            Self::Snippet(_) => (icons::SNIPPET, rgb(palette.accent)),
            Self::File(file) => icons::file_icon(&file.file_name, file.is_image),
            Self::Command(_) => (icons::TERMINAL, rgb(0x34D399)),
        }
    }

    fn is_image(&self) -> bool {
        self.clip().is_some_and(|item| item.kind == ContentKind::Image)
    }

    fn is_file(&self) -> bool {
        matches!(self, Self::File(_)) || self.clip().is_some_and(|item| item.kind == ContentKind::File)
    }

    pub(super) fn row(&self) -> Row<'_> {
        match self {
            Self::Clip(item) => Row::Clip(item),
            Self::Snippet(snippet) => Row::Snippet(snippet),
            Self::File(file) => Row::File(file),
            Self::Command(entry) => Row::Command(entry),
        }
    }

    pub(super) fn clip(&self) -> Option<&HistoryItem> {
        match self {
            Self::Clip(item) => Some(item),
            _ => None,
        }
    }

    pub(super) fn clip_mut(&mut self) -> Option<&mut HistoryItem> {
        match self {
            Self::Clip(item) => Some(item),
            _ => None,
        }
    }

    pub(super) fn url(&self) -> Option<&str> {
        let item = self.clip().filter(|item| item.kind == ContentKind::Url)?;
        item.text_content.as_deref().map(str::trim)
    }
}

enum OnMatch {
    Paste(PasteStrategy),
    Select { rows: usize, then_paste: Option<PasteStrategy> },
}

pub(super) struct PendingPaste {
    action: OnMatch,
    submitted: Instant,
    query: String,
    tab: CategoryTab,
    scope: SearchScope,
}

impl PendingPaste {
    pub(super) fn new(view: &KopipeWindow, strategy: PasteStrategy) -> Self {
        Self::for_match(view, OnMatch::Paste(strategy))
    }

    fn for_match(view: &KopipeWindow, action: OnMatch) -> Self {
        Self {
            action,
            submitted: Instant::now(),
            query: view.query.clone(),
            tab: view.category,
            scope: view.scope,
        }
    }
}

/// Something the selection can do. The bar and the keyboard guide list the same ones.
pub(super) struct BatchAction {
    pub(super) key: &'static str,
    pub(super) label: &'static str,
    id: &'static str,
    run: fn(&mut KopipeWindow, &mut Window, &mut Context<KopipeWindow>),
}

impl CategoryTab {
    pub(super) fn can_bundle(self) -> bool {
        self.is_active_history() || matches!(self, Self::Shell | Self::Timeline)
    }
}

impl KopipeWindow {
    // Fast Ctrl+X, Enter must not paste the earlier picks before the
    // requested row has arrived. The same cancellation rules apply to both.
    pub(super) fn awaiting_pick(&mut self, strategy: PasteStrategy) -> bool {
        if let Some(PendingPaste { action: OnMatch::Select { then_paste, .. }, .. }) = &mut self.pending_paste {
            *then_paste = Some(strategy);
            return true;
        }
        false
    }

    pub(super) fn finish_pending_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A query submitted during startup needs both the first read and the
        // ranked results. Keep it queued until the final read finishes.
        if self.pending_paste.is_none() || self.history_pending() {
            return;
        }
        let Some(paste) = self.pending_paste.take() else {
            return;
        };
        if paste.submitted.elapsed() >= Duration::from_secs(1)
            || paste.query != self.query
            || paste.tab != self.category
            || paste.scope != self.scope
            || !window.is_window_active()
            || !self.search_input.focus_handle(cx).is_focused(window)
            || !matches!(self.right_mode, RightPaneMode::Preview)
            || self.bundle_view.is_some()
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.pending_approval.is_some()
            || self.settings_open
            || self.selected_idx != 0
        {
            return;
        }
        match paste.action {
            OnMatch::Paste(strategy) => self.activate_selected(strategy, window, cx),
            OnMatch::Select { rows, then_paste } => {
                let selected = (0..rows).all(|_| self.select_and_advance(cx));
                if let Some(strategy) = then_paste.filter(|_| selected) {
                    self.activate_selected(strategy, window, cx);
                }
            }
        }
    }

    /// The selection. A tab that cannot show these rows hides it, so passing
    /// through that tab on the way to another one loses nothing. The reader and an
    /// enlarged picture hide it too, because their keys act on what they show.
    pub(super) fn selection(&self) -> &[Picked] {
        let hidden = self.reader_view.is_some()
            || self.image_lightbox.is_some()
            || !self.picked.iter().all(|row| row.fits(self.category));
        if hidden { &[] } else { &self.picked }
    }

    /// What a key applies to: the selection, or the row under the cursor.
    pub(super) fn targets(&self) -> Vec<Picked> {
        if self.selection().is_empty() { self.shown_row() } else { self.selection().to_vec() }
    }

    /// The row under the cursor, for the buttons beside its preview.
    pub(super) fn shown_row(&self) -> Vec<Picked> {
        if self.category.is_active_history() && self.history_selection_lost {
            return Vec::new();
        }
        self.row(&self.visible_rows(), self.selected_idx).map(Picked::from).into_iter().collect()
    }

    pub(super) fn row(&self, rows: &ListRows, idx: usize) -> Option<Row<'_>> {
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
    pub(super) fn selection_number(&self, rows: &ListRows, idx: usize) -> Option<usize> {
        let row = self.row(rows, idx)?;
        self.selection().iter().position(|picked| picked.is(&row)).map(|n| n + 1)
    }

    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.pending_paste = None;
        self.picked.clear();
        cx.notify();
    }

    pub(super) fn can_select(&self) -> bool {
        self.category != CategoryTab::Secrets && self.is_browsing()
    }

    /// Nothing covers the list or takes its keys.
    pub(super) fn is_browsing(&self) -> bool {
        !self.settings_open
            && self.pending_approval.is_none()
            && !self.is_covered()
            && matches!(self.right_mode, RightPaneMode::Preview)
    }

    /// A prompt, the reader or an enlarged picture lies over the list. What it acts on
    /// must not change unseen, so no key moves the list.
    pub(super) fn is_covered(&self) -> bool {
        self.command_palette.is_some() || self.reader_view.is_some() || self.image_lightbox.is_some()
    }

    pub(super) fn select_row(&mut self, _: &SelectRow, window: &mut Window, cx: &mut Context<Self>) {
        // Ctrl+X still cuts text that is selected in the search box. macOS cuts with Cmd+X.
        if cfg!(not(target_os = "macos")) && !self.search_input.read(cx).selected_range().is_empty() {
            return cx.propagate();
        }
        self.select_current(window, cx);
    }

    pub(super) fn select_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_select() {
            return;
        }
        self.sync_search_input(window, cx);
        self.one_hand_paste_armed = false;
        if self.waiting_for_best_match() || (self.history_pending() && self.visible_len() == 0) {
            let rows = match &self.pending_paste {
                Some(PendingPaste { action: OnMatch::Select { rows, .. }, .. }) => rows + 1,
                _ => 1,
            };
            self.pending_paste = Some(PendingPaste::for_match(self, OnMatch::Select { rows, then_paste: None }));
            return;
        }
        self.select_and_advance(cx);
    }

    fn select_and_advance(&mut self, cx: &mut Context<Self>) -> bool {
        let next = self.selected_idx + 1;
        let row_chosen = self.row_chosen;
        let toggled = self.toggle_row(self.selected_idx, cx);
        if toggled && next < self.visible_len() {
            self.move_cursor(next, cx);
        }
        // Another word of the search can follow, so Space stays what it was.
        self.row_chosen = row_chosen;
        toggled
    }

    pub(super) fn toggle_row(&mut self, idx: usize, cx: &mut Context<Self>) -> bool {
        let rows = self.visible_rows();
        let Some(row) = self.row(&rows, idx).filter(|_| self.can_select()).map(Picked::from) else {
            return false;
        };
        match self.selection_number(&rows, idx) {
            Some(number) => drop(self.picked.remove(number - 1)),
            None => self.add_to_selection([row]),
        }
        self.pending_paste = None;
        self.history_selection_lost = false;
        self.move_cursor(idx, cx);
        true
    }

    fn add_to_selection(&mut self, rows: impl IntoIterator<Item = Picked>) {
        // A hidden selection belongs to another tab. Choosing here starts a new one.
        if self.selection().is_empty() {
            self.picked.clear();
        }
        self.picked.extend(rows);
    }

    pub(super) fn select_through(&mut self, idx: usize, cx: &mut Context<Self>) {
        if !self.can_select() {
            return;
        }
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
        self.move_cursor(idx, cx);
        self.extending = true;
    }

    pub(super) fn extend_select_next(&mut self, _: &ExtendSelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_selection(true, cx);
    }

    pub(super) fn extend_select_prev(&mut self, _: &ExtendSelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_selection(false, cx);
    }

    fn extend_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.visible_rows();
        let current = self.selected_idx;
        let next = if down == self.layout_direction.is_reversed() {
            current.saturating_sub(1)
        } else {
            current + 1
        };
        if !self.can_select() || current >= rows.len() || next >= rows.len() || next == current {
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
            self.picked.truncate(if last == 2 { 0 } else { last - 1 });
            self.move_cursor(next, cx);
            self.extending = true;
        } else {
            self.select_through(next, cx);
        }
    }

    /// Puts the cursor on a row and drops what belonged to the previous one.
    pub(super) fn move_cursor(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.anchor_history_cursor();
        self.one_hand_paste_armed = false;
        self.selected_idx = idx;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.scroll_list_to_selected();
        cx.notify();
    }

    /// Why Enter cannot send the selection as it is.
    pub(super) fn selection_hint(&self, copy: bool) -> Option<&'static str> {
        let t = self.l10n();
        let rows = self.selection();
        if rows.len() < 2 {
            return None;
        }
        if rows.iter().any(
            |row| matches!(row, Picked::Snippet(snippet) if !extract_custom_placeholders(&snippet.body).is_empty()),
        ) {
            return Some(t.pick(
                "Paste snippets with input fields one at a time.",
                "入力欄のあるスニペットは、1件ずつ貼り付けてください",
                "含输入字段的片段请逐个粘贴。",
                "입력란이 있는 스니펫은 하나씩 붙여넣어 주세요.",
            ));
        }
        let one_write = !rows.iter().any(Picked::is_image)
            && (rows.iter().all(Picked::is_file) || !rows.iter().any(Picked::is_file));
        (copy && !one_write).then(|| {
            t.pick(
                "The clipboard cannot hold these together. Copy them one at a time.",
                "この組み合わせは一度にコピーできません。1件ずつコピーしてください",
                "剪贴板无法同时存放这些内容，请逐个复制。",
                "이 항목들은 한 번에 복사할 수 없습니다. 하나씩 복사하세요.",
            )
        })
    }

    fn copies(&self, strategy: PasteStrategy) -> bool {
        strategy == PasteStrategy::CopyOnly || (strategy == PasteStrategy::Auto && self.default_copies())
    }

    /// The selection in its order. Neighbouring texts share one paste, and so do files.
    fn selection_steps(&self) -> Vec<PasteStep> {
        let mut steps: Vec<PasteStep> = Vec::new();
        let mut has_text = false;
        let mut add_text = |steps: &mut Vec<PasteStep>, line: &str| {
            if !matches!(steps.last(), Some(PasteStep::Text { .. })) {
                steps.push(PasteStep::Text { text: String::new() });
            }
            if let Some(PasteStep::Text { text }) = steps.last_mut() {
                // An image between two texts adds no line break of its own.
                if has_text {
                    text.push('\n');
                }
                text.push_str(line);
            }
            has_text = true;
        };
        let add_files = |steps: &mut Vec<PasteStep>, more: &str| match steps.last_mut() {
            Some(PasteStep::Files { uris }) => {
                uris.push_str("\r\n");
                uris.push_str(more.trim_end());
            }
            _ => steps.push(PasteStep::Files { uris: more.trim_end().to_owned() }),
        };
        let mut context = None;
        for row in self.selection() {
            match row {
                Picked::Clip(item) if item.kind == ContentKind::Image => {
                    steps.push(PasteStep::Item { id: item.id, from_trash: item.deleted_at_ms.is_some() });
                }
                Picked::Clip(item) if item.kind == ContentKind::File => {
                    add_files(&mut steps, item.text_content.as_deref().unwrap_or_default());
                }
                Picked::Clip(item) => add_text(&mut steps, &history_preview::display_text(item)),
                Picked::File(file) => add_files(&mut steps, &file.file_uri),
                Picked::Command(entry) => add_text(&mut steps, &entry.command),
                Picked::Snippet(snippet) if snippet.body.contains("{{") => {
                    let context = context.get_or_insert_with(|| self.builtin_context());
                    add_text(&mut steps, &expand_template(&snippet.body, &BTreeMap::new(), context));
                }
                Picked::Snippet(snippet) => add_text(&mut steps, &snippet.body),
            }
        }
        steps
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        if self.selection_hint(false).is_some() {
            return None;
        }
        let mut steps = self.selection_steps();
        match (steps.pop(), steps.is_empty()) {
            (Some(PasteStep::Text { text }), true) => Some(text),
            _ => None,
        }
    }

    pub(super) fn paste_selection(&mut self, strategy: PasteStrategy, window: &mut Window, cx: &mut Context<Self>) {
        if let [row] = self.selection() {
            return self.activate(row.clone(), strategy, window, cx);
        }
        if let Some(hint) = self.selection_hint(self.copies(strategy)) {
            return self.show_toast(hint, cx);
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
        let write = if let Some(paths) = paths.flatten() {
            backend::paste_text(paths.join("\n"), strategy, target)
        } else if let Some(text) = self.selected_text() {
            backend::paste_text(text, strategy, target)
        } else {
            backend::paste_steps(self.selection_steps(), strategy, target)
        };
        self.finish_paste(write, window, cx);
    }

    pub(super) fn selection_actions(&self) -> Vec<BatchAction> {
        let t = self.l10n();
        let rows = self.selection();
        let trash = self.category == CategoryTab::Trash;
        let ready = self.pending_approval.is_none();
        let copies = self.default_copies();
        let mut actions = Vec::new();
        if self.selection_hint(copies).is_none() {
            actions.push(BatchAction {
                key: "Enter",
                label: if copies {
                    t.pick("Copy in order", "番号順にコピー", "按编号复制", "번호순 복사")
                } else {
                    t.pick("Paste in order", "番号順に貼る", "按编号粘贴", "번호순 붙여넣기")
                },
                id: "selection-paste",
                run: |this, window, cx| this.activate_selected(PasteStrategy::Auto, window, cx),
            });
        }
        if !copies && self.selection_hint(true).is_none() {
            actions.push(BatchAction {
                key: "Shift+Enter",
                label: t.copy_btn(),
                id: "selection-copy",
                run: |this, window, cx| this.activate_selected(PasteStrategy::CopyOnly, window, cx),
            });
        }
        if trash && ready {
            actions.push(BatchAction {
                key: "Ctrl+Enter",
                label: t.pick("Restore", "復元", "恢复", "복원"),
                id: "selection-restore",
                run: |this, window, cx| this.confirm_edit_paste(&ConfirmEditPaste, window, cx),
            });
        }
        if !trash && rows.iter().any(|row| row.clip().is_some()) {
            actions.push(BatchAction {
                key: "Ctrl+S",
                label: keybind_help::pin_label(t, rows.iter().filter_map(Picked::clip).all(|item| item.pinned)),
                id: "selection-pin",
                run: |this, window, cx| this.toggle_pin(&TogglePin, window, cx),
            });
        }
        if rows.iter().any(|row| row.url().is_some()) {
            actions.push(BatchAction {
                key: "Ctrl+O",
                label: t.open_in_browser(),
                id: "selection-open",
                run: |this, window, cx| this.open_selected_url(&OpenSelectedUrl, window, cx),
            });
        }
        if rows.iter().any(|row| !matches!(row, Picked::File(_))) {
            actions.push(BatchAction {
                key: "Ctrl+Shift+S",
                label: t.save_file(),
                id: "selection-save",
                run: |this, _, cx| this.save_current_to_file(cx),
            });
        }
        if ready && self.category.can_bundle() {
            actions.push(BatchAction {
                key: "Ctrl+B",
                label: t.pick("Bundle", "バンドル", "打包", "번들"),
                id: "selection-bundle",
                run: |this, window, cx| this.create_bundle_action(&CreateBundle, window, cx),
            });
        }
        if rows.iter().any(|row| matches!(row, Picked::Snippet(_))) {
            actions.push(BatchAction {
                key: "Ctrl+M",
                label: folders::FolderPrompt::Move.title(t),
                id: "selection-move",
                run: |this, window, cx| this.move_to_folder(&MoveToFolder, window, cx),
            });
        }
        if ready && rows.iter().any(|row| matches!(row, Picked::Clip(_) | Picked::Snippet(_))) {
            actions.push(BatchAction {
                key: "Ctrl+D",
                label: t.pick("Delete", "削除", "删除", "삭제"),
                id: "selection-delete",
                run: |this, window, cx| this.delete_selected(&DeleteSelected, window, cx),
            });
        }
        actions
    }

    pub(super) fn pick_button(&self, id: Ulid, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = self.palette.selection_bg;
        div()
            .id("history-pick")
            .test_support()
            .cursor_pointer()
            .rounded_sm()
            .p_1()
            .hover(move |s| s.bg(rgb(hover)))
            .tooltip(make_tooltip(self.l10n().pick(
                "Select (Ctrl+X)", "選択 (Ctrl+X)", "选择 (Ctrl+X)", "선택 (Ctrl+X)",
            )))
            .child(icons::icon_glyph(icons::MULTI_SELECT, rgb(self.palette.accent)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(idx) = this.visible_history().iter().position(|row| row.id == id) {
                    this.toggle_row(idx, cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }
            }))
    }

    /// The number of a selected row, or an empty circle once a selection exists.
    pub(super) fn select_mark(&self, number: Option<usize>) -> Option<Div> {
        if self.selection().is_empty() {
            return None;
        }
        let p = &self.palette;
        let mark = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(rems(1.25))
            .rounded_full()
            .border_1()
            .border_color(rgb(if number.is_some() { p.accent } else { p.muted }))
            .text_xs();
        Some(match number {
            Some(number) => mark
                .bg(rgb(p.accent))
                .text_color(rgb(p.background))
                .font_weight(FontWeight::SEMIBOLD)
                .child(number.to_string()),
            None => mark,
        })
    }

    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let count = self.selection().len();
        div()
            .id("selection-bar")
            .test_support()
            .h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.accent))
            .text_xs()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .pr_1()
                    .text_color(rgb(p.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(icons::MULTI_SELECT, rgb(p.accent)))
                    .child(match t.0 {
                        kopipe_core::UiLanguage::En => format!("{count} selected"),
                        _ => format!("{count}{}", t.pick("", " 件を選択中", " 项已选", "개 선택")),
                    }),
            )
            .children(self.selection_actions().into_iter().enumerate().map(|(i, action)| {
                key_button(action.key, action.label, i == 0, p, action.id).test_support().on_click(cx.listener(
                    move |this, _, window, cx| {
                        if !this.selection().is_empty() {
                            (action.run)(this, window, cx);
                        }
                    },
                ))
            }))
            .child(
                key_button(
                    if self.query.trim().is_empty() { "Esc" } else { "Esc ×2" },
                    t.pick("Clear", "解除", "取消选择", "선택 해제"),
                    false,
                    p,
                    "selection-clear",
                )
                .test_support()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clear_selection(cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                })),
            )
            .into_any_element()
    }

    /// The selected rows in their order. Many of them can be from other searches.
    pub(super) fn selection_tray(&self, alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let hover = hex_alpha(p.selection_bg, 0.42);
        div()
            .id("selection-tray")
            .test_support()
            .v_flex()
            .when(alone, |el| el.flex_1().min_h_0())
            .when(!alone, |el| el.flex_shrink_0().max_h(relative(0.45)))
            .overflow_y_scroll()
            .gap_0p5()
            .p_1p5()
            .rounded_md()
            .bg(self.inner_alpha())
            .border_1()
            .border_color(rgb(p.border))
            .text_xs()
            .children(self.selection().iter().enumerate().map(|(i, row)| {
                let (icon, color) = row.icon(p);
                let picture = row.clip().and_then(|item| self.image_preview_path(item));
                div()
                    .id(("tray-row", i))
                    .test_support()
                    .h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(make_tooltip(self.l10n().pick(
                        "Remove from the selection", "選択から外す", "移出选择", "선택에서 빼기",
                    )))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if i < this.selection().len() {
                            this.picked.remove(i);
                            cx.notify();
                        }
                        window.focus(&this.search_input.focus_handle(cx), cx);
                    }))
                    .children(self.select_mark(Some(i + 1)))
                    .child(match picture {
                        Some(path) => img(path).w(rems(2.)).h(rems(1.25)).object_fit(ObjectFit::Cover).into_any_element(),
                        None => icons::icon_glyph(icon, color).into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().truncate().child(row.title(self.l10n())))
                    .child(icons::icon_glyph(icons::CLOSE, rgb(p.muted)))
            }))
            .children(self.selection_hint(self.default_copies()).map(|hint| {
                div().id("selection-hint").test_support().p_1().text_color(rgb(p.muted)).child(hint)
            }))
            .into_any_element()
    }
}

/// A button that also teaches its key.
pub(super) fn key_button(
    key: &'static str,
    label: &'static str,
    primary: bool,
    palette: &ThemePalette,
    id: &'static str,
) -> Stateful<Div> {
    let key_color = rgb(if primary { palette.background } else { palette.foreground });
    action_button("", primary, palette, id)
        .h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .child(
            div()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(Rgba { a: 0.45, ..key_color })
                .text_color(key_color)
                .child(key),
        )
        .child(label)
}
