use super::*;
use crate::testing::sample_history_item;

fn clip(text: &str, used: i64) -> HistoryItem {
    HistoryItem { last_used_at_ms: used, ..sample_history_item(text, kopipe_core::classify_text(text)) }
}

fn app(items: Vec<HistoryItem>) -> AppState {
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All);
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
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All);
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
fn the_cursor_goes_around_top_to_bottom() {
    let mut app = app(vec![clip("a", 3), clip("b", 2), clip("c", 1)]);
    app.move_selection(-1, false);
    assert_eq!((app.selected_idx, app.scroll.take()), (2, Some(2)));
    app.move_selection(1, false);
    assert_eq!(app.selected_idx, 0);
    app.move_selection(1, false);
    assert_eq!(app.selected_idx, 1);
}

#[test]
fn a_page_stops_at_the_ends() {
    let mut app = app((0..25).map(|i| clip(&format!("row {i}"), 100 - i)).collect());
    app.move_page(10);
    app.move_page(10);
    assert_eq!(app.selected_idx, 20);
    app.move_page(10);
    assert_eq!((app.selected_idx, app.scroll.take()), (24, Some(24)));
    app.move_page(-10);
    assert_eq!(app.selected_idx, 14);
    app.move_page(-20);
    assert_eq!(app.selected_idx, 0);
    app.items.clear();
    app.move_page(-10);
    assert_eq!(app.selected_idx, 0);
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
fn joins_only_text_and_resets_after_deselecting_or_deleting_the_last_pick() {
    let mut app = app(vec![clip("first", 3), clip("second", 2), HistoryItem { kind: ContentKind::Image, ..clip("img", 1) }]);
    app.select_through(1);
    assert!(app.can_join_text());
    app.join_mode = MultiJoinMode::Comma;
    assert_eq!(app.selected_text().as_deref(), Some("first, second"));
    app.toggle_row(2);
    assert!(!app.can_join_text());
    assert!(app.selected_text().is_none());
    assert!(matches!(app.selection_steps().first(), Some(kopipe_core::PasteStep::Text { text }) if text == "first\nsecond"));
    app.toggle_row(2);
    app.toggle_row(1);
    app.toggle_row(0);
    assert_eq!(app.join_mode, MultiJoinMode::Newline);
    app.select_through(1);
    app.join_mode = MultiJoinMode::Space;
    app.drop_picks(&[app.items[0].id, app.items[1].id]);
    assert_eq!(app.join_mode, MultiJoinMode::Newline);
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
    let mut app = AppState::new(KopipeConfig::default(), None, None, CategoryTab::All);
    app.cycle_rows(1);
    app.cycle_rows(1);
    assert_eq!((app.steps_before_load, app.one_hand_paste_armed), (2, true));
}

#[test]
fn tabs_go_around_and_leave_nothing_waiting() {
    let mut app = app(vec![clip("a", 2), clip("b", 1)]);
    let tabs = app.visible_tabs();
    app.move_cursor(1);
    app.step_tab(false);
    assert_eq!((app.category, app.selected_idx), (*tabs.last().unwrap(), 0));
    app.step_tab(true);
    assert_eq!(app.category, tabs[0]);
}

#[test]
fn going_back_to_history_stays_on_the_same_copy() {
    let link = clip("https://example.com", 1);
    let mut app = app(vec![clip("newest", 2), link.clone()]);
    app.show_tab(CategoryTab::Links);
    app.show_history();
    assert_eq!((app.category, app.history_cursor()), (CategoryTab::All, Some(link.id)));
}

#[test]
fn new_settings_leave_a_tab_that_they_hide() {
    let mut app = app(vec![clip("a", 1)]);
    app.show_tab(CategoryTab::Colors);
    let mut config = app.config.clone();
    config.ui.tabs = vec!["pinned".into(), "all".into()];
    app.apply_config(config);
    assert_eq!(app.category, app.visible_tabs()[0]);
    assert_ne!(app.category, CategoryTab::Colors);
}

#[test]
fn filters_change_only_their_own_part_of_the_query() {
    let mut app = app(Vec::new());
    app.set_query("cargo dir:old".into());
    app.set_query(app.query_in_dir(Some("/srv/my project")));
    assert_eq!(app.query, "dir:myproject cargo");
    app.set_query(app.query_with_filter("after:24h"));
    assert_eq!(app.query_with_filter("AFTER:24h"), app.query, "a filter is added once");
    assert_eq!(app.active_search_filter_tokens(), ["dir:myproject", "after:24h"]);
    assert_eq!(app.query_without_filter("after:24h"), "dir:myproject cargo");
}

#[test]
fn a_changed_form_asks_once_before_it_closes() {
    let mut app = app(vec![clip("a", 1)]);
    app.enter(PASTE, true);
    app.open_draft(CategoryTab::All, Draft::new(DraftKind::Text, vec!["typed".into()]));
    let changed = |app: &AppState, now: &str| app.draft.as_ref().unwrap().changed(&[now.to_string()]);
    assert!(!changed(&app, "typed"));
    assert!(!app.must_ask(Destination::Close, false));
    assert!(changed(&app, "typed more"));
    assert!(app.must_ask(Destination::Tab(CategoryTab::Links), true));
    assert!(app.must_ask(Destination::Close, true));
    assert_eq!(app.leaving, Some(Destination::Tab(CategoryTab::Links)), "the first question stays");
    app.close_draft();
    assert!(app.draft.is_none() && app.leaving.is_none());
}

#[test]
fn saved_text_shows_even_if_the_scope_hid_it() {
    let _env = testing::TempKopipeEnv::new("app-save-text");
    let mut app = app(vec![clip("older", 1)]);
    app.target_window = Some(WindowContext { address: None, app_class: "firefox".into(), title: String::new() });
    app.show_scope(SearchScope::CurrentApp);
    app.show_tab(CategoryTab::Prompts);
    let row = app.save_text("Check the release".into()).ok().unwrap();
    assert_eq!((row, app.scope), (Some(0), SearchScope::Global));
    assert_eq!(texts(&app), ["Check the release"]);
    assert!(matches!(app.save_text("  ".into()), Err(backend::HistorySaveError::Empty)));
}

#[test]
fn an_edit_never_overwrites_a_newer_one() {
    let _env = testing::TempKopipeEnv::new("app-save-edit");
    let store = kopipe_store::Store::open_default().unwrap();
    let item = store.record_manual_text("kopipe-ui", "first".into()).unwrap().0;
    let mut app = app(vec![item.clone()]);
    let kind = DraftKind::Clip { id: item.id, saved_hash: item.content_hash.clone() };
    app.open_draft(CategoryTab::Later, Draft::new(kind, vec!["first".into()]));
    assert!(app.save_edit("second".into()).is_ok());
    assert!(!app.draft.as_ref().unwrap().changed(&["second".to_string()]), "the saved text needs no question");
    assert_eq!(texts(&app), ["second"]);
    store.update_history_text(item.id, "elsewhere".into()).unwrap();
    assert!(matches!(app.save_edit("third".into()), Err(backend::HistorySaveError::Changed)));
    assert_eq!(texts(&app), ["second"]);
}

#[test]
fn a_snippet_needs_a_title_and_a_text_and_shows_after_the_save() {
    let _env = testing::TempKopipeEnv::new("app-save-snippet");
    let mut app = app(Vec::new());
    assert_eq!(app.save_snippet("", " ", "text", None), Err(Missing::Title));
    assert_eq!(app.save_snippet("", "Greeting", "\n", None), Err(Missing::Body));
    assert_eq!(app.save_snippet("Work", "Greeting", "Hello", None), Ok(Some(Some(0))));
    let work = app.snippets.folders[0].id;
    app.show_folder(FolderFilter::Folder(work));
    assert_eq!(app.save_snippet("", "Unfiled", "Bye", None), Ok(Some(Some(0))));
    assert_eq!((app.folder_filter, app.visible_len()), (FolderFilter::All, 2), "a hidden folder would hide it");
    app.step_folder(1);
    assert_eq!(app.folder_filter(), FolderFilter::Folder(work));
    assert!(app.edit_folders(FolderEdit::Delete { id: work }));
    assert_eq!((app.folder_filter(), app.visible_len()), (FolderFilter::All, 2), "the snippets stay");
}

#[test]
fn snippet_shortcuts_rank_before_body_and_semicolon_limits_to_prefixes() {
    let _env = testing::TempKopipeEnv::new("snippet-keywords");
    let mut app = app(Vec::new());
    for (title, keyword) in [("Exact", " ;Sig "), ("Prefix", "Signature"), ("Other", "asig"), ("Body", " ; ")] {
        app.save_snippet("Work", title, ";sig", Some(keyword.into())).unwrap();
    }
    assert!(app.visible_snippets()[0].shortcut_keyword.is_none());
    let titles = |app: &AppState| app.visible_snippets().iter().map(|s| s.title.clone()).collect::<Vec<_>>();
    app.set_query("sIG".into());
    let rows = titles(&app);
    assert_eq!(&rows[..2], ["Exact", "Prefix"]);
    assert_eq!(rows.len(), 4);
    app.set_query(";SIG".into());
    assert_eq!(titles(&app), ["Exact", "Prefix"]);
    let id = app.visible_snippets()[0].id;
    assert_eq!(app.visible_snippets()[0].shortcut_keyword.as_deref(), Some("Sig"));
    app.open_draft(CategoryTab::Snippets, Draft::new(DraftKind::Snippet { id: Some(id) }, vec![]));
    assert_eq!(app.save_snippet("Work", "Edit", "x", Some("  ".into())), Ok(Some(None)));
    assert_eq!(titles(&app), ["Prefix"]);
    app.set_query(String::new());
    assert_eq!(app.visible_snippets().len(), 4);
    assert_eq!(app.visible_snippets()[0].id, id);
    assert!(app.visible_snippets()[0].shortcut_keyword.is_none());
}

#[test]
fn undo_brings_back_a_deleted_copy_and_keeps_the_cursor() {
    let _env = testing::TempKopipeEnv::new("app-trash");
    let store = kopipe_store::Store::open_default().unwrap();
    let items: Vec<_> =
        ["a", "b", "c"].map(|text| store.record_manual_text("agent:prompt", text.into()).unwrap().0).into();
    let mut app = app(items);
    app.show_tab(CategoryTab::Prompts);
    assert_eq!(app.visible_len(), 3);
    app.move_cursor(2);
    let cursor = app.history_cursor();
    let first = Picked::from(Row::Clip(app.visible_history()[0]));
    let ids = app.move_to_trash(&[first]);
    assert_eq!((ids.len(), app.visible_len(), app.selected_idx, app.history_cursor()), (1, 2, 1, cursor));
    assert_eq!(app.restore_trashed(ids.clone()), (1, 1));
    assert_eq!((app.visible_len(), app.history_cursor()), (3, cursor));
    assert_eq!(app.restore_trashed(ids), (0, 0), "a second undo has nothing left");
}
