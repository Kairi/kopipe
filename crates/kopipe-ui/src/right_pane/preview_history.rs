use crate::{
    CreateBundle, KopipeWindow, RightPaneMode, TogglePin, action_button, action_button_with_icon,
    backend, chrome, drag_out::PictureDrag, format_bytes, hex_alpha, highlight, icons,
    image_editor::ImageEditTool, make_tooltip, pin_icon,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{CategoryTab, Picked};
use kopipe_core::{ColorFormat, ContentKind, HistoryItem, PasteStrategy, TextTransform, UiLanguage, parse_color};

impl KopipeWindow {
    pub(crate) fn selected_rich_text(&self) -> Option<(&str, &str)> {
        if self.app.category.is_active_history() && self.app.history_selection_lost {
            return None;
        }
        let rows = self.app.visible_rows();
        let kopipe_app::Row::Clip(item) = self.app.row(&rows, self.app.selected_idx)? else {
            return None;
        };
        Some((item.text_content.as_deref()?, item.html_content.as_deref()?))
    }

    pub(crate) fn paste_rich_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plain, html)) = self.selected_rich_text() else { return };
        let target = self.app.target_window.clone();
        // wl-copy would paste the markup itself into a terminal.
        let app = target.as_ref().map(|window| window.app_class.as_str());
        let write = if cfg!(target_os = "linux")
            && self.app.config.effective_paste_strategy(app) == PasteStrategy::CtrlShiftV
        {
            backend::paste_text(plain.into(), PasteStrategy::Auto, target)
        } else {
            let step = kopipe_core::PasteStep::RichText { plain: plain.into(), html: html.into() };
            backend::paste_steps(vec![step], PasteStrategy::Auto, target)
        };
        self.finish_paste(write, window, cx);
    }

    pub(crate) fn paste_as_markdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plain, html)) = self.selected_rich_text() else { return };
        let markdown = kopipe_core::html_to_markdown(html);
        let text = if markdown.is_empty() { plain.into() } else { markdown };
        let write = backend::paste_text(text, PasteStrategy::Auto, self.app.target_window.clone());
        self.finish_paste(write, window, cx);
    }

    pub(super) fn render_history_preview(
        &self,
        now: i64,
        selected_history_item: Option<&HistoryItem>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let Some(item) = selected_history_item else {
                    return div().flex_1().into_any_element();
                };
                let img_path = self.image_preview_path(item);
                let parsed_color = if item.kind == ContentKind::Color {
                    item.text_content.as_deref().and_then(parse_color)
                } else {
                    None
                };

                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2p5()
                    .when(compact_preview, |el| el.gap_1p5())
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(
                                        if kopipe_core::is_agent_prompt_or_response(
                                            item.source_app.as_deref(),
                                        ) {
                                            icons::SPARKLE
                                        } else {
                                            icons::content_kind_icon(item.kind)
                                        },
                                        rgb(palette.accent),
                                    ))
                                    .when(item.pinned, |el| {
                                        el.child(pin_icon(rgb(palette.accent)))
                                    })
                                    .child(self.l10n().content_kind(item.kind)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child({
                                        let source = kopipe_app::row_metadata(item, t);
                                        let remote = kopipe_app::remote_hostname(item, &self.app.hostname)
                                            .map(|h| format!("@{h}"));
                                        let base = match remote {
                                            Some(host) if source.is_empty() => host,
                                            Some(host) => format!("{source} · {host}"),
                                            None => source,
                                        };
                                        if !self.expanded_preview || compact_preview {
                                            base
                                        } else {
                                            let uses = self.l10n().use_count(item.use_count);
                                            [base, uses, format_bytes(item.byte_size)].into_iter()
                                                .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
                                        }
                                    }),
                            )
                            .when(self.app.category.is_active_history(), |el| {
                                let pinned = item.pinned;
                                let pin_hover = if pinned {
                                    hex_alpha(palette.accent, 0.85)
                                } else {
                                    hex_alpha(palette.selection_bg, 0.72)
                                };
                                let edit_hover = hex_alpha(palette.selection_bg, 0.72);
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("history-pin-btn")
                                                .test_support()
                                                .cursor_pointer()
                                                .rounded_sm()
                                                .p_1()
                                                .when(pinned, |el| el.bg(rgb(palette.accent)))
                                                .hover(move |s| s.bg(pin_hover))
                                                .tooltip(make_tooltip(format!(
                                                    "{} ({})",
                                                    if pinned {
                                                        t.pick("Unpin", "ピン解除", "取消固定", "고정 해제")
                                                    } else {
                                                        t.pick("Pin", "ピン留め", "固定", "고정")
                                                    },
                                                    self.key_label(kopipe_core::UiKeyAction::TogglePin),
                                                )))
                                                .child(icons::icon_glyph(
                                                    icons::PIN,
                                                    rgb(if pinned { palette.background } else { palette.muted }),
                                                ))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_pin(&TogglePin, window, cx);
                                                    window.focus(&this.search_input.focus_handle(cx), cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("history-edit-btn")
                                                .test_support()
                                                .cursor_pointer()
                                                .rounded_sm()
                                                .p_1()
                                                .hover(move |s| s.bg(edit_hover))
                                                .tooltip(make_tooltip(format!(
                                                    "{} ({})",
                                                    t.pick("Edit", "編集", "编辑", "편집"),
                                                    self.key_label(kopipe_core::UiKeyAction::EditSelected),
                                                )))
                                                .child(icons::icon_glyph(icons::PENCIL, rgb(palette.muted)))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_inline_edit(window, cx);
                                                })),
                                        )
                                        .child(self.pick_button(item.id, cx))
                                        .child(self.move_to_trash_button(item.id, cx)),
                                )
                            }),
                    )
                    .when(item.html_content.is_some(), |el| {
                        el.child(
                            div().h_flex().items_center().flex_wrap().gap_1p5()
                                .child(
                                    div().id("history-html").test_support().text_xs().rounded_sm().px_1()
                                        .bg(hex_alpha(palette.accent, 0.12))
                                        .text_color(rgb(palette.muted))
                                        .child("HTML"),
                                )
                                .child(
                                    action_button(t.paste_rich_btn(), false, palette, "paste-rich-html")
                                        .test_support()
                                        .on_click(cx.listener(|this, _, w, cx| this.paste_rich_html(w, cx))),
                                )
                                .child(
                                    action_button(t.paste_markdown_btn(), false, palette, "paste-markdown")
                                        .test_support()
                                        .on_click(cx.listener(|this, _, w, cx| this.paste_as_markdown(w, cx))),
                                ),
                        )
                    })
                    .when(self.app.category == CategoryTab::Trash, |el| {
                        el.child(self.trash_buttons(item.id, cx))
                    })
                    .children(parsed_color.clone().map(|base_color| {
                        let (dh, ds, dl) = self.app.color_adjust;
                        let color = base_color.adjust_hsl(dh, ds, dl);
                        let swatch = color.to_u32_rgb();
                        let adjusted = dh.abs() > 0.01 || ds.abs() > 0.01 || dl.abs() > 0.01;
                        div()
                            .v_flex()
                            .gap_2()
                            .p_2p5()
                            .rounded_md()
                            .bg(rgb(palette.background))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w(px(48.0))
                                                    .h(px(48.0))
                                                    .rounded_md()
                                                    .border_1()
                                                    .border_color(rgb(palette.border))
                                                    .bg(rgb(swatch)),
                                            )
                                            .child(
                                                div()
                                                    .v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(palette.foreground))
                                                            .child(color.to_hex()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(t.pick(
                                                                "Adjust HSL or click any format to paste",
                                                                "HSL を調整するか、下の形式をクリックして貼り付け",
                                                                "调整 HSL 或点击下方格式粘贴",
                                                                "HSL을 조정하거나 아래 형식을 클릭해 붙여넣기",
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when(adjusted, |el| {
                                        el.child(
                                            action_button_with_icon(
                                                icons::RESTORE,
                                                t.pick("Reset", "リセット", "重置", "초기화"),
                                                false,
                                                palette,
                                                "color-reset",
                                            )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app.color_adjust = (0.0, 0.0, 0.0);
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .text_xs()
                                    .child(
                                        action_button("H -15°", false, palette, "clr-h-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.0 -= 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("H +15°", false, palette, "clr-h-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.0 += 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S -10%", false, palette, "clr-s-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.1 -= 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S +10%", false, palette, "clr-s-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.1 += 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L -8%", false, palette, "clr-l-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.2 -= 8.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L +8%", false, palette, "clr-l-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.2 += 8.0;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .children(ColorFormat::ALL.iter().copied().enumerate().map(|(fi, fmt)| {
                                let formatted = color.format_as(fmt);
                                let paste_val = formatted.clone();
                                let row_hover = hex_alpha(palette.selection_bg, 0.72);
                                let row_active = hex_alpha(palette.selection_bg, 0.95);
                                div()
                                    .id(("color-fmt-row", fi))
                                    .h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(self.surface_alpha())
                                    .border_1()
                                    .border_color(hex_alpha(palette.border, 0.55))
                                    .hover(move |s| s.bg(row_hover))
                                    .active(move |s| s.bg(row_active))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let write = backend::paste_text(
                                            paste_val.clone(),
                                            PasteStrategy::Auto,
                                            this.app.target_window.clone(),
                                        );
                                        this.finish_paste(write, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.accent))
                                            .child(fmt.label()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(formatted),
                                    )
                            }))
                    }))
                    .children(img_path.map(|path| {
                        let ocr_path = path.clone();
                        let img_item_id = item.id;
                        let existing_ocr = item.image_text().map(str::to_string);
                        let sensitive_findings = existing_ocr
                            .as_deref()
                            .map(kopipe_core::detect_sensitive_in_ocr)
                            .unwrap_or_default();
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_2()
                            .when(!sensitive_findings.is_empty(), |el| {
                                let warning = format!(
                                    "{}: {}",
                                    t.pick(
                                        "Sensitive content detected in screenshot",
                                        "スクリーンショット内に機密情報を検出しました",
                                        "截图中检测到敏感内容",
                                        "스크린샷에서 민감한 정보가 감지되었습니다",
                                    ),
                                    sensitive_findings.join(", ")
                                );
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(palette.surface))
                                        .border_1()
                                        .border_color(rgb(0xF59E0B))
                                        .text_xs()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .text_color(rgb(0xF59E0B))
                                                .child(icons::icon_glyph(
                                                    icons::WARN,
                                                    rgb(0xF59E0B),
                                                ))
                                                .child(warning),
                                        )
                                        .child(
                                            action_button_with_icon(
                                                icons::MOSAIC,
                                                t.pick("Blur / Mosaic", "モザイクで隠す", "打码 / 模糊", "모자이크 / 흐리게"),
                                                true,
                                                palette,
                                                "img-auto-blur-btn",
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_inline_edit(window, cx);
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.tool = ImageEditTool::Mosaic;
                                                    cx.notify();
                                                }
                                            })),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("img-preview-zoom")
                                    .map(|el| {
                                        let drag = PictureDrag::Row(Box::new(Picked::from(kopipe_app::Row::Clip(item))));
                                        self.zoom_picture(el, drag, path.clone(), cx)
                                    })
                                    .test_support()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .child(img(path).max_w_full().max_h_full().object_fit(ObjectFit::Contain)),
                            )
                            .when_some(existing_ocr, |el, ocr| {
                                let ocr_len = ocr.chars().count();
                                let ocr_for_copy = ocr.clone();
                                let ocr_for_paste = ocr.clone();
                                el.child(
                                    div()
                                        .v_flex()
                                        .gap_1()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .border_1()
                                        .border_color(rgb(palette.border))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(palette.accent))
                                                        .child(icons::icon_glyph(
                                                            icons::OCR,
                                                            rgb(palette.accent),
                                                        ))
                                                        .child(match self.l10n().0 {
                                                            UiLanguage::En => format!("OCR ({ocr_len} chars)"),
                                                            UiLanguage::Ja => format!("OCR ({ocr_len} 文字)"),
                                                            UiLanguage::Zh => format!("OCR ({ocr_len} 字)"),
                                                            UiLanguage::Ko => format!("OCR ({ocr_len}자)"),
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .text_xs()
                                                        .child(
                                                            action_button_with_icon(
                                                                icons::COPY,
                                                                self.l10n().copy_ocr_btn(),
                                                                false,
                                                                palette,
                                                                "copy-img-ocr-btn",
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let n =
                                                                        ocr_for_copy.chars().count();
                                                                    let write = backend::paste_text(
                                                                        ocr_for_copy.clone(),
                                                                        PasteStrategy::CopyOnly,
                                                                        this.app.target_window.clone(),
                                                                    );
                                                                    this.show_copy_result(
                                                                        write,
                                                                        format!("{} ({n})", t.pick("Copied OCR text", "OCR テキストをコピーしました", "已复制 OCR 文字", "OCR 텍스트를 복사했습니다")),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            action_button_with_icon(
                                                                icons::PASTE,
                                                                self.l10n().paste_ocr_btn(),
                                                                true,
                                                                palette,
                                                                "paste-img-ocr-btn",
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let write = backend::paste_text(
                                                                        ocr_for_paste.clone(),
                                                                        PasteStrategy::Auto,
                                                                        this.app.target_window.clone(),
                                                                    );
                                                                    this.finish_paste(write, window, cx);
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("img-ocr-preview-scroll")
                                                .max_h(px(92.0))
                                                .overflow_y_scroll()
                                                .text_xs()
                                                .text_color(rgb(palette.foreground))
                                                .child(ocr),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .justify_end()
                                    .gap_2()
                                    .text_xs()
                                    .child(
                                        action_button_with_icon(
                                            icons::OCR,
                                            self.l10n().ocr_extract_btn(),
                                            false,
                                            palette,
                                            "open-img-ocr",
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let p = ocr_path.clone();
                                            let target = this.app.target_window.clone();
                                            let language = UiLanguage::resolve(&this.app.config.ui.language);
                                            this.show_toast(t.pick("Running OCR...", "文字を抽出しています…", "正在识别文字…", "텍스트를 추출하는 중…"), cx);
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move { backend::read_image_text(img_item_id, &p, language) })
                                                    .await;
                                                let _ = this.update(cx, |this, cx| match res {
                                                    Ok(item) if item.image_text().is_some() => {
                                                        this.update_details(&item, cx);
                                                        let text = item.image_text().unwrap_or_default();
                                                        let n = text.chars().count();
                                                        let write = backend::paste_text(
                                                            text.to_owned(),
                                                            PasteStrategy::CopyOnly,
                                                            target,
                                                        );
                                                        this.show_copy_result(
                                                            write,
                                                            format!("{} ({n})", t.pick("OCR text indexed & copied", "抽出した文字をコピーしました", "已复制识别出的文字", "추출한 텍스트를 복사했습니다")),
                                                            cx,
                                                        );
                                                    }
                                                    Ok(_) => this.show_toast(
                                                        t.pick("OCR found no text", "文字が見つかりませんでした", "未识别到文字", "텍스트를 찾지 못했습니다"),
                                                        cx,
                                                    ),
                                                    Err(err) => this.show_toast(
                                                        format!("{}: {err}", t.pick("OCR error", "文字を抽出できませんでした", "识别失败", "텍스트를 추출하지 못했습니다")),
                                                        cx,
                                                    ),
                                                });
                                            })
                                            .detach();
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "preview-img-save-file",
                                            icons::SAVE,
                                            t.save_file(),
                                            Some("Ctrl+Shift+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_to_file(&this.app.shown_row(), cx);
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "preview-img-to-snippet",
                                            icons::SNIPPET,
                                            t.pick("Snippet", "スニペット", "片段", "스니펫"),
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let Some(clip) = this
                                                .app
                                                .active_history_slice()
                                                .iter()
                                                .find(|i| i.id == img_item_id)
                                                .cloned()
                                            else {
                                                return;
                                            };
                                            let Some(hash) = clip.blob_hash.clone() else {
                                                return;
                                            };
                                            let ocr = clip.image_text().unwrap_or("");
                                            let fallback_word = this.l10n().pick("Image", "画像", "图片", "이미지");
                                            let snip_title: String = if !ocr.trim().is_empty() {
                                                ocr.lines().next().unwrap_or(fallback_word).trim().chars().take(36).collect()
                                            } else {
                                                match (clip.image_width, clip.image_height) {
                                                    (Some(w), Some(h)) => format!("{fallback_word} {w}x{h}"),
                                                    _ => fallback_word.to_string(),
                                                }
                                            };
                                            this.open_snippet_form(
                                                this.app.category,
                                                ("", &snip_title, ocr),
                                                Some(hash),
                                                None,
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .child({
                                        let edit_key = self.key_label(kopipe_core::UiKeyAction::EditSelected);
                                        chrome::button(
                                            "open-img-edit",
                                            icons::PENCIL,
                                            t.pick("Edit Image", "画像を編集", "编辑图片", "이미지 편집"),
                                            Some(&edit_key),
                                            chrome::ButtonTone::Primary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_inline_edit(window, cx);
                                        }))
                                    }),
                            )
                    }))
                    .when(item.kind != ContentKind::Image && parsed_color.is_none(), |el| {
                        let item_id = item.id;
                        let preview = self.text_preview.as_ref().expect("selected text preview");
                        let line_count = preview.line_count;
                        let char_count = preview.char_count;
                        let quick_action = |icon, label: &'static str, key: Option<&str>, id| {
                            let (caption, shown_key) = if compact_preview { ("", None) } else { (label, key) };
                            chrome::button(id, icon, caption, shown_key, chrome::ButtonTone::Secondary, palette)
                                .when(compact_preview, |el| el.px_1p5().tooltip(make_tooltip(label)))
                        };
                        let reader_key = self.key_label(kopipe_core::UiKeyAction::OpenReader);
                        el.when(item.kind == ContentKind::Url, |el| {
                            el.child(self.link_card(item, compact_preview, cx))
                        })
                        .child({
                            div()
                                .id(preview.scroll_id.clone())
                                .test_support()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_3()
                                .when(compact_preview, |el| el.p_2())
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .child(highlight::styled_text_with_ranges(
                                    preview.text.clone(),
                                    preview.syntax,
                                    palette,
                                    &preview.ranges,
                                ))
                        })
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .when(compact_preview, |el| el.hidden())
                                        .text_color(rgb(palette.muted))
                                        .child({
                                            let count = self.l10n().text_size(line_count, char_count);
                                            if preview.clipped { format!("{count} · {reader_key}") } else { count }
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .child(
                                            quick_action(icons::READER, t.pick("Read", "閲覧", "阅读", "읽기"), Some(&reader_key), "quick-reader-view")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_reader_view(window, cx);
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SAVE, self.l10n().save_file(), None, "quick-save-file")
                                            .test_support()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_to_file(&this.app.shown_row(), cx);
                                            })),
                                        )
                                        .when_some(preview.quick_transform, |el, transform| {
                                            let (icon, id) = if transform == TextTransform::StripUrlTracking {
                                                (icons::LINK, "quick-clean-url")
                                            } else {
                                                (icons::CODE_TAGS, "quick-pretty-json")
                                            };
                                            el.child(
                                                quick_action(icon, t.transform_title(transform), None, id)
                                                    .test_support()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.paste_transform(transform, Some(item_id), window, cx);
                                                    })),
                                            )
                                        })
                                        .when(line_count > 1, |el| {
                                            el.child(
                                                quick_action(icons::SINGLE_LINE, self.l10n().copy_single_line(), None, "quick-single-line")
                                                .when(!compact_preview, |el| {
                                                    el.tooltip(make_tooltip(self.l10n().tip_join_single_line()))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let Some(text) = this.app.history_action_text(item_id) else { return };
                                                    let Ok(single_line) = TextTransform::SingleLine.apply(&text) else { return };
                                                    let write = backend::paste_text(
                                                        single_line,
                                                        PasteStrategy::CopyOnly,
                                                        this.app.target_window.clone(),
                                                    );
                                                    this.show_copy_result(write, t.pick("Copied as single line", "1行にまとめてコピーしました", "已复制为单行", "한 줄로 복사했습니다"), cx);
                                                })),
                                            )
                                        })
                                        .when(
                                            kopipe_core::is_agent_prompt_or_response(
                                                item.source_app.as_deref(),
                                            ),
                                            |el| {
                                                el.child(
                                                    quick_action(icons::SPARKLE, self.l10n().promote_template(), Some("Ctrl+T"), "quick-promote-prompt")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.promote_to_snippet(&this.app.shown_row(), window, cx);
                                                    })),
                                                )
                                            },
                                        )
                                        .child(
                                            quick_action(icons::PACKAGE, t.pick("Bundle", "バンドル", "打包", "번들"), Some("Ctrl+B"), "quick-bundle-agent")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_bundle_action(
                                                    &CreateBundle,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SNIPPET, self.l10n().pick("Snippet", "スニペット", "片段", "스니펫"), None, "quick-to-snippet")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let Some(text) = this.app.history_action_text(item_id) else { return };
                                                let snip_body = text.into_owned();
                                                let snip_title: String = snip_body.lines().next()
                                                    .unwrap_or("Snippet").trim().chars().take(36).collect();
                                                this.open_new_snippet_prefilled(
                                                    this.app.category,
                                                    "",
                                                    &snip_title,
                                                    &snip_body,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    .when(self.expanded_preview && !compact_preview, |el| el.child({
                        let app_name = item
                            .source_app
                            .clone()
                            .unwrap_or_else(|| t.pick("Unknown app", "不明なアプリ", "未知应用", "알 수 없는 앱").to_string());
                        let win_title = item
                            .source_title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(|s| {
                                let t: String = s.chars().take(28).collect();
                                format!(" · {t}")
                            })
                            .unwrap_or_default();
                        let short_hash: String = item.content_hash.chars().take(8).collect();
                        let mime_first = item
                            .mime_types
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "text/plain".to_string());
                        div()
                            .id("history-preview-details")
                            .test_support()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!(
                                "{app_name}{win_title} · {mime_first} · #{short_hash}"
                            ))
                            .child(self.l10n().relative_time(now, item.created_at_ms))
                    }))
                    .into_any_element()
    }
}
