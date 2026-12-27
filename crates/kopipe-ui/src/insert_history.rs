use super::*;
use gpui_kit::base::TestSupportExt as _;
use std::sync::Arc;

pub(super) struct Picker {
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
    query: Option<SharedString>,
    pending: Option<Arc<()>>,
    pub(super) insert_when_ready: bool,
    failed: bool,
    rows: Vec<HistoryItem>,
    hits: kopipe_app::HitOffsets,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Picker {
    fn typed(&self, window: &mut Window, cx: &mut App) -> SharedString {
        search_text(&self.input, self.query.as_deref().unwrap_or_default(), window, cx)
    }

    pub(super) fn preview(&self, item: &HistoryItem) -> String {
        let offset = self.hits.get(&item.id).copied().unwrap_or_default();
        kopipe_app::excerpt(&kopipe_app::display_text(item), offset, 80, 4000)
    }
}

impl RightPaneMode {
    pub(super) fn text_editor(&self) -> Option<&Entity<TextareaState>> {
        match self {
            Self::InlineTextEdit { editor, .. } => Some(editor),
            Self::NewHistoryForm { body_input, .. } | Self::NewSnippetForm { body_input, .. } => {
                Some(body_input)
            }
            _ => None,
        }
    }
}

pub(super) fn bind_keys(cx: &mut App) {
    let picker = Some("KopipeInsert > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-i", InsertFromHistory, Some("KopipeEditor > Input")),
        KeyBinding::new("ctrl-shift-i", InsertFromHistory, Some("KopipeSnippetForm > Input")),
        KeyBinding::new("escape", Quit, picker),
        KeyBinding::new("ctrl-shift-i", Quit, picker),
        KeyBinding::new("up", SelectPrev, picker),
        KeyBinding::new("ctrl-p", SelectPrev, picker),
        KeyBinding::new("down", SelectNext, picker),
        KeyBinding::new("ctrl-n", SelectNext, picker),
        KeyBinding::new("pageup", PageUp, picker),
        KeyBinding::new("pagedown", PageDown, picker),
        KeyBinding::new("enter", PasteSelected, picker),
    ]);
}

impl KopipeWindow {
    pub(super) fn insert_button(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.l10n();
        let label = if compact { t.pick("Insert", "挿入", "插入", "삽입") } else { t.insert_history() };
        chrome::button(
            "insert-history",
            icons::HISTORY,
            label,
            (!compact).then_some("Ctrl+Shift+I"),
            chrome::ButtonTone::Secondary,
            &self.palette,
        )
        .tooltip(make_tooltip(t.insert_history()))
        .on_click(cx.listener(|this, _, w, cx| this.open_insert(w, cx)))
        .text_xs()
        .test_support()
        .into_any_element()
    }

    pub(super) fn open_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_mode.text_editor().is_none() {
            return;
        }
        self.cancel_ctrl_hold(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(self.l10n().search_placeholder()));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_insert(w, cx);
            }
        });
        let composing = follow_composing(&input, window, cx, Self::search_insert);
        window.focus(&input.focus_handle(cx), cx);
        self.insert_picker = Some(Picker {
            input,
            _subscription: Subscription::join(subscription, composing),
            query: None,
            pending: None,
            insert_when_ready: false,
            failed: false,
            rows: Vec::new(),
            hits: HashMap::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        });
        self.search_insert(window, cx);
    }

    fn search_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.insert_picker else { return };
        let query = picker.typed(window, cx);
        if picker.query.as_ref() == Some(&query) {
            return;
        }
        picker.query = Some(query.clone());
        picker.selected = 0;
        picker.insert_when_ready = false;
        picker.failed = false;
        picker.rows.clear();
        picker.hits.clear();
        picker.scroll = UniformListScrollHandle::new();
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        picker.pending = Some(token);
        let romaji = self.app.config.features.romaji_search;
        let editing = match &self.app.draft {
            Some(Draft { kind: DraftKind::Clip { id, .. }, .. }) => Some(*id),
            _ => None,
        };
        cx.spawn_in(window, async move |this, cx| {
            let scan = request.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (mut rows, hits) = kopipe_app::search(&query, romaji, || scan.strong_count() == 0)?;
                    rows.retain(|row| {
                        Some(row.id) != editing
                            && row.kind != ContentKind::Image
                            && row.text_content.as_ref().is_some_and(|s| !s.is_empty())
                    });
                    Ok::<_, anyhow::Error>((rows, hits))
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(picker) = &mut this.insert_picker else { return };
                if request.strong_count() == 0 {
                    return;
                }
                picker.pending = None;
                picker.failed = result.is_err();
                (picker.rows, picker.hits) = result.unwrap_or_default();
                if std::mem::take(&mut picker.insert_when_ready)
                    && w.is_window_active()
                    && picker.input.focus_handle(cx).is_focused(w)
                    && picker.query.as_ref() == Some(&picker.typed(w, cx))
                {
                    this.insert_selected(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn move_insert(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.insert_picker else { return };
        picker.insert_when_ready = false;
        let next = picker.selected.saturating_add_signed(delta);
        if next < picker.rows.len() {
            picker.selected = next;
            picker.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn insert_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An immediate Enter can precede the queued input change.
        self.search_insert(window, cx);
        let Some(picker) = &mut self.insert_picker else { return };
        if picker.pending.is_some() {
            picker.insert_when_ready = true;
            return;
        }
        let Some(row) = picker.rows.get(picker.selected) else { return };
        let text = kopipe_app::display_text(row).into_owned();
        self.finish_insert(Some(text), window, cx);
    }

    fn finish_insert(&mut self, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_picker = None;
        if let Some(editor) = self.right_mode.text_editor() {
            window.focus(&editor.focus_handle(cx), cx);
            if let Some(text) = text {
                editor.update(cx, |input, cx| input.replace(text, window, cx));
            }
        }
        cx.notify();
    }

    fn insert_row(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.insert_picker.as_ref()?;
        let item = picker.rows.get(index)?;
        let id = item.id;
        let p = &self.palette;
        let active = picker.selected == index;
        let query = picker.query.as_deref().unwrap_or_default();
        let title = kopipe_app::row_title(item, picker.hits.get(&id).copied(), self.l10n());
        let title =
            highlight::styled_text_with_romaji(title, false, query, p, self.app.config.features.romaji_search);
        let hover = hex_alpha(p.selection_bg, 0.45);
        Some(
            div()
                .id(("insert-row", index))
                .test_support()
                .v_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_1()
                .cursor_pointer()
                .rounded_md()
                .border_l_2()
                .border_color(if active { rgb(p.accent) } else { rgba(0) })
                .overflow_hidden()
                .when(active, |el| el.bg(self.selection_alpha()).text_color(rgb(p.selection_fg)))
                .when(!active, |el| el.hover(move |el| el.bg(hover)))
                .child(div().text_sm().truncate().when(active, |el| el.font_weight(FontWeight::SEMIBOLD)).child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(if active { p.accent } else { p.muted }))
                        .truncate()
                        .child(kopipe_app::row_metadata(item, self.l10n())),
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(picker) = &mut this.insert_picker
                        && picker.rows.get(index).is_some_and(|row| row.id == id)
                        && picker.query.as_ref() == Some(&picker.typed(w, cx))
                    {
                        picker.selected = index;
                        this.insert_selected(w, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_insert(&self, picker: &Picker, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.l10n();
        let p = &self.palette;
        let len = picker.rows.len();
        let selection = picker.rows.get(picker.selected);
        let empty = if picker.pending.is_some() {
            t.pick("Searching…", "検索中…", "搜索中…", "검색 중…")
        } else if picker.failed {
            t.pick(
                "Unable to load history",
                "履歴を読み込めませんでした",
                "无法读取历史",
                "기록을 읽을 수 없습니다",
            )
        } else {
            t.empty_no_match()
        };
        let width = f32::from(window.viewport_size().width);
        div()
            .key_context("KopipeInsert")
            .on_action(cx.listener(|this, _: &Quit, w, cx| this.finish_insert(None, w, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_insert(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.move_insert(-1, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_insert(8, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_insert(-8, cx)))
            .on_action(cx.listener(|this, _: &PasteSelected, w, cx| this.insert_selected(w, cx)))
            .size_full()
            .v_flex()
            .gap_3()
            .p_4()
            .rounded_xl()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks()),
                ..Default::default()
            })
            .bg(self.bg_alpha())
            .text_color(rgb(p.foreground))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .text_sm()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icons::icon_glyph(icons::HISTORY, rgb(p.accent)))
                            .child(t.insert_history()),
                    )
                    .child(
                        chrome::button(
                            "insert-close",
                            icons::CLOSE,
                            t.cancel_btn(),
                            Some("Esc"),
                            chrome::ButtonTone::Secondary,
                            p,
                        )
                        .text_xs()
                        .on_click(cx.listener(|this, _, w, cx| this.finish_insert(None, w, cx)))
                        .test_support(),
                    ),
            )
            .child(
                div()
                    .id("insert-search")
                    .test_support()
                    .child(Input::new(&picker.input).cleanable(true).aria_label(t.insert_history())),
            )
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .when(selection.is_none(), |el| {
                        el.items_center()
                            .justify_center()
                            .child(div().text_sm().text_color(rgb(p.muted)).child(empty))
                    })
                    .when_some(selection, |el, item| {
                        let preview = picker.preview(item);
                        let text = highlight::styled_text_with_romaji(
                            preview,
                            false,
                            picker.query.as_deref().unwrap_or_default(),
                            p,
                            self.app.config.features.romaji_search,
                        );
                        el.child(
                            div()
                                .w(px((width * 0.4).min(480.)))
                                .h_full()
                                .rounded_lg()
                                .bg(self.surface_alpha())
                                .border_1()
                                .border_color(rgb(p.border))
                                .p_1()
                                .child(
                                    uniform_list(
                                        "insert-list",
                                        len,
                                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                            range.filter_map(|i| this.insert_row(i, cx)).collect()
                                        }),
                                    )
                                    .track_scroll(&picker.scroll)
                                    .size_full(),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .gap_2()
                                .p_3()
                                .rounded_lg()
                                .bg(self.surface_alpha())
                                .border_1()
                                .border_color(rgb(p.border))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(p.muted))
                                        .truncate()
                                        .child(kopipe_app::row_metadata(item, t)),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("insert-preview-{}", item.id)))
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_y_scroll()
                                        .text_sm()
                                        .child(text),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .text_color(rgb(p.muted))
                            .child(chrome::kbd_chip("↑ ↓", false, p))
                            .child(chrome::kbd_chip("PgUp/PgDn", false, p)),
                    )
                    .when_some(selection, |el, _| {
                        el.child(div().flex_1())
                            .child(div().text_color(rgb(p.muted)).child(format!("{} / {len}", picker.selected + 1)))
                            .child(
                                chrome::button(
                                    "insert-confirm",
                                    icons::PASTE,
                                    t.pick("Insert", "挿入", "插入", "삽입"),
                                    Some("Enter"),
                                    chrome::ButtonTone::Primary,
                                    p,
                                )
                                .on_click(cx.listener(|this, _, w, cx| this.insert_selected(w, cx)))
                                .test_support(),
                            )
                    }),
            )
    }

    pub(super) fn insert_help(&self) -> keybind_help::Help {
        let t = self.l10n();
        keybind_help::Help::new(
            icons::HISTORY,
            t.insert_history(),
            vec![
                ("↑ ↓ / Ctrl+P N", t.pick("Select a result", "検索結果を選択", "选择结果", "검색 결과 선택")),
                ("PageUp / PageDown", t.pick("Jump 8 rows", "8 行ずつ移動", "跳转 8 行", "8행씩 이동")),
                ("Enter", t.pick("Insert at cursor", "カーソル位置に挿入", "插入光标处", "커서 위치에 삽입")),
                ("Esc / Ctrl+Shift+I", t.cancel_btn()),
            ],
        )
    }
}
