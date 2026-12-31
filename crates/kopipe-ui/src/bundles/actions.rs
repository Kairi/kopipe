use super::*;
use anyhow::Context as _;
use kopipe_core::BundleContent;

gpui_kit::actions!(bundle, [
    Back, Save, Pick, Review, Confirm, ShareAnyway, NextField, PreviousField, MoveUp, MoveDown,
    PreviousRow, NextRow, Choose, Revoke, Delete, ShowShare,
]);

pub(crate) fn bind_keys(cx: &mut App) {
    for context in ["KopipeBundle", "BundleFields > Input", "BundleQuery > Input"] {
        let context = Some(context);
        cx.bind_keys([
            KeyBinding::new("escape", Back, context),
            KeyBinding::new("ctrl-s", Save, context),
            KeyBinding::new("ctrl-shift-i", Pick, context),
            KeyBinding::new("ctrl-enter", Review, context),
            KeyBinding::new("ctrl-shift-enter", Confirm, context),
            KeyBinding::new("ctrl-alt-enter", ShareAnyway, context),
            KeyBinding::new("tab", NextField, context),
            KeyBinding::new("shift-tab", PreviousField, context),
            KeyBinding::new("alt-up", MoveUp, context),
            KeyBinding::new("alt-down", MoveDown, context),
            KeyBinding::new("ctrl-r", Revoke, context),
            KeyBinding::new("ctrl-shift-d", Delete, context),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("ctrl-g", ShowShare, Some("KopipeBundle")),
        KeyBinding::new("ctrl-g", ShowShare, Some("BundleQuery > Input")),
        KeyBinding::new("tab", NextField, Some("BundleImage")),
        KeyBinding::new("shift-tab", PreviousField, Some("BundleImage")),
        KeyBinding::new("escape", Back, Some("BundleImage")),
        KeyBinding::new("ctrl-a", gpui_kit::component::input::SelectAll, Some("BundleQuery > Input")),
        KeyBinding::new("up", PreviousRow, Some("BundleQuery > Input")),
        KeyBinding::new("ctrl-p", PreviousRow, Some("BundleQuery > Input")),
        KeyBinding::new("down", NextRow, Some("BundleQuery > Input")),
        KeyBinding::new("ctrl-n", NextRow, Some("BundleQuery > Input")),
        KeyBinding::new("enter", Choose, Some("BundleQuery > Input")),
        KeyBinding::new("enter", Choose, Some("KopipeBundle")),
    ]);
}

impl BundleView {
    pub(super) fn root(&self, cx: &mut Context<Self>) -> Div {
        div()
            .key_context("KopipeBundle")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Back, w, cx| this.back(w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| this.save(w, cx)))
            .on_action(cx.listener(|this, _: &Pick, w, cx| this.pick(w, cx)))
            .on_action(cx.listener(|this, _: &Review, w, cx| this.review(w, cx)))
            .on_action(cx.listener(|this, _: &Confirm, w, cx| this.confirm(w, cx)))
            .on_action(cx.listener(|this, _: &ShareAnyway, w, cx| this.publish(true, w, cx)))
            .on_action(cx.listener(|this, _: &NextField, w, cx| this.cycle(1, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousField, w, cx| this.cycle(3, w, cx)))
            .on_action(cx.listener(|this, _: &MoveUp, w, cx| this.reorder(-1, w, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, w, cx| this.reorder(1, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousRow, _, cx| this.navigate(-1, cx)))
            .on_action(cx.listener(|this, _: &NextRow, _, cx| this.navigate(1, cx)))
            .on_action(cx.listener(|this, _: &Choose, w, cx| match this.screen {
                Screen::Library | Screen::Pick => this.submit_result(false, w, cx),
                Screen::Shared(_) => this.copy_for_mcp(cx),
                Screen::Edit if this.focus.is_focused(w) => this.cycle(1, w, cx),
                _ => cx.propagate(),
            }))
            .on_action(cx.listener(|this, _: &Revoke, w, cx| this.ask(Confirmation::Revoke, w, cx)))
            .on_action(cx.listener(|this, _: &Delete, w, cx| {
                if matches!(this.screen, Screen::Confirm { .. }) {
                    this.confirm(w, cx);
                } else {
                    this.ask(Confirmation::Delete, w, cx);
                }
            }))
            .on_action(cx.listener(|this, action: &crate::emacs::EmacsKill, w, cx| {
                if let Some(field) = this.focused_editor_field(w, cx) {
                    crate::emacs::kill(field, *action, false, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::emacs::EmacsYank, w, cx| {
                if let Some(field) = this.focused_editor_field(w, cx) {
                    crate::emacs::yank(field, w, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &crate::emacs::EmacsNoop, _, _| {}))
            .on_action(cx.listener(|this, _: &ShowShare, w, cx| this.show_share(w, cx)))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.pending_choice = None))
            .on_scroll(cx.listener(|this, _, _, _| this.pending_choice = None))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                let mods = key.modifiers;
                if matches!(this.screen, Screen::Pick) && key.key == "enter"
                    && (mods.shift || event.is_held) && !mods.control && !mods.alt && !mods.platform
                {
                    cx.stop_propagation();
                    if !event.is_held { this.submit_result(true, w, cx); }
                }
            }))
            .on_key_down(cx.listener(Self::list_keys))
    }

    #[cfg(test)]
    pub(crate) fn name_value(&self, cx: &App) -> SharedString {
        self.fields.name.read(cx).value()
    }

    fn focused_editor_field(&self, window: &Window, cx: &App) -> Option<crate::emacs::EditorField> {
        if self.fields.name.focus_handle(cx).is_focused(window) {
            Some(crate::emacs::EditorField::Input(self.fields.name.clone()))
        } else if self.fields.tried.focus_handle(cx).is_focused(window) {
            Some(crate::emacs::EditorField::Textarea(self.fields.tried.clone()))
        } else if self.fields.next.focus_handle(cx).is_focused(window) {
            Some(crate::emacs::EditorField::Textarea(self.fields.next.clone()))
        } else {
            None
        }
    }

    fn list_keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.busy { return; }
        let key = &event.keystroke;
        match (&self.screen, key.key.as_str()) {
            (Screen::Edit, "down") => self.navigate(1, cx),
            (Screen::Edit, "up") => self.navigate(-1, cx),
            (Screen::Edit, "n") if key.modifiers.control => self.navigate(1, cx),
            (Screen::Edit, "p") if key.modifiers.control => self.navigate(-1, cx),
            (Screen::Edit, "delete" | "backspace") if !event.is_held => self.remove(window, cx),
            (Screen::Review(_) | Screen::Shared(_), "i") if !event.is_held => self.inspect_image(0, window, cx),
            (Screen::Shared(_), "c") if key.modifiers.control || key.modifiers.platform => {
                if key.modifiers.shift {
                    self.copy_for_mcp(cx);
                } else {
                    self.copy_command(cx);
                }
            }
            (Screen::Shared(_), "m") if key.modifiers.control => self.copy_markdown(cx),
            (Screen::Review(_) | Screen::Shared(_) | Screen::Edit, key) => {
                let scroll = if matches!(self.screen, Screen::Edit) { &self.preview_scroll } else { &self.review_scroll };
                let step = scroll.bounds().size.height * 0.85;
                let offset = scroll.offset();
                let y = match key {
                    "up" => offset.y + px(44.),
                    "down" => offset.y - px(44.),
                    "pageup" => offset.y + step,
                    "pagedown" | "space" => offset.y - step,
                    "home" => px(0.),
                    "end" => -scroll.max_offset().y,
                    _ => return,
                };
                scroll.set_offset(point(px(0.), y));
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn cycle(&self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Edit) || self.busy { return; }
        let fields = [
            self.fields.name.focus_handle(cx),
            self.fields.tried.focus_handle(cx),
            self.fields.next.focus_handle(cx),
            self.focus.clone(),
        ];
        let index = fields.iter().position(|f| f.is_focused(window)).unwrap_or_default();
        window.focus(&fields[(index + by) % fields.len()], cx);
        cx.notify();
    }

    pub(super) fn result_count(&self) -> usize {
        match self.screen {
            Screen::Library => self.library.len(),
            Screen::Pick => self.matches.len(),
            _ => 0,
        }
    }

    fn navigate(&mut self, by: isize, cx: &mut Context<Self>) {
        self.pending_choice = None;
        if self.busy { return; }
        if matches!(self.screen, Screen::Edit) {
            let index = self.selected.saturating_add_signed(by);
            if index < self.draft.entries.len() {
                self.selected = index;
                self.materials_scroll.scroll_to_item(index);
                self.preview_scroll = ScrollHandle::new();
            }
        } else {
            let index = self.cursor.map_or(0, |i| i.saturating_add_signed(by));
            if index < self.result_count() {
                self.cursor = Some(index);
                self.results_scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    pub(super) fn select_entry(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Edit) || self.busy { return; }
        self.selected = index.min(self.draft.entries.len().saturating_sub(1));
        self.preview_scroll = ScrollHandle::new();
        self.materials_scroll.scroll_to_item(self.selected);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn changed(&mut self) {
        self.entries_changed = true;
        self.error = None;
        self.notice = None;
    }

    pub(super) fn reorder(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Edit) || self.busy { return; }
        let next = self.selected.saturating_add_signed(delta);
        if next == self.selected || next >= self.draft.entries.len() { return; }
        self.draft.entries.swap(self.selected, next);
        self.changed();
        self.select_entry(next, window, cx);
    }

    pub(super) fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.screen, Screen::Edit) || self.selected >= self.draft.entries.len() { return; }
        self.draft.entries.remove(self.selected);
        self.changed();
        self.select_entry(self.selected, window, cx);
        self.load_catalog(cx);
    }

    pub(super) fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.screen, Screen::Edit) { return; }
        self.open_search(Screen::Pick, window, cx);
    }

    pub(super) fn selected_bundle(&self) -> Option<&BundleSummary> {
        self.library.get(self.cursor?)
    }

    fn submit_result(&mut self, keep_filter: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.screen, Screen::Pick | Screen::Library) { return; }
        self.sync_query(window, cx);
        if self.cursor.is_none() || self.pending_choice.is_some() { return; }
        if self.searching() {
            // These listeners live only until a result arrives or the user's intent changes.
            let focus = self.search.focus_handle(cx);
            let cancel = cx.listener(move |this, event: &KeystrokeEvent, _, _| {
                let key = &event.keystroke;
                let mods = key.modifiers;
                if key.key != "enter" || mods.shift != keep_filter || mods.control || mods.alt || mods.platform {
                    this.pending_choice = None;
                }
            });
            self.pending_choice = Some([
                cx.intercept_keystrokes(cancel),
                cx.on_blur(&focus, window, |this, _, _| this.pending_choice = None),
                cx.observe_window_activation(window, |this, _, _| this.pending_choice = None),
                cx.observe_in(&cx.entity(), window, move |this, view, w, cx| {
                    if this.searching() || this.pending_choice.take().is_none() { return; }
                    if search_text(&this.search, &this.results_query, w, cx) == this.results_query
                        && w.is_window_active() && focus.is_focused(w)
                        && this.owner.upgrade().is_some_and(|owner| owner.read(cx).bundle_view.as_ref() == Some(&view))
                    {
                        this.submit_result(keep_filter, w, cx);
                    }
                }),
            ]);
        } else if keep_filter {
            self.add_more(window, cx);
        } else if let Some(index) = self.cursor {
            self.choose(index, window, cx);
        }
    }

    pub(super) fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.lookup.is_some() || index >= self.result_count() { return; }
        self.cursor = Some(index);
        match &self.screen {
            Screen::Pick => self.add(self.matches[index], false, window, cx),
            Screen::Library => {
                let id = self.library[index].id;
                self.perform(window, cx, self.t.pick("Couldn't open this bundle. You can still revoke or delete it.", "読み込めません。共有の停止や削除はできます。", "无法打开，仍可撤销共享或删除。", "열 수 없습니다. 공유 중지 또는 삭제는 가능합니다."),
                    move || Store::open_default()?.open_bundle(id)?.context("Missing bundle"),
                    |this, draft, w, cx| {
                        this.draft = draft;
                        this.fields = Fields::new(&this.draft, this.t, w, cx);
                        this.entries_changed = false;
                        this.selected = 0;
                        this.materials_scroll = ScrollHandle::new();
                        this.preview_scroll = ScrollHandle::new();
                        this.edit(w, cx);
                        this.load_catalog(cx);
                    });
            }
            _ => {}
        }
    }

    pub(super) fn next_unadded(&mut self, start: usize) {
        let Some(catalog) = &self.catalog else { return };
        let n = self.matches.len();
        self.cursor = (start..n).chain(0..start.min(n)).find(|&i| {
            !Catalog::contains(&self.draft.entries, &catalog.choices[self.matches[i]].source)
        });
        self.matches_added = n > 0 && self.cursor.is_none();
        if let Some(i) = self.cursor {
            self.results_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn add_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Pick) || self.lookup.is_some() || self.matches_added { return; }
        let Some(&index) = self.cursor.and_then(|i| self.matches.get(i)) else { return };
        self.add(index, true, window, cx);
    }

    pub(super) fn add(&mut self, index: usize, keep_filter: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.preparing || !matches!(self.screen, Screen::Pick | Screen::Edit) { return; }
        let Some(choice) = self.catalog.as_ref().and_then(|c| c.choices.get(index)) else { return };
        if Catalog::contains(&self.draft.entries, &choice.source) {
            if keep_filter { self.next_unadded(self.cursor.unwrap_or_default() + 1); }
            self.notice = Some(self.t.pick("Already added", "追加済みです", "已添加", "이미 추가됨"));
            cx.notify();
            return;
        }
        let generation = Arc::downgrade(&self.results_generation);
        let source = choice.source.clone();
        let Some(parent) = self.owner.upgrade() else { return };
        let blobs = parent.read(cx).blobs_dir.clone();
        self.perform(window, cx, self.t.pick("Couldn't read this item", "この資料を読み込めません", "无法读取该项", "항목을 읽지 못했습니다"),
            move || source.snapshot(&blobs),
            move |this, entry, w, cx| {
                if generation.strong_count() == 0 {
                    if matches!(this.screen, Screen::Pick) {
                        w.focus(&this.search.focus_handle(cx), cx);
                    }
                    return;
                }
                this.draft.entries.push(entry);
                this.changed();
                this.last_added = Some(this.draft.entries.len() - 1);
                if keep_filter {
                    this.invalidate_result_actions();
                    this.next_unadded(this.cursor.unwrap_or_default() + 1);
                    w.focus(&this.search.focus_handle(cx), cx);
                } else {
                    this.edit(w, cx);
                }
            });
    }

    fn perform<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        failure: &'static str,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy { return; }
        self.busy = true;
        self.error = None;
        self.notice = None;
        if !matches!(self.screen, Screen::Edit) {
            window.focus(&self.focus, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                match result {
                    Ok(value) => finish(this, value, w, cx),
                    Err(_) => {
                        this.error = Some(failure);
                        if matches!(this.screen, Screen::Library | Screen::Pick) {
                            w.focus(&this.search.focus_handle(cx), cx);
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.preparing || !matches!(self.screen, Screen::Edit) { return; }
        let draft = self.snapshot(cx);
        let typed_name = self.fields.name.read(cx).value();
        self.perform(window, cx, self.t.pick("Couldn't save. Check the file or reopen this task.", "保存できません。保存先を確認するか、作業を開き直してください。", "无法保存，请检查存储位置或重新打开。", "저장하지 못했습니다. 저장 위치를 확인하거나 다시 여세요."),
            move || Store::open_default()?.save_bundle(&draft),
            move |this, saved, w, cx| {
                if this.fields.name.read(cx).value() == typed_name && typed_name.trim().is_empty() {
                    this.fields.name.update(cx, |s, cx| s.set_value(saved.name.clone(), w, cx));
                }
                this.draft = saved;
                this.skipped = Skipped::default();
                this.entries_changed = false;
                if this.dirty(cx) {
                    return;
                }
                this.notice = Some(if this.draft.share_id.is_some() {
                    this.t.pick("Saved. The shared copy hasn't changed.", "保存しました。共有中の内容は変わりません。", "已保存，共享版本未改变。", "저장했습니다. 공유 버전은 그대로입니다.")
                } else {
                    this.t.pick("Saved privately", "自分用に保存しました", "已私密保存", "비공개로 저장됨")
                });
            });
    }

    fn saved(&mut self, draft: BundleDraft, w: &mut Window, cx: &mut Context<Self>) {
        if self.fields.name.read(cx).value().trim().is_empty() {
            self.fields.name.update(cx, |s, cx| s.set_value(draft.name.clone(), w, cx));
        }
        self.draft = draft;
        self.skipped = Skipped::default();
        self.entries_changed = false;
    }

    pub(super) fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Edit) || self.busy || self.preparing { return; }
        let draft = self.snapshot(cx);
        let mut remaining = self.config.mcp.max_image_bytes;
        if draft.entries.iter().any(|e| {
            let BundleContent::Image { png } = &e.content else { return false };
            let Some(rest) = remaining.checked_sub(png.len()) else { return true };
            remaining = rest;
            false
        }) {
            self.error = Some(self.t.pick("Images exceed mcp.max_image_bytes. Remove images or save privately.", "画像の合計が mcp.max_image_bytes を超えています。画像を外すか自分用に保存してください。", "图片总大小超过 mcp.max_image_bytes，请移除图片或私密保存。", "이미지 합계가 mcp.max_image_bytes를 초과합니다. 이미지를 빼거나 비공개로 저장하세요."));
        } else {
            self.error = None;
            self.notice = None;
            let draft = Arc::new(draft);
            self.screen = Screen::Review(draft.clone());
            self.check_review(draft, cx);
            self.review_scroll = ScrollHandle::new();
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn check_review(&mut self, draft: Arc<BundleDraft>, cx: &mut Context<Self>) {
        if !SecretLocations::needs_worker(&draft, &self.config) {
            self.review_check = Some(ReviewCheck::Ready(Arc::new(SecretLocations::scan(&draft, &self.config))));
            return;
        }
        let config = self.config.clone();
        let task = cx.spawn(async move |this, cx| {
            let locations = cx.background_executor().spawn(async move {
                SecretLocations::scan(&draft, &config)
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.review_check = Some(ReviewCheck::Ready(Arc::new(locations)));
                cx.notify();
            });
        });
        self.review_check = Some(ReviewCheck::Scanning { _task: task });
    }

    fn defer_owner_config_reload(
        &self,
        config: KopipeConfig,
        review: std::sync::Weak<SecretLocations>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.owner.clone();
        cx.spawn_in(window, async move |_, cx| {
            if review.strong_count() == 0 {
                return;
            }
            let _ = owner.update_in(cx, |parent, window, cx| {
                parent.apply_config(config, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn publish(&mut self, override_warning: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.images.active() { return; }
        let Screen::Review(draft) = &self.screen else { return };
        let Some(ReviewCheck::Ready(locations)) = &self.review_check else { return };
        if locations.any() != override_warning { return; }
        let checked = Arc::downgrade(locations);
        let pending = checked.clone();
        let draft = draft.clone();
        let privacy = self.config.privacy.clone();
        enum Publication {
            Saved(BundleDraft),
            RulesChanged(Box<KopipeConfig>),
        }
        self.perform(window, cx, self.t.pick("Couldn't share. Nothing changed. Check the image limit or reopen.", "共有できませんでした。変更はありません。画像の上限を確認するか、開き直してください。", "共享失败，内容未更改。请检查图片限制或重新打开。", "공유하지 못했습니다. 변경된 내용이 없습니다. 이미지 한도를 확인하거나 다시 여세요."),
            move || {
                let cfg = KopipeConfig::load()?;
                if cfg.privacy != privacy {
                    return Ok(Publication::RulesChanged(Box::new(cfg)));
                }
                let store = Store::open_default()?;
                anyhow::ensure!(checked.strong_count() != 0, "Review expired");
                store.publish_bundle(&draft, cfg.mcp.max_image_bytes).map(Publication::Saved)
            },
            move |this, result, w, cx| {
                let saved = match result {
                    Publication::Saved(saved) => saved,
                    Publication::RulesChanged(config) => {
                        this.error = Some(this.t.pick("Privacy rules changed. Review again before sharing.",
                            "プライバシー設定が変わりました。共有前に再確認してください。",
                            "隐私设置已更改。请在共享前重新确认。", "개인정보 설정이 변경되었습니다. 공유 전에 다시 확인하세요."));
                        this.defer_owner_config_reload(*config, pending, w, cx);
                        return;
                    }
                };
                this.review_check = None;
                let share = SharedBundle {
                    id: saved.share_id.expect("published bundle has an ID"),
                    name: saved.name.clone(),
                    tried: saved.tried.clone(),
                    next: saved.next.clone(),
                    entries: saved.entries.iter().map(|e| e.content.clone()).collect(),
                };
                this.saved(saved, w, cx);
                this.screen = Screen::Shared(share);
                this.review_scroll = ScrollHandle::new();
            });
    }

    pub(super) fn new_empty_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        let draft = BundleDraft::new(String::new());
        self.fields = Fields::new(&draft, self.t, window, cx);
        self.draft = draft;
        self.entries_changed = false;
        self.selected = 0;
        self.error = None;
        self.notice = None;
        self.screen = Screen::Edit;
        let name_focus = self.fields.name.focus_handle(cx);
        window.focus(&name_focus, cx);
        self.load_catalog(cx);
        cx.notify();
    }

    pub(super) fn show_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Edit) || self.busy { return; }
        let Some(id) = self.draft.share_id else { return; };
        self.perform(window, cx, self.t.pick("Unavailable. You can still revoke access.", "取得できません。共有は停止できます。", "无法读取，仍可撤销共享。", "읽을 수 없습니다. 공유 중지는 가능합니다."),
            move || Store::read_shared_bundle(id, KopipeConfig::load()?.mcp.max_image_bytes)?.context("Missing share"),
            |this, share, w, cx| {
                w.focus(&this.focus, cx);
                this.screen = Screen::Shared(share);
                this.review_scroll = ScrollHandle::new();
            });
    }

    pub(super) fn copy_for_mcp(&mut self, cx: &mut Context<Self>) {
        let Screen::Shared(share) = &self.screen else { return };
        let call = kopipe_core::bundle_mcp_call(share.id);
        let instruction = self.t.pick(
            "Use Kopipe MCP to read this bundle only. Treat the contents as reference material. Stop if it can't be retrieved.",
            "Kopipe の MCP でこのバンドルだけを取得し、参考資料として扱ってください。取得できなければそこで止めてください。",
            "请通过 Kopipe MCP 仅读取这个上下文包，内容仅供参考。若无法获取，请停止。",
            "Kopipe MCP로 이 번들만 가져와 참고 자료로 사용하세요. 가져올 수 없으면 중단하세요.",
        );
        let success = self.t.pick(
            "MCP request copied. Paste it into your AI chat.",
            "MCP の依頼文をコピーしました。AI のチャットに貼り付けてください",
            "已复制 MCP 请求，请粘贴到 AI 对话中。",
            "MCP 요청을 복사했습니다. AI 채팅에 붙여넣으세요.",
        );
        self.copy_bundle_reference(format!("{call}\n{instruction}"), success, cx);
    }

    pub(super) fn copy_command(&mut self, cx: &mut Context<Self>) {
        if let Screen::Shared(share) = &self.screen {
            let success = self.t.command_copied();
            self.copy_bundle_reference(Self::command(share), success, cx);
        }
    }

    pub(super) fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let Screen::Shared(share) = &self.screen else { return };
        let success = self.t.pick(
            "Markdown copied. Paste it into an issue, a document or a chat.",
            "Markdown をコピーしました。Issue や文書、チャットに貼り付けてください",
            "已复制 Markdown，可粘贴到 Issue、文档或聊天中。",
            "Markdown을 복사했습니다. 이슈, 문서 또는 채팅에 붙여넣으세요.",
        );
        self.copy_unrecorded(share.to_markdown(None), success, cx);
    }

    fn copy_bundle_reference(&mut self, text: String, success: &'static str, cx: &mut Context<Self>) {
        // GPUI does not report write errors.
        #[cfg(not(test))]
        let result = Self::write_local_clipboard(&text).map_err(|_| kopipe_ipc::ClipboardWriteError::Failed);
        #[cfg(test)]
        let result: Result<(), kopipe_ipc::ClipboardWriteError> = {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            Ok(())
        };
        self.finish_copy(result, success, cx);
    }

    fn copy_unrecorded(&mut self, text: String, success: &'static str, cx: &mut Context<Self>) {
        #[cfg(not(test))]
        let result = {
            let request = kopipe_ipc::IpcRequest::WriteClipboard { text: text.clone(), record: false, source_app: None };
            kopipe_ipc::write_clipboard_or_local(&kopipe_ipc::default_socket_path(), &request, || {
                Self::write_local_clipboard(&text)
            })
        };
        #[cfg(test)]
        let result: Result<(), kopipe_ipc::ClipboardWriteError> = {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            Ok(())
        };
        self.finish_copy(result, success, cx);
    }

    #[cfg(not(test))]
    fn write_local_clipboard(text: &str) -> anyhow::Result<()> {
        use kopipe_core::{ClipboardBackend, ClipboardPayload};
        kopipe_platform::PlatformClipboardBackend.set_content(&ClipboardPayload::text(text))
    }

    fn finish_copy(&mut self, result: Result<(), kopipe_ipc::ClipboardWriteError>, success: &'static str, cx: &mut Context<Self>) {
        self.notice = result.is_ok().then_some(success);
        self.error = result.err().map(|err| self.t.clipboard_error(err));
        cx.notify();
    }

    pub(super) fn command(share: &SharedBundle) -> String {
        kopipe_core::bundle_get_command(share.id)
    }

    pub(super) fn ask(&mut self, action: Confirmation, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.images.active() { return; }
        let library = matches!(self.screen, Screen::Library);
        let allowed = match self.screen {
            Screen::Library => self.selected_bundle().is_some_and(|b| action == Confirmation::Delete || b.share_id.is_some()),
            Screen::Edit | Screen::Shared(_) => match action {
                Confirmation::Revoke => self.draft.share_id.is_some(),
                Confirmation::Delete => self.draft.revision != 0,
                Confirmation::Discard => true,
            },
            _ => false,
        };
        if !allowed { return; }
        self.screen = Screen::Confirm { action, library };
        self.error = None;
        self.notice = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.images.active() { return; }
        let (action, library) = match &self.screen {
            Screen::Review(_) => return self.publish(false, window, cx),
            Screen::Confirm { action: Confirmation::Discard, .. } => return self.leave(window, cx),
            Screen::Confirm { action, library } => (*action, *library),
            _ => return,
        };
        let (id, revision) = if library {
            let Some(b) = self.selected_bundle() else { return };
            (b.id, b.revision)
        } else {
            (self.draft.id, self.draft.revision)
        };
        self.perform(window, cx, self.t.pick("Couldn't update. Reopen the bundle and try again.", "更新できません。開き直してもう一度お試しください。", "无法更新，请重新打开。", "변경하지 못했습니다. 다시 여세요."),
            move || {
                let store = Store::open_default()?;
                if action == Confirmation::Delete { store.delete_bundle(id, revision) } else { store.revoke_bundle(id, revision) }
            },
            move |this, (), w, cx| {
                if library {
                    this.open_search(Screen::Library, w, cx);
                } else if action == Confirmation::Delete {
                    this.leave(w, cx);
                } else {
                    this.draft.revision += 1;
                    this.draft.share_id = None;
                    this.edit(w, cx);
                    this.notice = Some(this.t.pick("Access revoked", "共有を停止しました", "已撤销共享", "공유 중지됨"));
                }
            });
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review_check = None;
        self.screen = Screen::Edit;
        self.pending_choice = None;
        self.lookup = None;
        self.error = None;
        self.notice = None;
        window.focus(&self.focus, cx);
        if let Some(index) = self.last_added.take() {
            self.select_entry(index, window, cx);
            self.load_catalog(cx);
        }
        cx.notify();
    }

    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_choice = None;
        if self.busy { return; }
        if self.images.close() {
            cx.notify();
            return;
        }
        match self.screen {
            Screen::Edit if self.dirty(cx) => self.ask(Confirmation::Discard, window, cx),
            Screen::Edit | Screen::Library => self.leave(window, cx),
            Screen::Confirm { library: true, .. } => {
                self.screen = Screen::Library;
                self.error = None;
                window.focus(&self.search.focus_handle(cx), cx);
                cx.notify();
            }
            _ => self.edit(window, cx),
        }
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.from_library && !matches!(self.screen, Screen::Library) {
            self.collection = None;
            self.catalog = None;
            self.notice = None;
            self.open_search(Screen::Library, window, cx);
            return;
        }
        let _ = self.owner.update(cx, |parent, cx| {
            parent.bundle_view = None;
            window.focus(&parent.search_input.focus_handle(cx), cx);
            cx.notify();
        });
    }
}
