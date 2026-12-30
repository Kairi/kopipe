use crate::{
    KopipeWindow, PlaceholderField, RightPaneMode, SelectNext, SelectPrev,
    action_button_with_icon, chrome, hex_alpha, icons, make_tooltip,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{Draft, DraftKind};
use kopipe_core::{PasteStrategy, expand_template};

impl KopipeWindow {
    pub(super) fn render_snippet_variable_form(
        &self,
        fields: &[PlaceholderField],
        fields_scroll: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let Some(Draft { kind: DraftKind::Fields { snippet, placeholders, strategy }, .. }) = &self.app.draft
                else {
                    return div().into_any_element();
                };
                let (icon, submit_label) = if *strategy == PasteStrategy::CopyOnly {
                    (icons::COPY, t.copy_btn())
                } else {
                    (icons::PASTE, t.paste_label())
                };
                let has_choices = fields.iter().any(|field| matches!(field, PlaceholderField::Choice { .. }));
                let hint = if has_choices {
                    t.pick(
                        "Tab / Shift+Tab to move · Arrows to choose",
                        "Tab / Shift+Tab で移動 · 矢印キーで選択",
                        "Tab / Shift+Tab 切换字段 · 方向键选择选项",
                        "Tab / Shift+Tab 입력란 이동 · 방향키로 선택",
                    )
                } else {
                    t.pick(
                        "Tab / Shift+Tab to move", "Tab / Shift+Tab で移動",
                        "Tab / Shift+Tab 切换字段", "Tab / Shift+Tab 입력란 이동",
                    )
                };
                let values = self.collect_snippet_form_values(cx);
                let live_preview =
                    expand_template(&snippet.body, &values, &self.app.builtin_context());
                div()
                    .key_context("KopipeFormInput")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2p5()
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SNIPPET, rgb(palette.accent)))
                                    .child(div().truncate().child(snippet.title.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(hint),
                            ),
                    )
                    .child(
                        div()
                            .id("snippet-fields")
                            .v_flex()
                            .gap_2()
                            .max_h(relative(0.6))
                            .overflow_y_scroll()
                            .track_scroll(fields_scroll)
                            .test_support()
                            .children(placeholders.iter().zip(fields.iter()).enumerate().map(
                                |(idx, (ph, field))| match field {
                                    PlaceholderField::Text(ent) => div()
                                        .flex_shrink_0()
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ph.name.clone()),
                                        )
                                        .child(Input::new(ent))
                                        .into_any_element(),
                                    PlaceholderField::Choice { options, selected, focus } => div()
                                        .id(("snippet-choice", idx))
                                        .flex_shrink_0()
                                        .test_support()
                                        .track_focus(focus)
                                        .key_context("KopipeChoice")
                                        .on_action(cx.listener(move |this, _: &SelectPrev, _, cx| {
                                            this.step_snippet_choice(idx, -1, cx);
                                        }))
                                        .on_action(cx.listener(move |this, _: &SelectNext, _, cx| {
                                            this.step_snippet_choice(idx, 1, cx);
                                        }))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(rgba(0))
                                        .focus(|style| style.border_color(rgb(palette.accent)))
                                        .p_1()
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ph.name.clone()),
                                        )
                                        .child(
                                            div().h_flex().flex_wrap().gap_1p5().children(
                                                options.iter().enumerate().map(|(opt_i, opt)| {
                                                    let is_sel = opt_i == *selected;
                                                    let (bg, fg, border_c) = if is_sel {
                                                        (
                                                            rgb(palette.accent),
                                                            rgb(palette.background),
                                                            rgb(palette.accent),
                                                        )
                                                    } else {
                                                        (
                                                            self.inner_alpha(),
                                                            rgb(palette.foreground),
                                                            hex_alpha(palette.border, 0.7),
                                                        )
                                                    };
                                                    div()
                                                        .id(("choice-opt", idx * 100 + opt_i))
                                                        .px_2p5()
                                                        .py_1()
                                                        .rounded_md()
                                                        .text_xs()
                                                        .font_weight(if is_sel { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                                        .border_1()
                                                        .border_color(border_c)
                                                        .bg(bg)
                                                        .text_color(fg)
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if is_sel {
                                                                s.opacity(0.92)
                                                            } else {
                                                                s.bg(rgb(palette.selection_bg))
                                                                    .border_color(rgb(palette.accent))
                                                            }
                                                        })
                                                        .active(|s| s.opacity(0.78))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                if let RightPaneMode::SnippetVariableForm {
                                                                    fields,
                                                                    ..
                                                                } = &mut this.right_mode
                                                                    && let Some(
                                                                        PlaceholderField::Choice {
                                                                            selected,
                                                                            focus,
                                                                            ..
                                                                        },
                                                                    ) = fields.get_mut(idx)
                                                                {
                                                                    *selected = opt_i;
                                                                    window.focus(focus, cx);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(opt.clone())
                                                }),
                                            ),
                                        )
                                        .into_any_element(),
                                },
                            )),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick("Preview", "プレビュー", "预览", "미리보기")),
                            )
                            .child(
                                div()
                                    .id("snippet-var-preview")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(hex_alpha(palette.border, 0.5))
                                    .text_sm()
                                    .child(live_preview),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_end()
                            .gap_2()
                            .text_xs()
                            .child(
                                chrome::button(
                                    "var-back",
                                    icons::CLOSE,
                                    t.cancel_btn(),
                                    Some("Esc"),
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_form(window, cx);
                                    })),
                            )
                            .child(
                                chrome::button(
                                    "var-submit",
                                    icon,
                                    submit_label,
                                    Some("Enter"),
                                    chrome::ButtonTone::Primary,
                                    palette,
                                )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_snippet_form(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
    }

    pub(super) fn render_new_history_form(
        &self,
        body_input: &Entity<TextareaState>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let text = body_input.read(cx).text();
                let line_count = text.lines_len();
                let char_count = text.len_chars();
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
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(icons::PLUS, rgb(palette.accent)))
                                        .child(t.new_text_label(self.app.category)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .truncate()
                                        .child(t.text_size(line_count, char_count)),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .text_xs()
                                .child(
                                    action_button_with_icon(
                                        icons::SNIPPET,
                                        t.pick("As Snippet", "スニペットへ", "转到片段", "스니펫으로"),
                                        false,
                                        palette,
                                        "switch-new-snip",
                                    )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_snippet_form(window, cx);
                                        })).test_support(),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::LOCK,
                                        t.pick("As Secret", "シークレットへ", "转到密钥", "비밀로"),
                                        false,
                                        palette,
                                        "switch-new-sec",
                                    )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_secret_form(window, cx);
                                        })).test_support(),
                                ),
                        ),
                )
                .child(div().flex_1().min_h_0().key_context("KopipeEditor").child(Textarea::new(body_input).h_full()))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .text_xs()
                        .flex_wrap()
                        .child(self.insert_button(compact_preview, cx))
                        .child(self.external_editor_button(compact_preview, cx))
                        .child(div().flex_1())
                        .child(
                            chrome::button(
                                "new-hist-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                (!compact_preview).then_some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })).test_support(),
                        )
                        .child(
                            chrome::button(
                                "new-hist-save",
                                icons::SAVE,
                                t.save_label(),
                                (!compact_preview).then_some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            )
                            .tooltip(make_tooltip("Ctrl+Enter / Ctrl+S"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_new_history_form(window, cx);
                            }))
                            .test_support(),
                        ),
                )
                .into_any_element()
    }

    pub(super) fn render_new_secret_form(
        &self,
        label_input: &Entity<InputState>,
        value_input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        div()
                .key_context("KopipeFormInput")
                .v_flex()
                .flex_1()
                .min_h_0()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.accent))
                        .child(icons::icon_glyph(icons::LOCK, rgb(palette.accent)))
                        .child(t.cmd_new_secret()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(t.pick(
                            "Values are hidden here and encrypted on this device.",
                            "値は伏せ字で表示し、この端末に暗号化して保存します。",
                            "密钥值会隐藏显示，并加密保存在此设备上。",
                            "값은 화면에서 가려지며 이 기기에 암호화되어 저장됩니다.",
                        )),
                )
                .child(Input::new(label_input))
                .child(Input::new(value_input).mask_toggle())
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "new-sec-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                Some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })),
                        )
                        .child(
                            chrome::button(
                                "new-sec-save",
                                icons::SAVE,
                                t.save_label(),
                                Some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_new_secret_form(window, cx);
                                })),
                        ),
                )
                .into_any_element()
    }

    pub(super) fn render_new_snippet_form(
        &self,
        (folder_input, title_input, keyword_input): (&Entity<InputState>, &Entity<InputState>, &Entity<InputState>),
        body_input: &Entity<TextareaState>,
        image_blob_hash: Option<&str>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let preview_img = image_blob_hash
                    .map(|h| self.blob_path_for(h))
                    .filter(|p| p.is_file());
                div()
                .key_context("KopipeSnippetForm")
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
                                .gap_1p5()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(
                                    if preview_img.is_some() { icons::IMAGE } else { icons::SNIPPET },
                                    rgb(palette.accent),
                                ))
                                .child(if self.app.editing_snippet_id().is_some() {
                                    t.edit_snippet()
                                } else if preview_img.is_some() {
                                    t.pick("New image snippet", "新しい画像スニペット", "新建图片片段", "새 이미지 스니펫")
                                } else {
                                    t.pick("New snippet", "新しいスニペット", "新建片段", "새 스니펫")
                                }),
                        )
                        .child(self.insert_button(compact_preview, cx)),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(div().w(px(140.0)).child(Input::new(folder_input)))
                        .child(div().flex_1().child(Input::new(title_input))),
                )
                .children(self.folder_suggestions(folder_input, cx))
                .when_some(preview_img, |el, path| {
                    el.child(
                        div()
                            .h(px(120.0))
                            .w_full()
                            .rounded_md()
                            .bg(rgb(palette.background))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(img(path).max_w_full().max_h_full().object_fit(ObjectFit::Contain)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .key_context("KopipeEditor").child(Textarea::new(body_input).h_full()),
                )
                .child(
                    div().h_flex().items_center().gap_2().text_xs().text_color(rgb(palette.muted))
                        .child(t.pick("Keyword", "キーワード", "关键词", "키워드"))
                        .child(div().flex_1().min_w_0().child(Input::new(keyword_input))),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "new-snip-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                Some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            ).test_support().on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                }),
                            ),
                        )
                        .child(
                            chrome::button(
                                "new-snip-save",
                                icons::SAVE,
                                t.save_label(),
                                Some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            ).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.save_new_snippet_form(window, cx);
                                }),
                            ),
                        ),
                )
                .into_any_element()
    }
}
