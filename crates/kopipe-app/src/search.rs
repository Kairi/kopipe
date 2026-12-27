use super::*;
use std::sync::{Arc, Weak};

pub const STATIC_ROWS: usize = 24;

/// A search that the UI runs in the background.
pub struct SearchRequest {
    query: String,
    romaji: bool,
    request: Weak<()>,
}

impl SearchRequest {
    /// Stops early once nothing waits for the result.
    pub fn run(&self) -> anyhow::Result<(Vec<HistoryItem>, HitOffsets)> {
        search(&self.query, self.romaji, || self.request.strong_count() == 0)
    }
}

impl HistorySearch {
    pub fn pending(&self) -> bool {
        self.phase != SearchPhase::Ready
    }

    pub fn request(&self) -> SearchRequest {
        SearchRequest { query: self.query.clone(), romaji: self.romaji, request: Arc::downgrade(&self.token) }
    }
}

/// The list and the editor search the same snapshot and show the same
/// excerpt for a match, including clips older than the popup's first page.
pub fn search(
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> anyhow::Result<(Vec<HistoryItem>, HitOffsets)> {
    if cancelled() {
        return Ok(Default::default());
    }
    let rows = if query.trim().is_empty() {
        kopipe_store::Store::open_default()?.popup_history(backend::HISTORY_PAGE)?
    } else {
        kopipe_store::search_active_history(&kopipe_core::default_data_dir(), query, romaji, &cancelled)?
    };
    let hits = search_hits(&rows, query, romaji, cancelled);
    Ok((rows, hits))
}

/// One token per request, including repeated queries after a backspace.
/// Dropping the last strong reference stops the reader when the popup closes.
pub struct HistorySearch {
    query: String,
    romaji: bool,
    token: Arc<()>,
    pub rows: Vec<HistoryItem>,
    pub hits: HitOffsets,
    phase: SearchPhase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchPhase {
    Provisional,
    Anchored,
    Ready,
}

impl AppState {
    pub fn active_search_filter_tokens(&self) -> Vec<String> {
        self.query
            .split_whitespace()
            .filter(|tok| is_structured_filter_token(tok))
            .map(ToString::to_string)
            .collect()
    }

    /// The bootstrap may come from a daemon that still groups pins first.
    /// Only reorder the popup's browse list, never a ranked search.
    pub fn order_recent_history(&mut self) {
        let pins_first = self.config.ui.pins_first;
        self.items.sort_by_key(|row| {
            std::cmp::Reverse((pins_first && row.pinned, row.last_used_at_ms))
        });
    }

    pub fn update_pin_order(&mut self) {
        let cursor = self.history_cursor();
        self.order_recent_history();
        self.restore_history_cursor(cursor);
    }

    pub fn current_search(&self) -> Option<&HistorySearch> {
        self.history_search.as_ref().filter(|search| {
            search.query == self.query && search.romaji == self.config.features.romaji_search
        })
    }

    pub fn refresh_history_search(&mut self) {
        self.refresh_trash();
        // A manual save can arrive first. Let it anchor the search by ID
        // before the startup read introduces older, higher-ranked matches.
        if (!self.history_loaded && self.items.is_empty()) || self.query.trim().is_empty() {
            self.history_search = None;
            return;
        }
        if self.current_search().is_some() {
            return;
        }
        self.history_search = None;
        if !self.category.is_active_history() {
            return;
        }
        let matcher = KopipeMatcher::with_romaji(&self.query, self.config.features.romaji_search);
        let mut rows: Vec<_> = self
            .items
            .iter()
            .take(STATIC_ROWS)
            .filter(|item| item.text_content.as_ref().is_none_or(|s| s.len() <= 4096))
            .filter(|item| matcher.matches_item(item))
            .cloned()
            .collect();
        rows.sort_by_cached_key(|item| std::cmp::Reverse(matcher.score_item(item)));
        self.start_history_scan(rows, HashMap::new(), SearchPhase::Provisional);
    }

    fn start_history_scan(
        &mut self,
        rows: Vec<HistoryItem>,
        hits: HitOffsets,
        phase: SearchPhase,
    ) {
        let search = self.history_search.insert(HistorySearch {
            query: self.query.clone(),
            romaji: self.config.features.romaji_search,
            token: Arc::new(()),
            rows,
            hits,
            phase,
        });
        self.work.push(Work::Search(search.request()));
    }

    /// Takes the result of `request`. An error is one that the user must hear about.
    pub fn finish_search(
        &mut self,
        request: &SearchRequest,
        result: anyhow::Result<(Vec<HistoryItem>, HitOffsets)>,
    ) -> anyhow::Result<()> {
        let Some(token) = request.request.upgrade() else {
            return Ok(());
        };
        match result {
            Ok((rows, hits)) => {
                self.apply_history_matches(&token, rows, hits);
                Ok(())
            }
            Err(err) => {
                self.pending_paste = None;
                if let Some(search) = self.history_search.as_mut() {
                    search.phase = SearchPhase::Ready;
                }
                Err(err)
            }
        }
    }

    pub fn history_changed(&mut self) {
        self.pending_paste = None;
        if let Some(search) = self.history_search.take()
            && search.query == self.query
            && search.romaji == self.config.features.romaji_search
            && self.category.is_active_history()
        {
            let phase = match search.phase {
                SearchPhase::Provisional => SearchPhase::Provisional,
                _ => SearchPhase::Anchored,
            };
            self.start_history_scan(search.rows, search.hits, phase);
        } else {
            self.refresh_history_search();
        }
    }

    pub fn patch_history_item(
        &mut self,
        id: Ulid,
        patch: impl Fn(&mut HistoryItem),
    ) {
        let cursor = self.history_cursor();
        let picked = self.picked.iter_mut().filter_map(Picked::clip_mut);
        let found = self.history_search.iter_mut().flat_map(|search| search.rows.iter_mut());
        let mut older = None;
        for row in picked.chain(found).filter(|row| row.id == id) {
            let previous_use = row.last_used_at_ms;
            patch(row);
            if row.pinned || row.last_used_at_ms != previous_use {
                older = Some(row.clone());
            }
        }
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            patch(item);
        } else {
            // A search can find a clip that is older than the loaded page.
            self.items.extend(older);
        }
        self.order_recent_history();
        self.history_changed();
        self.restore_history_cursor(cursor);
    }

    /// Details that arrive later neither move rows nor restart a search.
    pub fn update_details(&mut self, fresh: &HistoryItem) {
        let found = self.history_search.iter_mut().flat_map(|search| search.rows.iter_mut());
        let picked = self.picked.iter_mut().filter_map(Picked::clip_mut);
        for row in self.items.iter_mut().chain(found).chain(picked) {
            if row.id == fresh.id {
                row.link.clone_from(&fresh.link);
                if row.kind == ContentKind::Image {
                    row.text_content.clone_from(&fresh.text_content);
                }
            }
        }
    }

    pub fn history_pending(&self) -> bool {
        self.category.is_active_history()
            && (!self.history_loaded
                || (!self.query.trim().is_empty()
                    && self.current_search().is_none_or(HistorySearch::pending)))
    }

    pub fn waiting_for_best_match(&self) -> bool {
        self.history_pending()
            && self.selected_idx == 0
            && self
                .current_search()
                .is_none_or(|search| search.phase == SearchPhase::Provisional)
    }

    pub fn reset_search_selection(&mut self) {
        self.row_chosen = false;
        self.saved_above = false;
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.history_selection_lost = false;
        self.color_adjust = (0.0, 0.0, 0.0);
        self.selected_idx = 0;
        // Filters reuse the scan, but its old cursor no longer selects a specific item.
        if let Some(search) = &mut self.history_search
            && search.pending()
        {
            search.phase = SearchPhase::Provisional;
        }
    }

    pub fn anchor_history_cursor(&mut self) {
        self.row_chosen = true;
        self.extending = false;
        if self.category.is_active_history()
            && let Some(search) = &mut self.history_search
            && search.pending()
        {
            search.phase = SearchPhase::Anchored;
        }
    }

    fn apply_history_matches(
        &mut self,
        token: &Arc<()>,
        rows: Vec<HistoryItem>,
        hits: HitOffsets,
    ) {
        if !self
            .current_search()
            .is_some_and(|s| Arc::ptr_eq(&s.token, token))
        {
            return;
        }
        let cursor = if self.waiting_for_best_match() { None } else { self.history_cursor() };
        let Some(search) = self.history_search.as_mut() else {
            return;
        };
        search.rows = rows;
        search.hits = hits;
        search.phase = SearchPhase::Ready;
        self.restore_history_cursor(cursor);
    }

    pub fn history_cursor(&self) -> Option<Ulid> {
        if !self.category.is_active_history() {
            return None;
        }
        self.visible_history().get(self.selected_idx).map(|item| item.id)
    }

    pub fn restore_history_cursor(&mut self, cursor: Option<Ulid>) {
        if !self.category.is_active_history() {
            return;
        }
        let visible = self.visible_history();
        let next = visible.iter().position(|item| Some(item.id) == cursor);
        let fallback = self.selected_idx.min(visible.len().saturating_sub(1));
        if cursor.is_some() && next.is_none() {
            self.pending_paste = None;
            self.one_hand_paste_armed = false;
            self.history_selection_lost = true;
        }
        self.selected_idx = next.unwrap_or(fallback);
        self.show_cursor();
    }
}

impl AppState {
    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.show_first_row();
    }

    pub fn query_with_filter(&self, token: &str) -> String {
        let cur = self.query.trim();
        if cur.is_empty() {
            token.to_string()
        } else if cur.split_whitespace().any(|t| t.eq_ignore_ascii_case(token)) {
            cur.to_string()
        } else {
            format!("{cur} {token}")
        }
    }

    pub fn query_without_filter(&self, token: &str) -> String {
        self.query.split_whitespace().filter(|t| !t.eq_ignore_ascii_case(token)).collect::<Vec<_>>().join(" ")
    }

    /// The query limited to commands run in `dir`, or in any directory.
    pub fn query_in_dir(&self, dir: Option<&str>) -> String {
        let mut tokens: Vec<String> = self
            .query
            .split_whitespace()
            .filter(|t| !t.starts_with("dir:") && !t.starts_with("cwd:"))
            .map(ToString::to_string)
            .collect();
        if let Some(d) = dir.filter(|s| !s.trim().is_empty()) {
            let short = shorten_display_dir(d);
            let filter_val = if short.contains(char::is_whitespace) {
                d.rsplit(['/', '\\'])
                    .find(|seg| !seg.is_empty())
                    .unwrap_or(d)
                    .replace(char::is_whitespace, "")
            } else {
                short
            };
            if !filter_val.is_empty() {
                tokens.insert(0, format!("dir:{filter_val}"));
            }
        }
        tokens.join(" ")
    }
}
