use std::io::Cursor;

use anvil_types::{Error, ErrorKind, Result, Size};
use image::codecs::bmp::BmpDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::ico::IcoDecoder;
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, Limits};

use crate::sniff::Format;
use crate::{check_limits, Bitmap, MAX_DIMENSION, MAX_PIXELS};

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_PIXELS * 8);
    limits
}

pub(crate) fn raster_dimensions(bytes: &[u8], format: Format) -> Option<Size> {
    let (w, h, swaps) = match format {
        Format::Png => png_header_size(bytes).map(|(w, h)| (w, h, false))?,
        Format::Jpeg => {
            let (w, h) = jpeg_header_size(bytes)?;
            let swaps = matches!(
                jpeg_exif_orientation(bytes),
                Some(5..=8)
            );
            (w, h, swaps)
        }
        Format::Gif => gif_header_size(bytes).map(|(w, h)| (w, h, false))?,
        Format::Webp => webp_header_size(bytes).map(|(w, h)| (w, h, false))?,
        Format::Bmp => bmp_header_size(bytes).map(|(w, h)| (w, h, false))?,
        Format::Ico => ico_header_size(bytes).map(|(w, h)| (w, h, false))?,
        Format::Avif | Format::Svg => return None,
    };
    let (ow, oh) = if swaps { (h, w) } else { (w, h) };
    check_limits(ow, oh).ok()?;
    Some(Size {
        w: ow as f32,
        h: oh as f32,
    })
}

pub(crate) fn decode_raster(bytes: &[u8], format: Format) -> Result<Bitmap> {
    // Reject bombs from headers before constructing any decoder.
    if let Some((w, h)) = raw_header_size(bytes, format) {
        check_limits(w, h)?;
    }
    match format {
        Format::Png => {
            let decoder = PngDecoder::with_limits(Cursor::new(bytes), image_limits())
                .map_err(|e| map_decode_err("PNG", e))?;
            finish_decoder("PNG", decoder, Orientation::NoTransforms)
        }
        Format::Jpeg => {
            let mut decoder =
                JpegDecoder::new(Cursor::new(bytes)).map_err(|e| map_decode_err("JPEG", e))?;
            let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
            finish_decoder("JPEG", decoder, orientation)
        }
        Format::Gif => {
            // GifDecoder reads only the first frame through ImageDecoder.
            let decoder =
                GifDecoder::new(Cursor::new(bytes)).map_err(|e| map_decode_err("GIF", e))?;
            finish_decoder("GIF", decoder, Orientation::NoTransforms)
        }
        Format::Webp => {
            let decoder =
                WebPDecoder::new(Cursor::new(bytes)).map_err(|e| map_decode_err("WebP", e))?;
            finish_decoder("WebP", decoder, Orientation::NoTransforms)
        }
        Format::Bmp => {
            let decoder =
                BmpDecoder::new(Cursor::new(bytes)).map_err(|e| map_decode_err("BMP", e))?;
            finish_decoder("BMP", decoder, Orientation::NoTransforms)
        }
        Format::Ico => {
            let decoder =
                IcoDecoder::new(Cursor::new(bytes)).map_err(|e| map_decode_err("ICO", e))?;
            finish_decoder("ICO", decoder, Orientation::NoTransforms)
        }
        Format::Avif | Format::Svg => Err(Error::new(
            ErrorKind::Unsupported,
            "not a supported raster format",
        )),
    }
}

fn finish_decoder<D: ImageDecoder>(
    label: &str,
    mut decoder: D,
    orientation: Orientation,
) -> Result<Bitmap> {
    let (w, h) = decoder.dimensions();
    check_limits(w, h)?;
    if decoder.total_bytes() > MAX_PIXELS * 8 {
        return Err(Error::new(
            ErrorKind::Memory,
            format!(
                "{label} decoded buffer {} bytes exceeds limit",
                decoder.total_bytes()
            ),
        ));
    }
    decoder
        .set_limits(image_limits())
        .map_err(|e| map_decode_err(label, e))?;

    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| map_decode_err(label, e))?;
    if orientation != Orientation::NoTransforms {
        img.apply_orientation(orientation);
    }
    let rgba_img = img.into_rgba8();
    let (width, height) = rgba_img.dimensions();
    check_limits(width, height)?;
    Ok(Bitmap {
        width,
        height,
        rgba: rgba_img.into_raw(),
    })
}

fn map_decode_err(label: &str, err: image::ImageError) -> Error {
    let kind = match err {
        image::ImageError::Limits(_) => ErrorKind::Memory,
        image::ImageError::Unsupported(_) => ErrorKind::Unsupported,
        _ => ErrorKind::Parse,
    };
    Error::new(kind, format!("{label} decode failed: {err}"))
}

fn raw_header_size(bytes: &[u8], format: Format) -> Option<(u32, u32)> {
    match format {
        Format::Png => png_header_size(bytes),
        Format::Jpeg => jpeg_header_size(bytes),
        Format::Gif => gif_header_size(bytes),
        Format::Webp => webp_header_size(bytes),
        Format::Bmp => bmp_header_size(bytes),
        Format::Ico => ico_header_size(bytes),
        Format::Avif | Format::Svg => None,
    }
}

fn png_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

fn gif_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 {
        return None;
    }
    let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    Some((w, h))
}

fn bmp_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 22 {
        return None;
    }
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    if dib_size == 12 {
        // BITMAPCOREHEADER: 16-bit unsigned width/height.
        let w = u16::from_le_bytes([bytes[18], bytes[19]]) as u32;
        let h = u16::from_le_bytes([bytes[20], bytes[21]]) as u32;
        Some((w, h))
    } else if dib_size >= 40 && bytes.len() >= 26 {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        if w <= 0 || h == 0 || h == i32::MIN {
            return Some((u32::MAX, u32::MAX));
        }
        Some((w as u32, h.unsigned_abs()))
    } else {
        None
    }
}

fn ico_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if count == 0 {
        return None;
    }
    let available = (bytes.len() - 6) / 16;
    let entries = count.min(available);
    if entries == 0 {
        return None;
    }
    let mut best: Option<(u32, u32)> = None;
    let mut best_area = 0u64;
    for i in 0..entries {
        let off = 6 + i * 16;
        let mut w = bytes[off] as u32;
        let mut h = bytes[off + 1] as u32;
        if w == 0 {
            w = 256;
        }
        if h == 0 {
            h = 256;
        }
        // Check embedded PNG/BMP headers when present so a lied directory entry can't bypass limits.
        let img_size = u32::from_le_bytes([
            bytes[off + 8],
            bytes[off + 9],
            bytes[off + 10],
            bytes[off + 11],
        ]) as usize;
        let img_off = u32::from_le_bytes([
            bytes[off + 12],
            bytes[off + 13],
            bytes[off + 14],
            bytes[off + 15],
        ]) as usize;
        if let Some(end) = img_off.checked_add(img_size) {
            if end <= bytes.len() {
                let slice = &bytes[img_off..end];
                if slice.starts_with(b"\x89PNG\r\n\x1a\n") {
                    if let Some((pw, ph)) = png_header_size(slice) {
                        if check_limits(pw, ph).is_err() {
                            return Some((pw, ph));
                        }
                        w = pw;
                        h = ph;
                    }
                } else if slice.len() >= 12 {
                    let dib_size = u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
                    if dib_size >= 40 {
                        let bw = i32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]);
                        let bh = i32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]);
                        if bw <= 0 || bh == 0 || bh == i32::MIN {
                            return Some((u32::MAX, u32::MAX));
                        }
                        let (bw, bh) = (bw as u32, bh.unsigned_abs() / 2);
                        if check_limits(bw, bh).is_err() {
                            return Some((bw, bh));
                        }
                    }
                }
            }
        }
        let area = (w as u64) * (h as u64);
        if area > best_area {
            best_area = area;
            best = Some((w, h));
        }
    }
    best
}

fn webp_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let chunk = &bytes[12..16];
    match chunk {
        b"VP8X" => {
            if bytes.len() < 30 {
                return None;
            }
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            Some((w, h))
        }
        b"VP8 " => {
            if bytes.len() < 30 || bytes[23..26] != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff) as u32;
            Some((w, h))
        }
        b"VP8L" => {
            if bytes.len() < 25 || bytes[20] != 0x2f {
                return None;
            }
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3fff) + 1;
            let h = ((bits >> 14) & 0x3fff) + 1;
            Some((w, h))
        }
        _ => None,
    }
}

fn jpeg_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        while i < bytes.len() && bytes[i] != 0xFF {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        if matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        ) {
            if seg_len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            return Some((w, h));
        }
        i += seg_len;
    }
    None
}

fn jpeg_exif_orientation(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        if marker == 0xE1 && seg_len >= 16 && bytes.get(i + 2..i + 8) == Some(b"Exif\0\0") {
            return parse_tiff_orientation(&bytes[i + 8..i + seg_len]);
        }
        i += seg_len;
    }
    None
}

fn parse_tiff_orientation(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let s = tiff.get(off..off + 2)?;
        Some(if le {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            u16::from_be_bytes([s[0], s[1]])
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let s = tiff.get(off..off + 4)?;
        Some(if le {
            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
        } else {
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        })
    };
    if read_u16(2)? != 42 {
        return None;
    }
    let ifd_off = read_u32(4)? as usize;
    let count = read_u16(ifd_off)? as usize;
    let max_entries = count.min(tiff.len().saturating_sub(ifd_off + 2) / 12);
    for idx in 0..max_entries {
        let entry = ifd_off + 2 + idx * 12;
        if read_u16(entry)? == 0x0112 {
            let value = read_u16(entry + 8)?;
            return (1..=8).contains(&value).then_some(value);
        }
    }
    None
}
