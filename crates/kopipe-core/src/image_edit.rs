use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// Normalized rectangle in `[0.0, 1.0]` image space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormalizedRect {
    pub fn from_points(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let min_x = x0.min(x1).clamp(0.0, 1.0);
        let min_y = y0.min(y1).clamp(0.0, 1.0);
        let max_x = x0.max(x1).clamp(0.0, 1.0);
        let max_y = y0.max(y1).clamp(0.0, 1.0);
        Self {
            x: min_x,
            y: min_y,
            w: (max_x - min_x).max(0.0),
            h: (max_y - min_y).max(0.0),
        }
    }

    pub fn to_pixel_bounds(self, img_w: u32, img_h: u32) -> Option<(u32, u32, u32, u32)> {
        if img_w == 0 || img_h == 0 || self.w < 0.005 || self.h < 0.005 {
            return None;
        }
        let x0 = ((self.x * img_w as f32).floor() as u32).min(img_w - 1);
        let y0 = ((self.y * img_h as f32).floor() as u32).min(img_h - 1);
        let x1 = (((self.x + self.w) * img_w as f32).ceil() as u32).clamp(x0 + 1, img_w);
        let y1 = (((self.y + self.h) * img_h as f32).ceil() as u32).clamp(y0 + 1, img_h);
        Some((x0, y0, x1 - x0, y1 - y0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ImageEditOp {
    Crop(NormalizedRect),
    ResizePercent(u8),
    Highlight {
        rect: NormalizedRect,
        color_rgb: u32,
        stroke_px: u32,
    },
    Mosaic {
        rect: NormalizedRect,
        block_size: u32,
    },
}

#[derive(Debug, Clone)]
pub struct EditedImage {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn apply_image_edits(original_bytes: &[u8], ops: &[ImageEditOp]) -> Result<EditedImage> {
    let mut img = image::load_from_memory(original_bytes).context("decode source image")?;

    for op in ops {
        match *op {
            ImageEditOp::Crop(rect) => {
                let (w, h) = img.dimensions();
                if let Some((x, y, cw, ch)) = rect.to_pixel_bounds(w, h) {
                    img = img.crop_imm(x, y, cw, ch);
                }
            }
            ImageEditOp::ResizePercent(pct) => {
                let pct = pct.clamp(10, 200);
                if pct != 100 {
                    let (w, h) = img.dimensions();
                    let nw = ((w as f32 * pct as f32 / 100.0).round() as u32).max(1);
                    let nh = ((h as f32 * pct as f32 / 100.0).round() as u32).max(1);
                    img = img.resize_exact(nw, nh, FilterType::Lanczos3);
                }
            }
            ImageEditOp::Highlight {
                rect,
                color_rgb,
                stroke_px,
            } => {
                let mut rgba = img.to_rgba8();
                apply_highlight(&mut rgba, rect, color_rgb, stroke_px.max(2));
                img = DynamicImage::ImageRgba8(rgba);
            }
            ImageEditOp::Mosaic { rect, block_size } => {
                let mut rgba = img.to_rgba8();
                apply_mosaic(&mut rgba, rect, block_size.max(4));
                img = DynamicImage::ImageRgba8(rgba);
            }
        }
    }

    let (width, height) = img.dimensions();
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .context("encode edited PNG")?;

    Ok(EditedImage {
        png_bytes,
        width,
        height,
    })
}

fn apply_highlight(rgba: &mut RgbaImage, rect: NormalizedRect, color_rgb: u32, stroke_px: u32) {
    let (img_w, img_h) = rgba.dimensions();
    let Some((rx, ry, rw, rh)) = rect.to_pixel_bounds(img_w, img_h) else {
        return;
    };
    let hr = ((color_rgb >> 16) & 0xff) as u8;
    let hg = ((color_rgb >> 8) & 0xff) as u8;
    let hb = (color_rgb & 0xff) as u8;
    let border_px = Rgba([hr, hg, hb, 255]);

    for y in ry..(ry + rh) {
        for x in rx..(rx + rw) {
            let on_border = x < rx + stroke_px
                || x >= rx + rw.saturating_sub(stroke_px)
                || y < ry + stroke_px
                || y >= ry + rh.saturating_sub(stroke_px);
            if on_border {
                rgba.put_pixel(x, y, border_px);
            } else {
                // Subtle 18% highlight tint inside the rectangle.
                let orig = rgba.get_pixel(x, y);
                let blend = |o: u8, h: u8| -> u8 {
                    ((o as f32) * 0.82 + (h as f32) * 0.18)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                rgba.put_pixel(
                    x,
                    y,
                    Rgba([blend(orig[0], hr), blend(orig[1], hg), blend(orig[2], hb), orig[3]]),
                );
            }
        }
    }
}

fn apply_mosaic(rgba: &mut RgbaImage, rect: NormalizedRect, block_size: u32) {
    let (img_w, img_h) = rgba.dimensions();
    let Some((rx, ry, rw, rh)) = rect.to_pixel_bounds(img_w, img_h) else {
        return;
    };

    let mut by = ry;
    while by < ry + rh {
        let block_h = block_size.min(ry + rh - by);
        let mut bx = rx;
        while bx < rx + rw {
            let block_w = block_size.min(rx + rw - bx);
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for y in by..(by + block_h) {
                for x in bx..(bx + block_w) {
                    let p = rgba.get_pixel(x, y);
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                    sum[3] += p[3] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let avg = Rgba([
                    (sum[0] / count) as u8,
                    (sum[1] / count) as u8,
                    (sum[2] / count) as u8,
                    (sum[3] / count) as u8,
                ]);
                for y in by..(by + block_h) {
                    for x in bx..(bx + block_w) {
                        rgba.put_pixel(x, y, avg);
                    }
                }
            }
            bx += block_size;
        }
        by += block_size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(w: u32, h: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let r = if x < w / 2 { 200 } else { 20 };
                let g = if y < h / 2 { 100 } else { 240 };
                img.put_pixel(x, y, Rgba([r, g, 50, 255]));
            }
        }
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .expect("encode png");
        buf
    }

    #[test]
    fn crops_and_resizes_image_accurately() {
        let src = sample_png(100, 80);
        let edited = apply_image_edits(
            &src,
            &[
                ImageEditOp::Crop(NormalizedRect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.5,
                    h: 0.5,
                }),
                ImageEditOp::ResizePercent(50),
            ],
        )
        .expect("crop and resize");
        assert_eq!(edited.width, 25);
        assert_eq!(edited.height, 20);
    }

    #[test]
    fn highlights_and_mosaics_target_region_preserving_outside() {
        let src = sample_png(64, 64);
        let rect = NormalizedRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        };

        let hl = apply_image_edits(
            &src,
            &[ImageEditOp::Highlight {
                rect,
                color_rgb: 0xFF00AA,
                stroke_px: 2,
            }],
        )
        .expect("highlight");
        let decoded_hl = image::load_from_memory(&hl.png_bytes).unwrap().to_rgba8();
        assert_eq!(*decoded_hl.get_pixel(16, 16), Rgba([0xFF, 0x00, 0xAA, 255]));
        // Outside pixel untouched
        assert_eq!(*decoded_hl.get_pixel(0, 0), Rgba([200, 100, 50, 255]));

        let mos = apply_image_edits(
            &src,
            &[ImageEditOp::Mosaic {
                rect,
                block_size: 16,
            }],
        )
        .expect("mosaic");
        let decoded_mos = image::load_from_memory(&mos.png_bytes).unwrap().to_rgba8();
        // Inside a 16x16 mosaic block spanning x=[16..32), y=[16..32), pixels are uniform
        assert_eq!(decoded_mos.get_pixel(16, 16), decoded_mos.get_pixel(31, 31));
        assert_eq!(*decoded_mos.get_pixel(0, 0), Rgba([200, 100, 50, 255]));
    }
}
