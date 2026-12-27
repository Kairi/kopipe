use super::*;

/// The question about unsaved text. Where it leads is in `AppState::leaving`.
pub(super) struct DiscardPrompt {
    focus: FocusHandle,
    restore: FocusHandle,
}

impl RightPaneMode {
    pub(super) fn cycle_field(&self, reverse: bool, window: &mut Window, cx: &mut App) {
        let fields: Vec<_> = match self {
            Self::NewSecretForm {
                label_input,
                value_input,
            } => {
                vec![label_input.focus_handle(cx), value_input.focus_handle(cx)]
            }
            Self::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
                ..
            } => vec![
                folder_input.focus_handle(cx),
                title_input.focus_handle(cx),
                body_input.focus_handle(cx),
            ],
            Self::SnippetVariableForm { fields, .. } => fields
                .iter()
                .map(|field| field.focus_handle(cx))
                .collect(),
            _ => return,
        };
        let Some(index) = fields.iter().position(|field| field.is_focused(window)) else {
            return;
        };
        let step = if reverse { fields.len() - 1 } else { 1 };
        let next = (index + step) % fields.len();
        if let Self::SnippetVariableForm { fields_scroll, .. } = self {
            fields_scroll.scroll_to_item(next);
        }
        window.focus(&fields[next], cx);
    }

    /// The text of each input, in the order of the form.
    pub(super) fn texts(&self, cx: &App) -> Vec<Rope> {
        let input = |input: &Entity<InputState>| input.read(cx).text().clone();
        let area = |input: &Entity<TextareaState>| input.read(cx).text().clone();
        match self {
            Self::Preview | Self::InlineImageEdit(_) => Vec::new(),
            Self::NewHistoryForm { body_input } => vec![area(body_input)],
            Self::InlineTextEdit { editor } => vec![area(editor)],
            Self::NewSecretForm { label_input, value_input } => vec![input(label_input), input(value_input)],
            Self::NewSnippetForm { folder_input, title_input, body_input } => {
                vec![input(folder_input), input(title_input), area(body_input)]
            }
            Self::SnippetVariableForm { fields, .. } => fields
                .iter()
                .map(|field| match field {
                    PlaceholderField::Text(text) => input(text),
                    PlaceholderField::Choice { options, selected, .. } => {
                        options.get(*selected).map(|option| option.as_str().into()).unwrap_or_default()
                    }
                })
                .collect(),
        }
    }
}

impl KopipeWindow {
    pub(super) fn draft_changed(&self, cx: &App) -> bool {
        match (&self.right_mode, &self.app.draft) {
            (RightPaneMode::InlineImageEdit(state), _) => !state.ops.is_empty(),
            (form, Some(draft)) => draft.changed(&form.texts(cx)),
            _ => false,
        }
    }

    pub(super) fn pastes_once(&self) -> bool {
        self.app.leaving == Some(Destination::PasteOnce)
    }

    // Never replay a paste or launch another application on a discard click.
    pub(super) fn block_list_action(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.draft_changed(cx) {
            return false;
        }
        self.show_toast(
            self.l10n().pick(
                "Finish editing first, or press Esc to cancel",
                "先に編集を完了するか、Esc でキャンセルしてください",
                "请先完成编辑，或按 Esc 取消",
                "먼저 편집을 완료하거나 Esc로 취소하세요",
            ),
            cx,
        );
        true
    }

    pub(super) fn ask_discard(
        &mut self,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending_discard.is_some() {
            return true;
        }
        if !self.app.must_ask(destination, self.draft_changed(cx)) {
            return false;
        }
        self.cancel_ctrl_hold(cx);
        let restore = window
            .focused(cx)
            .unwrap_or_else(|| self.search_input.focus_handle(cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.pending_discard = Some(DiscardPrompt {
            focus,
            restore,
        });
        cx.notify();
        true
    }

    pub(super) fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ask_discard(Destination::Preview, window, cx) {
            self.exit_right_mode(window, cx);
        }
    }

    fn resume_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prompt) = self.pending_discard.take() {
            self.app.leaving = None;
            window.focus(&prompt.restore, cx);
            cx.notify();
        }
    }

    fn discard_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(prompt), Some(destination)) = (self.pending_discard.take(), self.app.leaving.take()) else {
            return;
        };
        if destination != Destination::PasteOnce {
            self.exit_right_mode(window, cx);
        }
        match destination {
            Destination::PasteOnce => {
                window.focus(&prompt.restore, cx);
                self.paste_edited(window, cx);
            }
            Destination::Preview => {}
            Destination::Tab(tab) => self.switch_to_tab(tab, window, cx),
            Destination::History => self.open_new_history_form(window, cx),
            Destination::Snippet => self.open_new_snippet_form(window, cx),
            Destination::Secret => self.open_new_secret_form(window, cx),
            Destination::Close => self.close_popup(window, cx),
        }
    }

    pub(super) fn render_discard(&self, prompt: &DiscardPrompt, cx: &mut Context<Self>) -> Div {
        let t = self.l10n();
        let p = &self.palette;
        let keep = t.pick(
            "Keep editing (Esc)",
            "編集を続ける (Esc)",
            "继续编辑 (Esc)",
            "계속 편집 (Esc)",
        );
        let (context, question, shortcut, label, id) = if self.pastes_once() {
            let question = if self.app.default_copies() {
                t.pick("Copy without saving changes?", "変更を保存せずにコピーしますか？", "不保存修改直接复制？", "변경 사항을 저장하지 않고 복사할까요?")
            } else {
                t.pick("Paste without saving changes?", "変更を保存せずに貼り付けますか？", "不保存修改直接粘贴？", "변경 사항을 저장하지 않고 붙여넣을까요?")
            };
            ("KopipePasteOnce", question, "Ctrl+Enter", self.paste_once_label(), "draft-paste-once")
        } else {
            ("KopipeDiscard", t.pick(
                "Discard unsaved changes?",
                "保存していない変更を破棄しますか？",
                "放弃未保存的更改？",
                "저장하지 않은 변경 사항을 버릴까요?",
            ), "Ctrl+Shift+D", t.pick("Discard", "破棄する", "放弃更改", "변경 사항 버리기"), "draft-discard")
        };
        div()
            .size_full()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks()),
                ..Font::default()
            })
            .track_focus(&prompt.focus)
            .key_context(context)
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.resume_form(window, cx)))
            .on_action(
                cx.listener(|this, _: &ConfirmDiscard, window, cx| this.discard_form(window, cx)),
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
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_2()
                            .text_xs()
                            .child(
                                action_button(keep, true, p, "draft-keep")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.resume_form(window, cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                action_button(
                                    &format!("{label} ({shortcut})"),
                                    false,
                                    p,
                                    id,
                                )
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 1 {
                                        this.discard_form(window, cx);
                                    }
                                }))
                                .test_support(),
                            ),
                    ),
            )
    }
}
