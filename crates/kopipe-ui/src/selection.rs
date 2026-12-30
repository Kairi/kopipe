use super::*;
use kopipe_core::MultiJoinMode;

fn picked_icon(row: &Picked, palette: &ThemePalette) -> (&'static str, Rgba) {
    match row {
        Picked::Clip(item) => (icons::content_kind_icon(item.kind), icons::content_kind_color(item.kind, palette)),
        Picked::Snippet(_) => (icons::SNIPPET, rgb(palette.accent)),
        Picked::File(file) => icons::file_icon(&file.file_name, file.is_image, palette),
        Picked::Command(_) => (icons::TERMINAL, rgb(0x34D399)),
    }
}

/// Something the selection can do. The bar and the keyboard guide list the same ones.
pub(super) struct BatchAction {
    pub(super) key: std::borrow::Cow<'static, str>,
    pub(super) label: &'static str,
    id: &'static str,
    run: fn(&mut KopipeWindow, &mut Window, &mut Context<KopipeWindow>),
}

impl KopipeWindow {
    pub(super) fn finish_pending_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.app.take_pending_paste(std::time::Instant::now()) else {
            return;
        };
        if !window.is_window_active()
            || !self.search_input.focus_handle(cx).is_focused(window)
            || !matches!(self.right_mode, RightPaneMode::Preview)
            || self.bundle_view.is_some()
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.pending_approval.is_some()
            || self.settings_open
        {
            return;
        }
        match action {
            OnMatch::Paste(strategy) => self.activate_selected(strategy, window, cx),
            OnMatch::Select { rows, then_paste } => {
                let selected = (0..rows).all(|_| self.app.select_and_advance());
                self.settle(cx);
                if let Some(strategy) = then_paste.filter(|_| selected) {
                    self.activate_selected(strategy, window, cx);
                }
            }
        }
    }

    /// The selection as it shows. The reader and an enlarged picture hide it, because
    /// their keys act on what they show.
    pub(super) fn selection(&self) -> &[Picked] {
        if self.shows_one_row() { &[] } else { self.app.selection() }
    }

    pub(super) fn shows_one_row(&self) -> bool {
        self.reader_view.is_some() || self.image_lightbox.is_some()
    }

    /// What a key applies to: the selection, or the row under the cursor.
    pub(super) fn targets(&self) -> Vec<Picked> {
        if self.shows_one_row() { self.app.shown_row() } else { self.app.targets() }
    }

    pub(super) fn selection_number(&self, rows: &ListRows, idx: usize) -> Option<usize> {
        if self.shows_one_row() { None } else { self.app.selection_number(rows, idx) }
    }

    pub(super) fn toggle_row(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.can_select() && self.app.toggle_row(idx) {
            self.settle(cx);
        }
    }

    pub(super) fn select_through(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.can_select() {
            self.app.select_through(idx);
            self.settle(cx);
        }
    }

    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.app.pending_paste = None;
        self.app.clear_picks();
        cx.notify();
    }

    pub(super) fn can_select(&self) -> bool {
        self.app.category != CategoryTab::Secrets && self.is_browsing()
    }

    /// Nothing covers the list or takes its keys.
    pub(super) fn is_browsing(&self) -> bool {
        !self.settings_open
            && self.pending_approval.is_none()
            && !self.is_covered()
            && matches!(self.right_mode, RightPaneMode::Preview)
    }

    /// A prompt, the reader, an enlarged picture, or a modal view lies over the list.
    /// What it acts on must not change unseen, so no key moves the list.
    pub(super) fn is_covered(&self) -> bool {
        self.command_palette.is_some()
            || self.onboarding.is_some()
            || self.reader_view.is_some()
            || self.image_lightbox.is_some()
            || self.pending_discard.is_some()
            || self.pending_purge.is_some()
            || self.bundle_view.is_some()
            || self.insert_picker.is_some()
    }

    pub(super) fn select_row(&mut self, _: &SelectRow, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::MultiPaste {
                let lang = kopipe_core::UiLanguage::resolve(&self.app.config.ui.language);
                state.toggle_pick_current(lang);
                cx.notify();
            }
            return;
        }
        // Ctrl+X still cuts text that is selected in the search box. macOS cuts with Cmd+X.
        if cfg!(not(target_os = "macos"))
            && self.app.config.keybindings.select_row
                == kopipe_core::UiKeyAction::SelectRow.default_chord()
            && !self.search_input.read(cx).selected_range().is_empty()
        {
            return cx.propagate();
        }
        self.select_current(window, cx);
    }

    pub(super) fn select_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_select() {
            return;
        }
        self.sync_search_input(window, cx);
        self.app.select_current();
        self.settle(cx);
    }

    pub(super) fn extend_select_next(&mut self, _: &ExtendSelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_selection(true, cx);
    }

    pub(super) fn extend_select_prev(&mut self, _: &ExtendSelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_selection(false, cx);
    }

    fn extend_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.onboarding {
            if state.step == kopipe_app::OnboardingStep::MultiPaste {
                let lang = kopipe_core::UiLanguage::resolve(&self.app.config.ui.language);
                state.extend_pick(down, lang);
                cx.notify();
            }
            return;
        }
        if self.can_select() {
            self.app.extend_selection(down);
            self.settle(cx);
        }
    }

    pub(super) fn move_cursor(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.app.move_cursor(idx);
        self.settle(cx);
    }

    pub(super) fn selection_actions(&self) -> Vec<BatchAction> {
        let t = self.l10n();
        let rows = self.selection();
        let trash = self.app.category == CategoryTab::Trash;
        let ready = self.pending_approval.is_none();
        let copies = self.app.default_copies();
        let mut actions = Vec::new();
        if self.app.selection_problem(copies).is_none() {
            actions.push(BatchAction {
                key: "Enter".into(),
                label: if copies {
                    t.pick("Copy in order", "番号順にコピー", "按编号复制", "번호순 복사")
                } else {
                    t.pick("Paste in order", "番号順に貼る", "按编号粘贴", "번호순 붙여넣기")
                },
                id: "selection-paste",
                run: |this, window, cx| this.activate_selected(PasteStrategy::Auto, window, cx),
            });
        }
        if !copies && self.app.selection_problem(true).is_none() {
            actions.push(BatchAction {
                key: "Shift+Enter".into(),
                label: t.copy_btn(),
                id: "selection-copy",
                run: |this, window, cx| this.activate_selected(PasteStrategy::CopyOnly, window, cx),
            });
        }
        if trash && ready {
            actions.push(BatchAction {
                key: "Ctrl+Enter".into(),
                label: t.restore_label(),
                id: "selection-restore",
                run: |this, window, cx| this.confirm_edit_paste(&ConfirmEditPaste, window, cx),
            });
        }
        if !trash && rows.iter().any(|row| row.clip().is_some()) {
            actions.push(BatchAction {
                key: self.key_label(kopipe_core::UiKeyAction::TogglePin).into(),
                label: keybind_help::pin_label(t, rows.iter().filter_map(Picked::clip).all(|item| item.pinned)),
                id: "selection-pin",
                run: |this, window, cx| this.toggle_pin(&TogglePin, window, cx),
            });
        }
        if rows.iter().any(|row| row.url().is_some()) {
            actions.push(BatchAction {
                key: "Ctrl+O".into(),
                label: t.open_in_browser(),
                id: "selection-open",
                run: |this, window, cx| this.open_selected_url(&OpenSelectedUrl, window, cx),
            });
        }
        if rows.iter().any(|row| !matches!(row, Picked::File(_))) {
            actions.push(BatchAction {
                key: "Ctrl+Shift+S".into(),
                label: t.save_file(),
                id: "selection-save",
                run: |this, _, cx| this.save_current_to_file(cx),
            });
        }
        if ready && self.app.category.can_bundle() {
            actions.push(BatchAction {
                key: "Ctrl+B".into(),
                label: t.pick("Bundle", "バンドル", "打包", "번들"),
                id: "selection-bundle",
                run: |this, window, cx| this.create_bundle_action(&CreateBundle, window, cx),
            });
        }
        if rows.iter().any(|row| matches!(row, Picked::Snippet(_))) {
            actions.push(BatchAction {
                key: "Ctrl+M".into(),
                label: folders::FolderPrompt::Move.title(t),
                id: "selection-move",
                run: |this, window, cx| this.move_to_folder(&MoveToFolder, window, cx),
            });
        }
        if ready && rows.iter().any(|row| matches!(row, Picked::Clip(_) | Picked::Snippet(_))) {
            actions.push(BatchAction {
                key: self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(),
                label: t.pick("Delete", "削除", "删除", "삭제"),
                id: "selection-delete",
                run: |this, window, cx| this.delete_selected(&DeleteSelected, window, cx),
            });
        }
        actions
    }

    pub(super) fn pick_button(&self, id: Ulid, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let is_picked = self.selection().iter().any(|row| row.clip().is_some_and(|c| c.id == id));
        let hover = if is_picked { hex_alpha(p.accent, 0.85) } else { hex_alpha(p.selection_bg, 0.72) };
        let fg = rgb(if is_picked { p.background } else { p.accent });
        div()
            .id("history-pick")
            .test_support()
            .cursor_pointer()
            .rounded_sm()
            .p_1()
            .when(is_picked, |el| el.bg(rgb(p.accent)))
            .hover(move |s| s.bg(hover))
            .tooltip(make_tooltip(format!(
                "{} ({})",
                if is_picked {
                    self.l10n().pick("Deselect", "選択を解除", "取消选择", "선택 해제")
                } else {
                    self.l10n().pick("Select", "選択", "选择", "선택")
                },
                self.key_label(kopipe_core::UiKeyAction::SelectRow),
            )))
            .child(icons::icon_glyph(icons::MULTI_SELECT, fg))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(idx) = this.app.visible_history().iter().position(|row| row.id == id) {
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
            .bg(self.surface_alpha())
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
            .when(self.app.can_join_text(), |el| {
                use MultiJoinMode::*;
                let (label, next) = match self.app.join_mode {
                    Newline => (t.pick("Newline", "改行", "换行", "줄바꿈"), Comma),
                    Comma => (t.pick("Comma", "カンマ", "逗号", "쉼표"), Space),
                    Space => (t.pick("Space", "空白", "空格", "공백"), MarkdownBullets),
                    MarkdownBullets => (t.pick("Bullets", "箇条書き", "项目符号", "글머리표"), CodeBlock),
                    CodeBlock => (t.pick("Code block", "コードブロック", "代码块", "코드 블록"), Newline),
                };
                el.child(
                    chrome::button("selection-join", icons::SYNC, label, None, chrome::ButtonTone::Secondary, p)
                        .test_support().px_1p5().py_0p5()
                        .tooltip(make_tooltip(t.pick("Change how to join text", "テキストの結合方法を変更", "切换文本连接方式", "텍스트 결합 방식 변경")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.app.join_mode = next;
                            window.focus(&this.search_input.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
            })
            .children(self.selection_actions().into_iter().enumerate().map(|(i, action)| {
                key_button(&action.key, action.label, i == 0, p, action.id).test_support().on_click(cx.listener(
                    move |this, _, window, cx| {
                        if !this.selection().is_empty() {
                            (action.run)(this, window, cx);
                        }
                    },
                ))
            }))
            .child(
                key_button(
                    if self.app.query.trim().is_empty() { "Esc" } else { "Esc ×2" },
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
        let t = self.l10n();
        let hover = hex_alpha(p.selection_bg, 0.42);
        let btn_hover = hex_alpha(p.selection_bg, 0.78);
        let total = self.selection().len();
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
                let (icon, color) = picked_icon(row, p);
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
                    .tooltip(make_tooltip(t.pick(
                        "Remove from the selection", "選択から外す", "移出选择", "선택에서 빼기",
                    )))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if i < this.selection().len() {
                            this.app.remove_pick(i);
                            cx.notify();
                        }
                        window.focus(&this.search_input.focus_handle(cx), cx);
                    }))
                    .children(self.select_mark(Some(i + 1)))
                    .child(match picture {
                        Some(path) => img(path).w(rems(2.)).h(rems(1.25)).object_fit(ObjectFit::Cover).into_any_element(),
                        None => icons::icon_glyph(icon, color).into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().truncate().child(row.title(t)))
                    .when(total > 1 && i > 0, |el| {
                        el.child(
                            div()
                                .id(("tray-up", i))
                                .test_support()
                                .px_1()
                                .rounded_sm()
                                .hover(move |s| s.bg(btn_hover))
                                .tooltip(make_tooltip(t.pick("Move up", "上へ", "上移", "위로")))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if i > 0 && i < this.app.picked.len() {
                                        this.app.picked.swap(i, i - 1);
                                        cx.notify();
                                    }
                                    window.focus(&this.search_input.focus_handle(cx), cx);
                                }))
                                .child(icons::icon_glyph(icons::CHEVRON_UP, rgb(p.muted))),
                        )
                    })
                    .when(total > 1 && i + 1 < total, |el| {
                        el.child(
                            div()
                                .id(("tray-down", i))
                                .test_support()
                                .px_1()
                                .rounded_sm()
                                .hover(move |s| s.bg(btn_hover))
                                .tooltip(make_tooltip(t.pick("Move down", "下へ", "下移", "아래로")))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if i + 1 < this.app.picked.len() {
                                        this.app.picked.swap(i, i + 1);
                                        cx.notify();
                                    }
                                    window.focus(&this.search_input.focus_handle(cx), cx);
                                }))
                                .child(icons::icon_glyph(icons::CHEVRON_DOWN, rgb(p.muted))),
                        )
                    })
                    .child(icons::icon_glyph(icons::CLOSE, rgb(p.muted)))
            }))
            .children(self.app.selection_problem(self.app.default_copies()).map(|hint| {
                div().id("selection-hint").test_support().p_1().text_color(rgb(p.muted)).child(hint.message(self.l10n()))
            }))
            .into_any_element()
    }
}

/// A button that also teaches its key.
pub(super) fn key_button(
    key: &str,
    label: &'static str,
    primary: bool,
    palette: &ThemePalette,
    id: &'static str,
) -> Stateful<Div> {
    let tone = if primary { chrome::ButtonTone::Primary } else { chrome::ButtonTone::Ghost };
    let fg = rgb(if primary { palette.background } else { palette.foreground });
    chrome::button(id, "", "", None, tone, palette)
        .gap_1()
        .px_1p5()
        .py_0p5()
        .text_color(fg)
        .child(chrome::kbd_chip(key, primary, palette))
        .child(label)
}
