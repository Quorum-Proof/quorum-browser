//! Picture decoding and encoding: PNG, JPEG (with EXIF orientation), GIF (first frame),
//! WebP, BMP, ICO, and SVG. AVIF returns `ErrorKind::Unsupported` because no small,
//! maintained pure-Rust decoder is available (`avif-decode` pulls in `rav1d`).
//! Hard limits are enforced before pixel buffers are allocated.

use std::sync::{Arc, OnceLock};

use anvil_text::Fonts;
use anvil_types::{Error, ErrorKind, Result, Size};

mod encode;
mod raster;
mod sniff;
mod svg;
mod svg_text;

pub use encode::{encode_jpeg, encode_png};

pub const MAX_DIMENSION: u32 = 16_384;
pub const MAX_PIXELS: u64 = 100_000_000;
pub const MAX_INPUT_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_SVG_DEPTH: usize = 128;
pub const MAX_SVG_ELEMENTS: usize = 50_000;
/// Maximum Gaussian/drop-shadow blur sigma (in rendered pixels) allowed inside an SVG filter.
pub const MAX_SVG_BLUR_STD_DEV: f32 = 128.0;
/// Maximum total filter primitives evaluated across a single SVG render.
pub const MAX_SVG_FILTER_PRIMITIVES: usize = 32;
/// Maximum rendered pixel area of any single SVG filter region.
pub const MAX_SVG_FILTER_PIXELS: u64 = 16_000_000;
/// Aggregate blur work budget (pixels * (1 + 0.1 * sigma)) across all blurs in an SVG.
pub const MAX_SVG_TOTAL_BLUR_WORK: f64 = 32_000_000.0;

#[derive(Debug, Clone, Default)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /** RGBA, not premultiplied */
    pub rgba: Vec<u8>,
}

fn default_svg_fonts() -> &'static Fonts {
    static FONTS: OnceLock<Arc<Fonts>> = OnceLock::new();
    FONTS.get_or_init(Fonts::new).as_ref()
}

pub fn decode(bytes: &[u8], content_type: Option<&str>, svg_size: Option<Size>) -> Result<Bitmap> {
    check_input_size(bytes)?;
    let format = sniff::detect(bytes, content_type)
        .ok_or_else(|| Error::new(ErrorKind::Unsupported, "unrecognized image format"))?;

    match format {
        sniff::Format::Avif => Err(Error::new(
            ErrorKind::Unsupported,
            "AVIF decoding is unsupported (no small pure-Rust decoder available)",
        )),
        sniff::Format::Svg => svg::decode_svg(bytes, svg_size, Some(default_svg_fonts())),
        raster_fmt => raster::decode_raster(bytes, raster_fmt),
    }
}

/// Decodes an SVG using a caller-supplied `anvil_text::Fonts` instance (including any page web fonts)
/// to render `<text>` and `<tspan>` elements.
pub fn decode_svg_with_fonts(
    bytes: &[u8],
    svg_size: Option<Size>,
    fonts: &Fonts,
) -> Result<Bitmap> {
    check_input_size(bytes)?;
    svg::decode_svg(bytes, svg_size, Some(fonts))
}

/// Size without decoding the pixels.
pub fn dimensions(bytes: &[u8]) -> Option<Size> {
    if bytes.is_empty() || bytes.len() > MAX_INPUT_BYTES {
        return None;
    }
    let format = sniff::sniff_bytes(bytes)?;
    match format {
        sniff::Format::Avif => None,
        sniff::Format::Svg => svg::svg_dimensions(bytes),
        raster_fmt => raster::raster_dimensions(bytes, raster_fmt),
    }
}

pub(crate) fn check_input_size(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Err(Error::new(ErrorKind::Parse, "empty image input"));
    }
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(Error::new(
            ErrorKind::Memory,
            format!(
                "image input size {} bytes exceeds limit of {} bytes",
                bytes.len(),
                MAX_INPUT_BYTES
            ),
        ));
    }
    Ok(())
}

pub(crate) fn check_limits(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("image dimensions must be non-zero, got {width}x{height}"),
        ));
    }
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("image dimensions {width}x{height} exceed {MAX_DIMENSION}px side limit"),
        ));
    }
    let pixels = (width as u64) * (height as u64);
    if pixels > MAX_PIXELS {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("image pixel count {pixels} exceeds {MAX_PIXELS} limit"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
