use crate::bundle::decode_image;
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    Arrow {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color_rgb: u32,
        stroke_px: u32,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        color_rgb: u32,
        font_px: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageExportFormat {
    Png,
    Jpeg,
    Webp,
}

impl ImageExportFormat {
    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
        }
    }
}

pub fn export_image_format_with_quality(
    png_bytes: &[u8],
    fmt: ImageExportFormat,
    jpeg_quality: u8,
) -> Result<Vec<u8>> {
    let img = || image::load_from_memory(png_bytes).context("decode image for export");
    let mut out = Vec::new();
    match fmt {
        ImageExportFormat::Png => out.extend_from_slice(png_bytes),
        ImageExportFormat::Jpeg => {
            let rgb = DynamicImage::ImageRgb8(img()?.to_rgb8());
            let mut enc =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, jpeg_quality.clamp(10, 100));
            enc.encode_image(&rgb).context("encode JPEG")?;
        }
        ImageExportFormat::Webp => {
            img()?.write_to(&mut Cursor::new(&mut out), ImageFormat::WebP)
                .context("encode WebP")?;
        }
    }
    Ok(out)
}

/// A small copy of a page's picture. Photos don't need lossless storage.
pub fn page_thumbnail(bytes: &[u8]) -> Result<Vec<u8>> {
    const WIDTH: u32 = 720;
    const HEIGHT: u32 = 400;
    let mut image = decode_image(bytes, image::guess_format(bytes)?)?;
    if image.width() > WIDTH || image.height() > HEIGHT {
        image = image.thumbnail(WIDTH, HEIGHT);
    }
    let mut out = Cursor::new(Vec::new());
    if image.color().has_alpha() {
        image.write_to(&mut out, ImageFormat::Png)?;
    } else {
        image.to_rgb8().write_to(&mut out, ImageFormat::Jpeg)?;
    }
    Ok(out.into_inner())
}

const OCR_MAX_PIXELS: f64 = 16_000_000.0;
// At 2.5 and above, tesseract starts to drop headings and side menus.
const OCR_TARGET_SCALE: f64 = 2.0;
const OCR_MAX_TILES: usize = 16;
const OCR_GUTTER_SEARCH_PX: u32 = 48;

fn prepare_ocr_luma(bytes: &[u8]) -> Result<image::GrayImage> {
    let mut image = decode_image(bytes, image::guess_format(bytes)?)?;
    if image.color().has_alpha() {
        // Without a background, black text on nothing turns into black on black.
        let mut white = RgbaImage::from_pixel(image.width(), image.height(), Rgba([255; 4]));
        image::imageops::overlay(&mut white, &image, 0, 0);
        image = white.into();
    }
    Ok(image.into_luma8())
}

fn encode_ocr_tile(tile: &image::GrayImage) -> Result<Vec<u8>> {
    let (width, height) = tile.dimensions();
    let scale = (OCR_MAX_PIXELS / (f64::from(width) * f64::from(height)))
        .sqrt()
        .clamp(1.0, OCR_TARGET_SCALE);
    let size = |length: u32| ((f64::from(length) * scale) as u32).max(1);
    let resized = image::imageops::resize(tile, size(width), size(height), FilterType::Triangle);
    let mut out = Cursor::new(Vec::new());
    resized.write_to(&mut out, ImageFormat::Bmp)?;
    Ok(out.into_inner())
}

/// Choose a horizontal split row within `[target - OCR_GUTTER_SEARCH_PX, target]` with the lowest
/// horizontal contrast so vertical tiling cuts between lines of text instead of through glyphs.
fn find_quiet_cut_row(luma: &image::GrayImage, target: u32, min_y: u32) -> u32 {
    let (width, height) = luma.dimensions();
    let hi = target.min(height.saturating_sub(1));
    let lo = hi.saturating_sub(OCR_GUTTER_SEARCH_PX).max(min_y);
    if width < 2 || lo >= hi {
        return hi;
    }
    let mut best_y = hi;
    let mut best_energy = u64::MAX;
    for y in (lo..=hi).rev() {
        let mut energy = 0u64;
        let mut prev = luma.get_pixel(0, y).0[0];
        for x in 1..width {
            let cur = luma.get_pixel(x, y).0[0];
            energy += u64::from(cur.abs_diff(prev));
            prev = cur;
        }
        if energy < best_energy {
            best_energy = energy;
            best_y = y;
            if energy == 0 {
                break;
            }
        }
    }
    best_y
}

/// Text on a screen is too small for OCR, which expects a 300 dpi scan.
/// Returns a single BMP image (scaled up to 2x within the pixel cap).
pub fn enlarge_for_ocr(bytes: &[u8]) -> Result<Vec<u8>> {
    let luma = prepare_ocr_luma(bytes)?;
    encode_ocr_tile(&luma)
}

/// Prepare one or more 2x-upscaled BMP tiles for OCR.
/// Tall scrolling captures that would otherwise be forced below 2x by the pixel cap are
/// split vertically on quiet horizontal gutters so every tile keeps crisp 2x text resolution.
pub fn enlarge_for_ocr_tiles(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    let luma = prepare_ocr_luma(bytes)?;
    let (width, height) = luma.dimensions();
    let single_scale = (OCR_MAX_PIXELS / (f64::from(width) * f64::from(height)))
        .sqrt()
        .clamp(1.0, OCR_TARGET_SCALE);
    if single_scale >= OCR_TARGET_SCALE || width == 0 || height == 0 {
        return Ok(vec![encode_ocr_tile(&luma)?]);
    }
    let max_tile_h = (OCR_MAX_PIXELS / (OCR_TARGET_SCALE * OCR_TARGET_SCALE * f64::from(width))).floor() as u32;
    if max_tile_h < 128 || height <= max_tile_h {
        return Ok(vec![encode_ocr_tile(&luma)?]);
    }

    let mut tiles = Vec::new();
    let mut y = 0u32;
    while y < height {
        let remaining = height - y;
        let cut = if remaining <= max_tile_h || tiles.len() + 1 >= OCR_MAX_TILES {
            height
        } else {
            find_quiet_cut_row(&luma, y + max_tile_h, y + 64)
        };
        let sub = image::imageops::crop_imm(&luma, 0, y, width, cut - y).to_image();
        tiles.push(encode_ocr_tile(&sub)?);
        y = cut;
    }
    Ok(tiles)
}

#[derive(Debug, Clone)]
pub struct EditedImage {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn apply_image_edits(original_bytes: &[u8], ops: &[ImageEditOp]) -> Result<EditedImage> {
    apply_image_edits_with_fonts(original_bytes, ops, &[])
}

pub fn apply_image_edits_with_fonts(
    original_bytes: &[u8],
    ops: &[ImageEditOp],
    fonts: &[&[u8]],
) -> Result<EditedImage> {
    let mut img = image::load_from_memory(original_bytes).context("decode source image")?;

    for op in ops {
        match op {
            ImageEditOp::Crop(rect) => {
                let (w, h) = img.dimensions();
                if let Some((x, y, cw, ch)) = rect.to_pixel_bounds(w, h) {
                    img = img.crop_imm(x, y, cw, ch);
                }
            }
            ImageEditOp::ResizePercent(pct) => {
                let pct = (*pct).clamp(10, 200);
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
                apply_highlight(&mut rgba, *rect, *color_rgb, (*stroke_px).max(2));
                img = DynamicImage::ImageRgba8(rgba);
            }
            ImageEditOp::Mosaic { rect, block_size } => {
                let mut rgba = img.to_rgba8();
                apply_mosaic(&mut rgba, *rect, (*block_size).max(4));
                img = DynamicImage::ImageRgba8(rgba);
            }
            ImageEditOp::Arrow {
                x0,
                y0,
                x1,
                y1,
                color_rgb,
                stroke_px,
            } => {
                let mut rgba = img.to_rgba8();
                apply_arrow(&mut rgba, *x0, *y0, *x1, *y1, *color_rgb, (*stroke_px).max(2));
                img = DynamicImage::ImageRgba8(rgba);
            }
            ImageEditOp::Text {
                x,
                y,
                text,
                color_rgb,
                font_px,
            } => {
                if !text.trim().is_empty() {
                    let mut rgba = img.to_rgba8();
                    apply_text(&mut rgba, *x, *y, text, *color_rgb, (*font_px).max(12), fonts);
                    img = DynamicImage::ImageRgba8(rgba);
                }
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

    for by in (ry..ry + rh).step_by(block_size as usize) {
        let block_h = block_size.min(ry + rh - by);
        for bx in (rx..rx + rw).step_by(block_size as usize) {
            let block_w = block_size.min(rx + rw - bx);
            let mut sum = [0u64; 4];
            let count = u64::from(block_w) * u64::from(block_h);
            for y in by..(by + block_h) {
                for x in bx..(bx + block_w) {
                    let p = rgba.get_pixel(x, y);
                    for (total, channel) in sum.iter_mut().zip(p.0) {
                        *total += u64::from(channel);
                    }
                }
            }
            let avg = Rgba(sum.map(|channel| (channel / count) as u8));
            for y in by..(by + block_h) {
                for x in bx..(bx + block_w) {
                    rgba.put_pixel(x, y, avg);
                }
            }
        }
    }
}

fn draw_thick_segment(
    rgba: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    color: Rgba<u8>,
) {
    let (w, h) = rgba.dimensions();
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let r = radius.ceil() as i32;
    let r2 = radius * radius;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let cx = x0 + dx * t;
        let cy = y0 + dy * t;
        let ix = cx.round() as i32;
        let iy = cy.round() as i32;
        for oy in -r..=r {
            for ox in -r..=r {
                if (ox * ox + oy * oy) as f32 <= r2 {
                    let px = ix + ox;
                    let py = iy + oy;
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                        rgba.put_pixel(px as u32, py as u32, color);
                    }
                }
            }
        }
    }
}

fn apply_arrow(
    rgba: &mut RgbaImage,
    nx0: f32,
    ny0: f32,
    nx1: f32,
    ny1: f32,
    color_rgb: u32,
    stroke_px: u32,
) {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let x0 = nx0.clamp(0.0, 1.0) * (w - 1) as f32;
    let y0 = ny0.clamp(0.0, 1.0) * (h - 1) as f32;
    let x1 = nx1.clamp(0.0, 1.0) * (w - 1) as f32;
    let y1 = ny1.clamp(0.0, 1.0) * (h - 1) as f32;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 4.0 {
        return;
    }

    let color = Rgba([
        ((color_rgb >> 16) & 0xff) as u8,
        ((color_rgb >> 8) & 0xff) as u8,
        (color_rgb & 0xff) as u8,
        255,
    ]);
    let radius = (stroke_px as f32 / 2.0).max(1.5);
    draw_thick_segment(rgba, x0, y0, x1, y1, radius, color);

    let head_len = (stroke_px as f32 * 4.5).max(14.0).min(len * 0.45);
    let angle = dy.atan2(dx);
    let spread = 0.52_f32; // ~30 deg
    let lx = x1 - head_len * (angle - spread).cos();
    let ly = y1 - head_len * (angle - spread).sin();
    let rx = x1 - head_len * (angle + spread).cos();
    let ry = y1 - head_len * (angle + spread).sin();
    draw_thick_segment(rgba, x1, y1, lx, ly, radius, color);
    draw_thick_segment(rgba, x1, y1, rx, ry, radius, color);
}

fn blend_rgba(dst: &mut Rgba<u8>, src: [u8; 3], alpha: u8) {
    if alpha == 0 {
        return;
    }
    let a = alpha as u32;
    let inv = 255 - a;
    dst.0[0] = ((src[0] as u32 * a + dst.0[0] as u32 * inv + 127) / 255) as u8;
    dst.0[1] = ((src[1] as u32 * a + dst.0[1] as u32 * inv + 127) / 255) as u8;
    dst.0[2] = ((src[2] as u32 * a + dst.0[2] as u32 * inv + 127) / 255) as u8;
    dst.0[3] = dst.0[3].saturating_add(alpha);
}

fn fill_rounded_pill(
    rgba: &mut RgbaImage,
    (x0, y0): (i32, i32),
    (w, h): (i32, i32),
    radius: i32,
    rgb: [u8; 3],
    alpha: u8,
) {
    let (img_w, img_h) = rgba.dimensions();
    let r = radius.min(w / 2).min(h / 2).max(0);
    let r_sq = (r * r) as f32;
    for py in y0.max(0)..(y0 + h).min(img_h as i32) {
        for px in x0.max(0)..(x0 + w).min(img_w as i32) {
            let lx = px - x0;
            let ly = py - y0;
            let dx = if lx < r {
                r - lx
            } else if lx >= w - r {
                lx - (w - r - 1)
            } else {
                0
            };
            let dy = if ly < r {
                r - ly
            } else if ly >= h - r {
                ly - (h - r - 1)
            } else {
                0
            };
            if dx > 0 && dy > 0 && (dx * dx + dy * dy) as f32 > r_sq {
                continue;
            }
            blend_rgba(rgba.get_pixel_mut(px as u32, py as u32), rgb, alpha);
        }
    }
}

fn apply_text(
    rgba: &mut RgbaImage,
    nx: f32,
    ny: f32,
    text: &str,
    color_rgb: u32,
    font_px: u32,
    fonts: &[&[u8]],
) {
    use swash::scale::{Render, ScaleContext, Source};
    use swash::zeno::Format;
    use swash::FontRef;

    let (img_w, img_h) = rgba.dimensions();
    if img_w == 0 || img_h == 0 {
        return;
    }
    let font_refs: Vec<FontRef<'_>> = fonts
        .iter()
        .filter_map(|bytes| FontRef::from_index(bytes, 0))
        .collect();
    let size = font_px as f32;

    struct RasterGlyph {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        alpha: Vec<u8>,
    }

    let mut glyphs = Vec::new();
    let mut pen_x: f32 = 0.0;
    let mut ascent: f32 = size * 0.8;
    let mut descent: f32 = size * 0.2;

    if let Some(primary) = font_refs.first() {
        let m = primary.metrics(&[]).scale(size);
        if m.ascent > 0.0 {
            ascent = m.ascent;
            descent = m.descent.abs();
        }
    }

    let mut scale_ctx = ScaleContext::new();
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' {
            pen_x += size * 0.5;
            continue;
        }
        let found = font_refs
            .iter()
            .copied()
            .find_map(|f| {
                let gid = f.charmap().map(ch);
                (gid != 0).then_some((f, gid))
            });
        let Some((font, gid)) = found else {
            pen_x += if ch.is_whitespace() { size * 0.45 } else { size * 0.6 };
            continue;
        };
        let advance = font.glyph_metrics(&[]).scale(size).advance_width(gid);
        let mut scaler = scale_ctx.builder(font).size(size).hint(true).build();
        if let Some(image) = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, gid)
        {
            glyphs.push(RasterGlyph {
                x: pen_x.round() as i32 + image.placement.left,
                y: -image.placement.top,
                w: image.placement.width,
                h: image.placement.height,
                alpha: image.data,
            });
        }
        pen_x += if advance > 0.0 { advance } else { size * 0.5 };
    }

    let pad_x = ((font_px as f32 * 0.45).round() as i32).max(6);
    let pad_y = ((font_px as f32 * 0.28).round() as i32).max(4);
    let text_w = (pen_x.ceil() as i32).max(font_px as i32 / 2);
    let text_h = ((ascent + descent).ceil() as i32).max(font_px as i32);
    let box_w = text_w + pad_x * 2;
    let box_h = text_h + pad_y * 2;

    let anchor_x = (nx.clamp(0.0, 1.0) * (img_w - 1) as f32).round() as i32;
    let anchor_y = (ny.clamp(0.0, 1.0) * (img_h - 1) as f32).round() as i32;
    let x0 = (anchor_x - box_w / 2).clamp(0, (img_w as i32 - box_w).max(0));
    let y0 = (anchor_y - box_h / 2).clamp(0, (img_h as i32 - box_h).max(0));

    let bg_rgb = [
        ((color_rgb >> 16) & 0xff) as u8,
        ((color_rgb >> 8) & 0xff) as u8,
        (color_rgb & 0xff) as u8,
    ];
    let radius = (box_h / 4).clamp(4, 12);
    fill_rounded_pill(rgba, (x0, y0), (box_w, box_h), radius, bg_rgb, 235);

    let baseline_x = x0 + pad_x;
    let baseline_y = y0 + pad_y + ascent.round() as i32;
    let fg_rgb = [255, 255, 255];

    for g in glyphs {
        for gy in 0..g.h {
            let py = baseline_y + g.y + gy as i32;
            if py < 0 || py >= img_h as i32 {
                continue;
            }
            for gx in 0..g.w {
                let px = baseline_x + g.x + gx as i32;
                if px < 0 || px >= img_w as i32 {
                    continue;
                }
                let a = g.alpha[(gy * g.w + gx) as usize];
                if a > 0 {
                    blend_rgba(rgba.get_pixel_mut(px as u32, py as u32), fg_rgb, a);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_sees_dark_text_on_a_transparent_background() {
        let mut image = RgbaImage::new(4, 4);
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            image.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let large = image::load_from_memory(&enlarge_for_ocr(png.get_ref()).unwrap()).unwrap().into_luma8();
        assert_eq!(large.dimensions(), (8, 8));
        assert_eq!((large.get_pixel(0, 0).0, large.get_pixel(7, 7).0), ([0], [255]));
    }

    #[test]
    fn tall_captures_tile_at_full_2x_scale_and_cut_on_quiet_gutters() {
        // 1200 x 5000 exceeds the 4M-pixel 2x single-tile threshold (max_tile_h = 3333).
        let (w, h) = (1200u32, 5000u32);
        let mut img = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
        // Draw simulated high-contrast text stripes around the naive cut (3333), leaving a clean gutter at y=3310.
        for y in 3290..=3340 {
            if (3308..=3314).contains(&y) {
                continue;
            }
            for x in (0..w).step_by(4) {
                img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).unwrap();

        let tiles = enlarge_for_ocr_tiles(png.get_ref()).unwrap();
        assert_eq!(tiles.len(), 2);
        let first = image::load_from_memory(&tiles[0]).unwrap().into_luma8();
        let second = image::load_from_memory(&tiles[1]).unwrap().into_luma8();
        assert_eq!(first.width(), w * 2);
        assert_eq!(second.width(), w * 2);
        assert_eq!(first.height() + second.height(), h * 2);
        // The cut must land inside the blank gutter [3308..=3314], never on the noisy stripe at 3333.
        let cut_y = first.height() / 2;
        assert!(
            (3308..=3314).contains(&cut_y),
            "expected cut on quiet gutter 3308..=3314, got {cut_y}"
        );
    }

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

    #[test]
    fn short_arrow_and_partial_mosaic_fit_small_crops() {
        let mut img = RgbaImage::from_pixel(16, 16, Rgba([10, 20, 30, 255]));
        apply_arrow(&mut img, 0.2, 0.5, 0.8, 0.5, 0xFF2222, 2);
        assert_eq!(*img.get_pixel(12, 8), Rgba([255, 34, 34, 255]));
        let rect = NormalizedRect { x: 0.25, y: 0.25, w: 0.5, h: 0.5 };
        apply_mosaic(&mut img, rect, u32::MAX);
        assert_eq!(img.get_pixel(4, 4), img.get_pixel(11, 11));
        assert_ne!(img.get_pixel(4, 4), img.get_pixel(0, 0));
    }

    #[test]
    fn draws_arrow_and_exports_formats() {
        let src = sample_png(120, 60);
        let edited = apply_image_edits(
            &src,
            &[
                ImageEditOp::Arrow {
                    x0: 0.1,
                    y0: 0.5,
                    x1: 0.9,
                    y1: 0.5,
                    color_rgb: 0xFF2222,
                    stroke_px: 4,
                },
                ImageEditOp::ResizePercent(50),
            ],
        )
        .expect("arrow and resize");
        assert_eq!(edited.width, 60);
        assert_eq!(edited.height, 30);

        let jpg = export_image_format_with_quality(&edited.png_bytes, ImageExportFormat::Jpeg, 85).expect("jpeg");
        assert!(jpg.starts_with(&[0xFF, 0xD8]));
        let webp = export_image_format_with_quality(&edited.png_bytes, ImageExportFormat::Webp, 85).expect("webp");
        assert!(webp.starts_with(b"RIFF"));
    }

    #[test]
    fn draws_text_annotation_pill_inside_image_bounds() {
        let src = sample_png(160, 80);
        let edited = apply_image_edits(
            &src,
            &[ImageEditOp::Text {
                x: 0.5,
                y: 0.5,
                text: "Note".into(),
                color_rgb: 0xE53955,
                font_px: 18,
            }],
        )
        .expect("text annotation");
        let decoded = image::load_from_memory(&edited.png_bytes).unwrap().to_rgba8();
        assert_ne!(*decoded.get_pixel(80, 40), Rgba([20, 240, 50, 255]));
        assert_eq!(*decoded.get_pixel(0, 0), Rgba([200, 100, 50, 255]));
    }
}
