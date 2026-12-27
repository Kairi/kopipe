use super::*;
use crate::testing::sample_history_item;
use kopipe_core::PopupLayoutDirection;

fn clip(text: &str, used: i64) -> HistoryItem {
    HistoryItem { last_used_at_ms: used, ..sample_history_item(text, kopipe_core::classify_text(text)) }
}

fn app(items: Vec<HistoryItem>) -> AppState {
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All, PopupLayoutDirection::default());
    app.load_history("here".into(), items, SnippetBundle { folders: Vec::new(), snippets: Vec::new() });
    app
}

fn texts(app: &AppState) -> Vec<&str> {
    app.visible_history().iter().filter_map(|item| item.text_content.as_deref()).collect()
}

/// The search that the UI would run in the background now.
fn asked_search(app: &mut AppState) -> SearchRequest {
    std::mem::take(&mut app.work)
        .into_iter()
        .find_map(|work| match work {
            Work::Search(request) => Some(request),
            Work::Trash(_) => None,
        })
        .expect("a search")
}

fn type_query(app: &mut AppState, query: &str) {
    app.query = query.into();
    app.reset_search_selection();
    app.refresh_history_search();
}

#[test]
fn filters_by_category_scope_and_romaji_kanji_query() {
    let from = |app: &str, item| HistoryItem { source_app: Some(app.into()), ..item };
    let items = [
        HistoryItem { pinned: true, ..from("ghostty", clip("日本語の検索テスト", 3)) },
        from("firefox", clip("https://atuin.sh/", 2)),
        from("hyprpicker", clip("#89B4FA", 1)),
    ];
    let found = |tab, query, app| filter_history_indices(&items, tab, query, app, true);
    assert_eq!(found(CategoryTab::All, "kennsaku", None), [0]);
    assert_eq!(found(CategoryTab::All, "", Some("firefox")), [1]);
    assert_eq!(found(CategoryTab::Pinned, "", None), [0]);
    assert_eq!(found(CategoryTab::Colors, "", None), [2]);
}

#[test]
fn each_tab_lists_its_own_rows_newest_first() {
    let later = HistoryItem { paste_later: true, ..clip("after lunch", 4) };
    let mut app = app(vec![clip("plain", 1), clip("https://example.com", 2), later, clip("newest", 3)]);
    assert_eq!(texts(&app), ["newest", "https://example.com", "plain"], "History leaves out Later");
    app.category = CategoryTab::Links;
    assert_eq!(texts(&app), ["https://example.com"]);
    app.category = CategoryTab::Later;
    assert_eq!(texts(&app), ["after lunch"]);
    app.load_commands(Vec::new());
    for tab in CategoryTab::ALL {
        app.category = tab;
        assert_eq!(app.tab_item_count(tab), app.visible_len(), "{tab:?}");
    }
}

#[test]
fn a_save_before_the_first_read_stays_and_keeps_the_cursor() {
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All, PopupLayoutDirection::default());
    let saved = clip("saved early", 5);
    app.items.push(saved.clone());
    app.load_history("here".into(), vec![clip("newer", 9), saved.clone()], SnippetBundle {
        folders: Vec::new(),
        snippets: Vec::new(),
    });
    assert_eq!(texts(&app), ["newer", "saved early"]);
    assert_eq!(app.history_cursor(), Some(saved.id));
}

#[test]
fn a_search_shows_loaded_matches_first_and_then_the_ranked_result() {
    let near = clip("pie recipe", 2);
    let mut app = app(vec![near.clone(), clip("other", 1)]);
    type_query(&mut app, "pie");
    assert_eq!(texts(&app), ["pie recipe"]);
    assert!(app.waiting_for_best_match());
    let request = asked_search(&mut app);
    app.finish_search(&request, Ok((vec![clip("pie", 0), near], HitOffsets::new()))).unwrap();
    assert_eq!(texts(&app), ["pie", "pie recipe"]);
    assert_eq!((app.selected_idx, app.history_pending()), (0, false));
}

#[test]
fn a_late_result_neither_replaces_a_newer_search_nor_moves_a_chosen_row() {
    let (a, b) = (clip("pie A", 2), clip("pie B", 1));
    let mut app = app(vec![a.clone(), b.clone()]);
    type_query(&mut app, "pie");
    let stale = asked_search(&mut app);
    type_query(&mut app, "pie ");
    let request = asked_search(&mut app);
    app.finish_search(&stale, Ok(Default::default())).unwrap();
    assert_eq!(app.visible_len(), 2);

    app.anchor_history_cursor();
    app.selected_idx = 1;
    let chosen = app.history_cursor();
    app.finish_search(&request, Ok((vec![clip("pie", 0), a, b], HitOffsets::new()))).unwrap();
    assert_eq!((app.selected_idx, app.history_cursor()), (2, chosen));
}

#[test]
fn a_failed_search_reports_once_and_leaves_the_loaded_matches() {
    let mut app = app(vec![clip("pie", 1)]);
    type_query(&mut app, "pie");
    let request = asked_search(&mut app);
    assert!(app.finish_search(&request, Err(anyhow::anyhow!("disk"))).is_err());
    assert_eq!((texts(&app), app.history_pending()), (vec!["pie"], false));
}

#[test]
fn a_result_without_the_chosen_row_blocks_the_next_key() {
    let mut app = app(vec![clip("pie A", 2), clip("pie B", 1)]);
    type_query(&mut app, "pie");
    app.anchor_history_cursor();
    let request = asked_search(&mut app);
    app.finish_search(&request, Ok((vec![clip("pie C", 0)], HitOffsets::new()))).unwrap();
    assert!(app.history_selection_lost);
}

#[test]
fn leaving_the_bin_cancels_its_read() {
    let mut app = app(Vec::new());
    app.category = CategoryTab::Trash;
    app.refresh_trash();
    let Some(Work::Trash(request)) = app.work.pop() else { panic!("a read of the Bin") };
    app.category = CategoryTab::All;
    app.refresh_trash();
    app.finish_trash(&request, Ok(vec![clip("deleted", 1)]));
    assert!(matches!(app.trash_load, Load::Idle) && app.trashed_items.is_empty());
}
