//! Page.captureScreenshot: PNG only, cropped to `clip` when one is given.
use super::*;

impl PageThread {
    pub(super) fn capture_screenshot(&mut self, p: &J) -> Res {
        match p_str(p, "format").unwrap_or("png") {
            "png" => {}
            other => return Err(CdpError::unsupported(format!("{other} screenshots (PNG only)"))),
        }
        let clip = match p.get("clip") { Some(c) if !c.is_null() => Some(Clip::parse(c)?), _ => None };
        let Some(clip) = clip else {
            let png = self.frame_screenshot(false, &mut 16_000_000)?;
            return Ok(json!({"data": b64(&png)}));
        };
        if (clip.scale - 1.0).abs() > 1e-6 { return Err(CdpError::unsupported("scaled screenshot clips")); }
        let m = self.helper_json("metrics", &[])?;
        let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
        let (vw, vh, sx, sy) = (n("w"), n("h"), n("sx"), n("sy"));
        let inside = clip.x >= sx && clip.y >= sy && clip.x + clip.w <= sx + vw + 0.5 && clip.y + clip.h <= sy + vh + 0.5;
        let (png, ox, oy, css_w) = if inside || vw <= 0.0 {
            (self.frame_screenshot(false, &mut 16_000_000)?, sx, sy, vw)
        } else {
            (self.frame_screenshot(true, &mut 16_000_000)?, 0.0, 0.0, vw.max(n("cw")))
        };
        let out = crop(&png, clip.x - ox, clip.y - oy, clip.w, clip.h, css_w)?;
        Ok(json!({"data": b64(&out)}))
    }
}

struct Clip { x: f64, y: f64, w: f64, h: f64, scale: f64 }
impl Clip {
    fn parse(c: &J) -> Result<Self, CdpError> {
        let f = |k: &str| c.get(k).and_then(J::as_f64).ok_or_else(|| CdpError::invalid(format!("Invalid parameters: clip.{k}")));
        let clip = Clip { x: f("x")?, y: f("y")?, w: f("width")?, h: f("height")?, scale: c.get("scale").and_then(J::as_f64).unwrap_or(1.0) };
        if !(clip.w > 0.0 && clip.h > 0.0) || [clip.x, clip.y, clip.w, clip.h].iter().any(|v| !v.is_finite() || v.abs() > 1e7) {
            return Err(CdpError::invalid("Invalid parameters: clip rectangle"));
        }
        Ok(clip)
    }
}

/// Crops a PNG given in CSS pixels; `css_w` is the CSS width the image covers.
pub(crate) fn crop(png: &[u8], x: f64, y: f64, w: f64, h: f64, css_w: f64) -> Result<Vec<u8>, CdpError> {
    let bad = |e: &dyn std::fmt::Display| CdpError::server(format!("Anvil screenshot is not a readable PNG: {e}"));
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| bad(&e))?;
    let (iw, ih) = { let i = reader.info(); (i.width as usize, i.height as usize) };
    if iw == 0 || ih == 0 || iw.saturating_mul(ih) > 400_000_000 { return Err(CdpError::server("screenshot size out of range")); }
    let mut buf = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
    let (ct, _) = reader.output_color_type();
    let bpp = match ct { png::ColorType::Rgba => 4, png::ColorType::Rgb => 3, png::ColorType::GrayscaleAlpha => 2, png::ColorType::Grayscale => 1, _ => return Err(CdpError::server("unexpected PNG color type")) };
    let k = if css_w > 0.0 { iw as f64 / css_w } else { 1.0 };
    let x0 = ((x * k).round().max(0.0) as usize).min(iw);
    let y0 = ((y * k).round().max(0.0) as usize).min(ih);
    let x1 = (((x + w) * k).round().max(0.0) as usize).min(iw);
    let y1 = (((y + h) * k).round().max(0.0) as usize).min(ih);
    if x1 <= x0 || y1 <= y0 { return Err(CdpError::server("Screenshot clip is outside the page")); }
    if x0 == 0 && y0 == 0 && x1 == iw && y1 == ih { return Ok(png.to_vec()); }
    let stride = frame.line_size;
    let (cw, chh) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity(cw * chh * 4);
    for row in y0..y1 {
        let line = &buf[row * stride..row * stride + iw * bpp];
        for px in x0..x1 {
            let s = &line[px * bpp..px * bpp + bpp];
            match bpp { 4 => out.extend_from_slice(s), 3 => out.extend_from_slice(&[s[0], s[1], s[2], 255]),
                2 => out.extend_from_slice(&[s[0], s[0], s[0], s[1]]), _ => out.extend_from_slice(&[s[0], s[0], s[0], 255]) }
        }
    }
    let mut enc_buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut enc_buf, cw as u32, chh as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| CdpError::server(e.to_string()))?;
        wr.write_image_data(&out).map_err(|e| CdpError::server(e.to_string()))?;
    }
    Ok(enc_buf)
}

pub(crate) fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}
