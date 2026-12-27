use super::*;
use gpui_kit::base::TestSupportExt as _;

impl KopipeWindow {
    pub(super) fn refresh_recording(&mut self, cx: &mut Context<Self>) {
        self.update_recording(None, cx);
    }

    pub(super) fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        self.update_recording(Some(self.daemon_status), cx);
    }

    fn update_recording(&mut self, clicked: Option<DaemonStatus>, cx: &mut Context<Self>) {
        if !self.history_loaded || self.changing_recording {
            return;
        }
        self.recording_refresh_pending = false;
        let toggle = clicked.filter(|state| state.can_toggle());
        let first_copies = self.items.iter().all(|item| item.paste_later);
        // A previous status read must not overwrite a newer pause/resume.
        self.recording_refresh = None;
        self.changing_recording = toggle.is_some();
        let task = cx.spawn(async move |this, cx| {
            let (changed, status, items) = cx
                .background_executor()
                .spawn(async move {
                    let changed = toggle.and_then(backend::toggle_daemon_pause);
                    let status = changed.unwrap_or_else(backend::recording_status);
                    let items = first_copies
                        .then(backend::recent_history)
                        .unwrap_or_default();
                    (changed, status, items)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.changing_recording = false;
                this.recording_refresh = None;
                this.daemon_status = status;
                // A draft may be open, or a new entry saved, while the read is in flight.
                if this.items.iter().all(|item| item.paste_later) && !items.is_empty() {
                    merge_initial_rows(&mut this.items, items, |item| item.id);
                    this.order_recent_history();
                    this.history_changed(cx);
                }
                let t = this.l10n();
                if this.recording_refresh_pending {
                    this.refresh_recording(cx);
                } else if let DaemonStatus::Failed(error) = status
                    && clicked.is_some()
                {
                    this.show_toast(t.recorder_hint(error), cx);
                } else if toggle.is_some() {
                    let message = match changed {
                        Some(DaemonStatus::Paused) => t.pick(
                            "Recording paused",
                            "記録を一時停止しました",
                            "已暂停记录",
                            "기록이 일시 중지되었습니다",
                        ),
                        Some(DaemonStatus::Live) => t.pick(
                            "Recording resumed",
                            "記録を再開しました",
                            "已恢复记录",
                            "기록을 다시 시작했습니다",
                        ),
                        _ => t.pick(
                            "Could not change recording. Check kopipe status.",
                            "記録を切り替えられません。kopipe status で状態を確認してください。",
                            "无法切换记录。请运行 kopipe status 查看状态。",
                            "기록 상태를 변경하지 못했습니다. kopipe status로 확인하세요.",
                        ),
                    };
                    this.show_toast(message, cx);
                } else if clicked.is_some() && status == DaemonStatus::Offline {
                    this.show_toast(t.start_recording(), cx);
                }
                cx.notify();
            });
        });
        if self.changing_recording {
            // An explicit pause or resume should still take effect if the popup closes.
            task.detach();
        } else {
            self.recording_refresh = Some(task);
        }
        cx.notify();
    }

    pub(super) fn show_empty_guide(&self) -> bool {
        if self.category.is_active_history() {
            return !self.history_pending();
        }
        // Keep loading and failed reads distinct from a completed search.
        !self.query.trim().is_empty() && match self.category {
            CategoryTab::Snippets => self.history_loaded,
            CategoryTab::Files => self.files_loaded,
            CategoryTab::Shell => self.shell_loaded,
            CategoryTab::Timeline => self.history_loaded && self.shell_loaded,
            CategoryTab::Secrets => self.secrets_loaded,
            CategoryTab::Trash => matches!(self.trash_load, trash::Load::Ready),
            _ => false,
        }
    }

    pub(super) fn empty_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let all = self.visible_tabs().contains(&CategoryTab::All);
        let can_broaden = self.category.is_active_history()
            && (self.category != CategoryTab::All || self.scope != SearchScope::Global);
        let mut panel = div()
            .id("history-guide")
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_center()
            .when(!self.is_simple(), |el| {
                el.rounded_lg().bg(self.surface_alpha()).border_1().border_color(rgb(p.border))
            })
            .p_4()
            .overflow_y_scroll()
            .child(div().flex_1());
        if self.category == CategoryTab::Later && self.query.trim().is_empty() {
            panel = panel
                .child(div().text_sm().child(t.tab_description("later")))
                .child(div().mt_3().text_xs().child(
                    action_button_with_icon(icons::PLUS, &format!("{}  Ctrl+Shift+A", t.new_text_label(self.category)), true, p, "new-later")
                        .on_click(cx.listener(|this, _, w, cx| this.open_new_history_form(w, cx)))
                        .test_support(),
                ));
        } else if !can_broaden && self.query.trim().is_empty() {
            panel = panel.child(self.first_paste_guide(cx));
        } else {
            panel = panel.child(
                div()
                    .v_flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_xl()
                            .text_color(rgb(p.muted))
                            .child(icons::SEARCH),
                    )
                    .child(div().text_sm().child(t.empty_no_match()))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .text_xs()
                            .when(all && can_broaden, |el| {
                                el.child(
                                    action_button(
                                        t.pick(
                                            "Search all history",
                                            "すべての履歴から探す",
                                            "搜索全部历史记录",
                                            "전체 기록 검색",
                                        ),
                                        true,
                                        p,
                                        "broaden-history",
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.pending_paste = None;
                                        this.scope = SearchScope::Global;
                                        if this.category == CategoryTab::All {
                                            this.reset_search_selection();
                                            cx.notify();
                                        } else {
                                            this.switch_to_tab(CategoryTab::All, window, cx);
                                        }
                                        window.focus(&this.search_input.focus_handle(cx), cx);
                                    }))
                                    .test_support(),
                                )
                            })
                            .when(!self.query.trim().is_empty(), |el| {
                                el.child(
                                    action_button(
                                        t.pick(
                                            "Clear search  Esc",
                                            "検索をクリア  Esc",
                                            "清空搜索  Esc",
                                            "검색어 지우기  Esc",
                                        ),
                                        !can_broaden,
                                        p,
                                        "clear-empty-search",
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_search_query_text(String::new(), window, cx);
                                    }))
                                    .test_support(),
                                )
                            }),
                    ),
            );
        }
        panel.child(div().flex_1()).into_any_element()
    }

    fn first_paste_guide(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.l10n();
        let p = &self.palette;
        let failure = match self.daemon_status {
            DaemonStatus::Failed(error) => Some(error),
            _ => None,
        };
        let steps = [
            t.pick(
                "Close kopipe with Esc. Copy two different lines, one at a time.",
                "Esc で閉じて、別々の文を一つずつコピーします。",
                "按 Esc 关闭窗口。依次复制两段不同的文字。",
                "Esc로 닫고 서로 다른 문장을 하나씩 복사하세요.",
            ),
            t.pick(
                "Click where you want to paste, then open kopipe again.",
                "貼り付けたい場所にカーソルを置き、もう一度 Kopipe を開きます。",
                "把光标放到要粘贴的位置，然后重新打开 kopipe。",
                "붙여넣을 곳에 커서를 두고 kopipe를 다시 여세요.",
            ),
            t.pick(
                "Type a word from the first line. Press Enter to paste it.",
                "最初の文にある言葉で検索し、Enter で貼り付けます。",
                "输入第一段文字中的词，按 Enter 粘贴。",
                "첫 문장의 단어를 검색하고 Enter로 붙여넣으세요.",
            ),
        ];
        let live = self.daemon_status == DaemonStatus::Live;
        let steps = if live { &steps[..] } else { &[][..] };
        div()
            .id("first-paste-guide")
            .v_flex()
            .w_full()
            .max_w(px(630.))
            .flex_shrink_0()
            .gap_3()
            .text_sm()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_lg()
                    .child(icons::icon_glyph(icons::CLIPBOARD, rgb(p.accent)))
                    .child(if !live {
                        t.recording_status(self.daemon_status)
                    } else {
                        t.pick(
                            "Paste the first thing you copied",
                            "先にコピーした文を貼ってみましょう",
                            "试试粘贴先复制的文字",
                            "먼저 복사한 문장을 붙여보세요",
                        )
                    }),
            )
            .when_some(failure, |el, error| {
                el.child(
                    div()
                        .id("recording-failed")
                        .text_color(rgb(p.accent))
                        .child(t.recorder_hint(error))
                        .test_support(),
                )
            })
            .when(self.daemon_status == DaemonStatus::Offline, |el| {
                el.child(
                    div()
                        .id("recording-offline")
                        .text_color(rgb(p.accent))
                        .child(t.start_recording())
                        .test_support(),
                )
            })
            .when(self.daemon_status == DaemonStatus::Paused, |el| {
                el.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .child(t.pick(
                            "Recording is paused",
                            "記録は一時停止中です",
                            "已暂停记录",
                            "기록이 일시 중지되었습니다",
                        ))
                        .child(
                            action_button(
                                t.pick(
                                    "Resume recording",
                                    "記録を再開",
                                    "恢复记录",
                                    "기록 다시 시작",
                                ),
                                true,
                                p,
                                "resume-recording",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.daemon_status == DaemonStatus::Paused {
                                    this.toggle_recording(cx);
                                }
                            }))
                            .test_support(),
                        ),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        action_button(
                            t.pick("Try a sample", "例文で試す", "试用示例", "예문으로 체험"),
                            true, p, "first-sample",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let sample = this.l10n().pick(
                                "Design review · Friday at 2 pm",
                                "デザイン会議　金曜日 14:00",
                                "设计评审会　周五 14:00",
                                "디자인 회의　금요일 14:00",
                            );
                            this.open_history_draft(sample.to_owned(), window, cx);
                        }))
                        .test_support(),
                    )
                    .child(div().text_xs().text_color(rgb(p.muted)).child(t.pick(
                        "Ctrl+Enter to save, then Shift+Enter to copy. Esc cancels.",
                        "Ctrl+Enter で保存、Shift+Enter でコピー。Esc でキャンセル。",
                        "Ctrl+Enter 保存，Shift+Enter 复制。Esc 取消。",
                        "Ctrl+Enter로 저장한 뒤 Shift+Enter로 복사하세요. Esc로 취소합니다.",
                    ))),
            )
            .children(steps.iter().copied().enumerate().map(|(i, text)| {
                div()
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child((i + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().child(text))
            }))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_1()
                    .text_xs()
                    .child(
                        action_button(
                            if self.recording_refresh.is_some() || self.changing_recording {
                                t.pick("Checking…", "確認中…", "正在检查…", "확인 중…")
                            } else {
                                t.refresh_recording()
                            },
                            !self.daemon_status.can_toggle(),
                            p,
                            "refresh-recording",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_recording(cx)))
                        .test_support(),
                    )
                    .child(
                        action_button_with_icon(
                            icons::PLUS,
                            &format!("{}  Ctrl+Shift+A", t.new_text_label(self.category)),
                            false,
                            p,
                            "first-add",
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.open_new_history_form(window, cx)
                            }),
                        )
                        .test_support(),
                    ),
            )
            .test_support()
    }
}
