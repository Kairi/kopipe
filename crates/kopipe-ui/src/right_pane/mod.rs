mod forms_view;
mod image_edit;
mod preview_history;
mod preview_tabs;

use crate::{
    ConfirmEditPaste, KopipeWindow, RightPaneMode, action_button_with_icon, chrome, icons,
    make_tooltip,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{CategoryTab, TimelineEntry};
use kopipe_core::HistoryItem;

impl KopipeWindow {
    pub(crate) fn render_right_pane(
        &self,
        now: i64,
        selected_history_item: Option<&HistoryItem>,
        timeline_entry: Option<(usize, &TimelineEntry)>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                self.render_inline_text_edit(editor, compact_preview, cx)
            }
            RightPaneMode::InlineImageEdit(state) => self.render_inline_image_edit(state, cx),
            RightPaneMode::SnippetVariableForm {
                fields,
                fields_scroll,
                ..
            } => self.render_snippet_variable_form(fields, fields_scroll, cx),
            RightPaneMode::NewHistoryForm { body_input, .. } => {
                self.render_new_history_form(body_input, compact_preview, cx)
            }
            RightPaneMode::NewSecretForm {
                label_input,
                value_input,
            } => self.render_new_secret_form(label_input, value_input, cx),
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
                keyword_input,
                image_blob_hash,
            } => self.render_new_snippet_form(
                (folder_input, title_input, keyword_input),
                body_input,
                image_blob_hash.as_deref(),
                compact_preview,
                cx,
            ),
            RightPaneMode::Preview => match self.app.category {
                CategoryTab::Snippets => self.render_snippets_preview(cx),
                CategoryTab::Files => self.render_files_preview(now, cx),
                CategoryTab::Timeline => {
                    self.render_timeline_preview(now, timeline_entry, compact_preview, cx)
                }
                CategoryTab::Secrets => self.render_secrets_preview(now, cx),
                CategoryTab::Shell => self.render_shell_preview(now, cx),
                _ => self.render_history_preview(now, selected_history_item, compact_preview, cx),
            },
        }
    }

    fn render_inline_text_edit(
        &self,
        editor: &Entity<TextareaState>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let text = editor.read(cx).text();
                let line_count = text.lines_len();
                let char_count = text.len_chars();
                let tool = |icon, label: &'static str, id| {
                    let caption = if compact_preview { "" } else { label };
                    action_button_with_icon(icon, caption, false, palette, id)
                        .when(compact_preview, |el| el.px_1p5().tooltip(make_tooltip(label)))
                };
                let save_action = |icon, label, key: &'static str, primary, id| {
                    let tone = if primary {
                        chrome::ButtonTone::Primary
                    } else {
                        chrome::ButtonTone::Secondary
                    };
                    if compact_preview {
                        chrome::button(id, "", label, None, tone, palette).px_1p5()
                    } else {
                        chrome::button(id, icon, label, Some(key), tone, palette)
                    }
                };
                let ed_trim = editor.clone();
                let ed_single = editor.clone();
                let ed_json = editor.clone();
                let ed_code = editor.clone();
                let ed_quote = editor.clone();
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.accent))
                                            .child(icons::icon_glyph(
                                                icons::PENCIL,
                                                rgb(palette.accent),
                                            ))
                                            .child(self.l10n().inline_edit_title()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .truncate()
                                            .child(t.text_size(line_count, char_count)),
                                    ),
                            )
                            .child(self.insert_button(compact_preview, cx)),
                    )
                    // One-click text transform toolbar + opt-in external editor
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(
                                        tool(icons::CUT, t.pick("Trim", "前後の空白を削除", "去除首尾空白", "앞뒤 공백 제거"), "edit-tf-trim")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let v = ed_trim.read(cx).value().trim().to_string();
                                                ed_trim.update(cx, |s, cx| s.set_value(v, window, cx));
                                                this.show_toast(t.pick("Trimmed whitespace", "前後の空白を削除しました", "已去除首尾空白", "앞뒤 공백을 제거했습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::SINGLE_LINE, t.pick("Join lines", "1行に結合", "合并为单行", "한 줄로 합치기"), "edit-tf-single")
                                        .when(!compact_preview, |el| el.tooltip(make_tooltip(t.tip_join_single_line())))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let v = ed_single
                                                    .read(cx)
                                                    .value()
                                                    .split_whitespace()
                                                    .collect::<Vec<_>>()
                                                    .join(" ");
                                                ed_single.update(cx, |s, cx| s.set_value(v, window, cx));
                                                this.show_toast(t.pick("Joined into single line", "1行に結合しました", "已合并为单行", "한 줄로 합쳤습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::CODE_JSON, t.pick("Format JSON", "JSON を整形", "格式化 JSON", "JSON 정렬"), "edit-tf-json")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_json.read(cx).value().to_string();
                                                match kopipe_core::format_json_pretty(&raw) {
                                                    Ok(pretty) => {
                                                        ed_json.update(cx, |s, cx| s.set_value(pretty, window, cx));
                                                        this.show_toast(t.pick("Formatted JSON", "JSON を整形しました", "已格式化 JSON", "JSON을 정렬했습니다"), cx);
                                                    }
                                                    Err(_) => this.show_toast(t.pick("Not valid JSON", "JSON として読み取れません", "不是有效的 JSON", "올바른 JSON이 아닙니다"), cx),
                                                }
                                            })),
                                    )
                                    .child(
                                        tool(icons::CODE_TAGS, t.pick("Code Block", "コードブロック", "代码块", "코드 블록"), "edit-tf-code")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_code.read(cx).value().to_string();
                                                let wrapped = format!("```\n{}\n```", raw.trim_end());
                                                ed_code.update(cx, |s, cx| s.set_value(wrapped, window, cx));
                                                this.show_toast(t.pick("Wrapped in code block", "コードブロックで囲みました", "已包裹为代码块", "코드 블록으로 감쌌습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::QUOTE, t.pick("Quote", "引用", "引用", "인용"), "edit-tf-quote")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_quote.read(cx).value().to_string();
                                                let quoted = raw
                                                    .lines()
                                                    .map(|l| format!("> {l}"))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                ed_quote.update(cx, |s, cx| s.set_value(quoted, window, cx));
                                                this.show_toast(t.pick("Quoted lines", "引用形式にしました", "已添加引用前缀", "인용 형식으로 변환했습니다"), cx);
                                            })),
                                    ),
                            )
                            .child(self.external_editor_button(compact_preview, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .id("edit-body").test_support()
                            .key_context("KopipeEditor").child(Textarea::new(editor).h_full()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                tool(icons::SAVE, t.save_file(), "edit-save-file")
                                .when(!compact_preview, |el| el.tooltip(make_tooltip("Ctrl+Shift+S")))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_current_to_file(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        save_action(icons::CLOSE, self.l10n().cancel_btn(), "Esc", false, "edit-cancel")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel_form(window, cx);
                                            })),
                                    )
                                    .child(
                                        save_action(icons::SAVE, t.save_only(), "Ctrl+Alt+S", true, "edit-save-only")
                                            .tooltip(make_tooltip("Ctrl+Alt+S"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_inline_text_edit(false, window, cx);
                                            }))
                                            .test_support(),
                                    )
                                    .child(
                                        save_action(
                                            icons::SAVE,
                                            self.save_edit_label(),
                                            "Ctrl+S",
                                            false,
                                            "edit-save-paste",
                                        )
                                        .tooltip(make_tooltip("Ctrl+S"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_inline_text_edit(true, window, cx);
                                        }))
                                        .test_support(),
                                    )
                                    .child(
                                        save_action(
                                            icons::PASTE,
                                            self.paste_once_label(),
                                            "Ctrl+Enter",
                                            false,
                                            "edit-paste",
                                        )
                                        .tooltip(make_tooltip("Ctrl+Enter"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_edit_paste(&ConfirmEditPaste, window, cx);
                                            })).test_support(),
                                    ),
                            ),
                    )
                    .into_any_element()
    }
}
