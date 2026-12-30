use super::*;

// A virtual list owns its row mapping across frames, without copying snippets or commands.
pub enum ListRows {
    History(Vec<usize>),
    Snippets(Vec<usize>),
    Files(Vec<usize>),
    Shell(Vec<usize>),
    Secrets(Vec<usize>),
    Timeline(Vec<TimelineEntry>),
}

impl ListRows {
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        match self {
            Self::History(rows) | Self::Snippets(rows) | Self::Files(rows)
            | Self::Shell(rows) | Self::Secrets(rows) => rows.len(),
            Self::Timeline(rows) => rows.len(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptRoleFilter {
    #[default]
    All,
    Prompts,
    Responses,
}

#[derive(Debug, Clone)]
pub enum TimelineSource {
    Clipboard,
    Shell,
}

#[derive(Debug, Clone)]
pub struct TimelineEntry {
    pub source: TimelineSource,
    pub timestamp_ms: i64,
    pub origin: String,
    pub text: String,
    /// Into `items` or `shell_history`, as `source` says.
    pub index: usize,
}

pub fn row_indices<T>(source: &[T], rows: Vec<&T>) -> Vec<usize> {
    rows.into_iter()
        .map(|row| source.element_offset(row).expect("filtered row belongs to source"))
        .collect()
}

// A user can save a row before the background read finishes.
pub fn merge_initial_rows<T>(rows: &mut Vec<T>, initial: Vec<T>, id: impl Fn(&T) -> Ulid) {
    if rows.is_empty() {
        *rows = initial;
    } else {
        let saved: std::collections::HashSet<_> = rows.iter().map(&id).collect();
        rows.extend(initial.into_iter().filter(|row| !saved.contains(&id(row))));
    }
}

pub fn filter_history_indices(
    items: &[HistoryItem],
    category: CategoryTab,
    query: &str,
    app_filter: Option<&str>,
    romaji_search: bool,
) -> Vec<usize> {
    if items.is_empty() {
        return Vec::new();
    }
    if query.is_empty() && app_filter.is_none() && matches!(category, CategoryTab::All | CategoryTab::Trash) {
        return (0..items.len()).collect();
    }
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    let mut filtered: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            if !category.matches_history(item) {
                return false;
            }
            if let Some(app) = app_filter
                && item
                    .source_app
                    .as_deref()
                    .is_none_or(|a| !a.eq_ignore_ascii_case(app))
            {
                return false;
            }
            matcher.matches_item(item)
        })
        .map(|(i, _)| i)
        .collect();
    if !matcher.is_empty() {
        filtered.sort_by_cached_key(|&i| std::cmp::Reverse(matcher.score_item(&items[i])));
    }
    filtered
}

pub fn filter_snippets<'a>(
    bundle: &'a SnippetBundle,
    query: &str,
    romaji_search: bool,
) -> Vec<&'a Snippet> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return bundle.snippets.iter().collect();
    }
    let folder_map: HashMap<Ulid, &str> = bundle
        .folders
        .iter()
        .map(|f| (f.id, f.name.as_str()))
        .collect();
    let mut matches: Vec<_> = bundle.snippets.iter().filter_map(|s| {
        let folder = s.folder_id.and_then(|id| folder_map.get(&id).copied());
        snippet_match_rank(&matcher, s, folder).map(|rank| (rank, s))
    }).collect();
    matches.sort_by_key(|&(rank, _)| rank);
    matches.into_iter().map(|(_, s)| s).collect()
}

pub fn filter_recent_files<'a>(
    files: &'a [RecentFile],
    query: &str,
    romaji_search: bool,
) -> Vec<&'a RecentFile> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return files.iter().collect();
    }
    files
        .iter()
        .filter(|f| {
            matcher.matches_text(&f.file_name) || matcher.matches_text(&f.folder_label)
        })
        .collect()
}

pub fn filter_shell_history<'a>(
    entries: &'a [ShellHistoryEntry],
    query: &str,
    romaji_search: bool,
) -> Vec<&'a ShellHistoryEntry> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|e| {
            matcher.matches_shell_entry(&e.command, &e.shell, e.cwd.as_deref(), e.timestamp_ms)
        })
        .collect()
}

pub fn is_saved(item: &HistoryItem) -> bool {
    item.paste_later || item.pinned
}

impl AppState {
    pub fn tab_item_count(&self, tab: CategoryTab) -> usize {
        if tab.is_active_history() {
            let search = self.current_search();
            let rows = search.map_or(&self.items, |s| &s.rows);
            let app = self.history_app_filter();
            if tab == CategoryTab::All && app.is_none() && search.is_some() {
                return rows.len();
            }
            let captures_only = tab == CategoryTab::All && search.is_none() && !self.saved_above;
            return rows.iter().filter(|item| {
                tab.matches_history(item)
                    && !(captures_only && item.paste_later)
                    && app.is_none_or(|app| item.source_app.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(app)))
                    && (tab != CategoryTab::Prompts || self.prompt_role_matches(item))
            }).count();
        }
        match tab {
            CategoryTab::Snippets => self.snippets.snippets.len(),
            CategoryTab::Timeline => {
                self.items
                    .iter()
                    .filter(|i| !i.paste_later && !kopipe_core::is_agent_prompt_or_response(i.source_app.as_deref()))
                    .count()
                    + self.shell_history.len()
            }
            CategoryTab::Files => self.recent_files.len(),
            CategoryTab::Shell => self.shell_history.len(),
            CategoryTab::Secrets => self.secrets.len(),
            CategoryTab::Trash => self.trash_rows().len(),
            _ => unreachable!("active history tabs counted above"),
        }
    }

    pub fn visible_tabs(&self) -> Vec<CategoryTab> {
        let mut tabs = CategoryTab::visible_tabs_from_config(&self.config);
        // Show the destination of a save even if a custom tab list omits it.
        if !tabs.contains(&self.category) {
            tabs.push(self.category);
        }
        tabs
    }

    pub fn builtin_context(&self) -> BuiltinContext {
        let latest_clip = self
            .items
            .iter()
            .find(|i| !i.paste_later && i.kind != ContentKind::Image)
            .and_then(|i| i.text_content.clone())
            .unwrap_or_default();
        BuiltinContext {
            clipboard: latest_clip,
            hostname: self.hostname.clone(),
            now_epoch_secs: None,
        }
    }

    pub fn active_history_slice(&self) -> &[HistoryItem] {
        if self.category == CategoryTab::Trash {
            self.trash_rows()
        } else if let Some(search) = self.current_search() {
            &search.rows
        } else {
            &self.items
        }
    }

    pub fn history_app_filter(&self) -> Option<&str> {
        // Notes are authored in kopipe. Keep the target app filter for when
        // the user switches back to their captured clipboard history.
        if self.category == CategoryTab::Later {
            return None;
        }
        match self.scope {
            SearchScope::CurrentApp => self
                .target_window
                .as_ref()
                .map(|w| w.app_class.as_str())
                .filter(|s| !s.is_empty()),
            SearchScope::Global => None,
        }
    }

    pub fn prompt_role_matches(&self, item: &HistoryItem) -> bool {
        let suffix = match self.prompt_role_filter {
            PromptRoleFilter::All => return true,
            PromptRoleFilter::Prompts => ":prompt",
            PromptRoleFilter::Responses => ":response",
        };
        item.source_app.as_deref().is_some_and(|app| app.to_ascii_lowercase().ends_with(suffix))
    }

    pub fn visible_history_indices(&self) -> Vec<usize> {
        let app_filter = self.history_app_filter();
        // Ranked results already match the query. The unfiltered History tab
        // shows only captured clips, while a query also finds saved notes.
        let ranked = self.category != CategoryTab::Trash && self.current_search().is_some();
        let query = if ranked { "" } else { &self.query };
        let mut indices = filter_history_indices(
            self.active_history_slice(),
            self.category,
            query,
            app_filter,
            self.config.features.romaji_search,
        );
        if self.category == CategoryTab::All && self.query.trim().is_empty() {
            let source = self.active_history_slice();
            if self.saved_above {
                let mut rows = self.saved_indices(&indices);
                rows.extend(indices.into_iter().filter(|&i| !is_saved(&source[i])));
                return rows;
            }
            indices.retain(|&i| !source[i].paste_later);
        }
        if self.category == CategoryTab::Prompts && self.prompt_role_filter != PromptRoleFilter::All {
            let source = self.active_history_slice();
            indices.retain(|&i| self.prompt_role_matches(&source[i]));
        }
        indices
    }

    pub fn visible_history(&self) -> Vec<&HistoryItem> {
        let source = self.active_history_slice();
        self.visible_history_indices()
            .into_iter()
            .map(|i| &source[i])
            .collect()
    }

    pub fn visible_recent_files(&self) -> Vec<&RecentFile> {
        filter_recent_files(
            &self.recent_files,
            &self.query,
            self.config.features.romaji_search,
        )
    }

    pub fn visible_shell_history(&self) -> Vec<&ShellHistoryEntry> {
        let entries = filter_shell_history(
            &self.shell_history,
            &self.query,
            self.config.features.romaji_search,
        );
        if self.scope == SearchScope::CurrentApp
            && let Some(active_cwd) = self.active_shell_cwd.as_deref()
        {
            let target_lower = active_cwd.to_ascii_lowercase();
            return entries
                .into_iter()
                .filter(|e| {
                    e.cwd
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&target_lower))
                })
                .collect();
        }
        entries
    }

    pub fn is_category_ready(&self) -> bool {
        if self.category.is_active_history() {
            return !self.history_pending();
        }
        match self.category {
            CategoryTab::Snippets => self.history_loaded,
            CategoryTab::Files => self.files_loaded,
            CategoryTab::Shell => self.shell_loaded,
            CategoryTab::Timeline => self.history_loaded && self.shell_loaded,
            CategoryTab::Secrets => self.secrets_loaded,
            CategoryTab::Trash => matches!(self.trash_load, Load::Ready),
            _ => false,
        }
    }

    pub fn visible_secrets(&self) -> Vec<&SecretSummary> {
        let matcher = KopipeMatcher::with_romaji(&self.query, false);
        self.secrets
            .iter()
            .filter(|s| matcher.matches_secret(s))
            .collect()
    }

    pub fn visible_timeline(&self) -> Vec<TimelineEntry> {
        if !self.history_loaded || !self.shell_loaded {
            return Vec::new();
        }
        let matcher = KopipeMatcher::with_romaji(&self.query, self.config.features.romaji_search);
        // Sort light keys first, so only the rows shown clone their text.
        let mut keys = Vec::with_capacity(self.items.len() + self.shell_history.len());
        for (idx, item) in self.items.iter().enumerate() {
            if !item.paste_later && !kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref())
                && (matcher.is_empty() || matcher.matches_item(item))
            {
                keys.push((item.last_used_at_ms, TimelineSource::Clipboard, idx));
            }
        }
        let fallback_now = now_ms();
        for (idx, sh) in self.shell_history.iter().enumerate() {
            if matcher.is_empty()
                || matcher.matches_shell_entry(&sh.command, &sh.shell, sh.cwd.as_deref(), sh.timestamp_ms)
            {
                let ts = sh.timestamp_ms.unwrap_or_else(|| fallback_now - (idx as i64) * 60_000);
                keys.push((ts, TimelineSource::Shell, idx));
            }
        }
        keys.sort_by_key(|&(ts, ..)| std::cmp::Reverse(ts));
        keys.truncate(150);
        keys.into_iter()
            .map(|(timestamp_ms, source, idx)| match source {
                TimelineSource::Clipboard => {
                    let item = &self.items[idx];
                    let text = item.text_content.clone().unwrap_or_else(|| {
                        if item.kind == ContentKind::Image {
                            format!(
                                "[Image {}x{}]",
                                item.image_width.unwrap_or(0),
                                item.image_height.unwrap_or(0)
                            )
                        } else {
                            format!("[{}]", item.kind.label())
                        }
                    });
                    let origin = item.source_app.clone().unwrap_or_else(|| "clipboard".to_string());
                    TimelineEntry { source, timestamp_ms, origin, text, index: idx }
                }
                TimelineSource::Shell => {
                    let sh = &self.shell_history[idx];
                    let origin = match sh.cwd.as_deref() {
                        Some(dir) => format!("{} · {}", sh.shell, shorten_display_dir(dir)),
                        None => sh.shell.clone(),
                    };
                    TimelineEntry { source, timestamp_ms, origin, text: sh.command.clone(), index: idx }
                }
            })
            .collect()
    }

    pub fn visible_rows(&self) -> ListRows {
        match self.category {
            CategoryTab::Snippets => ListRows::Snippets(row_indices(
                &self.snippets.snippets, self.visible_snippets(),
            )),
            CategoryTab::Files => ListRows::Files(row_indices(
                &self.recent_files, self.visible_recent_files(),
            )),
            CategoryTab::Shell => ListRows::Shell(row_indices(
                &self.shell_history, self.visible_shell_history(),
            )),
            CategoryTab::Secrets => ListRows::Secrets(row_indices(
                &self.secrets, self.visible_secrets(),
            )),
            CategoryTab::Timeline => ListRows::Timeline(self.visible_timeline()),
            _ => ListRows::History(self.visible_history_indices()),
        }
    }

    pub fn visible_len(&self) -> usize {
        self.visible_rows().len()
    }

    pub fn top_shell_dirs(&self, limit: usize) -> Vec<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for entry in &self.shell_history {
            if let Some(cwd) = entry.cwd.as_deref() {
                let short = shorten_display_dir(cwd);
                *counts.entry(short).or_insert(0) += 1;
            }
        }
        let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        pairs.truncate(limit);
        pairs
    }

    /// Of these rows, favorites and then Later, each with the last used one nearest to the newest copy.
    pub fn saved_indices(&self, rows: &[usize]) -> Vec<usize> {
        let source = self.active_history_slice();
        let mut saved: Vec<usize> = rows.iter().rev().copied().filter(|&i| is_saved(&source[i])).collect();
        saved.sort_by_key(|&i| source[i].paste_later);
        saved
    }
}

impl AppState {
    /// Rows that disappear above the cursor must not move it to another clip.
    pub fn keep_cursor_without(&mut self, ids: &[Ulid]) {
        let rows = self.visible_rows();
        let above = (0..self.selected_idx)
            .filter_map(|i| self.row(&rows, i))
            .filter(|row| {
                matches!(row, Row::Clip(HistoryItem { id, .. }) | Row::Snippet(Snippet { id, .. }) if ids.contains(id))
            })
            .count();
        self.selected_idx -= above;
    }

    pub fn drop_picks(&mut self, ids: &[Ulid]) {
        self.picked.retain(|row| {
            !matches!(row, Picked::Clip(HistoryItem { id, .. }) | Picked::Snippet(Snippet { id, .. }) if ids.contains(id))
        });
        if self.picked.is_empty() {
            self.join_mode = MultiJoinMode::default();
        }
    }

    pub fn clamp_after_removal(&mut self) {
        let len = self.visible_len();
        self.selected_idx = self.selected_idx.min(len.saturating_sub(1));
        self.show_cursor();
    }

    /// Asks the UI to bring the row under the cursor into view.
    pub fn show_cursor(&mut self) {
        self.scroll = Some(self.selected_idx);
    }

    /// Moves down by `step` rows on the screen, and around at the ends. In the simple
    /// window, going past the newest copy brings out the saved ones.
    pub fn move_selection(&mut self, step: isize, simple: bool) {
        if step < 0 && simple && self.show_saved_above() {
            return;
        }
        let len = self.visible_len();
        if len > 0 {
            self.anchor_history_cursor();
            self.color_adjust = (0.0, 0.0, 0.0);
            self.selected_idx = (self.selected_idx as isize + step).rem_euclid(len as isize) as usize;
            self.show_cursor();
        }
    }

    /// Moves `step` rows on the screen and stops at the ends.
    pub fn move_page(&mut self, step: isize) {
        let last = self.visible_len().saturating_sub(1);
        self.anchor_history_cursor();
        self.color_adjust = (0.0, 0.0, 0.0);
        self.selected_idx = self.selected_idx.saturating_add_signed(step).min(last);
        self.show_cursor();
    }

    /// Moves the cursor and pastes that row once the modifier keys are up.
    pub fn cycle_rows(&mut self, step: isize) {
        if !self.selection().is_empty() {
            return;
        }
        let len = self.visible_len();
        if len == 0 {
            if self.history_pending() {
                self.one_hand_paste_armed = true;
                self.steps_before_load += step;
            }
            return;
        }
        self.anchor_history_cursor();
        self.one_hand_paste_armed = true;
        self.selected_idx = (self.selected_idx as isize + step).rem_euclid(len as isize) as usize;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.show_cursor();
    }

    /// Whether going past the newest copy brings out Later and the favorites.
    pub fn has_saved_above(&self) -> bool {
        !self.saved_above
            && !self.history_pending()
            && self.query.trim().is_empty()
            && self.items.iter().any(is_saved)
    }

    /// Puts Later and the favorites before the newest copy and goes to the nearest one.
    pub fn show_saved_above(&mut self) -> bool {
        if self.selected_idx != 0 || !self.has_saved_above() {
            return false;
        }
        let current = self.history_cursor();
        self.saved_above = true;
        // The newest copy can be a favorite itself.
        let nearest = self
            .visible_history()
            .iter()
            .enumerate()
            .take_while(|(_, item)| is_saved(item))
            .filter(|(_, item)| Some(item.id) != current)
            .last()
            .map(|(idx, _)| idx);
        let Some(nearest) = nearest else {
            self.saved_above = false;
            return false;
        };
        self.anchor_history_cursor();
        self.color_adjust = (0.0, 0.0, 0.0);
        // Show some of the saved rows further on too, with their headings.
        self.scroll = Some(nearest.saturating_sub(5));
        self.selected_idx = nearest;
        true
    }

    pub fn is_typing_search(&self) -> bool {
        !self.row_chosen && !self.query.trim().is_empty()
    }
}
