use gpui_kit::*;
use kopipe_core::{
    ImageEditOp, ImageExportFormat, NormalizedRect, apply_image_edits,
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
}

impl ImageEditTool {
    pub const ALL: [ImageEditTool; 4] = [Self::Crop, Self::Highlight, Self::Mosaic, Self::Arrow];

    pub fn label(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Highlight => "Highlight",
            Self::Mosaic => "Mosaic",
            Self::Arrow => "Arrow",
        }
    }
}

pub struct ImageEditorState {
    pub session_id: Ulid,
    pub original_bytes: Vec<u8>,
    pub ops: Vec<ImageEditOp>,
    pub tool: ImageEditTool,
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
    pub estimated_bytes: u64,
}

impl Drop for ImageEditorState {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.preview_path);
    }
}

impl ImageEditorState {
    pub fn from_bytes(bytes: Vec<u8>) -> anyhow::Result<Self> {
        let session_id = Ulid::new();
        let initial = apply_image_edits(&bytes, &[])?;
        let preview_path = Self::path_for(session_id, 0);
        let estimated_bytes = initial.png_bytes.len() as u64;
        std::fs::write(&preview_path, &initial.png_bytes)?;

        Ok(Self {
            session_id,
            original_bytes: bytes,
            ops: Vec::new(),
            tool: ImageEditTool::Crop,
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
            estimated_bytes,
        })
    }

    fn path_for(session_id: Ulid, rev: u64) -> PathBuf {
        std::env::temp_dir().join(format!("kopipe-edit-{session_id}-{rev}.png"))
    }

    pub fn fitted_display_size(&self, max_w: f32, max_h: f32) -> (f32, f32) {
        if self.width == 0 || self.height == 0 {
            return (max_w, max_h);
        }
        // Allow gentle upscaling up to 2.0x for small screenshots while fitting large ones cleanly.
        let scale = (max_w / self.width as f32)
            .min(max_h / self.height as f32)
            .min(2.0);
        (
            (self.width as f32 * scale).max(60.0),
            (self.height as f32 * scale).max(60.0),
        )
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
        self.ops.push(op);
        let _ = self.rebuild_preview();
    }

    pub fn undo(&mut self) {
        if self.ops.pop().is_some() {
            let _ = self.rebuild_preview();
        }
    }

    pub fn reset(&mut self) {
        self.resize_percent = 100;
        if !self.ops.is_empty() {
            self.ops.clear();
            let _ = self.rebuild_preview();
        }
    }

    pub fn set_resize_percent(&mut self, pct: u8) {
        let clamped = pct.clamp(10, 100);
        self.resize_percent = clamped;
        self.ops.retain(|op| !matches!(op, ImageEditOp::ResizePercent(_)));
        if clamped < 100 {
            self.ops.push(ImageEditOp::ResizePercent(clamped));
        }
        let _ = self.rebuild_preview();
    }

    pub fn set_export_format(&mut self, fmt: ImageExportFormat) {
        self.export_format = fmt;
        self.refresh_estimated_bytes();
    }

    pub fn set_jpeg_quality(&mut self, quality: u8) {
        self.jpeg_quality = quality.clamp(30, 100);
        self.refresh_estimated_bytes();
    }

    fn refresh_estimated_bytes(&mut self) {
        if let Ok(png_bytes) = std::fs::read(&self.preview_path) {
            if self.export_format == ImageExportFormat::Png {
                self.estimated_bytes = png_bytes.len() as u64;
            } else if let Ok(encoded) =
                export_image_format_with_quality(&png_bytes, self.export_format, self.jpeg_quality)
            {
                self.estimated_bytes = encoded.len() as u64;
            }
        }
    }

    pub fn commit_drag(&mut self, accent_rgb: u32) {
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
                color_rgb: 0xF7768E,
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
                    color_rgb: accent_rgb,
                    stroke_px,
                }
            }
            ImageEditTool::Mosaic => {
                let block_size = (self.width.max(self.height) / 48).clamp(8, 28);
                ImageEditOp::Mosaic { rect, block_size }
            }
            ImageEditTool::Arrow => unreachable!(),
        };
        self.push_op(op);
    }

    pub fn export_to_dir(
        &self,
        dir: &std::path::Path,
        fmt: ImageExportFormat,
    ) -> anyhow::Result<(PathBuf, usize)> {
        let png_bytes = std::fs::read(&self.preview_path)?;
        let encoded = export_image_format_with_quality(&png_bytes, fmt, self.jpeg_quality)?;
        std::fs::create_dir_all(dir)?;
        let short_id = &self.session_id.to_string()[..8];
        let out_path = dir.join(format!("kopipe-{short_id}.{}", fmt.ext()));
        let len = encoded.len();
        std::fs::write(&out_path, &encoded)?;
        Ok((out_path, len))
    }

    fn rebuild_preview(&mut self) -> anyhow::Result<()> {
        let edited = apply_image_edits(&self.original_bytes, &self.ops)?;
        self.rev += 1;
        let next_path = Self::path_for(self.session_id, self.rev);
        std::fs::write(&next_path, &edited.png_bytes)?;
        let _ = std::fs::remove_file(&self.preview_path);
        self.preview_path = next_path;
        self.width = edited.width;
        self.height = edited.height;
        self.refresh_estimated_bytes();
        Ok(())
    }
}
