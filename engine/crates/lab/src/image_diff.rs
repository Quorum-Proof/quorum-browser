//! PNG decoding, pixel match with tolerance, shift-tolerant structural score, and diff PNG output.

use anvil_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

const MAX_DIM: u32 = 4096;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // width * height * 4
}

impl RgbaImage {
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self> {
        let expected = (width as u64)
            .checked_mul(height as u64)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::new(ErrorKind::Parse, "image dimensions overflow"))?;
        if width > MAX_DIM || height > MAX_DIM || (width as u64 * height as u64) > MAX_PIXELS {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("image too large: {width}x{height}"),
            ));
        }
        if pixels.len() as u64 != expected {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("pixel buffer len mismatch: got {}, expected {expected}", pixels.len()),
            ));
        }
        Ok(Self { width, height, pixels })
    }

    pub fn decode_png(bytes: &[u8]) -> Result<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| Error::new(ErrorKind::Parse, format!("png header error: {e}")))?;
        let info = reader.info();
        if info.width == 0 || info.height == 0 {
            return Err(Error::new(ErrorKind::Parse, "png has zero dimension"));
        }
        if info.width > MAX_DIM
            || info.height > MAX_DIM
            || (info.width as u64 * info.height as u64) > MAX_PIXELS
        {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("png too large: {}x{}", info.width, info.height),
            ));
        }
        let buf_size = reader
            .output_buffer_size()
            .ok_or_else(|| Error::new(ErrorKind::Memory, "png buffer size overflow"))?;
        let mut buf = vec![0u8; buf_size];
        let out_info = reader
            .next_frame(&mut buf)
            .map_err(|e| Error::new(ErrorKind::Parse, format!("png decode error: {e}")))?;
        let raw = &buf[..out_info.buffer_size()];
        let count = (out_info.width as usize) * (out_info.height as usize);
        let mut rgba = Vec::with_capacity(count * 4);
        match out_info.color_type {
            png::ColorType::Rgba => {
                if raw.len() < count * 4 {
                    return Err(Error::new(ErrorKind::Parse, "truncated rgba png"));
                }
                rgba.extend_from_slice(&raw[..count * 4]);
            }
            png::ColorType::Rgb => {
                if raw.len() < count * 3 {
                    return Err(Error::new(ErrorKind::Parse, "truncated rgb png"));
                }
                for p in raw[..count * 3].chunks_exact(3) {
                    rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                if raw.len() < count * 2 {
                    return Err(Error::new(ErrorKind::Parse, "truncated gray-alpha png"));
                }
                for p in raw[..count * 2].chunks_exact(2) {
                    rgba.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
                }
            }
            png::ColorType::Grayscale => {
                if raw.len() < count {
                    return Err(Error::new(ErrorKind::Parse, "truncated grayscale png"));
                }
                for &g in &raw[..count] {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            png::ColorType::Indexed => {
                return Err(Error::new(ErrorKind::Parse, "unexpanded indexed png"));
            }
        }
        Ok(Self {
            width: out_info.width,
            height: out_info.height,
            pixels: rgba,
        })
    }

    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| Error::new(ErrorKind::Io, format!("png write header: {e}")))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|e| Error::new(ErrorKind::Io, format!("png write data: {e}")))?;
        }
        Ok(out)
    }

    #[inline]
    fn px(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) as usize) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CompareConfig {
    pub channel_tol: u8,
    pub shift_radius: i32,
}

impl Default for CompareConfig {
    fn default() -> Self {
        Self {
            channel_tol: 8,
            shift_radius: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageMetrics {
    pub ref_width: u32,
    pub ref_height: u32,
    pub sut_width: u32,
    pub sut_height: u32,
    pub dimension_match: bool,
    pub pixel_match_pct: f64,
    pub exact_match_pct: f64,
    pub structural_score_pct: f64,
    pub block_ssim_pct: f64,
    pub shift_match_pct: f64,
    pub total_pixels: u64,
    pub diff_pixels: u64,
    pub tolerance_pixels: u64,
}

pub struct ImageComparison {
    pub metrics: ImageMetrics,
    pub diff_png: Vec<u8>,
}

#[inline]
fn channel_max_diff(a: [u8; 4], b: [u8; 4]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
        .max(a[3].abs_diff(b[3]))
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn block_ssim(a: &RgbaImage, b: &RgbaImage, w: u32, h: u32) -> f64 {
    // 8x8 tile luminance/color and contrast similarity (SSIM without phase-sensitive covariance)
    // forgives 1-2px glyph shifts while catching color swaps, missing regions, and large reflows.
    const TILE: u32 = 8;
    const C1: f64 = 6.5025; // (0.01 * 255)^2
    const C2: f64 = 58.5225; // (0.03 * 255)^2
    let mut sum_score = 0.0f64;
    let mut tiles = 0u64;
    let mut y0 = 0;
    while y0 < h {
        let y1 = (y0 + TILE).min(h);
        let mut x0 = 0;
        while x0 < w {
            let x1 = (x0 + TILE).min(w);
            let mut n = 0.0f64;
            let mut sa = [0.0f64; 3];
            let mut sb = [0.0f64; 3];
            let mut sa2 = [0.0f64; 3];
            let mut sb2 = [0.0f64; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let pa = if x < a.width && y < a.height {
                        a.px(x, y)
                    } else {
                        [255, 0, 255, 255]
                    };
                    let pb = if x < b.width && y < b.height {
                        b.px(x, y)
                    } else {
                        [0, 255, 255, 255]
                    };
                    n += 1.0;
                    for c in 0..3 {
                        let va = pa[c] as f64;
                        let vb = pb[c] as f64;
                        sa[c] += va;
                        sb[c] += vb;
                        sa2[c] += va * va;
                        sb2[c] += vb * vb;
                    }
                }
            }
            let mut tile_score = 0.0f64;
            for c in 0..3 {
                let ma = sa[c] / n;
                let mb = sb[c] / n;
                let va = (sa2[c] / n - ma * ma).max(0.0).sqrt();
                let vb = (sb2[c] / n - mb * mb).max(0.0).sqrt();
                let lum = (2.0 * ma * mb + C1) / (ma * ma + mb * mb + C1);
                let con = (2.0 * va * vb + C2) / (va * va + vb * vb + C2);
                tile_score += (lum * con).clamp(0.0, 1.0);
            }
            sum_score += tile_score / 3.0;
            tiles += 1;
            x0 += TILE;
        }
        y0 += TILE;
    }
    if tiles == 0 {
        1.0
    } else {
        sum_score / tiles as f64
    }
}

fn pixel_matches_neighborhood(
    src: [u8; 4],
    other: &RgbaImage,
    x: i32,
    y: i32,
    radius: i32,
    tol: u8,
) -> bool {
    let w = other.width as i32;
    let h = other.height as i32;
    for dy in -radius..=radius {
        let ny = y + dy;
        if ny < 0 || ny >= h {
            continue;
        }
        for dx in -radius..=radius {
            let nx = x + dx;
            if nx < 0 || nx >= w {
                continue;
            }
            if channel_max_diff(src, other.px(nx as u32, ny as u32)) <= tol {
                return true;
            }
        }
    }
    false
}

pub fn compare_images(
    reference: &RgbaImage,
    sut: &RgbaImage,
    cfg: CompareConfig,
) -> Result<ImageComparison> {
    let w = reference.width.max(sut.width);
    let h = reference.height.max(sut.height);
    let total = (w as u64) * (h as u64);
    let tol = cfg.channel_tol;
    let radius = cfg.shift_radius.clamp(0, 6);

    let mut exact_match = 0u64;
    let mut tol_match = 0u64;
    let mut diff_pixels = 0u64;
    let mut shifted_ok = 0u64;
    let mut diff_buf = vec![0u8; (total as usize) * 4];

    for y in 0..h {
        for x in 0..w {
            let out_i = ((y * w + x) as usize) * 4;
            let in_ref = x < reference.width && y < reference.height;
            let in_sut = x < sut.width && y < sut.height;
            if !in_ref || !in_sut {
                diff_pixels += 1;
                diff_buf[out_i] = 220;
                diff_buf[out_i + 1] = 38;
                diff_buf[out_i + 2] = 38;
                diff_buf[out_i + 3] = 255;
                continue;
            }
            let pa = reference.px(x, y);
            let pb = sut.px(x, y);
            let d = channel_max_diff(pa, pb);
            if d == 0 {
                exact_match += 1;
                tol_match += 1;
                shifted_ok += 1;
                let luma = ((pa[0] as u16 * 30 + pa[1] as u16 * 59 + pa[2] as u16 * 11) / 100) as u8;
                let faded = luma / 3 + 170;
                diff_buf[out_i] = faded;
                diff_buf[out_i + 1] = faded;
                diff_buf[out_i + 2] = faded;
                diff_buf[out_i + 3] = 255;
            } else if d <= tol {
                tol_match += 1;
                shifted_ok += 1;
                diff_buf[out_i] = 245;
                diff_buf[out_i + 1] = 190;
                diff_buf[out_i + 2] = 60;
                diff_buf[out_i + 3] = 255;
            } else {
                diff_pixels += 1;
                let matched_shift = radius > 0
                    && pixel_matches_neighborhood(pa, sut, x as i32, y as i32, radius, tol)
                    && pixel_matches_neighborhood(pb, reference, x as i32, y as i32, radius, tol);
                if matched_shift {
                    shifted_ok += 1;
                    // Cyan marks slight shift forgiven by the structural score.
                    diff_buf[out_i] = 56;
                    diff_buf[out_i + 1] = 189;
                    diff_buf[out_i + 2] = 248;
                    diff_buf[out_i + 3] = 255;
                } else {
                    diff_buf[out_i] = 225;
                    diff_buf[out_i + 1] = 29;
                    diff_buf[out_i + 2] = 110;
                    diff_buf[out_i + 3] = 255;
                }
            }
        }
    }

    let ssim = block_ssim(reference, sut, w, h);
    let denom = total.max(1) as f64;
    let exact_pct = (exact_match as f64 / denom) * 100.0;
    let pixel_pct = (tol_match as f64 / denom) * 100.0;
    let shift_pct = (shifted_ok as f64 / denom) * 100.0;
    let ssim_pct = ssim * 100.0;
    let structural_pct = 0.55 * ssim_pct + 0.45 * shift_pct;

    let diff_img = RgbaImage::from_rgba(w, h, diff_buf)?;
    let diff_png = diff_img.encode_png()?;

    Ok(ImageComparison {
        metrics: ImageMetrics {
            ref_width: reference.width,
            ref_height: reference.height,
            sut_width: sut.width,
            sut_height: sut.height,
            dimension_match: reference.width == sut.width && reference.height == sut.height,
            pixel_match_pct: round2(pixel_pct),
            exact_match_pct: round2(exact_pct),
            structural_score_pct: round2(structural_pct),
            block_ssim_pct: round2(ssim_pct),
            shift_match_pct: round2(shift_pct),
            total_pixels: total,
            diff_pixels,
            tolerance_pixels: tol_match.saturating_sub(exact_match),
        },
        diff_png,
    })
}
