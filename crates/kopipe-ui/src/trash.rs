use super::*;
use gpui_kit::base::TestSupportExt as _;
use selection::Picked;
use std::sync::Arc;

pub(super) enum Load {
    Idle,
    Loading(Arc<()>),
    Ready,
    Failed,
}

pub(super) enum PurgeTarget {
    /// Clips in the Bin, or snippets.
    Rows(Vec<Picked>),
    Secret {
        id: Ulid,
        label: String,
    },
}

pub(super) struct PurgePrompt {
    target: PurgeTarget,
    focus: FocusHandle,
    pub(super) approval_denied: bool,
}

impl PurgePrompt {
    pub(super) fn question(&self, t: i18n::L10n) -> &'static str {
        match &self.target {
            PurgeTarget::Rows(rows) => match rows.as_slice() {
                [Picked::Snippet(_)] => t.pick(
                    "Delete this snippet forever?",
                    "このスニペットを完全に削除しますか？",
                    "永久删除此片段？",
                    "이 스니펫을 영구 삭제할까요?",
                ),
                [Picked::Snippet(_), ..] => t.pick(
                    "Delete the selected snippets forever?",
                    "選択したスニペットを完全に削除しますか？",
                    "永久删除所选片段？",
                    "선택한 스니펫을 영구 삭제할까요?",
                ),
                [_] => t.pick(
                    "Delete this clip forever?",
                    "この履歴を完全に削除しますか？",
                    "永久删除此条记录？",
                    "이 기록을 영구 삭제할까요?",
                ),
                _ => t.pick(
                    "Delete the selected clips forever?",
                    "選択した履歴を完全に削除しますか？",
                    "永久删除所选记录？",
                    "선택한 기록을 영구 삭제할까요?",
                ),
            },
            PurgeTarget::Secret { .. } => t.pick(
                "Delete this secret forever?",
                "このシークレットを完全に削除しますか？",
                "永久删除此密钥？",
                "이 시크릿을 영구 삭제할까요?",
            ),
        }
    }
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
            "Move to Bin (Ctrl+D)",
            "ゴミ箱に移動 (Ctrl+D)",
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
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // The button belongs to the clip in the preview, not to a selection.
                if event.click_count() == 1
                    && this.pending_approval.is_none()
                    && let Some(item) = this.visible_history().into_iter().find(|item| item.id == id)
                {
                    let row = Picked::Clip(item.clone());
                    this.move_to_trash(vec![row], cx);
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
                .on_click(cx.listener(move |this, _, _, cx| this.restore_trashed(vec![id], cx)))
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
                .on_click(
                    cx.listener(move |this, _, window, cx| this.ask_clip_purge(id, window, cx)),
                )
                .test_support(),
            )
    }

    pub(super) fn ask_clip_purge(&mut self, id: Ulid, window: &mut Window, cx: &mut Context<Self>) {
        if self.category != CategoryTab::Trash {
            return;
        }
        let Some(item) = self.trashed_items.iter().find(|row| row.id == id) else {
            return;
        };
        let row = Picked::Clip(item.clone());
        self.ask_purge(PurgeTarget::Rows(vec![row]), window, cx);
    }

    pub(super) fn ask_purge(
        &mut self,
        target: PurgeTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_purge.is_some() || self.pending_approval.is_some() {
            return;
        }
        let focus = cx.focus_handle();
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.cancel_ctrl_hold(cx);
        self.pending_purge = Some(PurgePrompt {
            target,
            focus: focus.clone(),
            approval_denied: false,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<PurgeTarget> {
        let prompt = self.pending_purge.take()?;
        window.focus(&self.search_input.focus_handle(cx), cx);
        cx.notify();
        Some(prompt.target)
    }

    fn confirm_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.close_purge(window, cx) else {
            return;
        };
        let t = self.l10n();
        let (message, done, total) = match target {
            PurgeTarget::Secret { id, .. } => {
                let done = backend::delete_secret(id);
                if done {
                    self.secrets.retain(|item| item.id != id);
                }
                let message =
                    t.pick("Secret deleted", "シークレットを削除しました", "已删除密钥", "시크릿을 삭제했습니다");
                (message, done.into(), 1)
            }
            PurgeTarget::Rows(rows) => {
                let message = if matches!(rows[0], Picked::Snippet(_)) {
                    t.pick("Snippet deleted", "スニペットを削除しました", "已删除片段", "스니펫을 삭제했습니다")
                } else {
                    t.pick("Permanently deleted from Bin", "完全削除しました", "已永久删除", "영구 삭제했습니다")
                };
                let purge = |row: &Picked| match row {
                    Picked::Clip(item) => backend::purge_history_item(item.id).then_some(item.id),
                    Picked::Snippet(snippet) => backend::delete_snippet(snippet.id).then_some(snippet.id),
                    _ => None,
                };
                let gone: Vec<Ulid> = rows.iter().filter_map(purge).collect();
                self.keep_cursor_without(&gone);
                self.trashed_items.retain(|item| !gone.contains(&item.id));
                self.snippets.snippets.retain(|item| !gone.contains(&item.id));
                self.drop_picks(&gone);
                (message, gone.len(), rows.len())
            }
        };
        if done == 0 {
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
        self.one_hand_paste_armed = false;
        self.clamp_after_removal(cx);
        self.show_toast(done_of(message, done, total), cx);
    }

    pub(super) fn render_purge(&self, prompt: &PurgePrompt, cx: &mut Context<Self>) -> Div {
        let t = self.l10n();
        let p = &self.palette;
        let (names, clip, in_bin) = match &prompt.target {
            PurgeTarget::Secret { label, .. } => (vec![label.clone()], None, false),
            PurgeTarget::Rows(rows) => (
                rows.iter().map(Picked::title).collect(),
                rows[0].clip().filter(|_| rows.len() == 1),
                rows[0].clip().is_some(),
            ),
        };
        let question = done_of(prompt.question(t), names.len(), names.len());
        let source = clip.map(|item| {
            format!(
                "{} · {} · {}",
                item.source_app.as_deref().unwrap_or(item.kind.label()),
                format_bytes(item.byte_size),
                item.source_title.as_deref().filter(|s| !s.is_empty()).unwrap_or(item.kind.label())
            )
        });
        let image = clip.and_then(|item| self.image_preview_path(item));
        const NAMES: usize = 6;
        let hidden = names.len().saturating_sub(NAMES);
        let warning = if in_bin {
            t.pick(
                "This cannot be undone. Saved bundles keep their copies.",
                "取り消せません。保存済みのバンドルにはコピーが残ります。",
                "此操作无法撤销。已保存的上下文包会保留副本。",
                "실행 취소할 수 없습니다. 저장된 번들에는 사본이 남습니다.",
            )
        } else {
            t.pick(
                "This skips the Bin and cannot be undone.",
                "ゴミ箱には移動しません。削除は取り消せません。",
                "不会移至回收站，删除后无法撤销。",
                "휴지통으로 이동하지 않으며 삭제를 취소할 수 없습니다.",
            )
        };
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
                            .child(question),
                    )
                    .when(prompt.approval_denied, |el| {
                        el.child(div().text_xs().text_color(rgb(p.accent)).child(t.pick(
                            "A vault request was denied during confirmation.",
                            "確認中に届いたシークレットの利用申請を拒否しました。",
                            "确认期间已拒绝密钥访问请求。",
                            "확인하는 동안 보안 저장소 요청을 거부했습니다.",
                        )))
                    })
                    .when_some(image, |el, path| {
                        el.child(img(path).h(px(84.)).object_fit(ObjectFit::Contain))
                    })
                    .children(names.into_iter().take(NAMES).map(|name| div().text_sm().truncate().child(name)))
                    .children(
                        source
                            .or_else(|| (hidden > 0).then(|| format!("+ {hidden}")))
                            .map(|line| div().text_xs().text_color(rgb(p.muted)).truncate().child(line)),
                    )
                    .child(div().text_xs().child(warning))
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
