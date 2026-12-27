//! Drags pictures out of the window into another app.

use super::*;
use kopipe_store::BlobStore;
use kopipe_app::{Picked, Row};

#[derive(Clone)]
pub(super) enum PictureDrag {
    Row(Box<Picked>),
    /// Every selected picture, in numbered order.
    Selection,
    /// The picture as the editor shows it.
    Edited,
}

/// Follows the pointer inside the window.
struct DragGhost {
    picture: PathBuf,
    count: usize,
    at: Point<Pixels>,
    palette: ThemePalette,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let count = div()
            .absolute()
            .top_1()
            .right_1()
            .px_1p5()
            .rounded_full()
            .bg(rgb(p.accent))
            .text_color(rgb(p.background))
            .text_xs()
            .child(self.count.to_string());
        div().pl(self.at.x + px(12.)).pt(self.at.y + px(12.)).child(
            div()
                .relative()
                .w(rems(7.))
                .h(rems(4.5))
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(p.accent))
                .bg(rgb(p.background))
                .child(img(self.picture.clone()).absolute().inset_0().size_full().object_fit(ObjectFit::Contain))
                .when(self.count > 1, |el| el.child(count)),
        )
    }
}

/// GPUI can hand a drag to other apps on Wayland and macOS only.
pub(super) fn is_supported(cx: &App) -> bool {
    cfg!(any(test, target_os = "macos")) || cx.compositor_name() == "Wayland"
}

impl KopipeWindow {
    pub(super) fn row_picture(&self, row: &Row) -> Option<PathBuf> {
        match row {
            Row::Clip(item) => self.image_preview_path(item),
            Row::File(file) => (file.is_image && file.path.is_file()).then(|| file.path.clone()),
            Row::Snippet(snippet) => self.snippet_image_path(snippet),
            Row::Command(_) => None,
        }
    }

    /// A row with a picture can be dragged. A selected one takes the other selected pictures along.
    pub(super) fn drag_row(
        &self,
        el: Stateful<Div>,
        rows: &ListRows,
        idx: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(row) = self.app.row(rows, idx) else { return el };
        let Some(picture) = self.row_picture(&row) else { return el };
        let drag = match self.selection_number(rows, idx) {
            Some(_) => PictureDrag::Selection,
            None => PictureDrag::Row(Box::new(row.into())),
        };
        self.drag_picture(el, drag, picture, cx)
    }

    /// A picture in the preview. A click fills the window with it.
    pub(super) fn zoom_picture(
        &self,
        el: Stateful<Div>,
        drag: PictureDrag,
        picture: PathBuf,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.l10n();
        let tip = if is_supported(cx) {
            t.pick(
                "Click to zoom, drag to another app",
                "クリックで拡大、ドラッグでほかのアプリへ",
                "点击放大，拖到其他应用",
                "클릭하면 확대, 끌면 다른 앱으로",
            )
        } else {
            t.pick("Click to zoom", "クリックで拡大", "点击放大", "클릭하면 확대")
        };
        self.drag_picture(el, drag, picture.clone(), cx)
            .cursor_pointer()
            .tooltip(make_tooltip(tip))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.image_lightbox = Some(picture.clone());
                cx.notify();
            }))
    }

    pub(super) fn drag_picture(
        &self,
        el: Stateful<Div>,
        drag: PictureDrag,
        picture: PathBuf,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !is_supported(cx) {
            return el;
        }
        let count = match drag {
            PictureDrag::Selection => self.selected_pictures().count(),
            PictureDrag::Row(_) | PictureDrag::Edited => 1,
        };
        let palette = self.palette.clone();
        let view = cx.entity().downgrade();
        el.on_drag(drag, move |_, at, _, cx| {
            let (picture, palette) = (picture.clone(), palette.clone());
            cx.new(|_| DragGhost { picture, count, at, palette })
        })
        .external_drag_payload(move |drag: &PictureDrag, _, cx| {
            let copies = view.update(cx, |this, cx| this.hand_over(drag, cx)).ok()?;
            let files = FileDragPaths::new(copies.into_iter().map(|path| (path, false)));
            (!files.entries().is_empty()).then_some(ExternalDragPayload::Files(files))
        })
    }

    fn selected_pictures(&self) -> impl Iterator<Item = &Picked> {
        self.selection().iter().filter(|picked| self.row_picture(&picked.row()).is_some())
    }

    fn hand_over(&mut self, drag: &PictureDrag, cx: &mut Context<Self>) -> Vec<PathBuf> {
        self.dragged_out = true;
        self.copy_pictures(drag).unwrap_or_else(|err| {
            let failed = self.l10n().pick(
                "Could not hand over the picture",
                "画像を渡せませんでした",
                "无法传递图片",
                "이미지를 전달하지 못했습니다",
            );
            self.show_toast(format!("{failed}: {err}"), cx);
            Vec::new()
        })
    }

    /// The other app gets copies, because it may move or change them.
    fn copy_pictures(&self, drag: &PictureDrag) -> anyhow::Result<Vec<PathBuf>> {
        let dir = BlobStore::outbox(&self.blobs_dir)?;
        let copy = |picked: &Picked| match picked {
            Picked::File(file) => {
                let mut path = dir.join(&file.file_name);
                if path.exists() {
                    path = BlobStore::outbox(&self.blobs_dir)?.join(&file.file_name);
                }
                std::fs::copy(&file.path, &path)?;
                Ok(Some(path))
            }
            _ => self.export_row(picked, &dir).transpose(),
        };
        match drag {
            PictureDrag::Row(picked) => Ok(copy(picked)?.into_iter().collect()),
            PictureDrag::Selection => self.selected_pictures().filter_map(|picked| copy(picked).transpose()).collect(),
            PictureDrag::Edited => match &self.right_mode {
                RightPaneMode::InlineImageEdit(state) => Ok(vec![state.export_to_dir(&dir)?]),
                _ => Ok(Vec::new()),
            },
        }
    }
}
