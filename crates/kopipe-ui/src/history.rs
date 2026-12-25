use super::*;
use std::sync::Arc;

/// The list and the editor search the same snapshot and show the same
/// excerpt for a match, including clips older than the popup's first page.
pub(super) fn search(
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> anyhow::Result<(Vec<HistoryItem>, history_preview::HitOffsets)> {
    if cancelled() {
        return Ok(Default::default());
    }
    let rows = if query.trim().is_empty() {
        kopipe_store::Store::open_default()?.popup_history(backend::HISTORY_PAGE)?
    } else {
        kopipe_store::search_active_history(&kopipe_core::default_data_dir(), query, romaji, &cancelled)?
    };
    let hits = history_preview::search_hits(&rows, query, romaji, cancelled);
    Ok((rows, hits))
}

/// One token per request, including repeated queries after a backspace.
/// Dropping the last strong reference stops the reader when the popup closes.
pub(super) struct HistorySearch {
    query: String,
    romaji: bool,
    pub(super) token: Arc<()>,
    pub(super) rows: Vec<HistoryItem>,
    pub(super) hits: history_preview::HitOffsets,
    phase: SearchPhase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchPhase {
    Provisional,
    Anchored,
    Ready,
}

impl HistorySearch {
    pub(super) fn pending(&self) -> bool {
        self.phase != SearchPhase::Ready
    }
}

struct HistorySelection {
    cursor: Option<Ulid>,
    selected: Vec<Ulid>,
}

impl KopipeWindow {
    /// The bootstrap may come from a daemon that still groups pins first.
    /// Only reorder the popup's browse list, never a ranked search.
    pub(super) fn order_recent_history(&mut self) {
        let pins_first = self.config.ui.pins_first;
        self.items.sort_by_key(|row| {
            std::cmp::Reverse((pins_first && row.pinned, row.last_used_at_ms))
        });
    }

    pub(super) fn update_pin_order(&mut self) {
        let selection = self.history_selection();
        self.order_recent_history();
        self.restore_history_selection(selection);
    }

    pub(super) fn current_search(&self) -> Option<&HistorySearch> {
        self.history_search.as_ref().filter(|search| {
            search.query == self.query && search.romaji == self.config.features.romaji_search
        })
    }

    pub(super) fn refresh_history_search(&mut self, cx: &mut Context<Self>) {
        self.refresh_trash(cx);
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
        self.start_history_scan(rows, HashMap::new(), SearchPhase::Provisional, cx);
    }

    fn start_history_scan(
        &mut self,
        rows: Vec<HistoryItem>,
        hits: history_preview::HitOffsets,
        phase: SearchPhase,
        cx: &mut Context<Self>,
    ) {
        let query = self.query.clone();
        let romaji = self.config.features.romaji_search;
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        self.history_search = Some(HistorySearch {
            query: query.clone(),
            romaji,
            token,
            rows,
            hits,
            phase,
        });
        cx.spawn(async move |this, cx| {
            let scan = request.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    search(&query, romaji, || scan.strong_count() == 0)
                })
                .await;
            let Some(token) = request.upgrade() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok((rows, hits)) => this.apply_history_matches(&token, rows, hits),
                    Err(err) => {
                        this.pending_paste = None;
                        if let Some(search) = this.history_search.as_mut() {
                            search.phase = SearchPhase::Ready;
                        }
                        this.show_toast(format!("History search failed: {err}"), cx);
                    }
                }
                this.finish_pending_paste(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn history_changed(&mut self, cx: &mut Context<Self>) {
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
            self.start_history_scan(search.rows, search.hits, phase, cx);
        } else {
            self.refresh_history_search(cx);
        }
    }

    pub(super) fn patch_history_item(
        &mut self,
        id: Ulid,
        patch: impl Fn(&mut HistoryItem),
        cx: &mut Context<Self>,
    ) {
        let selection = self.history_selection();
        if let Some(row) = self.picked_history.iter_mut().find(|row| row.id == id) {
            patch(row);
        }
        let recent = self.items.iter_mut().find(|item| item.id == id);
        if let Some(search) = self.history_search.as_mut()
            && let Some(row) = search.rows.iter_mut().find(|row| row.id == id)
        {
            let previous_use = row.last_used_at_ms;
            patch(row);
            if let Some(item) = recent {
                patch(item);
            } else if row.pinned || row.last_used_at_ms != previous_use {
                // An edited search result can be older than the loaded page.
                self.items.insert(0, row.clone());
            }
        } else if let Some(item) = recent {
            patch(item);
        }
        self.order_recent_history();
        self.history_changed(cx);
        self.restore_history_selection(selection);
    }

    /// Details that arrive later neither move rows nor restart a search.
    pub(super) fn update_details(&mut self, fresh: &HistoryItem, cx: &mut Context<Self>) {
        let found = self.history_search.iter_mut().flat_map(|search| search.rows.iter_mut());
        for row in self.items.iter_mut().chain(found).chain(&mut self.picked_history) {
            if row.id == fresh.id {
                row.link.clone_from(&fresh.link);
                if row.kind == ContentKind::Image {
                    row.text_content.clone_from(&fresh.text_content);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn history_pending(&self) -> bool {
        self.category.is_active_history()
            && (!self.history_loaded
                || (!self.query.trim().is_empty()
                    && self.current_search().is_none_or(HistorySearch::pending)))
    }

    pub(super) fn waiting_for_best_match(&self) -> bool {
        self.history_pending()
            && self.selected_idx == 0
            && self.multi_selected.is_empty()
            && self
                .current_search()
                .is_none_or(|search| search.phase == SearchPhase::Provisional)
    }

    pub(super) fn reset_search_selection(&mut self) {
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.history_selection_lost = false;
        self.multi_selected.clear();
        if !self.category.is_active_history() {
            self.picked_history.clear();
        }
        self.color_adjust = (0.0, 0.0, 0.0);
        self.selected_idx = 0;
        // Filters reuse the scan, but its old cursor no longer selects a specific item.
        if let Some(search) = &mut self.history_search
            && search.pending()
        {
            search.phase = SearchPhase::Provisional;
        }
    }

    pub(super) fn anchor_history_cursor(&mut self) {
        if self.category.is_active_history()
            && let Some(search) = &mut self.history_search
            && search.pending()
        {
            search.phase = SearchPhase::Anchored;
        }
    }

    pub(super) fn apply_history_matches(
        &mut self,
        token: &Arc<()>,
        rows: Vec<HistoryItem>,
        hits: history_preview::HitOffsets,
    ) {
        if !self
            .current_search()
            .is_some_and(|s| Arc::ptr_eq(&s.token, token))
        {
            return;
        }
        let selection = if self.waiting_for_best_match() {
            None
        } else {
            self.history_selection()
        };
        let Some(search) = self.history_search.as_mut() else {
            return;
        };
        search.rows = rows;
        search.hits = hits;
        search.phase = SearchPhase::Ready;
        if selection.is_some() {
            self.restore_history_selection(selection);
        } else if self.category.is_active_history() {
            self.scroll_list_to_selected();
        }
    }

    fn history_selection(&self) -> Option<HistorySelection> {
        if !self.category.is_active_history() {
            return None;
        }
        let visible = self.visible_history();
        let cursor = visible.get(self.selected_idx).map(|item| item.id);
        let selected = self
            .multi_selected
            .iter()
            .filter_map(|&idx| visible.get(idx).map(|item| item.id))
            .collect();
        Some(HistorySelection { cursor, selected })
    }

    fn restore_history_selection(&mut self, selection: Option<HistorySelection>) {
        let Some(HistorySelection { cursor, selected }) = selection else {
            return;
        };
        let visible = self.visible_history();
        let next = visible.iter().position(|item| Some(item.id) == cursor);
        let lost = cursor.is_some() && next.is_none();
        let fallback = self.selected_idx.min(visible.len().saturating_sub(1));
        self.multi_selected = if selected.is_empty() {
            Vec::new()
        } else {
            let positions: HashMap<_, _> = visible
                .iter()
                .enumerate()
                .map(|(idx, item)| (item.id, idx))
                .collect();
            selected
                .iter()
                .filter_map(|id| positions.get(id).copied())
                .collect()
        };
        if lost || self.multi_selected.len() != selected.len() {
            self.pending_paste = None;
            self.one_hand_paste_armed = false;
            self.history_selection_lost = true;
        }
        // Unpinning can remove the cursor from Pinned without removing
        // earlier choices. Keep Enter on one of those surviving clips.
        self.selected_idx = next
            .or_else(|| self.multi_selected.last().copied())
            .unwrap_or(fallback);
        if self.multi_selected.len() == 1 {
            self.multi_selected.clear();
        }
        self.scroll_list_to_selected();
    }
}

impl CategoryTab {
    pub(super) fn is_active_history(self) -> bool {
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
}

pub(super) const STATIC_ROWS: usize = 24;

impl KopipeWindow {
    pub(super) fn sync_virtual_list(&self, len: usize) {
        if self.virtual_list.item_count() != len {
            self.virtual_list.reset_with_uniform_height(len, px(56.));
        }
        let idx = self.selected_idx.min(len - 1);
        let visual = if self.layout_direction.is_reversed() {
            len - 1 - idx
        } else {
            idx
        };
        if visual + 1 == len {
            self.virtual_list.scroll_to_end();
        } else if self.virtual_list.bounds_for_item(visual).is_none() {
            // Unmeasured rows have no reliable height for scroll_to_reveal_item.
            self.virtual_list.scroll_to(ListOffset {
                item_ix: visual,
                offset_in_item: px(0.),
            });
        } else {
            self.virtual_list.scroll_to_reveal_item(visual);
        }
    }
}

pub(super) fn row_metadata(item: &HistoryItem, t: i18n::L10n) -> String {
    if item.paste_later {
        return t.tab_label("later").into();
    }
    let app = item
        .source_app
        .as_deref()
        .unwrap_or(t.pick("Unknown", "不明", "未知", "알 수 없음"));
    if item.kind == ContentKind::Url
        && let Some(title) = item
            .source_title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
    {
        format!("{app} · {title}")
    } else {
        app.to_owned()
    }
}

pub(super) fn compact_url(url: &str) -> String {
    let raw = url.trim().split_once("://").map_or(url.trim(), |(_, s)| s);
    let host = raw.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or(host);
    let tail = &raw[raw.find(['/', '?', '#']).unwrap_or(raw.len())..];
    let mut label: String = host.chars().take(80).collect();
    if label.len() < host.len() {
        label.push('…');
    }
    let room = 128usize.saturating_sub(label.chars().count());
    if let Some((start, _)) = tail.char_indices().rev().nth(room) {
        label.push('…');
        label.push_str(&tail[start..]);
    } else {
        label.push_str(tail);
    }
    label
}
