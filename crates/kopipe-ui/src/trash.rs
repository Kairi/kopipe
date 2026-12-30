use super::*;
use gpui_kit::base::TestSupportExt as _;
use kopipe_app::Picked;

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
    pub(super) fn move_to_trash_button(
        &self,
        id: Ulid,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hint = format!(
            "{} ({})",
            self.l10n().pick("Move to Bin", "ゴミ箱に移動", "移至回收站", "휴지통으로 이동"),
            self.key_label(kopipe_core::UiKeyAction::DeleteSelected),
        );
        let color = self.palette.muted;
        let danger = self.palette.danger();
        let hover = hex_alpha(danger, 0.16);
        div()
            .id("history-trash-btn")
            .cursor_pointer()
            .rounded_sm()
            .p_1()
            .hover(move |s| s.bg(hover).text_color(rgb(danger)))
            .tooltip(make_tooltip(hint))
            .child(icons::icon_glyph(icons::TRASH, rgb(color)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // The button belongs to the clip in the preview, not to a selection.
                if event.click_count() == 1
                    && this.pending_approval.is_none()
                    && let Some(item) = this.app.visible_history().into_iter().find(|item| item.id == id)
                {
                    let row = Picked::from(kopipe_app::Row::Clip(item));
                    this.move_to_trash(vec![row], cx);
                }
            }))
            .test_support()
    }

    pub(super) fn trash_buttons(&self, id: Ulid, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.l10n();
        let p = &self.palette;
        let delete_key = self.key_label(kopipe_core::UiKeyAction::DeleteSelected);
        div()
            .h_flex()
            .gap_2()
            .text_xs()
            .child(
                chrome::button(
                    "trash-restore-btn",
                    icons::RESTORE,
                    t.restore_label(),
                    Some("Ctrl+Enter"),
                    chrome::ButtonTone::Primary,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.restore_trashed(vec![id], cx)))
                .test_support(),
            )
            .child(
                chrome::button(
                    "trash-purge-btn",
                    icons::DELETE_FOREVER,
                    t.delete_forever_btn(),
                    Some(&delete_key),
                    chrome::ButtonTone::Danger,
                    p,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.ask_clip_purge(id, window, cx)),
                )
                .test_support(),
            )
    }

    pub(super) fn ask_clip_purge(&mut self, id: Ulid, window: &mut Window, cx: &mut Context<Self>) {
        if self.app.category != CategoryTab::Trash {
            return;
        }
        let Some(item) = self.app.trashed_items.iter().find(|row| row.id == id) else {
            return;
        };
        let row = Picked::from(kopipe_app::Row::Clip(item));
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
        self.app.pending_paste = None;
        self.app.one_hand_paste_armed = false;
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
                let message =
                    t.pick("Secret deleted", "シークレットを削除しました", "已删除密钥", "시크릿을 삭제했습니다");
                (message, self.app.purge_secret(id), 1)
            }
            PurgeTarget::Rows(rows) => {
                let message = if matches!(rows[0], Picked::Snippet(_)) {
                    t.pick("Snippet deleted", "スニペットを削除しました", "已删除片段", "스니펫을 삭제했습니다")
                } else {
                    t.pick("Permanently deleted from Bin", "完全削除しました", "已永久删除", "영구 삭제했습니다")
                };
                (message, self.app.purge_rows(&rows), rows.len())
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
        self.settle(cx);
        self.show_toast(done_of(message, done, total), cx);
    }

    pub(super) fn render_purge(&self, prompt: &PurgePrompt, cx: &mut Context<Self>) -> AnyElement {
        let t = self.l10n();
        let p = &self.palette;
        let (names, clip, in_bin) = match &prompt.target {
            PurgeTarget::Secret { label, .. } => (vec![label.clone()], None, false),
            PurgeTarget::Rows(rows) => (
                rows.iter().map(|row| row.title(t)).collect(),
                rows[0].clip().filter(|_| rows.len() == 1),
                rows[0].clip().is_some(),
            ),
        };
        let question = done_of(prompt.question(t), names.len(), names.len());
        let source = clip.map(|item| {
            let meta = kopipe_app::row_metadata(item, t);
            let bytes = format_bytes(item.byte_size);
            if meta.is_empty() { bytes } else { format!("{meta} · {bytes}") }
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
        chrome::modal_backdrop("purge-modal-backdrop")
            .track_focus(&prompt.focus)
            .key_context("KopipePurge")
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.close_purge(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ConfirmPurge, window, cx| this.confirm_purge(window, cx)),
            )
            .child(
                chrome::modal_card("purge-modal-card", p, false)
                    .max_w(px(480.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icons::icon_glyph(icons::WARN, rgb(p.danger())))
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
                    .child(div().text_xs().text_color(rgb(p.muted)).child(warning))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .text_xs()
                            .child(
                                chrome::button(
                                    "trash-cancel-btn",
                                    "",
                                    t.pick("Cancel", "キャンセル", "取消", "취소"),
                                    Some("Esc"),
                                    chrome::ButtonTone::Primary,
                                    p,
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_purge(window, cx);
                                }))
                                .test_support(),
                            )
                            .child(
                                chrome::button(
                                    "trash-confirm-btn",
                                    icons::DELETE_FOREVER,
                                    t.delete_forever_btn(),
                                    Some("Ctrl+Shift+D"),
                                    chrome::ButtonTone::Danger,
                                    p,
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
            .into_any_element()
    }
}
