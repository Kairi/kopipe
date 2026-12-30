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
        if !self.app.history_loaded || self.changing_recording {
            return;
        }
        self.recording_refresh_pending = false;
        let toggle = clicked.filter(|state| state.can_toggle());
        let first_copies = self.app.items.iter().all(|item| item.paste_later);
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
                this.app.load_first_copies(items);
                this.run_work(cx);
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
        self.app.is_category_ready()
    }

    pub(super) fn empty_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let all = self.app.visible_tabs().contains(&CategoryTab::All);
        let has_query = !self.app.query.trim().is_empty();
        let can_broaden = self.app.category != CategoryTab::All || self.app.scope != SearchScope::Global;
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
        if self.app.category == CategoryTab::Later && !has_query {
            panel = panel
                .child(div().text_xl().text_color(rgb(p.muted)).mb_2().child(icons::BOOKMARK))
                .child(div().text_sm().text_center().child(t.tab_description("later")))
                .child(div().mt_3().text_xs().child({
                    let new_key = self.key_label(kopipe_core::UiKeyAction::NewItem);
                    chrome::button(
                        "new-later",
                        icons::PLUS,
                        t.new_text_label(self.app.category),
                        Some(&new_key),
                        chrome::ButtonTone::Primary,
                        p,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.open_new_history_form(w, cx)))
                    .test_support()
                }));
        } else if self.app.category == CategoryTab::All && self.app.scope == SearchScope::Global && !has_query {
            panel = panel.child(self.first_paste_guide(cx));
        } else {
            let nothing_yet = !has_query && self.app.scope == SearchScope::Global;
            let message: SharedString = if !nothing_yet {
                t.empty_no_match().into()
            } else {
                match self.app.category {
                    CategoryTab::Pinned => {
                        let pin_key = self.key_label(kopipe_core::UiKeyAction::TogglePin);
                        match t.0 {
                            kopipe_core::UiLanguage::En => format!(
                                "Press {pin_key} on a copy in History to keep it here. Favorites are never deleted automatically."
                            ),
                            kopipe_core::UiLanguage::Ja => format!(
                                "「履歴」でコピーを選んで {pin_key} を押すと、ここに残せます。自動では削除されません。"
                            ),
                            kopipe_core::UiLanguage::Zh => format!(
                                "在历史记录中选中内容并按 {pin_key}，即可保留在这里。收藏不会自动删除。"
                            ),
                            kopipe_core::UiLanguage::Ko => format!(
                                "기록에서 항목을 선택하고 {pin_key}를 누르면 여기에 보관됩니다. 자동으로 삭제되지 않습니다."
                            ),
                        }
                        .into()
                    }
                    CategoryTab::Prompts => t.pick(
                        "Prompts and responses from Claude Code appear here after you run kopipe hook install.",
                        "kopipe hook install を実行すると、Claude Code とのやりとりがここに入ります。",
                        "运行 kopipe hook install 后，Claude Code 的提示词和回复会显示在这里。",
                        "kopipe hook install을 실행하면 Claude Code의 프롬프트와 응답이 여기에 표시됩니다.",
                    ).into(),
                    CategoryTab::Snippets => t.empty_snippets(&self.key_label(kopipe_core::UiKeyAction::NewItem)).into(),
                    CategoryTab::Files => t.empty_files().into(),
                    CategoryTab::Shell => t.empty_shell().into(),
                    CategoryTab::Secrets => t.empty_secrets().into(),
                    CategoryTab::Timeline => t.empty_timeline().into(),
                    CategoryTab::Trash => t.bin_empty().into(),
                    _ => t.pick(
                        "Nothing here yet. New ones appear here automatically.",
                        "まだありません。見つかると自動でここに並びます。",
                        "暂无内容。有新内容时会自动显示在这里。",
                        "아직 없습니다. 새 항목은 자동으로 여기에 표시됩니다.",
                    ).into(),
                }
            };
            let create_cta = nothing_yet
                && matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Secrets | CategoryTab::Prompts);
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
                            .child(if nothing_yet { icons::category_icon(self.app.category) } else { icons::SEARCH }),
                    )
                    .child(div().id("empty-message").test_support().text_sm().text_center().child(message))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .text_xs()
                            .when(create_cta, |el| {
                                let label = match self.app.category {
                                    CategoryTab::Snippets => t.pick("New Snippet", "新規スニペット", "新建片段", "새 스니펫"),
                                    CategoryTab::Secrets => t.pick("New Secret", "新規シークレット", "新建密钥", "새 시크릿"),
                                    _ => t.new_text_label(self.app.category),
                                };
                                let new_key = self.key_label(kopipe_core::UiKeyAction::NewItem);
                                el.child(
                                    chrome::button(
                                        "empty-create-item",
                                        icons::PLUS,
                                        label,
                                        Some(&new_key),
                                        chrome::ButtonTone::Primary,
                                        p,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_snippet_action(&NewSnippet, window, cx);
                                    }))
                                    .test_support(),
                                )
                            })
                            .when(all && can_broaden, |el| {
                                el.child(
                                    chrome::button(
                                        "broaden-history",
                                        "",
                                        if nothing_yet {
                                            t.pick("Open History", "履歴を開く", "打开历史记录", "기록 열기")
                                        } else {
                                            t.pick(
                                                "Search all history",
                                                "すべての履歴から探す",
                                                "搜索全部历史记录",
                                                "전체 기록 검색",
                                            )
                                        },
                                        None,
                                        if create_cta { chrome::ButtonTone::Secondary } else { chrome::ButtonTone::Primary },
                                        p,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.app.pending_paste = None;
                                        this.app.show_scope(SearchScope::Global);
                                        this.settle(cx);
                                        if this.app.category != CategoryTab::All {
                                            this.switch_to_tab(CategoryTab::All, window, cx);
                                        }
                                        window.focus(&this.search_input.focus_handle(cx), cx);
                                    }))
                                    .test_support(),
                                )
                            })
                            .when(has_query, |el| {
                                el.child(
                                    chrome::button(
                                        "clear-empty-search",
                                        "",
                                        t.clear_search(),
                                        Some("Esc"),
                                        if can_broaden { chrome::ButtonTone::Secondary } else { chrome::ButtonTone::Primary },
                                        p,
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
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("recording-offline")
                                .text_color(rgb(p.accent))
                                .child(t.start_recording())
                                .test_support(),
                        )
                        .child(
                            chrome::button(
                                "copy-daemon-cmd",
                                icons::COPY,
                                "kopipe daemon",
                                None,
                                chrome::ButtonTone::Secondary,
                                p,
                            )
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let write = backend::paste_text(
                                    "kopipe daemon".to_string(),
                                    PasteStrategy::CopyOnly,
                                    this.app.target_window.clone(),
                                );
                                this.show_copy_result(
                                    write,
                                    this.l10n().pick("Copied command", "コマンドをコピーしました", "已复制命令", "명령어를 복사했습니다"),
                                    cx,
                                );
                            }))
                            .test_support(),
                        ),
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
                        chrome::button(
                            "first-tutorial",
                            icons::SPARKLE,
                            t.start_tutorial_label(),
                            None,
                            chrome::ButtonTone::Secondary,
                            p,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_onboarding(window, cx);
                        }))
                        .test_support(),
                    )
                    .child(
                        chrome::button(
                            "first-keybindings",
                            icons::KEYBOARD,
                            t.configure_keybindings_label(),
                            None,
                            chrome::ButtonTone::Secondary,
                            p,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_keybindings_settings(window, cx);
                        }))
                        .test_support(),
                    )
                    .child(
                        chrome::button(
                            "first-add",
                            icons::PLUS,
                            t.new_text_label(self.app.category),
                            Some(&self.key_label(kopipe_core::UiKeyAction::NewItem)),
                            chrome::ButtonTone::Secondary,
                            p,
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
