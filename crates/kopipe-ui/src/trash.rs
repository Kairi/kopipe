use super::*;
use gpui_kit::base::TestSupportExt as _;
use std::sync::Arc;

pub(super) enum Load {
    Idle,
    Loading(Arc<()>),
    Ready,
    Failed,
}

pub(super) struct PurgePrompt {
    id: Ulid,
    focus: FocusHandle,
    preview: String,
    source: String,
    image: Option<PathBuf>,
    pub(super) approval_denied: bool,
}

impl KopipeWindow {
    // Before the snapshot loads, trashed_items only holds local moves for Undo.
    // Never expose a partial list whose selection could shift on completion.
    pub(super) fn trash_rows(&self) -> &[HistoryItem] {
        match self.trash_load {
            Load::Ready => &self.trashed_items,
            _ => &[],
        }
    }

    pub(super) fn cancel_trash_load(&mut self) {
        if !matches!(self.trash_load, Load::Ready) {
            self.trash_load = Load::Idle;
        }
    }

    pub(super) fn refresh_trash(&mut self, cx: &mut Context<Self>) {
        if self.category != CategoryTab::Trash {
            self.cancel_trash_load();
            return;
        }
        if !self.history_loaded || !matches!(self.trash_load, Load::Idle) {
            return;
        }
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        self.trash_load = Load::Loading(token);
        cx.spawn(async move |this, cx| {
            if request.strong_count() == 0 {
                return;
            }
            let scan = request.clone();
            let rows = cx
                .background_executor()
                .spawn(async move {
                    kopipe_store::load_trashed_history(&kopipe_core::default_data_dir(), || {
                        scan.strong_count() == 0
                    })
                })
                .await;
            let Some(token) = request.upgrade() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !matches!(&this.trash_load, Load::Loading(active) if Arc::ptr_eq(&token, active))
                {
                    return;
                }
                if this.category != CategoryTab::Trash {
                    this.cancel_trash_load();
                    return;
                }
                match rows {
                    Ok(rows) => {
                        this.trashed_items = rows;
                        this.trash_load = Load::Ready;
                        this.scroll_list_to_selected();
                    }
                    Err(_) => this.trash_load = Load::Failed,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn move_to_trash_button(
        &self,
        id: Ulid,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hint = self.l10n().pick(
            "Move to Trash (Ctrl+D)",
            "ごみ箱に移動 (Ctrl+D)",
            "移至回收站 (Ctrl+D)",
            "휴지통으로 이동 (Ctrl+D)",
        );
        let color = self.palette.muted;
        let hover = self.palette.selection_bg;
        div()
            .id("history-trash-btn")
            .cursor_pointer()
            .rounded_sm()
            .p_1()
            .hover(move |s| s.bg(rgb(hover)))
            .tooltip(make_tooltip(hint))
            .child(icons::icon_glyph(icons::TRASH, rgb(color)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 1
                    && this.category.is_active_history()
                    && this
                        .visible_history()
                        .get(this.selected_idx)
                        .is_some_and(|item| item.id == id)
                {
                    this.delete_selected(&DeleteSelected, window, cx);
                }
            }))
            .test_support()
    }

    pub(super) fn trash_buttons(&self, id: Ulid, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.l10n();
        div()
            .h_flex()
            .gap_2()
            .text_xs()
            .child(
                action_button_with_icon(
                    icons::RESTORE,
                    t.restore_btn(),
                    true,
                    &self.palette,
                    "trash-restore-btn",
                )
                .on_click(cx.listener(move |this, _, _, cx| this.restore_trashed_item(id, cx)))
                .test_support(),
            )
            .child(
                action_button_with_icon(
                    icons::DELETE_FOREVER,
                    t.delete_forever_btn(),
                    false,
                    &self.palette,
                    "trash-purge-btn",
                )
                .on_click(cx.listener(move |this, _, window, cx| this.ask_purge(id, window, cx)))
                .test_support(),
            )
    }

    pub(super) fn ask_purge(&mut self, id: Ulid, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_purge.is_some()
            || self.pending_approval.is_some()
            || self.category != CategoryTab::Trash
        {
            return;
        }
        let Some(item) = self.trashed_items.iter().find(|row| row.id == id) else {
            return;
        };
        let focus = cx.focus_handle();
        self.pending_paste = None;
        self.pending_purge = Some(PurgePrompt {
            id,
            focus: focus.clone(),
            approval_denied: false,
            preview: match (item.kind, item.image_width, item.image_height) {
                (ContentKind::Image, Some(w), Some(h)) => format!("{w} × {h} px"),
                (ContentKind::Image, _, _) => item.kind.label().into(),
                _ => compact_preview(item),
            },
            source: format!(
                "{} · {} · {}",
                item.source_app.as_deref().unwrap_or(item.kind.label()),
                format_bytes(item.byte_size),
                item.source_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(item.kind.label())
            ),
            image: item
                .blob_hash
                .as_deref()
                .filter(|_| item.kind == ContentKind::Image)
                .map(|hash| self.blob_path_for(hash))
                .filter(|path| path.exists()),
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Ulid> {
        let prompt = self.pending_purge.take()?;
        window.focus(&self.search_input.focus_handle(cx), cx);
        cx.notify();
        Some(prompt.id)
    }

    fn confirm_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.close_purge(window, cx) else {
            return;
        };
        let t = self.l10n();
        if !backend::purge_history_item(id) {
            self.show_toast(
                t.pick(
                    "Could not delete permanently",
                    "完全削除できませんでした",
                    "无法永久删除",
                    "영구 삭제하지 못했습니다",
                ),
                cx,
            );
            return;
        }
        self.trashed_items.retain(|item| item.id != id);
        self.multi_selected.clear();
        self.one_hand_paste_armed = false;
        self.clamp_after_removal(cx);
        self.show_toast(
            t.pick(
                "Permanently deleted from Trash",
                "完全削除しました",
                "已永久删除",
                "영구 삭제했습니다",
            ),
            cx,
        );
    }

    pub(super) fn render_purge(&self, prompt: &PurgePrompt, cx: &mut Context<Self>) -> Div {
        let t = self.l10n();
        let p = &self.palette;
        let confirm = format!("{} (Ctrl+Shift+D)", t.delete_forever_btn());
        div()
            .size_full()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks.clone()),
                ..Font::default()
            })
            .track_focus(&prompt.focus)
            .key_context("KopipePurge")
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.close_purge(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ConfirmPurge, window, cx| this.confirm_purge(window, cx)),
            )
            .v_flex()
            .items_center()
            .justify_center()
            .rounded_xl()
            .bg(rgb(p.background))
            .text_color(rgb(p.foreground))
            .p_3()
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .max_w(px(480.))
                    .gap_3()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(p.surface))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.pick(
                                "Delete this clip forever?",
                                "この履歴を完全に削除しますか？",
                                "永久删除此条记录？",
                                "이 기록을 영구 삭제할까요?",
                            )),
                    )
                    .when(prompt.approval_denied, |el| {
                        el.child(div().text_xs().text_color(rgb(p.accent)).child(t.pick(
                            "A vault request was denied during confirmation.",
                            "確認中に届いたシークレットの利用申請を拒否しました。",
                            "确认期间已拒绝密钥访问请求。",
                            "확인하는 동안 보안 저장소 요청을 거부했습니다.",
                        )))
                    })
                    .when_some(prompt.image.clone(), |el, path| {
                        el.child(img(path).h(px(84.)).object_fit(ObjectFit::Contain))
                    })
                    .child(div().text_sm().truncate().child(prompt.preview.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .truncate()
                            .child(prompt.source.clone()),
                    )
                    .child(div().text_xs().child(t.pick(
                        "This cannot be undone. Saved bundles keep their copies.",
                        "取り消せません。保存済みのバンドルにはコピーが残ります。",
                        "此操作无法撤销。已保存的上下文包会保留副本。",
                        "실행 취소할 수 없습니다. 저장된 번들에는 사본이 남습니다.",
                    )))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_2()
                            .text_xs()
                            .child(
                                action_button(t.cancel_esc(), true, p, "trash-cancel-btn")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_purge(window, cx);
                                    }))
                                    .test_support(),
                            )
                            .child(
                                action_button_with_icon(
                                    icons::DELETE_FOREVER,
                                    &confirm,
                                    false,
                                    p,
                                    "trash-confirm-btn",
                                )
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 1 {
                                        this.confirm_purge(window, cx);
                                    }
                                }))
                                .test_support(),
                            ),
                    ),
            )
    }
}
