use gpui_kit::component::input::InputState;
use gpui_kit::*;
use kopipe_core::{
    ImageEditOp, ImageExportFormat, NormalizedRect, apply_image_edits_with_fonts,
    export_image_format_with_quality,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageEditTool {
    Crop,
    Highlight,
    Mosaic,
    Arrow,
    Text,
}

impl ImageEditTool {
    pub const ALL: [ImageEditTool; 5] = [Self::Crop, Self::Highlight, Self::Mosaic, Self::Arrow, Self::Text];

    pub fn label(self, t: crate::i18n::L10n) -> &'static str {
        match self {
            Self::Crop => t.pick("Crop", "切り抜き", "裁剪", "자르기"),
            Self::Highlight => t.pick("Highlight", "ハイライト", "高亮", "강조"),
            Self::Mosaic => t.pick("Mosaic", "モザイク", "马赛克", "모자이크"),
            Self::Arrow => t.pick("Arrow", "矢印", "箭头", "화살표"),
            Self::Text => t.pick("Text", "テキスト", "文本", "텍스트"),
        }
    }
}

pub const ANNOTATION_COLORS: [(&str, u32); 5] = [
    ("Red", 0xE53955),
    ("Amber", 0xF59E0B),
    ("Green", 0x10B981),
    ("Blue", 0x3B82F6),
    ("White", 0xF8FAFC),
];

pub struct ImageEditorState {
    pub session_id: Ulid,
    pub original_bytes: Vec<u8>,
    pub ops: Vec<ImageEditOp>,
    pub redo_ops: Vec<ImageEditOp>,
    pub tool: ImageEditTool,
    pub color_rgb: u32,
    pub text_input: Option<Entity<InputState>>,
    pub width: u32,
    pub height: u32,
    pub rev: u64,
    pub preview_path: PathBuf,
    pub drag_start: Option<(f32, f32)>,
    pub drag_current: Option<(f32, f32)>,
    pub canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub export_format: ImageExportFormat,
    pub jpeg_quality: u8,
    pub resize_percent: u8,
    pub last_error: Option<String>,
    /// The picture in the chosen format, encoded with every change. An app gets nothing
    /// from a drag if the button goes up before the file is ready.
    exported: anyhow::Result<Vec<u8>>,
}

impl Drop for ImageEditorState {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.preview_path);
    }
}

impl ImageEditorState {
    pub fn from_bytes(bytes: Vec<u8>) -> anyhow::Result<Self> {
        let session_id = Ulid::new();
        let initial = apply_image_edits_with_fonts(&bytes, &[], Self::annotation_fonts())?;
        let preview_path = Self::path_for(session_id, 0);
        std::fs::write(&preview_path, &initial.png_bytes)?;

        Ok(Self {
            session_id,
            original_bytes: bytes,
            ops: Vec::new(),
            redo_ops: Vec::new(),
            tool: ImageEditTool::Crop,
            color_rgb: ANNOTATION_COLORS[0].1,
            text_input: None,
            width: initial.width,
            height: initial.height,
            rev: 0,
            preview_path,
            drag_start: None,
            drag_current: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            export_format: ImageExportFormat::Png,
            jpeg_quality: 85,
            resize_percent: 100,
            last_error: None,
            exported: Ok(initial.png_bytes),
        })
    }

    fn annotation_fonts() -> &'static [&'static [u8]] {
        // Bold Latin + CJK fallback, both already embedded in kopipe-ui.
        &crate::EMBEDDED_FONTS[3..5]
    }

    pub fn ensure_text_input(&mut self, window: &mut Window, cx: &mut App, placeholder: &str) -> Entity<InputState> {
        if let Some(existing) = &self.text_input {
            return existing.clone();
        }
        let placeholder = placeholder.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        self.text_input = Some(input.clone());
        input
    }

    pub fn text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.text_input
            .as_ref()
            .is_some_and(|input| input.focus_handle(cx).is_focused(window))
    }

    pub fn add_text(&mut self, x: f32, y: f32, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let font_px = (self.width.max(self.height) / 22).clamp(16, 48);
        self.push_op(ImageEditOp::Text {
            x,
            y,
            text: trimmed.to_string(),
            color_rgb: self.color_rgb,
            font_px,
        });
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    pub fn current_drag_line(&self) -> Option<((f32, f32), (f32, f32))> {
        let (x0, y0) = self.drag_start?;
        let (x1, y1) = self.drag_current?;
        ((x1 - x0).hypot(y1 - y0) >= 0.015).then_some(((x0, y0), (x1, y1)))
    }

    fn sync_resize_percent(&mut self) {
        self.resize_percent = self
            .ops
            .iter()
            .rev()
            .find_map(|op| match op {
                ImageEditOp::ResizePercent(pct) => Some(*pct),
                _ => None,
            })
            .unwrap_or(100);
    }

    fn apply_rebuild(&mut self) {
        self.last_error = self.rebuild_preview().err().map(|err| err.to_string());
    }

    fn path_for(session_id: Ulid, rev: u64) -> PathBuf {
        std::env::temp_dir().join(format!("kopipe-edit-{session_id}-{rev}.png"))
    }

    /// Small pictures grow to twice their size at most.
    pub fn max_display_size(&self) -> Size<Pixels> {
        let grown = |length: u32| px((length as f32 * 2.0).max(60.0));
        size(grown(self.width), grown(self.height))
    }

    pub fn normalized_point(&self, pos: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.canvas_bounds.get();
        let w = f32::from(b.size.width);
        let h = f32::from(b.size.height);
        if w <= 1.0 || h <= 1.0 {
            return None;
        }
        let nx = ((f32::from(pos.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0);
        let ny = ((f32::from(pos.y) - f32::from(b.origin.y)) / h).clamp(0.0, 1.0);
        Some((nx, ny))
    }

    pub fn current_drag_rect(&self) -> Option<NormalizedRect> {
        let (x0, y0) = self.drag_start?;
        let (x1, y1) = self.drag_current?;
        let rect = NormalizedRect::from_points(x0, y0, x1, y1);
        (rect.w >= 0.01 && rect.h >= 0.01).then_some(rect)
    }

    pub fn push_op(&mut self, op: ImageEditOp) {
        self.redo_ops.clear();
        self.ops.push(op);
        self.sync_resize_percent();
        self.apply_rebuild();
    }

    pub fn undo(&mut self) {
        if let Some(op) = self.ops.pop() {
            self.redo_ops.push(op);
            self.sync_resize_percent();
            self.apply_rebuild();
        }
    }

    pub fn redo(&mut self) {
        if let Some(op) = self.redo_ops.pop() {
            self.ops.push(op);
            self.sync_resize_percent();
            self.apply_rebuild();
        }
    }

    pub fn reset(&mut self) {
        self.resize_percent = 100;
        self.redo_ops.clear();
        if !self.ops.is_empty() {
            self.ops.clear();
            self.apply_rebuild();
        }
    }

    pub fn set_resize_percent(&mut self, pct: u8) {
        let clamped = pct.clamp(10, 100);
        self.resize_percent = clamped;
        self.redo_ops.clear();
        self.ops.retain(|op| !matches!(op, ImageEditOp::ResizePercent(_)));
        if clamped < 100 {
            self.ops.push(ImageEditOp::ResizePercent(clamped));
        }
        self.apply_rebuild();
    }

    pub fn set_export_format(&mut self, fmt: ImageExportFormat) {
        self.export_format = fmt;
        self.refresh_export();
    }

    pub fn set_jpeg_quality(&mut self, quality: u8) {
        self.jpeg_quality = quality.clamp(30, 100);
        self.refresh_export();
    }

    fn refresh_export(&mut self) {
        self.exported = std::fs::read(&self.preview_path)
            .map_err(Into::into)
            .and_then(|png| export_image_format_with_quality(&png, self.export_format, self.jpeg_quality));
    }

    pub fn exported_size(&self) -> u64 {
        self.exported.as_ref().map_or(0, |bytes| bytes.len() as u64)
    }

    pub fn commit_drag(&mut self) {
        let start = self.drag_start.take();
        let end = self.drag_current.take();
        let (Some((x0, y0)), Some((x1, y1))) = (start, end) else {
            return;
        };
        if self.tool == ImageEditTool::Arrow {
            if (x1 - x0).hypot(y1 - y0) < 0.015 {
                return;
            }
            let stroke_px = (self.width.max(self.height) / 140).clamp(3, 12);
            self.push_op(ImageEditOp::Arrow {
                x0,
                y0,
                x1,
                y1,
                color_rgb: self.color_rgb,
                stroke_px,
            });
            return;
        }
        let rect = NormalizedRect::from_points(x0, y0, x1, y1);
        if rect.w < 0.01 || rect.h < 0.01 {
            return;
        }
        let op = match self.tool {
            ImageEditTool::Crop => ImageEditOp::Crop(rect),
            ImageEditTool::Highlight => {
                let stroke_px = (self.width.max(self.height) / 140).clamp(3, 12);
                ImageEditOp::Highlight {
                    rect,
                    color_rgb: self.color_rgb,
                    stroke_px,
                }
            }
            ImageEditTool::Mosaic => {
                let block_size = (self.width.max(self.height) / 48).clamp(8, 28);
                ImageEditOp::Mosaic { rect, block_size }
            }
            ImageEditTool::Arrow | ImageEditTool::Text => unreachable!(),
        };
        self.push_op(op);
    }

    pub fn export_to_dir(&self, dir: &std::path::Path) -> anyhow::Result<PathBuf> {
        let bytes = self.exported.as_ref().map_err(|err| anyhow::anyhow!("{err:#}"))?;
        kopipe_core::export_bytes_to_dir(dir, self.export_format.ext(), bytes)
    }

    fn rebuild_preview(&mut self) -> anyhow::Result<()> {
        let edited = apply_image_edits_with_fonts(&self.original_bytes, &self.ops, Self::annotation_fonts())?;
        self.rev += 1;
        let next_path = Self::path_for(self.session_id, self.rev);
        std::fs::write(&next_path, &edited.png_bytes)?;
        let _ = std::fs::remove_file(&self.preview_path);
        self.preview_path = next_path;
        self.width = edited.width;
        self.height = edited.height;
        self.refresh_export();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn undo_restores_resize_percent_redo_reapplies_and_arrow_previews_horizontal_drag() {
        // Minimal valid 1x1 24-bit BMP.
        let bmp: Vec<u8> = vec![
            0x42, 0x4D, 0x3A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
            0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00,
            0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x13, 0x0B, 0x00, 0x00,
            0x13, 0x0B, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF,
            0xFF, 0x00,
        ];
        let mut st = ImageEditorState::from_bytes(bmp).unwrap();
        assert_eq!(st.resize_percent, 100);
        st.set_resize_percent(50);
        assert_eq!(st.resize_percent, 50);
        st.undo();
        assert_eq!(st.resize_percent, 100);
        assert_eq!(st.redo_ops.len(), 1);
        st.redo();
        assert_eq!(st.resize_percent, 50);
        assert!(st.redo_ops.is_empty());

        st.tool = ImageEditTool::Arrow;
        st.color_rgb = ANNOTATION_COLORS[2].1;
        st.drag_start = Some((0.1, 0.5));
        st.drag_current = Some((0.8, 0.5));
        // Purely horizontal drag fails rect check yet produces a valid arrow line preview and commit.
        assert!(st.current_drag_rect().is_none());
        assert!(st.current_drag_line().is_some());
        st.commit_drag();
        assert!(matches!(
            st.ops.last(),
            Some(ImageEditOp::Arrow { color_rgb, .. }) if *color_rgb == ANNOTATION_COLORS[2].1
        ));
    }
}
