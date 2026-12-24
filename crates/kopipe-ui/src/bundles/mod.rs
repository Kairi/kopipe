mod actions;
mod help;
mod images;
mod related;
mod view;

use crate::{CategoryTab, CreateBundle, KopipeWindow, OpenBundles, RightPaneMode, i18n::L10n};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use kopipe_core::{BundleDraft, BundleSummary, KopipeConfig, SharedBundle, ThemePalette};
use kopipe_platform::ShellHistoryEntry;
use kopipe_store::Store;
use related::{Catalog, SecretLocations, Skipped, Source};
use std::sync::Arc;

pub(super) use actions::bind_keys;

impl KopipeWindow {
    fn selected_sources(&self) -> Vec<Source> {
        if self.category.is_active_history() && !self.picked_history.is_empty() {
            return self.picked_history.iter().map(Source::history).collect();
        }
        if self.category.is_active_history() && self.history_selection_lost {
            return Vec::new();
        }
        let indices = if self.multi_selected.is_empty() {
            std::slice::from_ref(&self.selected_idx)
        } else {
            &self.multi_selected
        };
        match self.category {
            CategoryTab::Secrets | CategoryTab::Trash | CategoryTab::Files | CategoryTab::Snippets => vec![],
            CategoryTab::Shell => {
                let rows = self.visible_shell_history();
                indices.iter().filter_map(|&i| rows.get(i).map(|e| Source::Command((*e).clone()))).collect()
            }
            CategoryTab::Timeline => {
                let rows = self.visible_timeline();
                indices.iter().filter_map(|&i| {
                    let row = rows.get(i)?;
                    if let Some(index) = row.history_idx {
                        self.items.get(index).map(Source::history)
                    } else {
                        Some(Source::Command(ShellHistoryEntry {
                            shell: row.origin.clone(), command: row.text.clone(), cwd: None,
                            timestamp_ms: Some(row.timestamp_ms), frequency: 1,
                        }))
                    }
                }).collect()
            }
            _ => {
                let rows = self.visible_history();
                indices.iter().filter_map(|&i| rows.get(i).map(|item| Source::history(item))).collect()
            }
        }
    }

    pub(super) fn create_bundle_action(&mut self, _: &CreateBundle, window: &mut Window, cx: &mut Context<Self>) {
        let sources = self.selected_sources();
        if sources.is_empty() {
            self.show_toast(self.l10n().pick("Select a clipboard item or command", "履歴かコマンドを選んでください", "请选择剪贴板内容或命令", "클립보드 항목이나 명령어를 선택하세요"), cx);
            return;
        }
        self.show_bundles(Some(sources), window, cx);
    }

    pub(super) fn open_bundles(&mut self, _: &OpenBundles, window: &mut Window, cx: &mut Context<Self>) {
        self.show_bundles(None, window, cx);
    }

    fn show_bundles(&mut self, sources: Option<Vec<Source>>, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) || self.settings_open
            || self.pending_approval.is_some() || self.command_palette.is_some()
            || self.reader_view.is_some() || self.image_lightbox.is_some()
        {
            return;
        }
        self.cancel_ctrl_hold(cx);
        self.one_hand_paste_armed = false;
        self.keybind_overlay_open = false;
        self.keybind_overlay_pinned = false;
        self.search_help_open = false;
        let parent = cx.weak_entity();
        self.bundle_view = Some(cx.new(|cx| BundleView::new(self, parent, sources, window, cx)));
        cx.notify();
    }
}

enum Screen {
    Library,
    Edit,
    Pick,
    Review(Arc<BundleDraft>),
    Shared(SharedBundle),
    Confirm { action: Confirmation, library: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Discard,
    Delete,
    Revoke,
}

enum ReviewCheck {
    Scanning { _task: Task<()> },
    Ready(Arc<SecretLocations>),
}

struct Fields {
    name: Entity<InputState>,
    tried: Entity<TextareaState>,
    next: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}

impl Fields {
    fn new(draft: &BundleDraft, t: L10n, window: &mut Window, cx: &mut Context<BundleView>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone())
            .placeholder(t.pick("Name this task", "作業名を付ける", "为任务命名", "작업 이름 입력")));
        let tried = cx.new(|cx| TextareaState::new(window, cx).default_value(draft.tried.clone())
            .placeholder(t.pick("What worked? What didn't?", "試したことや分かったこと", "做了什么？结果如何？", "시도한 일과 그 결과")));
        let next = cx.new(|cx| TextareaState::new(window, cx).default_value(draft.next.clone())
            .placeholder(t.pick("Where will you start next time?", "次はどこから始める？", "下次从哪里开始？", "다음에 어디서 시작할까요?")));
        let subscriptions = vec![
            cx.subscribe(&name, |this, _, event: &InputEvent, cx| this.field_changed(event, cx)),
            cx.subscribe(&tried, |this, _, event: &InputEvent, cx| this.field_changed(event, cx)),
            cx.subscribe(&next, |this, _, event: &InputEvent, cx| this.field_changed(event, cx)),
        ];
        Self { name, tried, next, _subscriptions: subscriptions }
    }
}

pub(super) struct BundleView {
    owner: WeakEntity<KopipeWindow>,
    palette: ThemePalette,
    config: KopipeConfig,
    t: L10n,
    focus: FocusHandle,
    screen: Screen,
    from_library: bool,
    draft: BundleDraft,
    fields: Fields,
    entries_changed: bool,
    skipped: Skipped,
    review_check: Option<ReviewCheck>,
    selected: usize,
    materials_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    review_scroll: ScrollHandle,
    images: images::Images,
    search: Entity<InputState>,
    _search_sub: Subscription,
    library_query: SharedString,
    results_query: SharedString,
    library: Vec<BundleSummary>,
    catalog: Option<Arc<Catalog>>,
    catalog_failed: bool,
    matches: Vec<usize>,
    last_added: Option<usize>,
    matches_added: bool,
    cursor: Option<usize>,
    results_generation: Arc<()>,
    pending_choice: Option<[Subscription; 4]>,
    results_scroll: UniformListScrollHandle,
    lookup: Option<Task<()>>,
    collection: Option<Task<()>>,
    preparing: bool,
    busy: bool,
    error: Option<&'static str>,
    notice: Option<&'static str>,
}

impl BundleView {
    fn new(owner: &KopipeWindow, parent: WeakEntity<KopipeWindow>, sources: Option<Vec<Source>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = owner.l10n();
        let search = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sync_query(cx);
            }
        });
        let draft = BundleDraft::new(String::new());
        let mut this = Self {
            owner: parent,
            palette: owner.palette.clone(),
            config: owner.config.clone(),
            t,
            focus: cx.focus_handle(),
            screen: Screen::Edit,
            from_library: sources.is_none(),
            fields: Fields::new(&draft, t, window, cx),
            draft,
            entries_changed: false,
            skipped: Skipped::default(),
            review_check: None,
            selected: 0,
            materials_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            review_scroll: ScrollHandle::new(),
            images: images::Images::default(),
            search,
            _search_sub: sub,
            library_query: SharedString::default(),
            results_query: SharedString::default(),
            library: Vec::new(),
            catalog: None,
            catalog_failed: false,
            matches: Vec::new(),
            last_added: None,
            matches_added: false,
            cursor: None,
            results_generation: Arc::new(()),
            pending_choice: None,
            results_scroll: UniformListScrollHandle::new(),
            lookup: None,
            collection: None,
            preparing: false,
            busy: false,
            error: None,
            notice: None,
        };
        if let Some(sources) = sources {
            window.focus(&this.fields.name.focus_handle(cx), cx);
            this.prepare_selection(sources, owner.blobs_dir.clone(), cx);
        } else {
            this.open_search(Screen::Library, window, cx);
        }
        this
    }

    fn prepare_selection(&mut self, sources: Vec<Source>, blobs: std::path::PathBuf, cx: &mut Context<Self>) {
        self.preparing = true;
        let config = self.config.clone();
        cx.spawn(async move |this, cx| {
            let ((entries, skipped), sources, config, blobs) = cx.background_executor().spawn(async move {
                (related::prepare_selection(&sources, &config, &blobs), sources, config, blobs)
            }).await;
            let _ = this.update(cx, |this, cx| {
                if config.privacy != this.config.privacy || config.features.shell_history != this.config.features.shell_history {
                    this.prepare_selection(sources, blobs, cx);
                    return;
                }
                this.preparing = false;
                this.draft.entries = entries;
                this.skipped = skipped;
                this.load_catalog(cx);
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn approval_denied(&mut self, cx: &mut Context<Self>) {
        self.pending_choice = None;
        self.notice = Some(self.t.pick(
            "A vault request was denied while this bundle was open.",
            "バンドルを開いているため、保管庫へのアクセス要求を拒否しました",
            "此上下文包打开期间，已拒绝一次保密库访问请求。",
            "번들을 열어 둔 동안 보관함 접근 요청을 거부했습니다.",
        ));
        cx.notify();
    }

    fn field_changed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.notice = None;
            cx.notify();
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.entries_changed || self.fields.name.read(cx).value().as_ref() != self.draft.name
            || self.fields.tried.read(cx).value().as_ref() != self.draft.tried
            || self.fields.next.read(cx).value().as_ref() != self.draft.next
    }

    fn snapshot(&self, cx: &App) -> BundleDraft {
        let mut draft = self.draft.clone();
        draft.name = self.fields.name.read(cx).value().to_string();
        if draft.name.trim().is_empty() {
            draft.name = self.t.pick("Untitled bundle", "無題のバンドル", "未命名上下文包", "제목 없는 번들").to_owned();
        }
        draft.tried = self.fields.tried.read(cx).value().to_string();
        draft.next = self.fields.next.read(cx).value().to_string();
        draft
    }

    pub(super) fn reload_config(&mut self, owner: &KopipeWindow, cx: &mut Context<Self>) {
        self.pending_choice = None;
        let cfg = &owner.config;
        let privacy_changed = self.config.privacy != cfg.privacy;
        let refresh = privacy_changed
            || self.config.features.shell_history != cfg.features.shell_history
            || self.config.sources.shell_history_limit != cfg.sources.shell_history_limit
            || self.config.features.romaji_search != cfg.features.romaji_search;
        self.config = cfg.clone();
        self.palette = owner.palette.clone();
        self.t = owner.l10n();
        if privacy_changed && let Screen::Review(draft) = &self.screen {
            self.check_review(draft.clone(), cx);
        }
        if refresh && !self.preparing && !matches!(self.screen, Screen::Library | Screen::Confirm { library: true, .. }) {
            let restore = if matches!(self.screen, Screen::Pick) {
                self.cursor.take()
                    .and_then(|i| self.matches.get(i))
                    .and_then(|&i| self.catalog.as_ref()?.choices.get(i))
                    .map(|c| c.source.clone())
            } else { None };
            self.lookup = None;
            self.catalog = None;
            self.collect_sources(self.shell_snapshot(owner), restore, cx);
        }
        cx.notify();
    }

    fn shell_snapshot(&self, owner: &KopipeWindow) -> Option<Vec<ShellHistoryEntry>> {
        (self.catalog.is_none() && self.config.features.shell_history && owner.shell_loaded)
            .then(|| owner.shell_history.clone())
    }

    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let shell = self.owner.upgrade().and_then(|parent| self.shell_snapshot(parent.read(cx)));
        self.collect_sources(shell, None, cx);
    }

    fn invalidate_result_actions(&mut self) {
        self.results_generation = Arc::new(());
    }

    fn collect_sources(&mut self, shell: Option<Vec<ShellHistoryEntry>>, restore: Option<Source>, cx: &mut Context<Self>) {
        let previous = self.catalog.take();
        self.invalidate_result_actions();
        self.matches.clear();
        self.catalog_failed = false;
        let config = self.config.clone();
        let entries = self.draft.entries.clone();
        self.collection = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                if let Some(catalog) = previous {
                    return Ok(Arc::new(catalog.rerank(&entries)));
                }
                Catalog::load(shell.unwrap_or_else(|| crate::backend::load_shell_history(&config)), &config, &entries)
                    .map(Arc::new)
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.catalog_failed = result.is_err();
                this.catalog = result.ok();
                if matches!(this.screen, Screen::Pick) {
                    this.run_search(restore, cx);
                }
                cx.notify();
            });
        }));
    }

    fn open_search(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        let (placeholder, query) = match screen {
            Screen::Library => (self.t.pick("Search names, notes and contents", "作業名・メモ・資料の内容で検索", "搜索名称、笔记和内容", "이름, 메모, 내용 검색"), self.library_query.clone()),
            _ => (self.t.pick("Search clipboard history and commands", "履歴とコマンドから検索", "搜索剪贴板历史和命令", "기록과 명령어 검색"), SharedString::default()),
        };
        self.search.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(query, window, cx);
        });
        self.screen = screen;
        self.last_added = None;
        window.focus(&self.search.focus_handle(cx), cx);
        self.search_results(cx);
    }

    // Enter can arrive before the input's queued Change events are delivered.
    fn sync_query(&mut self, cx: &mut Context<Self>) {
        if self.search.read(cx).value() != self.results_query {
            self.search_results(cx);
        }
    }

    fn search_results(&mut self, cx: &mut Context<Self>) {
        self.pending_choice = None;
        self.results_query = self.search.read(cx).value();
        self.invalidate_result_actions();
        self.cursor = Some(0);
        self.run_search(None, cx);
    }

    fn searching(&self) -> bool {
        self.lookup.is_some() || matches!(self.screen, Screen::Pick) && self.catalog.is_none() && !self.catalog_failed
    }

    // Catalog arrival continues the current query, including any queued Enter.
    fn run_search(&mut self, restore: Option<Source>, cx: &mut Context<Self>) {
        let query = self.results_query.clone();
        let romaji = self.config.features.romaji_search;
        self.lookup = None;
        self.error = None;
        self.notice = None;
        self.matches_added = false;
        self.results_scroll = UniformListScrollHandle::new();
        self.lookup = match self.screen {
            Screen::Library => {
                self.library_query = query.clone();
                self.library.clear();
                Some(cx.spawn(async move |this, cx| {
                    let result = cx.background_executor().spawn(async move {
                        Store::open_default()?.find_bundles(&query, romaji)
                    }).await;
                    let _ = this.update(cx, |this, cx| {
                        this.lookup = None;
                        match result {
                            Ok(rows) => this.library = rows,
                            Err(_) => this.error = Some(this.t.pick("Couldn't load saved bundles", "保存したバンドルを読み込めません", "无法读取已保存的上下文包", "저장된 번들을 읽지 못했습니다")),
                        }
                        cx.notify();
                    });
                }))
            }
            Screen::Pick => {
                self.matches.clear();
                let generation = Arc::downgrade(&self.results_generation);
                self.catalog.clone().map(|catalog| cx.spawn(async move |this, cx| {
                    let (rows, index) = cx.background_executor().spawn(async move {
                        let rows = catalog.filter(&query, romaji, || generation.strong_count() == 0);
                        let index = restore.and_then(|selected| rows.iter()
                            .position(|&i| selected.same_item(&catalog.choices[i].source)));
                        (rows, index)
                    }).await;
                    let _ = this.update(cx, |this, cx| {
                        this.lookup = None;
                        this.matches = rows;
                        if this.cursor.is_some() {
                            this.next_unadded(0);
                        } else if let Some(i) = index {
                            this.cursor = Some(i);
                            this.results_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                        }
                        cx.notify();
                    });
                }))
            }
            _ => None,
        };
        cx.notify();
    }
}

impl BundleView {
    pub(super) fn allow_popup_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.pending_choice = None;
        if self.busy || self.preparing || matches!(self.screen, Screen::Review(_) | Screen::Confirm { .. }) {
            return false;
        }
        if !matches!(self.screen, Screen::Library) && self.dirty(cx) {
            self.ask(Confirmation::Discard, window, cx);
            return false;
        }
        true
    }
}
