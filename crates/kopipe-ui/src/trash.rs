use super::*;
use gpui_kit::base::TestSupportExt as _;
use std::sync::Arc;

pub(super) enum Load {
    Idle,
    Loading(Arc<()>),
    Ready,
    Failed,
}

pub(super) enum PurgeTarget {
    Clip {
        id: Ulid,
        preview: String,
        source: String,
        image: Option<PathBuf>,
    },
    Secret {
        id: Ulid,
        label: String,
    },
    Snippet {
        id: Ulid,
        title: String,
    },
}

pub(super) struct PurgePrompt {
    target: PurgeTarget,
    focus: FocusHandle,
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
        let target = PurgeTarget::Clip {
            id,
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
        };
        self.ask_purge(target, window, cx);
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
        let message = match target {
            PurgeTarget::Clip { id, .. } if backend::purge_history_item(id) => {
                self.trashed_items.retain(|item| item.id != id);
                t.pick(
                    "Permanently deleted from Trash",
                    "完全削除しました",
                    "已永久删除",
                    "영구 삭제했습니다",
                )
            }
            PurgeTarget::Secret { id, .. } if backend::delete_secret(id) => {
                self.secrets.retain(|item| item.id != id);
                t.pick(
                    "Secret deleted",
                    "シークレットを削除しました",
                    "已删除密钥",
                    "시크릿을 삭제했습니다",
                )
            }
            PurgeTarget::Snippet { id, .. } if backend::delete_snippet(id) => {
                self.snippets.snippets.retain(|item| item.id != id);
                t.pick(
                    "Snippet deleted",
                    "スニペットを削除しました",
                    "已删除片段",
                    "스니펫을 삭제했습니다",
                )
            }
            _ => {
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
        };
        self.multi_selected.clear();
        self.one_hand_paste_armed = false;
        self.clamp_after_removal(cx);
        self.show_toast(message, cx);
    }

    pub(super) fn render_purge(&self, prompt: &PurgePrompt, cx: &mut Context<Self>) -> Div {
        let t = self.l10n();
        let p = &self.palette;
        let (question, preview, source, image) = match &prompt.target {
            PurgeTarget::Clip {
                preview,
                source,
                image,
                ..
            } => (
                t.pick(
                    "Delete this clip forever?",
                    "この履歴を完全に削除しますか？",
                    "永久删除此条记录？",
                    "이 기록을 영구 삭제할까요?",
                ),
                preview,
                Some(source),
                image.clone(),
            ),
            PurgeTarget::Secret { label, .. } => (
                t.pick(
                    "Delete this secret forever?",
                    "このシークレットを完全に削除しますか？",
                    "永久删除此密钥？",
                    "이 시크릿을 영구 삭제할까요?",
                ),
                label,
                None,
                None,
            ),
            PurgeTarget::Snippet { title, .. } => (
                t.pick(
                    "Delete this snippet forever?",
                    "このスニペットを完全に削除しますか？",
                    "永久删除此片段？",
                    "이 스니펫을 영구 삭제할까요?",
                ),
                title,
                None,
                None,
            ),
        };
        let warning = if matches!(prompt.target, PurgeTarget::Clip { .. }) {
            t.pick(
                "This cannot be undone. Saved bundles keep their copies.",
                "取り消せません。保存済みのバンドルにはコピーが残ります。",
                "此操作无法撤销。已保存的上下文包会保留副本。",
                "실행 취소할 수 없습니다. 저장된 번들에는 사본이 남습니다.",
            )
        } else {
            t.pick(
                "This skips Trash and cannot be undone.",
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
                    .child(div().text_sm().truncate().child(preview.clone()))
                    .when_some(source, |el, source| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(p.muted))
                                .truncate()
                                .child(source.clone()),
                        )
                    })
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
