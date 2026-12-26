//! Bounded PNG validation and blank/one-color detection without external image crates.

use crate::Verdict;
use flate2::read::ZlibDecoder;
use std::io::Read;

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const MAX_DIMENSION: u32 = 16_384;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_CHUNKS: usize = 4_096;

#[derive(Debug, Clone)]
struct Ihdr {
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    compression: u8,
    filter: u8,
    interlace: u8,
}

pub fn judge_screenshot(bytes: &[u8]) -> Verdict {
    if bytes.is_empty() {
        return Verdict::Failed("empty screenshot".to_string());
    }
    if bytes.len() < PNG_SIG.len() || bytes[..8] != PNG_SIG {
        return Verdict::Failed("screenshot is not a valid PNG".to_string());
    }

    let (ihdr, idat, palette, trns) = match parse_chunks(&bytes[8..]) {
        Ok(parsed) => parsed,
        Err(reason) => return Verdict::Failed(format!("invalid PNG: {reason}")),
    };

    if ihdr.width == 0 || ihdr.height == 0 {
        return Verdict::Failed("PNG has zero dimension".to_string());
    }
    if ihdr.width > MAX_DIMENSION || ihdr.height > MAX_DIMENSION {
        return Verdict::Failed("PNG dimensions exceed safety limit".to_string());
    }
    if ihdr.compression != 0 || ihdr.filter != 0 {
        return Verdict::Failed("unsupported PNG compression or filter method".to_string());
    }
    if ihdr.interlace > 1 {
        return Verdict::Failed("unsupported PNG interlace method".to_string());
    }
    if idat.is_empty() {
        return Verdict::Failed("PNG has no IDAT image data".to_string());
    }

    let channels = match ihdr.color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        other => return Verdict::Failed(format!("unsupported PNG color type {other}")),
    };
    let valid_depth = match ihdr.color_type {
        0 => matches!(ihdr.bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(ihdr.bit_depth, 8 | 16),
        3 => matches!(ihdr.bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !valid_depth {
        return Verdict::Failed(format!(
            "invalid PNG bit depth {} for color type {}",
            ihdr.bit_depth, ihdr.color_type
        ));
    }

    let expected_len = match expected_raw_len(&ihdr, channels) {
        Some(len) if len <= MAX_DECODED_BYTES => len,
        _ => return Verdict::Failed("PNG decoded size exceeds safety limit".to_string()),
    };

    let mut raw = Vec::new();
    let decoder = ZlibDecoder::new(idat.as_slice());
    if decoder
        .take(expected_len as u64 + 1)
        .read_to_end(&mut raw)
        .is_err()
    {
        return Verdict::Failed("corrupt PNG zlib stream".to_string());
    }
    if raw.len() != expected_len {
        return Verdict::Failed(format!(
            "PNG decoded length mismatch (got {}, expected {})",
            raw.len(),
            expected_len
        ));
    }

    let stats = match inspect_pixels(&ihdr, channels, &raw, &palette, &trns) {
        Ok(s) => s,
        Err(reason) => return Verdict::Failed(format!("invalid PNG scanlines: {reason}")),
    };

    if stats.all_transparent {
        return Verdict::Thin("blank screenshot (fully transparent)".to_string());
    }
    if stats.is_one_color() {
        return Verdict::Thin(format!(
            "one-color screenshot (rgb ~ {},{},{})",
            stats.min_rgb[0], stats.min_rgb[1], stats.min_rgb[2]
        ));
    }
    Verdict::Good
}

fn parse_chunks(mut data: &[u8]) -> Result<(Ihdr, Vec<u8>, Vec<[u8; 3]>, Vec<u8>), String> {
    let mut ihdr: Option<Ihdr> = None;
    let mut idat = Vec::new();
    let mut palette = Vec::new();
    let mut trns = Vec::new();
    let mut seen_iend = false;
    let mut chunks = 0usize;

    while !data.is_empty() {
        chunks += 1;
        if chunks > MAX_CHUNKS {
            return Err("too many chunks".to_string());
        }
        if data.len() < 12 {
            return Err("truncated chunk header".to_string());
        }
        let len = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let kind = &data[4..8];
        if data.len() - 12 < len {
            return Err("truncated chunk payload".to_string());
        }
        let payload = &data[8..8 + len];
        data = &data[12 + len..];

        match kind {
            b"IHDR" => {
                if ihdr.is_some() || len != 13 {
                    return Err("bad IHDR chunk".to_string());
                }
                ihdr = Some(Ihdr {
                    width: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
                    height: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                    bit_depth: payload[8],
                    color_type: payload[9],
                    compression: payload[10],
                    filter: payload[11],
                    interlace: payload[12],
                });
            }
            b"PLTE" => {
                if len % 3 != 0 || len > 256 * 3 {
                    return Err("bad PLTE chunk".to_string());
                }
                palette.clear();
                for rgb in payload.chunks_exact(3) {
                    palette.push([rgb[0], rgb[1], rgb[2]]);
                }
            }
            b"tRNS" => {
                if len > 256 {
                    return Err("bad tRNS chunk".to_string());
                }
                trns = payload.to_vec();
            }
            b"IDAT" => {
                if idat.len().saturating_add(len) > MAX_DECODED_BYTES {
                    return Err("IDAT exceeds safety limit".to_string());
                }
                idat.extend_from_slice(payload);
            }
            b"IEND" => {
                seen_iend = true;
                break;
            }
            _ => {}
        }
    }

    if !seen_iend {
        return Err("missing IEND chunk".to_string());
    }
    let ihdr = ihdr.ok_or_else(|| "missing IHDR chunk".to_string())?;
    Ok((ihdr, idat, palette, trns))
}

fn adam7_passes(width: u32, height: u32) -> [(u32, u32); 7] {
    const X_START: [u32; 7] = [0, 4, 0, 2, 0, 1, 0];
    const Y_START: [u32; 7] = [0, 0, 4, 0, 2, 0, 1];
    const X_STEP: [u32; 7] = [8, 8, 4, 4, 2, 2, 1];
    const Y_STEP: [u32; 7] = [8, 8, 8, 4, 4, 2, 2];

    let mut out = [(0u32, 0u32); 7];
    for i in 0..7 {
        let pw = if width <= X_START[i] {
            0
        } else {
            (width - X_START[i] + X_STEP[i] - 1) / X_STEP[i]
        };
        let ph = if height <= Y_START[i] {
            0
        } else {
            (height - Y_START[i] + Y_STEP[i] - 1) / Y_STEP[i]
        };
        out[i] = (pw, ph);
    }
    out
}

fn row_bytes(width: u32, bits_per_pixel: usize) -> Option<usize> {
    let bits = (width as usize).checked_mul(bits_per_pixel)?;
    Some((bits + 7) / 8)
}

fn expected_raw_len(ihdr: &Ihdr, channels: usize) -> Option<usize> {
    let bpp = channels.checked_mul(ihdr.bit_depth as usize)?;
    if ihdr.interlace == 0 {
        let rb = row_bytes(ihdr.width, bpp)?;
        rb.checked_add(1)?.checked_mul(ihdr.height as usize)
    } else {
        let mut total = 0usize;
        for (pw, ph) in adam7_passes(ihdr.width, ihdr.height) {
            if pw == 0 || ph == 0 {
                continue;
            }
            let rb = row_bytes(pw, bpp)?;
            total = total.checked_add(rb.checked_add(1)?.checked_mul(ph as usize)?)?;
        }
        Some(total)
    }
}

struct PixelStats {
    count: usize,
    all_transparent: bool,
    min_rgb: [u8; 3],
    max_rgb: [u8; 3],
    min_a: u8,
    max_a: u8,
}

impl PixelStats {
    fn new() -> Self {
        Self {
            count: 0,
            all_transparent: true,
            min_rgb: [255; 3],
            max_rgb: [0; 3],
            min_a: 255,
            max_a: 0,
        }
    }

    fn push(&mut self, r: u8, g: u8, b: u8, a: u8) {
        self.count += 1;
        if a > 0 {
            self.all_transparent = false;
        }
        self.min_rgb[0] = self.min_rgb[0].min(r);
        self.min_rgb[1] = self.min_rgb[1].min(g);
        self.min_rgb[2] = self.min_rgb[2].min(b);
        self.max_rgb[0] = self.max_rgb[0].max(r);
        self.max_rgb[1] = self.max_rgb[1].max(g);
        self.max_rgb[2] = self.max_rgb[2].max(b);
        self.min_a = self.min_a.min(a);
        self.max_a = self.max_a.max(a);
    }

    fn is_one_color(&self) -> bool {
        if self.count == 0 {
            return true;
        }
        let dr = self.max_rgb[0].saturating_sub(self.min_rgb[0]);
        let dg = self.max_rgb[1].saturating_sub(self.min_rgb[1]);
        let db = self.max_rgb[2].saturating_sub(self.min_rgb[2]);
        let da = self.max_a.saturating_sub(self.min_a);
        dr <= 2 && dg <= 2 && db <= 2 && da <= 2
    }
}

fn inspect_pixels(
    ihdr: &Ihdr,
    channels: usize,
    raw: &[u8],
    palette: &[[u8; 3]],
    trns: &[u8],
) -> Result<PixelStats, String> {
    let bits_per_pixel = channels * ihdr.bit_depth as usize;
    let filter_bpp = ((bits_per_pixel + 7) / 8).max(1);
    let mut stats = PixelStats::new();
    let mut offset = 0usize;

    let passes: Vec<(u32, u32)> = if ihdr.interlace == 0 {
        vec![(ihdr.width, ihdr.height)]
    } else {
        adam7_passes(ihdr.width, ihdr.height)
            .into_iter()
            .filter(|&(w, h)| w > 0 && h > 0)
            .collect()
    };

    for (pw, ph) in passes {
        let rb = row_bytes(pw, bits_per_pixel).ok_or_else(|| "row size overflow".to_string())?;
        let mut prev = vec![0u8; rb];
        let mut curr = vec![0u8; rb];
        for _ in 0..ph {
            let filter = raw[offset];
            let src = &raw[offset + 1..offset + 1 + rb];
            offset += 1 + rb;
            unfilter_row(filter, src, &prev, &mut curr, filter_bpp)?;
            record_row(&curr, pw as usize, ihdr, palette, trns, &mut stats)?;
            std::mem::swap(&mut prev, &mut curr);
        }
    }

    Ok(stats)
}

fn unfilter_row(
    filter: u8,
    src: &[u8],
    prev: &[u8],
    out: &mut [u8],
    bpp: usize,
) -> Result<(), String> {
    match filter {
        0 => out.copy_from_slice(src),
        1 => {
            for i in 0..src.len() {
                let left = if i >= bpp { out[i - bpp] } else { 0 };
                out[i] = src[i].wrapping_add(left);
            }
        }
        2 => {
            for i in 0..src.len() {
                out[i] = src[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..src.len() {
                let left = if i >= bpp { out[i - bpp] as u16 } else { 0 };
                let up = prev[i] as u16;
                out[i] = src[i].wrapping_add(((left + up) / 2) as u8);
            }
        }
        4 => {
            for i in 0..src.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                out[i] = src[i].wrapping_add(paeth(a, b, c));
            }
        }
        other => return Err(format!("unknown filter type {other}")),
    }
    Ok(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

fn record_row(
    row: &[u8],
    width: usize,
    ihdr: &Ihdr,
    palette: &[[u8; 3]],
    trns: &[u8],
    stats: &mut PixelStats,
) -> Result<(), String> {
    let d = ihdr.bit_depth;
    match (ihdr.color_type, d) {
        (6, 8) => {
            for px in row.chunks_exact(4).take(width) {
                stats.push(px[0], px[1], px[2], px[3]);
            }
        }
        (6, 16) => {
            for px in row.chunks_exact(8).take(width) {
                stats.push(px[0], px[2], px[4], px[6]);
            }
        }
        (2, 8) => {
            for px in row.chunks_exact(3).take(width) {
                stats.push(px[0], px[1], px[2], 255);
            }
        }
        (2, 16) => {
            for px in row.chunks_exact(6).take(width) {
                stats.push(px[0], px[2], px[4], 255);
            }
        }
        (4, 8) => {
            for px in row.chunks_exact(2).take(width) {
                stats.push(px[0], px[0], px[0], px[1]);
            }
        }
        (4, 16) => {
            for px in row.chunks_exact(4).take(width) {
                stats.push(px[0], px[0], px[0], px[2]);
            }
        }
        (0, 8) => {
            for &g in row.iter().take(width) {
                stats.push(g, g, g, 255);
            }
        }
        (0, 16) => {
            for px in row.chunks_exact(2).take(width) {
                stats.push(px[0], px[0], px[0], 255);
            }
        }
        (0, 1 | 2 | 4) => {
            let max_val = ((1u16 << d) - 1) as u32;
            for i in 0..width {
                let sample = read_subbyte(row, i, d as usize) as u32;
                let g = (sample * 255 / max_val) as u8;
                stats.push(g, g, g, 255);
            }
        }
        (3, 1 | 2 | 4 | 8) => {
            for i in 0..width {
                let idx = if d == 8 {
                    row[i] as usize
                } else {
                    read_subbyte(row, i, d as usize) as usize
                };
                let rgb = palette
                    .get(idx)
                    .ok_or_else(|| format!("palette index {idx} out of range"))?;
                let a = trns.get(idx).copied().unwrap_or(255);
                stats.push(rgb[0], rgb[1], rgb[2], a);
            }
        }
        _ => return Err("unsupported pixel format".to_string()),
    }
    Ok(())
}

fn read_subbyte(row: &[u8], index: usize, bits: usize) -> u8 {
    let bit_pos = index * bits;
    let byte = row[bit_pos / 8];
    let shift = 8 - bits - (bit_pos % 8);
    (byte >> shift) & ((1u8 << bits) - 1)
}
