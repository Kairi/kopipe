use crate::{
    ConfirmEditPaste, KopipeWindow, RightPaneMode, action_button, action_button_with_icon, backend,
    chrome, drag_out, drag_out::PictureDrag, format_bytes, hex_alpha, icons, image_editor,
    image_editor::{ImageEditTool, ImageEditorState},
    make_tooltip,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{ImageExportFormat, PasteStrategy, UiLanguage};

impl KopipeWindow {
    pub(super) fn render_inline_image_edit(
        &self,
        state: &ImageEditorState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
                let max_size = state.max_display_size();
                let picture_size = size(DevicePixels::from(state.width), state.height.into());
                let bounds_cell = state.canvas_bounds.clone();
                let preview_path = state.preview_path.clone();
                let active_tool = state.tool;
                let active_color = state.color_rgb;
                let undo_count = state.ops.len();
                let redo_count = state.redo_ops.len();
                let active_fmt = state.export_format;
                let jpeg_quality = state.jpeg_quality;
                let resize_pct = state.resize_percent;
                let est_label = format_bytes(state.exported_size());
                let dims_label = format!("{}x{} · {}% · ~{}", state.width, state.height, resize_pct, est_label);
                let drag_rect = state.current_drag_rect();
                let drag_line = (active_tool == ImageEditTool::Arrow)
                    .then(|| state.current_drag_line())
                    .flatten();
                let typed_label = state
                    .text_input
                    .as_ref()
                    .map(|input| input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                let uses_color = matches!(
                    active_tool,
                    ImageEditTool::Highlight | ImageEditTool::Arrow | ImageEditTool::Text
                );
                let preview_path_str_save = preview_path.to_string_lossy().to_string();
                let accent_u32 = palette.accent;
                let sep = || div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(hex_alpha(palette.border, 0.7));

                div()
                    .key_context("KopipeImageEdit")
                    .track_focus(&self.image_focus)
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .justify_between()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(ImageEditTool::ALL.iter().copied().enumerate().map(
                                                |(ti, tool)| {
                                                    let is_active = tool == active_tool;
                                                    let key_num = ["1", "2", "3", "4", "5"][ti];
                                                    let tone = if is_active {
                                                        chrome::ButtonTone::Primary
                                                    } else {
                                                        chrome::ButtonTone::Secondary
                                                    };
                                                    chrome::button(
                                                        match ti {
                                                            0 => "img-tool-0",
                                                            1 => "img-tool-1",
                                                            2 => "img-tool-2",
                                                            3 => "img-tool-3",
                                                            _ => "img-tool-4",
                                                        },
                                                        icons::image_tool_icon(tool),
                                                        tool.label(t),
                                                        Some(key_num),
                                                        tone,
                                                        palette,
                                                    )
                                                    .px_2()
                                                    .py_1()
                                                    .tooltip(make_tooltip(tool.label(t)))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let placeholder = this.l10n().pick(
                                                            "Type label, then click image to place",
                                                            "注釈を入力して画像をクリック",
                                                            "输入标注后点击图片放置",
                                                            "주석을 입력하고 이미지를 클릭하세요",
                                                        );
                                                        if let RightPaneMode::InlineImageEdit(st) =
                                                            &mut this.right_mode
                                                        {
                                                            st.tool = tool;
                                                            if tool == ImageEditTool::Text {
                                                                let input = st.ensure_text_input(window, cx, placeholder);
                                                                window.focus(&input.focus_handle(cx), cx);
                                                            } else {
                                                                window.focus(&this.image_focus, cx);
                                                            }
                                                            cx.notify();
                                                        }
                                                    }))
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .when(drag_out::is_supported(cx), |el| {
                                                let handle = action_button_with_icon(
                                                    icons::GRIP,
                                                    t.pick("Drag to an app", "ドラッグで渡す", "拖到应用", "앱으로 끌기"),
                                                    false,
                                                    palette,
                                                    "img-drag-out",
                                                );
                                                let picture = preview_path.clone();
                                                let handle = self.drag_picture(handle, PictureDrag::Edited, picture, cx);
                                                el.child(handle.cursor_grab().test_support())
                                            })
                                            .child(
                                                action_button_with_icon(
                                                    icons::UNDO,
                                                    &format!(
                                                        "{} ({undo_count})",
                                                        t.pick("Undo", "元に戻す", "撤销", "실행 취소")
                                                    ),
                                                    false,
                                                    palette,
                                                    "img-undo",
                                                )
                                                .when(undo_count == 0, |el| el.opacity(0.45))
                                                .tooltip(make_tooltip("Ctrl+Z"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.undo();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action_button_with_icon(
                                                    icons::REDO,
                                                    "",
                                                    false,
                                                    palette,
                                                    "img-redo",
                                                )
                                                .px_2()
                                                .when(redo_count == 0, |el| el.opacity(0.45))
                                                .tooltip(make_tooltip(t.pick(
                                                    "Redo (Ctrl+Shift+Z)",
                                                    "やり直す (Ctrl+Shift+Z)",
                                                    "重做 (Ctrl+Shift+Z)",
                                                    "다시 실행 (Ctrl+Shift+Z)",
                                                )))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.redo();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action_button_with_icon(
                                                    icons::RESTORE,
                                                    t.pick("Reset", "リセット", "重置", "초기화"),
                                                    false,
                                                    palette,
                                                    "img-reset",
                                                )
                                                .when(undo_count == 0, |el| el.opacity(0.45))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.reset();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        action_button("-10%", false, palette, "img-resize-minus")
                                            .px_2()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let err = if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = st.resize_percent.saturating_sub(10).max(10);
                                                    st.set_resize_percent(next);
                                                    st.take_error()
                                                } else {
                                                    None
                                                };
                                                if let Some(msg) = err {
                                                    this.show_toast(msg, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .children([25u8, 50, 75, 100].into_iter().map(|pct| {
                                        let is_cur = resize_pct == pct;
                                        action_button(
                                            match pct {
                                                25 => "25%",
                                                50 => "50%",
                                                75 => "75%",
                                                _ => "100%",
                                            },
                                            is_cur,
                                            palette,
                                            match pct {
                                                25 => "img-resize-25",
                                                50 => "img-resize-50",
                                                75 => "img-resize-75",
                                                _ => "img-resize-100",
                                            },
                                        )
                                        .px_2()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let err = if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                            {
                                                st.set_resize_percent(pct);
                                                st.take_error()
                                            } else {
                                                None
                                            };
                                            if let Some(msg) = err {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }))
                                    }))
                                    .child(
                                        action_button("+10%", false, palette, "img-resize-plus")
                                            .px_2()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let err = if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = (st.resize_percent + 10).min(100);
                                                    st.set_resize_percent(next);
                                                    st.take_error()
                                                } else {
                                                    None
                                                };
                                                if let Some(msg) = err {
                                                    this.show_toast(msg, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(sep())
                                    .children(
                                        [
                                            ImageExportFormat::Png,
                                            ImageExportFormat::Jpeg,
                                            ImageExportFormat::Webp,
                                        ]
                                        .into_iter()
                                        .map(|fmt| {
                                            action_button(
                                                fmt.label(),
                                                active_fmt == fmt,
                                                palette,
                                                match fmt {
                                                    ImageExportFormat::Png => "img-fmt-png",
                                                    ImageExportFormat::Jpeg => "img-fmt-jpg",
                                                    ImageExportFormat::Webp => "img-fmt-webp",
                                                },
                                            )
                                            .px_2()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.set_export_format(fmt);
                                                    cx.notify();
                                                }
                                            }))
                                        }),
                                    )
                                    .when(active_fmt == ImageExportFormat::Jpeg, |el| {
                                        el.children([60u8, 75, 85, 95].into_iter().map(|q| {
                                            action_button(
                                                match q {
                                                    60 => "Q60",
                                                    75 => "Q75",
                                                    85 => "Q85",
                                                    _ => "Q95",
                                                },
                                                jpeg_quality == q,
                                                palette,
                                                match q {
                                                    60 => "img-q-60",
                                                    75 => "img-q-75",
                                                    85 => "img-q-85",
                                                    _ => "img-q-95",
                                                },
                                            )
                                            .px_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.set_jpeg_quality(q);
                                                    cx.notify();
                                                }
                                            }))
                                        }))
                                    })
                                    .child(
                                        chrome::button(
                                            "img-export-fmt",
                                            icons::SAVE,
                                            &format!("{} {}", t.pick("Export", "書き出し", "导出", "내보내기"), active_fmt.label()),
                                            Some("Ctrl+Shift+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| this.save_current_to_file(cx))),
                                    )
                                    .when(uses_color, |el| {
                                        el.child(sep()).child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .children(image_editor::ANNOTATION_COLORS.iter().copied().enumerate().map(|(ci, (name, hex))| {
                                                    let selected = active_color == hex;
                                                    let border = if selected { rgb(palette.accent) } else { hex_alpha(palette.border, 0.9) };
                                                    div()
                                                        .id(("img-color", ci))
                                                        .test_support()
                                                        .p(px(2.0))
                                                        .rounded_full()
                                                        .border_2()
                                                        .border_color(border)
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(name))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                                                                st.color_rgb = hex;
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(div().size(px(14.0)).rounded_full().bg(rgb(hex)))
                                                })),
                                        )
                                    }),
                            )
                            .when_some(
                                (active_tool == ImageEditTool::Text)
                                    .then(|| {
                                        if let RightPaneMode::InlineImageEdit(st) = &self.right_mode {
                                            st.text_input.clone()
                                        } else {
                                            None
                                        }
                                    })
                                    .flatten(),
                                |el, text_input| {
                                    el.child(
                                        div()
                                            .key_context("KopipeImageText")
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&text_input).id("img-text-input").small()),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_color(rgb(palette.muted))
                                                    .child(chrome::kbd_chip("Enter", false, palette))
                                                    .child(t.pick(
                                                        "then click image",
                                                        "のあと画像をクリック",
                                                        "后点击图片",
                                                        "후 이미지 클릭",
                                                    )),
                                            ),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .id("img-edit-area")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(self.inner_alpha())
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("img-edit-surface")
                                    .relative()
                                    .size_full()
                                    .max_w(max_size.width)
                                    .max_h(max_size.height)
                                    .cursor_crosshair()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            let placeholder = this.l10n().pick(
                                                "Type label, then click image to place",
                                                "注釈を入力して画像をクリック",
                                                "输入标注后点击图片放置",
                                                "주석을 입력하고 이미지를 클릭하세요",
                                            );
                                            let empty_hint = this.l10n().pick(
                                                "Type text first, then click the image",
                                                "先にテキストを入力してから画像をクリックしてください",
                                                "请先输入文字，再点击图片",
                                                "먼저 텍스트를 입력한 뒤 이미지를 클릭하세요",
                                            );
                                            let mut need_toast = None;
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && let Some(pt) = st.normalized_point(ev.position)
                                            {
                                                if st.tool == ImageEditTool::Text {
                                                    let input = st.ensure_text_input(window, cx, placeholder);
                                                    let label = input.read(cx).value().to_string();
                                                    if label.trim().is_empty() {
                                                        window.focus(&input.focus_handle(cx), cx);
                                                        need_toast = Some(empty_hint.to_string());
                                                    } else {
                                                        st.add_text(pt.0, pt.1, label);
                                                        need_toast = st.take_error();
                                                        input.update(cx, |state, cx| state.set_value("", window, cx));
                                                        window.focus(&this.image_focus, cx);
                                                    }
                                                } else {
                                                    st.drag_start = Some(pt);
                                                    st.drag_current = Some(pt);
                                                }
                                            }
                                            if let Some(msg) = need_toast {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                                        if let RightPaneMode::InlineImageEdit(st) =
                                            &mut this.right_mode
                                            && st.drag_start.is_some()
                                            && let Some(pt) = st.normalized_point(ev.position)
                                        {
                                            st.drag_current = Some(pt);
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseUpEvent, _, cx| {
                                            let err = if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && st.drag_start.is_some()
                                            {
                                                if let Some(pt) = st.normalized_point(ev.position) {
                                                    st.drag_current = Some(pt);
                                                }
                                                st.commit_drag();
                                                st.take_error()
                                            } else {
                                                None
                                            };
                                            if let Some(msg) = err {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    // In the normal flow the picture's own proportions would push it out of the surface.
                                    .child(
                                        img(preview_path)
                                            .id("img-edit-picture")
                                            .absolute()
                                            .inset_0()
                                            .size_full()
                                            .object_fit(ObjectFit::Contain)
                                            .test_support(),
                                    )
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                let picture = ObjectFit::Contain.get_bounds(bounds, picture_size);
                                                bounds_cell.set(picture);
                                                picture
                                            },
                                            move |_, picture, window, _| {
                                                let at = |x, y| picture.origin + point(picture.size.width * x, picture.size.height * y);
                                                if let Some(((x0, y0), (x1, y1))) = drag_line {
                                                    let p0 = at(x0, y0);
                                                    let p1 = at(x1, y1);
                                                    let dx = f32::from(p1.x - p0.x);
                                                    let dy = f32::from(p1.y - p0.y);
                                                    let len = dx.hypot(dy);
                                                    if len > 2.0 {
                                                        let mut path = PathBuilder::stroke(px(3.0));
                                                        path.move_to(p0);
                                                        path.line_to(p1);
                                                        let head = (len * 0.22).clamp(10.0, 22.0);
                                                        let angle = dy.atan2(dx);
                                                        let spread = 0.48f32;
                                                        for sign in [-1.0f32, 1.0] {
                                                            let a = angle + std::f32::consts::PI + sign * spread;
                                                            path.move_to(p1);
                                                            path.line_to(point(
                                                                p1.x + px(head * a.cos()),
                                                                p1.y + px(head * a.sin()),
                                                            ));
                                                        }
                                                        if let Ok(built) = path.build() {
                                                            window.paint_path(built, rgb(active_color));
                                                        }
                                                    }
                                                    return;
                                                }
                                                let Some(r) = drag_rect else { return };
                                                let bounds = Bounds::from_corners(at(r.x, r.y), at(r.x + r.w, r.y + r.h));
                                                let frame_color = if active_tool == ImageEditTool::Highlight {
                                                    rgb(active_color)
                                                } else {
                                                    rgb(accent_u32)
                                                };
                                                let frame = outline(bounds, frame_color, BorderStyle::Solid);
                                                window.paint_quad(frame.border_widths(px(2.)));
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .id("img-edit-status")
                                    .test_support()
                                    .flex_1()
                                    .min_w(px(140.0))
                                    .truncate()
                                    .text_color(rgb(palette.muted))
                                    .child(if active_tool == ImageEditTool::Text {
                                        if typed_label.is_empty() {
                                            format!(
                                                "{} · {dims_label}",
                                                t.pick(
                                                    "Type text, then click image",
                                                    "テキストを入力して画像をクリック",
                                                    "输入文字后点击图片",
                                                    "텍스트를 입력하고 이미지를 클릭하세요",
                                                )
                                            )
                                        } else {
                                            let preview_txt: String = typed_label.chars().take(20).collect();
                                            format!(
                                                "{} \"{preview_txt}\" · {dims_label}",
                                                t.pick(
                                                    "Click image to place",
                                                    "画像をクリックして配置:",
                                                    "点击图片放置",
                                                    "이미지를 클릭해 배치:",
                                                )
                                            )
                                        }
                                    } else {
                                        match t.0 {
                                            UiLanguage::En => format!(
                                                "Drag to apply {} · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Ja => format!(
                                                "ドラッグで{}を適用 · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Zh => format!(
                                                "拖动以应用{} · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Ko => format!(
                                                "드래그하여 {} 적용 · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .child(
                                        chrome::button(
                                            "img-cancel",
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
                                            "img-save-paste",
                                            icons::SAVE,
                                            self.save_edit_label(),
                                            Some("Ctrl+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_image_file(
                                                preview_path_str_save.clone(),
                                                PasteStrategy::Auto,
                                                this.app.target_window.clone(),
                                                true,
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "img-paste",
                                            icons::PASTE,
                                            self.paste_once_label(),
                                            Some("Ctrl+Enter"),
                                            chrome::ButtonTone::Primary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_edit_paste(&ConfirmEditPaste, window, cx);
                                        }))
                                        .test_support(),
                                    ),
                            ),
                    )
                    .into_any_element()
    }
}
