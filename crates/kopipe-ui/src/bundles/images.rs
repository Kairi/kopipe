use super::actions::{Back, NextField, PreviousField};
use super::*;
use crate::icons;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use kopipe_core::BundleContent;

struct Picture {
    entry: usize,
    png: Arc<[u8]>,
    image: Arc<gpui_kit::Image>,
}

impl Picture {
    fn size(&self) -> (u32, u32) {
        // PNG's IHDR contains big-endian pixel dimensions after the signature and chunk header.
        let Some([a, b, c, d, e, f, g, h]) = self.png.get(16..24) else {
            return (0, 0);
        };
        (
            u32::from_be_bytes([*a, *b, *c, *d]),
            u32::from_be_bytes([*e, *f, *g, *h]),
        )
    }
}

#[derive(Default)]
pub(super) struct Images {
    pictures: Vec<Picture>,
    viewer: Option<Viewer>,
}

struct Viewer {
    index: usize,
    double: bool,
    scroll: ScrollHandle,
}

impl Images {
    pub(super) fn prepare(&mut self, screen: &Screen, draft: &BundleDraft, selected: usize) {
        let mut count = 0;
        let mut cache = |entry, content: &BundleContent| {
            let BundleContent::Image { png } = content else {
                return;
            };
            if let Some(picture) = self.pictures.get_mut(count)
                && Arc::ptr_eq(&picture.png, png)
            {
                picture.entry = entry;
            } else {
                let picture = Picture {
                    entry,
                    png: png.clone(),
                    image: Arc::new(gpui_kit::Image::from_bytes(
                        gpui_kit::ImageFormat::Png,
                        png.to_vec(),
                    )),
                };
                if count == self.pictures.len() {
                    self.pictures.push(picture);
                } else {
                    self.pictures[count] = picture;
                }
            }
            count += 1;
        };
        match screen {
            Screen::Review(frozen) => {
                for (i, entry) in frozen.entries.iter().enumerate() {
                    cache(i, &entry.content);
                }
            }
            Screen::Shared(share) => {
                for (i, content) in share.entries.iter().enumerate() {
                    cache(i, content);
                }
            }
            Screen::Edit => {
                if let Some(entry) = draft.entries.get(selected) {
                    cache(selected, &entry.content);
                }
            }
            _ => {}
        }
        self.pictures.truncate(count);
    }

    pub(super) fn has_images(&self) -> bool {
        !self.pictures.is_empty()
    }

    pub(super) fn has_multiple(&self) -> bool {
        self.pictures.len() > 1
    }

    pub(super) fn active(&self) -> bool {
        self.viewer.is_some()
    }

    pub(super) fn close(&mut self) -> bool {
        self.viewer.take().is_some()
    }
}

impl BundleView {
    pub(super) fn image_preview(
        &self,
        entry: usize,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Ok(index) = self
            .images
            .pictures
            .binary_search_by_key(&entry, |picture| picture.entry)
        else {
            return div().into_any_element();
        };
        let picture = &self.images.pictures[index];
        let image = img(picture.image.clone())
            .w_full()
            .h(px(height))
            .object_fit(ObjectFit::Contain);
        if matches!(self.screen, Screen::Edit) {
            return image.into_any_element();
        }
        let (width, height) = picture.size();
        div()
            .id(("bundle-png", entry))
            .v_flex()
            .gap_1()
            .cursor_pointer()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(self.label(format!("{width} × {height}")).flex_1())
                    .child(
                        self.status(
                            self.t
                                .pick("Inspect image", "拡大表示", "放大查看", "이미지 확대"),
                            icons::EXPAND,
                        ),
                    ),
            )
            .child(image)
            .on_click(cx.listener(move |this, _, w, cx| this.inspect_image(index, w, cx)))
            .test_support()
            .into_any_element()
    }

    pub(super) fn image_notice(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        div()
            .h_flex()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(
                self.label(t.pick(
                    "Full PNG images. OCR text and source metadata are excluded.",
                    "画像は PNG 全体を共有します。OCR テキストとコピー元情報は含みません。",
                    "共享完整 PNG，不含 OCR 文本或来源信息。",
                    "PNG 전체를 공유합니다. OCR 텍스트와 출처 정보는 제외됩니다.",
                ))
                .flex_1()
                .min_w_0(),
            )
            .child(
                self.button(
                    "bundle-inspect",
                    icons::EXPAND,
                    t.pick("Inspect  I", "拡大  I", "放大  I", "확대  I"),
                    false,
                )
                .on_click(cx.listener(|this, _, w, cx| this.inspect_image(0, w, cx)))
                .test_support(),
            )
    }

    pub(super) fn inspect_image(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || !matches!(self.screen, Screen::Review(_) | Screen::Shared(_))
            || index >= self.images.pictures.len()
        {
            return;
        }
        self.images.viewer = Some(Viewer {
            index,
            double: false,
            scroll: ScrollHandle::new(),
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn zoom(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.images.viewer {
            viewer.double = !viewer.double;
            cx.notify();
        }
    }

    fn cycle_image(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = &self.images.viewer else {
            return;
        };
        let count = self.images.pictures.len();
        if count > 1 {
            let step = if reverse { count - 1 } else { 1 };
            self.inspect_image((viewer.index + step) % count, window, cx);
        }
    }

    fn image_keys(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(viewer) = &self.images.viewer else {
            return;
        };
        let scroll = &viewer.scroll;
        let mut offset = scroll.offset();
        match event.keystroke.key.as_str() {
            "space" if !event.is_held => return self.zoom(cx),
            "up" => offset.y += px(64.),
            "down" => offset.y -= px(64.),
            "left" => offset.x += px(64.),
            "right" => offset.x -= px(64.),
            "pageup" => offset.y += scroll.bounds().size.height * 0.85,
            "pagedown" => offset.y -= scroll.bounds().size.height * 0.85,
            _ => return,
        }
        scroll.set_offset(offset);
        cx.notify();
    }

    pub(super) fn image_viewer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let viewer = self.images.viewer.as_ref()?;
        let picture = &self.images.pictures[viewer.index];
        let (width, height) = picture.size();
        let scale = if viewer.double { 2. } else { 1. };
        let t = self.t;
        let count = self.images.pictures.len();
        let zoom = t.pick("Zoom", "倍率", "缩放", "확대");
        let next = t.pick("Next", "次へ", "下一张", "다음");
        let p = &self.palette;
        Some(
            div()
                .key_context("BundleImage")
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &Back, w, cx| this.back(w, cx)))
                .on_action(cx.listener(|this, _: &NextField, w, cx| this.cycle_image(false, w, cx)))
                .on_action(
                    cx.listener(|this, _: &PreviousField, w, cx| this.cycle_image(true, w, cx)),
                )
                .on_key_down(cx.listener(Self::image_keys))
                .size_full()
                .v_flex()
                .overflow_hidden()
                .p_4()
                .gap_3()
                .rounded_xl()
                .bg(rgb(p.background))
                .text_color(rgb(p.foreground))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .flex_shrink_0()
                        .child(self.status(
                            format!("{:02}   PNG   {width} × {height}", picture.entry + 1),
                            icons::IMAGE,
                        ))
                        .child(div().flex_1())
                        .child(
                            self.button(
                                "bundle-image-back",
                                icons::UNDO,
                                t.pick("Back  Esc", "戻る  Esc", "返回  Esc", "뒤로  Esc"),
                                false,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.back(w, cx)))
                            .test_support(),
                        ),
                )
                .child(
                    div()
                        .id("bundle-image-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_scroll()
                        .track_scroll(&viewer.scroll)
                        .rounded_md()
                        .bg(rgb(p.surface))
                        .child(
                            div()
                                .id("bundle-image-pixels")
                                .w(px(width as f32 * scale))
                                .h(px(height as f32 * scale))
                                .flex_shrink_0()
                                .child(img(picture.image.clone()).size_full())
                                .test_support(),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .flex_shrink_0()
                        .child(self.label(t.pick(
                            "←↑↓→  Pan",
                            "←↑↓→  移動",
                            "←↑↓→  移动",
                            "←↑↓→  이동",
                        )))
                        .child(div().flex_1())
                        .when(count > 1, |el| {
                            el.child(
                                self.button(
                                    "bundle-image-next",
                                    icons::IMAGE,
                                    &format!("{} / {count}   {next}  Tab", viewer.index + 1),
                                    false,
                                )
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.cycle_image(false, w, cx)),
                                )
                                .test_support(),
                            )
                        })
                        .child(
                            self.button(
                                "bundle-image-zoom",
                                icons::EXPAND,
                                &format!("{zoom}  {}%   Space", scale * 100.),
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.zoom(cx)))
                            .test_support(),
                        ),
                ),
        )
    }
}
