use anvil_types::{Error, ErrorKind, Result};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use crate::{check_limits, Bitmap};

fn validate_bitmap(b: &Bitmap) -> Result<()> {
    check_limits(b.width, b.height)?;
    let expected = (b.width as usize)
        .checked_mul(b.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::new(ErrorKind::Memory, "bitmap byte size overflow"))?;
    if b.rgba.len() != expected {
        return Err(Error::new(
            ErrorKind::Parse,
            format!(
                "bitmap buffer length {} does not match {}x{}x4 ({expected})",
                b.rgba.len(),
                b.width,
                b.height
            ),
        ));
    }
    Ok(())
}

pub fn encode_png(b: &Bitmap) -> Result<Vec<u8>> {
    validate_bitmap(b)?;
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive);
    encoder
        .write_image(&b.rgba, b.width, b.height, ExtendedColorType::Rgba8)
        .map_err(|e| Error::new(ErrorKind::Other, format!("PNG encode failed: {e}")))?;
    Ok(out)
}

pub fn encode_jpeg(b: &Bitmap, quality: u8) -> Result<Vec<u8>> {
    validate_bitmap(b)?;
    let q = quality.clamp(1, 100);
    let pixel_count = (b.width as usize) * (b.height as usize);
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    // Composite non-premultiplied RGBA over white before JPEG encoding.
    for px in b.rgba.as_chunks::<4>().0 {
        let a = px[3] as u32;
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else if a == 0 {
            rgb.extend_from_slice(&[255, 255, 255]);
        } else {
            let inv = 255 - a;
            rgb.push(((px[0] as u32 * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((px[1] as u32 * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((px[2] as u32 * a + 255 * inv + 127) / 255) as u8);
        }
    }
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, q);
    encoder
        .encode(&rgb, b.width, b.height, ExtendedColorType::Rgb8)
        .map_err(|e| Error::new(ErrorKind::Other, format!("JPEG encode failed: {e}")))?;
    Ok(out)
}
