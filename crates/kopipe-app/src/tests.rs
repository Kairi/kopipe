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

const PASTE: PasteStrategy = PasteStrategy::Auto;

fn picked_texts(app: &AppState) -> Vec<String> {
    app.selection().iter().map(|row| row.title(i18n::L10n(kopipe_core::UiLanguage::En))).collect()
}

#[test]
fn the_cursor_goes_around_and_follows_the_direction_on_the_screen() {
    let mut app = app(vec![clip("a", 3), clip("b", 2), clip("c", 1)]);
    app.move_selection(-1, false);
    assert_eq!((app.selected_idx, app.scroll.take()), (2, Some(2)));
    app.move_selection(1, false);
    assert_eq!(app.selected_idx, 0);
    app.layout_direction = PopupLayoutDirection::BottomToTop;
    app.move_selection(-1, false);
    assert_eq!(app.selected_idx, 1, "up goes to older rows if the newest is at the bottom");
}

#[test]
fn going_past_the_newest_copy_brings_out_the_saved_ones_only_in_the_simple_window() {
    let later = HistoryItem { paste_later: true, ..clip("later", 1) };
    let favorite = HistoryItem { pinned: true, ..clip("favorite", 2) };
    let mut app = app(vec![clip("newest", 9), later, favorite]);
    app.move_selection(-1, false);
    assert!(!app.saved_above);
    app.selected_idx = 0;
    app.move_selection(-1, true);
    assert_eq!(texts(&app), ["favorite", "later", "newest"]);
    assert_eq!(app.selected_idx, 1);
}

#[test]
fn a_selection_keeps_its_order_and_hides_on_a_tab_that_cannot_show_it() {
    let mut app = app(vec![clip("a", 3), clip("b", 2), clip("c", 1)]);
    app.selected_idx = 2;
    app.select_through(1);
    assert_eq!(picked_texts(&app), ["c", "b"]);
    app.extend_selection(false);
    assert_eq!(picked_texts(&app), ["c", "b", "a"]);
    app.extend_selection(true);
    assert_eq!(picked_texts(&app), ["c", "b"], "going back takes the last row out");
    assert_eq!(app.selected_text().as_deref(), Some("c\nb"));

    app.category = CategoryTab::Snippets;
    assert!(app.selection().is_empty());
    app.category = CategoryTab::Text;
    assert_eq!(picked_texts(&app), ["c", "b"]);
}

#[test]
fn enter_waits_for_the_best_match_and_then_takes_it() {
    let mut app = app(vec![clip("pie recipe", 1)]);
    type_query(&mut app, "pie");
    assert_eq!(app.enter(PASTE, true), Enter::Nothing);
    assert!(app.take_pending_paste(std::time::Instant::now()).is_none(), "the search still runs");
    let request = asked_search(&mut app);
    app.finish_search(&request, Ok((vec![clip("pie", 0)], HitOffsets::new()))).unwrap();
    assert!(matches!(app.take_pending_paste(std::time::Instant::now()), Some(OnMatch::Paste(PASTE))));
    assert_eq!(app.enter(PASTE, true), Enter::Row(0));
}

#[test]
fn a_waiting_enter_is_dropped_when_it_is_old_or_the_search_changed() {
    let wait = |change: &dyn Fn(&mut AppState), seconds| {
        let mut app = app(vec![clip("pie", 1)]);
        type_query(&mut app, "pie");
        app.enter(PASTE, true);
        let request = asked_search(&mut app);
        app.finish_search(&request, Ok((vec![clip("pie", 0)], HitOffsets::new()))).unwrap();
        change(&mut app);
        app.take_pending_paste(std::time::Instant::now() + std::time::Duration::from_secs(seconds)).is_some()
    };
    assert!(wait(&|_| {}, 0));
    assert!(!wait(&|_| {}, 1));
    assert!(!wait(&|app| app.scope = SearchScope::CurrentApp, 0));
    assert!(!wait(&|app| app.selected_idx = 1, 0));
}

#[test]
fn selecting_before_the_match_arrives_counts_the_rows_and_holds_enter_back() {
    let mut app = app(vec![clip("pie A", 2), clip("pie B", 1)]);
    type_query(&mut app, "pie");
    app.select_current();
    app.select_current();
    assert_eq!(app.enter(PASTE, true), Enter::Nothing);
    let request = asked_search(&mut app);
    let rows = vec![clip("pie A", 2), clip("pie B", 1)];
    app.finish_search(&request, Ok((rows, HitOffsets::new()))).unwrap();
    let Some(OnMatch::Select { rows: 2, then_paste: Some(PASTE) }) = app.take_pending_paste(std::time::Instant::now())
    else {
        panic!("two rows, then paste")
    };
}

#[test]
fn enter_pastes_neither_a_lost_row_nor_a_mix_that_one_copy_cannot_hold() {
    let image = HistoryItem { kind: ContentKind::Image, text_content: None, ..clip("", 2) };
    let mut app = app(vec![image, clip("text", 1)]);
    app.history_selection_lost = true;
    assert_eq!(app.enter(PASTE, true), Enter::Nothing);
    app.toggle_row(0);
    app.toggle_row(1);
    assert_eq!(app.enter(PASTE, true), Enter::Selection);
    assert_eq!(app.enter(PASTE, false), Enter::Row(1), "the reader shows one row");
    assert!(matches!(
        app.paste_selection(PasteStrategy::CopyOnly),
        Paste::Blocked(SelectionProblem::Mixed)
    ));
}

#[test]
fn steps_during_startup_are_remembered() {
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All, PopupLayoutDirection::default());
    app.cycle_rows(1);
    app.cycle_rows(1);
    assert_eq!((app.steps_before_load, app.one_hand_paste_armed), (2, true));
}
