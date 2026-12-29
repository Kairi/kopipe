use crate::{
    DeleteSelected, KopipeWindow, MoveToFolder, backend, chrome, drag_out::PictureDrag, folders,
    format_bytes, highlight, icons, pin_icon, render_empty_state,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{Picked, TimelineEntry, TimelineSource};
use kopipe_core::{PasteStrategy, expand_template, extract_custom_placeholders};
use kopipe_platform::shorten_display_dir;
use std::collections::BTreeMap;

impl KopipeWindow {
    pub(super) fn render_snippets_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                    let visible = self.app.visible_snippets();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(snip) = visible.get(idx).copied() else {
                        return render_empty_state(
                            icons::SNIPPET,
                            self.l10n().empty_snippets(&self.key_label(kopipe_core::UiKeyAction::NewItem)),
                            false,
                            palette,
                        );
                    };
                    let snip_img = self.snippet_image_path(snip);
                    if let Some(img_path) = snip_img {
                        let drag = PictureDrag::Row(Box::new(Picked::Snippet(snip.clone())));
                        return div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_2p5()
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
                                            .text_color(rgb(palette.accent))
                                            .child(icons::icon_glyph(icons::IMAGE, rgb(palette.accent)))
                                            .child(snip.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .children(self.folder_tag(snip))
                                            .child(self.l10n().use_count(snip.use_count)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("snip-img-preview")
                                    .flex_1()
                                    .min_h_0()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|el| self.zoom_picture(el, drag, img_path.clone(), cx))
                                    .child(
                                        img(img_path)
                                            .max_w_full()
                                            .max_h_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                    .test_support(),
                            )
                            .when(!snip.body.trim().is_empty(), |el| {
                                el.child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(snip.body.clone()),
                                )
                            })
                            .into_any_element();
                    }
                    let vars = extract_custom_placeholders(&snip.body);
                    let preview =
                        expand_template(&snip.body, &BTreeMap::new(), &self.app.builtin_context());
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2p5()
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
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(
                                            icons::SNIPPET,
                                            rgb(palette.accent),
                                        ))
                                        .child(snip.title.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .children(self.folder_tag(snip))
                                        .child(self.l10n().use_count(snip.use_count)),
                                ),
                        )
                        .when(!vars.is_empty(), |el| {
                            el.child(div().h_flex().gap_1p5().text_xs().children(vars.iter().map(
                                |v| {
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(palette.background))
                                        .text_color(rgb(palette.accent))
                                        .child(format!("{{{{{}}}}}", v.name))
                                },
                            )))
                        })
                        .child(
                            div()
                                .id(("snip-body-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .child(highlight::match_text(
                                    snip.body.clone(),
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                    false,
                                )),
                        )
                        .when(preview != snip.body || !vars.is_empty(), |el| {
                            el.child(
                                div()
                                    .v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(t.pick("Expanded preview", "展開結果", "展开结果", "치환 미리보기")),
                                    )
                                    .child(
                                        div()
                                            .id(("snip-expanded-scroll", idx))
                                            .max_h(px(120.0))
                                            .overflow_y_scroll()
                                            .p_2()
                                            .rounded_md()
                                            .bg(self.inner_alpha())
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(preview),
                                    ),
                            )
                        })
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.copy_btn()
                            } else {
                                t.paste_label()
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1p5()
                                        .child(
                                            chrome::button(
                                                "snip-move-btn",
                                                icons::FOLDER,
                                                folders::FolderPrompt::Move.title(t),
                                                Some("Ctrl+M"),
                                                chrome::ButtonTone::Secondary,
                                                palette,
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.move_to_folder(&MoveToFolder, window, cx);
                                            })),
                                        )
                                        .child({
                                            let delete_key = self.key_label(kopipe_core::UiKeyAction::DeleteSelected);
                                            chrome::button(
                                                "snip-delete-btn",
                                                icons::TRASH,
                                                t.pick("Delete", "削除", "删除", "삭제"),
                                                Some(&delete_key),
                                                chrome::ButtonTone::Danger,
                                                palette,
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.delete_selected(&DeleteSelected, window, cx);
                                            }))
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1p5()
                                        .when(!copies, |el| {
                                            el.child(
                                                chrome::button(
                                                    "snip-copy-btn",
                                                    icons::COPY,
                                                    t.copy_btn(),
                                                    Some("Shift+Enter"),
                                                    chrome::ButtonTone::Secondary,
                                                    palette,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                                })),
                                            )
                                        })
                                        .child(
                                            chrome::button(
                                                "snip-paste-btn",
                                                primary_icon,
                                                primary_label,
                                                Some("Enter"),
                                                chrome::ButtonTone::Primary,
                                                palette,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                            })),
                                        ),
                                )
                        })
                        .into_any_element()
    }

    pub(super) fn render_files_preview(&self, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                    let visible = self.app.visible_recent_files();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(file) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.files_loaded {
                            (icons::SYNC, t.loading_files(), true)
                        } else {
                            (icons::FOLDER, t.empty_files(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let path_display = file.path.to_string_lossy().to_string();
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image, palette);
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2p5()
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
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(f_icon, f_icon_color))
                                        .child(file.file_name.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(icons::icon_glyph(
                                            icons::FOLDER,
                                            rgb(palette.muted),
                                        ))
                                        .child(format!(
                                            "{} · {}",
                                            file.folder_label,
                                            format_bytes(file.byte_size)
                                        )),
                                ),
                        )
                        .when(file.is_image, |el| {
                            el.child(
                                div()
                                    .id("file-preview")
                                    .map(|el| {
                                        let drag = PictureDrag::Row(Box::new(Picked::File(file.clone())));
                                        self.zoom_picture(el, drag, file.path.clone(), cx)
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
                                    .child(
                                        img(file.path.clone())
                                            .max_w_full()
                                            .max_h_full()
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .v_flex()
                                .gap_1()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(palette.foreground))
                                        .child(path_display),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.muted))
                                        .child(format!(
                                            "{} {}",
                                            self.l10n().pick("Modified", "更新", "修改于", "수정"),
                                            self.l10n().relative_time(now, file.modified_ms)
                                        )),
                                ),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.pick("Copy Path", "パスをコピー", "复制路径", "경로 복사")
                            } else {
                                t.paste_label()
                            };
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "file-copy-path",
                                            icons::COPY,
                                            t.pick("Copy Path", "パスをコピー", "复制路径", "경로 복사"),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "file-paste-uri",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                        })
                        .into_any_element()
    }

    pub(super) fn render_timeline_preview(
        &self,
        now: i64,
        timeline_entry: Option<(usize, &TimelineEntry)>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
                    let Some((idx, entry)) = timeline_entry else {
                        return render_empty_state(
                            icons::HISTORY,
                            self.l10n().empty_timeline(),
                            false,
                            palette,
                        );
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, self.l10n().pick("Copy", "コピー", "复制", "복사"), rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, self.l10n().pick("Command", "コマンド", "命令", "명령"), rgb(palette.success())),
                    };
                    let copies = self.app.default_copies();
                    let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                    let primary_label = if copies {
                        self.l10n().copy_btn()
                    } else {
                        self.l10n().paste_label()
                    };
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_3()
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
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(badge_color)
                                        .child(icons::icon_glyph(badge_icon, badge_color))
                                        .child(format!("{badge} · {}", entry.origin)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(self.l10n().relative_time(now, entry.timestamp_ms)),
                                ),
                        )
                        .children(self.selected_link().map(|link| self.link_card(link, compact_preview, cx)))
                        .child(
                            div()
                                .id(("timeline-preview-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .p_3()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .overflow_y_scroll()
                                .child(highlight::styled_text_with_romaji(
                                    entry.text.clone(),
                                    matches!(entry.source, TimelineSource::Shell) || highlight::looks_like_code(&entry.text),
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "timeline-copy",
                                        icons::COPY,
                                        self.l10n().copy_btn(),
                                        Some("Shift+Enter"),
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                    }))
                                    .test_support(),
                                )
                                .child(
                                    chrome::button(
                                        "timeline-paste",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    }))
                                    .test_support(),
                                ),
                        )
                        .into_any_element()
    }

    pub(super) fn render_secrets_preview(&self, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                    let visible = self.app.visible_secrets();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(sec) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.secrets_loaded {
                            (icons::SYNC, t.loading_secrets(), true)
                        } else {
                            (icons::LOCK, t.empty_secrets(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let sec_id = sec.id;
                    let revealed_val = self
                        .revealed_secret
                        .as_ref()
                        .filter(|(rid, _)| *rid == sec_id)
                        .map(|(_, val)| val.clone());
                    let display_secret = revealed_val
                        .clone()
                        .unwrap_or_else(|| sec.masked_preview.clone());
                    let masked_for_copy = sec.masked_preview.clone();
                    let expiry = t.secret_expiry(sec.pinned, sec.expires_at_ms, now);
                    let origin = match sec.detector.as_str() {
                        "manual" => t.pick("Added by hand", "手動で追加", "手动添加", "직접 추가"),
                        _ => sec.source_app.as_deref().unwrap_or(&sec.detector),
                    };
                    let meta = format!("{origin} · {expiry}");
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_3()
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
                                        .child(icons::icon_glyph(icons::KEY, rgb(palette.accent)))
                                        .when(sec.pinned, |el| el.child(pin_icon(rgb(palette.accent))))
                                        .child(sec.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(meta),
                                ),
                        )
                        .child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .border_1()
                                .border_color(if revealed_val.is_some() {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.border)
                                })
                                .text_sm()
                                .text_color(rgb(palette.foreground))
                                .child(display_secret),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Enter pastes the full value. Shift+Enter copies it to the clipboard. Values are encrypted locally.",
                                    "Enter で値を貼り付け、Shift+Enter でクリップボードにコピーします。値はこの端末に暗号化して保存されます。",
                                    "Enter 粘贴完整密钥值。Shift+Enter 将其复制到剪贴板。密钥值在本机加密保存。",
                                    "Enter로 전체 값을 붙여넣고 Shift+Enter로 복사합니다. 값은 이 기기에 암호화되어 저장됩니다.",
                                )),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.pick("Copy secret", "値をコピー", "复制密钥", "시크릿 복사")
                            } else {
                                t.pick("Paste secret", "値を貼り付け", "粘贴密钥", "시크릿 붙여넣기")
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "secret-paste-btn",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "secret-copy-btn",
                                            icons::COPY,
                                            t.pick("Copy only", "値をコピー", "复制密钥", "시크릿 복사"),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "secret-reveal-btn",
                                        if revealed_val.is_some() { icons::EYE_OFF } else { icons::EYE },
                                        if revealed_val.is_some() {
                                            t.pick("Hide", "隠す", "隐藏", "숨기기")
                                        } else {
                                            t.pick("Reveal (3s)", "3秒表示", "显示 3 秒", "3초간 보기")
                                        },
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .revealed_secret
                                            .as_ref()
                                            .is_some_and(|(rid, _)| *rid == sec_id)
                                        {
                                            this.revealed_secret = None;
                                            cx.notify();
                                        } else if let Some(val) =
                                            backend::reveal_secret_value(sec_id)
                                        {
                                            this.revealed_secret = Some((sec_id, val));
                                            this.show_toast(t.pick("Visible for 3s", "3秒間表示します", "显示 3 秒", "3초간 표시합니다"), cx);
                                            cx.spawn(async move |this, cx| {
                                                cx.background_executor()
                                                    .timer(std::time::Duration::from_secs(3))
                                                    .await;
                                                let _ = this.update(cx, |this, cx| {
                                                    if this
                                                        .revealed_secret
                                                        .as_ref()
                                                        .is_some_and(|(rid, _)| *rid == sec_id)
                                                    {
                                                        this.revealed_secret = None;
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                            .detach();
                                        }
                                    })),
                                )
                                .child(
                                    chrome::button(
                                        "secret-copy-masked-btn",
                                        icons::SHIELD_OUTLINE,
                                        t.pick("Copy masked", "伏せ字でコピー", "复制掩码", "가려진 값 복사"),
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let write = backend::paste_text(
                                            masked_for_copy.clone(),
                                            PasteStrategy::CopyOnly,
                                            this.app.target_window.clone(),
                                        );
                                        this.show_copy_result(write, t.pick("Copied masked preview", "伏せ字でコピーしました", "已复制掩码", "가려진 값을 복사했습니다"), cx);
                                    })),
                                )
                        })
                        .into_any_element()
    }

    pub(super) fn render_shell_preview(&self, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                    let visible = self.app.visible_shell_history();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(entry) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.shell_loaded {
                            (icons::SYNC, t.loading_shell(), true)
                        } else {
                            (icons::TERMINAL, t.empty_shell(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let cmd_for_snip = entry.command.clone();
                    let title_for_snip: String = entry.command.chars().take(36).collect();
                    let when_label = entry
                        .timestamp_ms
                        .map(|ts| self.l10n().relative_time(now, ts))
                        .unwrap_or_else(|| {
                            self.l10n()
                                .pick("unknown time", "時刻不明", "时间未知", "시간 알 수 없음")
                                .to_string()
                        });
                    let meta = format!("{} · {}x · {}", entry.shell, entry.frequency, when_label);
                    let entry_cwd = entry.cwd.clone();
                    let has_any_cwd = self.app.shell_history.iter().any(|e| e.cwd.is_some());
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2p5()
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
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(
                                            icons::TERMINAL,
                                            rgb(0x34D399),
                                        ))
                                        .child(format!(
                                            "{} ({})",
                                            self.l10n().pick("Shell Command", "コマンド", "终端命令", "셸 명령"),
                                            entry.shell
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(meta),
                                ),
                        )
                        .when_some(entry_cwd, |el, cwd| {
                            let display_dir = shorten_display_dir(&cwd);
                            let dir_for_click = cwd.clone();
                            el.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(icons::icon_glyph(
                                                icons::FOLDER,
                                                rgb(0xE0AF68),
                                            ))
                                            .child(display_dir),
                                    )
                                    .child(
                                        chrome::button(
                                            "shell-filter-cwd-btn",
                                            icons::FILTER,
                                            t.pick("Filter dir", "このフォルダーで絞り込む", "按此目录筛选", "이 폴더로 필터링"),
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .px_2()
                                        .py_0p5()
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let query = this.app.query_in_dir(Some(&dir_for_click));
                                            this.set_search_query_text(query, window, cx);
                                        })),
                                    ),
                            )
                        })
                        .when(!has_any_cwd, |el| {
                            el.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(self.inner_alpha())
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick(
                                        "Tip: Add `eval \"$(kopipe shell-init zsh)\"` (or bash/fish) to record working directories.",
                                        "ヒント: `eval \"$(kopipe shell-init zsh)\"`（bash/fish も可）を追加すると作業フォルダーを記録できます。",
                                        "提示：添加 `eval \"$(kopipe shell-init zsh)\"`（或 bash/fish）可记录工作目录。",
                                        "팁: `eval \"$(kopipe shell-init zsh)\"`(또는 bash/fish)을 추가하면 작업 디렉터리를 기록합니다.",
                                    )),
                            )
                        })
                        .child(
                            div()
                                .id(("shell-preview-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .p_2p5()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .overflow_y_scroll()
                                .text_sm()
                                .text_color(rgb(palette.foreground))
                                .child(highlight::styled_text_with_romaji(
                                    entry.command,
                                    true,
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                )),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.copy_btn()
                            } else {
                                t.paste_label()
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "shell-save-snippet",
                                        icons::SNIPPET,
                                        t.pick("Save as Snippet", "スニペットとして保存", "存为片段", "스니펫으로 저장"),
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_new_snippet_prefilled(
                                            this.app.category,
                                            "Shell",
                                            &title_for_snip,
                                            &cmd_for_snip,
                                            window,
                                            cx,
                                        );
                                    })),
                                )
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "shell-copy-only",
                                            icons::COPY,
                                            t.copy_btn(),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "shell-paste-cmd",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                        })
                        .into_any_element()
    }
}
