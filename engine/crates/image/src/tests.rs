//! Comprehensive unit tests for anvil-image.
//! Covers every format with generated files, truncated files, wrong content types,
//! EXIF orientations, multi-frame GIF, decompression bombs, SVG isolation/limits,
//! AVIF unsupported error, encoding, and 10,000 random-byte fuzz rounds.

use anvil_types::{ErrorKind, Size};
use image::codecs::bmp::BmpEncoder;
use image::codecs::gif::GifEncoder;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::codecs::webp::WebPEncoder;
use image::{Delay, ExtendedColorType, Frame, RgbaImage};

use crate::{
    decode, dimensions, encode_jpeg, encode_png, Bitmap, MAX_DIMENSION, MAX_INPUT_BYTES,
    MAX_SVG_DEPTH, MAX_SVG_ELEMENTS,
};

fn solid_bitmap(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> Bitmap {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    Bitmap {
        width: w,
        height: h,
        rgba,
    }
}

fn px(b: &Bitmap, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * b.width + x) * 4) as usize;
    [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2], b.rgba[i + 3]]
}

fn make_png(b: &Bitmap) -> Vec<u8> {
    encode_png(b).expect("png encode")
}

fn make_jpeg(b: &Bitmap, q: u8) -> Vec<u8> {
    encode_jpeg(b, q).expect("jpeg encode")
}

fn make_gif(frames: &[Bitmap]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        for bm in frames {
            let img = RgbaImage::from_raw(bm.width, bm.height, bm.rgba.clone()).unwrap();
            let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(100, 1));
            enc.encode_frame(frame).unwrap();
        }
    }
    out
}

fn make_webp(b: &Bitmap) -> Vec<u8> {
    let mut out = Vec::new();
    let enc = WebPEncoder::new_lossless(&mut out);
    enc.encode(&b.rgba, b.width, b.height, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

fn make_bmp(b: &Bitmap) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = BmpEncoder::new(&mut out);
    enc.encode(&b.rgba, b.width, b.height, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

fn make_ico(b: &Bitmap) -> Vec<u8> {
    let mut out = Vec::new();
    let enc = IcoEncoder::new(&mut out);
    let frame = IcoFrame::as_png(&b.rgba, b.width, b.height, ExtendedColorType::Rgba8).unwrap();
    enc.encode_images(&[frame]).unwrap();
    out
}

/// Inserts an APP1 Exif segment carrying only the TIFF Orientation tag (0x0112).
fn inject_exif_orientation(jpeg: &[u8], orientation: u16, little_endian: bool) -> Vec<u8> {
    assert_eq!(&jpeg[0..2], &[0xFF, 0xD8]);
    let mut tiff = Vec::new();
    if little_endian {
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&0u16.to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
    } else {
        tiff.extend_from_slice(b"MM");
        tiff.extend_from_slice(&42u16.to_be_bytes());
        tiff.extend_from_slice(&8u32.to_be_bytes());
        tiff.extend_from_slice(&1u16.to_be_bytes());
        tiff.extend_from_slice(&0x0112u16.to_be_bytes());
        tiff.extend_from_slice(&3u16.to_be_bytes());
        tiff.extend_from_slice(&1u32.to_be_bytes());
        tiff.extend_from_slice(&orientation.to_be_bytes());
        tiff.extend_from_slice(&0u16.to_be_bytes());
        tiff.extend_from_slice(&0u32.to_be_bytes());
    }
    let payload_len = 6 + tiff.len();
    let seg_len = (payload_len + 2) as u16;
    let mut out = Vec::with_capacity(jpeg.len() + payload_len + 4);
    out.extend_from_slice(&jpeg[0..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// Generates a tiny 3x2 image with distinct quadrants:
/// top row: red, green, blue; bottom row: yellow, cyan, magenta.
fn asymmetric_3x2() -> Bitmap {
    let mut rgba = Vec::new();
    rgba.extend_from_slice(&[255, 0, 0, 255]); // (0,0) red
    rgba.extend_from_slice(&[0, 255, 0, 255]); // (1,0) green
    rgba.extend_from_slice(&[0, 0, 255, 255]); // (2,0) blue
    rgba.extend_from_slice(&[255, 255, 0, 255]); // (0,1) yellow
    rgba.extend_from_slice(&[0, 255, 255, 255]); // (1,1) cyan
    rgba.extend_from_slice(&[255, 0, 255, 255]); // (2,1) magenta
    Bitmap {
        width: 3,
        height: 2,
        rgba,
    }
}

fn approx_color(got: [u8; 4], want: [u8; 3], tol: u8) -> bool {
    got[0].abs_diff(want[0]) <= tol
        && got[1].abs_diff(want[1]) <= tol
        && got[2].abs_diff(want[2]) <= tol
        && got[3] == 255
}

fn make_png_with_ihdr(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0]); // dummy CRC
    out
}

fn make_bmp_with_dims(w: i32, h: i32) -> Vec<u8> {
    let mut out = vec![0u8; 54];
    out[0..2].copy_from_slice(b"BM");
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&w.to_le_bytes());
    out[22..26].copy_from_slice(&h.to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes());
    out[28..30].copy_from_slice(&32u16.to_le_bytes());
    out
}

fn make_gif_with_dims(w: u16, h: u16) -> Vec<u8> {
    let mut out = vec![0u8; 13];
    out[0..6].copy_from_slice(b"GIF89a");
    out[6..8].copy_from_slice(&w.to_le_bytes());
    out[8..10].copy_from_slice(&h.to_le_bytes());
    out
}

fn make_webp_vp8x(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; 30];
    out[0..4].copy_from_slice(b"RIFF");
    out[4..8].copy_from_slice(&22u32.to_le_bytes());
    out[8..12].copy_from_slice(b"WEBP");
    out[12..16].copy_from_slice(b"VP8X");
    out[16..20].copy_from_slice(&10u32.to_le_bytes());
    let wm1 = w - 1;
    let hm1 = h - 1;
    out[24..27].copy_from_slice(&wm1.to_le_bytes()[..3]);
    out[27..30].copy_from_slice(&hm1.to_le_bytes()[..3]);
    out
}

fn make_jpeg_sof(w: u16, h: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8]);
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&[1, 1, 0x11, 0]);
    out
}

fn make_svg_simple(w: u32, h: u32) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="rgb(10,20,30)"/></svg>"#
    )
    .into_bytes()
}

fn make_avif_header() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&24u32.to_be_bytes());
    out.extend_from_slice(b"ftypavif");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"avifmif1");
    out
}

fn assert_truncations_safe(data: &[u8]) {
    let mut step = 0usize;
    while step < data.len() {
        let slice = &data[..step];
        let _ = dimensions(slice);
        let res = decode(slice, None, None);
        if step < data.len() && slice.len() < 4 {
            assert!(res.is_err());
        }
        step += 1;
    }
}

#[test]
fn roundtrip_png_and_dimensions() {
    let src = Bitmap {
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 10, 20, 30, 200,
        ],
    };
    let png = make_png(&src);
    assert_eq!(dimensions(&png), Some(Size { w: 2.0, h: 2.0 }));
    let decoded = decode(&png, Some("image/jpeg"), None).unwrap(); // wrong content type
    assert_eq!(decoded.width, 2);
    assert_eq!(decoded.height, 2);
    assert_eq!(decoded.rgba, src.rgba);
    assert_truncations_safe(&png);
}

#[test]
fn jpeg_transparency_on_white_and_wrong_content_type() {
    let src = Bitmap {
        width: 16,
        height: 16,
        rgba: {
            let mut v = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16 {
                for x in 0..16 {
                    if x < 8 && y < 8 {
                        v.extend_from_slice(&[0, 0, 0, 0]); // transparent -> white
                    } else if x >= 8 && y < 8 {
                        v.extend_from_slice(&[255, 0, 0, 128]); // half-red over white -> pink
                    } else {
                        v.extend_from_slice(&[0, 0, 255, 255]); // opaque blue
                    }
                }
            }
            v
        },
    };
    let jpg = make_jpeg(&src, 95);
    assert_eq!(dimensions(&jpg), Some(Size { w: 16.0, h: 16.0 }));
    let decoded = decode(&jpg, Some("image/png"), None).unwrap();
    assert_eq!(decoded.width, 16);
    assert_eq!(decoded.height, 16);
    assert!(approx_color(px(&decoded, 2, 2), [255, 255, 255], 12));
    assert!(approx_color(px(&decoded, 12, 2), [255, 128, 128], 20));
    assert!(approx_color(px(&decoded, 2, 12), [0, 0, 255], 20));
    assert_truncations_safe(&jpg);
}

#[test]
fn jpeg_exif_all_orientations() {
    // Use 40x20 blocks so JPEG chroma subsampling doesn't blur corners.
    let mut base = Bitmap {
        width: 32,
        height: 16,
        rgba: vec![0; 32 * 16 * 4],
    };
    for y in 0..16 {
        for x in 0..32 {
            let color = if x < 16 && y < 8 {
                [255, 0, 0, 255] // TL red
            } else if x >= 16 && y < 8 {
                [0, 255, 0, 255] // TR green
            } else if x < 16 && y >= 8 {
                [0, 0, 255, 255] // BL blue
            } else {
                [255, 255, 0, 255] // BR yellow
            };
            let i = ((y * 32 + x) * 4) as usize;
            base.rgba[i..i + 4].copy_from_slice(&color);
        }
    }
    let raw_jpg = make_jpeg(&base, 95);

    // Expected (w, h, TL_rgb) for each EXIF orientation 1..=8.
    let cases: &[(u16, u32, u32, [u8; 3])] = &[
        (1, 32, 16, [255, 0, 0]),   // normal: TL=red
        (2, 32, 16, [0, 255, 0]),   // flip H: TL=green
        (3, 32, 16, [255, 255, 0]), // rotate 180: TL=yellow
        (4, 32, 16, [0, 0, 255]),   // flip V: TL=blue
        (5, 16, 32, [255, 0, 0]),   // transpose: TL=red
        (6, 16, 32, [0, 0, 255]),   // rotate 90 CW: TL=blue
        (7, 16, 32, [255, 255, 0]), // transverse: TL=yellow
        (8, 16, 32, [0, 255, 0]),   // rotate 270 CW: TL=green
    ];

    for le in [true, false] {
        for &(ori, ew, eh, tl) in cases {
            let jpg = inject_exif_orientation(&raw_jpg, ori, le);
            assert_eq!(
                dimensions(&jpg),
                Some(Size {
                    w: ew as f32,
                    h: eh as f32
                }),
                "dimensions mismatch for ori={ori} le={le}"
            );
            let bm = decode(&jpg, None, None).unwrap();
            assert_eq!((bm.width, bm.height), (ew, eh), "ori={ori} le={le}");
            assert!(
                approx_color(px(&bm, 2, 2), tl, 25),
                "ori={ori} le={le}: got {:?}, want {:?}",
                px(&bm, 2, 2),
                tl
            );
        }
    }
}

#[test]
fn gif_first_frame_only() {
    let f1 = solid_bitmap(4, 3, 255, 0, 0, 255);
    let f2 = solid_bitmap(4, 3, 0, 0, 255, 255);
    let gif = make_gif(&[f1, f2]);
    assert_eq!(dimensions(&gif), Some(Size { w: 4.0, h: 3.0 }));
    let decoded = decode(&gif, Some("image/webp"), None).unwrap();
    assert_eq!((decoded.width, decoded.height), (4, 3));
    assert_eq!(px(&decoded, 1, 1), [255, 0, 0, 255]);
    assert_truncations_safe(&gif);
}

#[test]
fn webp_roundtrip_and_truncations() {
    let src = asymmetric_3x2();
    let webp = make_webp(&src);
    assert_eq!(dimensions(&webp), Some(Size { w: 3.0, h: 2.0 }));
    let decoded = decode(&webp, Some("image/bmp"), None).unwrap();
    assert_eq!((decoded.width, decoded.height), (3, 2));
    assert_eq!(decoded.rgba, src.rgba);
    assert_truncations_safe(&webp);
}

#[test]
fn bmp_roundtrip_and_truncations() {
    let src = asymmetric_3x2();
    let bmp = make_bmp(&src);
    assert_eq!(dimensions(&bmp), Some(Size { w: 3.0, h: 2.0 }));
    let decoded = decode(&bmp, Some("image/gif"), None).unwrap();
    assert_eq!((decoded.width, decoded.height), (3, 2));
    assert_eq!(decoded.rgba, src.rgba);
    assert_truncations_safe(&bmp);
}

#[test]
fn ico_roundtrip_and_truncations() {
    let src = solid_bitmap(8, 8, 12, 34, 56, 255);
    let ico = make_ico(&src);
    assert_eq!(dimensions(&ico), Some(Size { w: 8.0, h: 8.0 }));
    let decoded = decode(&ico, Some("image/png"), None).unwrap();
    assert_eq!((decoded.width, decoded.height), (8, 8));
    assert_eq!(px(&decoded, 4, 4), [12, 34, 56, 255]);
    assert_truncations_safe(&ico);
}

#[test]
fn svg_decode_transparency_unpremultiply_and_scaling() {
    let svg = br#"<?xml version="1.0" encoding="UTF-8"?>
    <svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
      <rect x="0" y="0" width="10" height="10" fill="rgb(200,100,50)" fill-opacity="0.5"/>
    </svg>"#;
    assert_eq!(dimensions(svg), Some(Size { w: 10.0, h: 10.0 }));

    let bm = decode(svg, Some("image/png"), None).unwrap();
    assert_eq!((bm.width, bm.height), (10, 10));
    let p = px(&bm, 5, 5);
    assert!(p[3] > 110 && p[3] < 145, "alpha={}", p[3]);
    // Unpremultiplied RGB must stay near (200, 100, 50), not halved.
    assert!(
        p[0].abs_diff(200) <= 10 && p[1].abs_diff(100) <= 10 && p[2].abs_diff(50) <= 10,
        "expected unpremultiplied ~(200,100,50), got {:?}",
        p
    );

    let scaled = decode(svg, None, Some(Size { w: 20.0, h: 30.0 })).unwrap();
    assert_eq!((scaled.width, scaled.height), (20, 30));
    assert_truncations_safe(svg);
}

#[test]
fn svg_blocks_external_files_dtd_and_excessive_nesting_or_elements() {
    // External file reference must not read anything from disk.
    let ext_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
      <image href="file:///etc/passwd" width="10" height="10"/>
    </svg>"#;
    let bm = decode(ext_svg, None, None).unwrap();
    assert_eq!(px(&bm, 5, 5), [0, 0, 0, 0]);

    // DTD / entity expansion must be rejected.
    let dtd_svg = br#"<?xml version="1.0"?>
    <!DOCTYPE svg [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;">]>
    <svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text>&lol2;</text></svg>"#;
    let err = decode(dtd_svg, None, None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Parse);

    // Excessive nesting depth.
    let mut deep = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">"#);
    for _ in 0..(MAX_SVG_DEPTH + 5) {
        deep.push_str("<g>");
    }
    for _ in 0..(MAX_SVG_DEPTH + 5) {
        deep.push_str("</g>");
    }
    deep.push_str("</svg>");
    let err = decode(deep.as_bytes(), None, None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);

    // Excessive element count.
    let mut many = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">"#);
    for _ in 0..(MAX_SVG_ELEMENTS + 10) {
        many.push_str("<g/>");
    }
    many.push_str("</svg>");
    let err = decode(many.as_bytes(), None, None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);

    // Exponential <use> bomb.
    let mut use_bomb = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs><g id="l0"><rect width="1" height="1"/></g>"#,
    );
    for i in 1..20 {
        let prev = i - 1;
        use_bomb.push_str(&format!(
            r##"<g id="l{i}"><use href="#l{prev}"/><use href="#l{prev}"/></g>"##
        ));
    }
    use_bomb.push_str(r##"</defs><use href="#l19"/></svg>"##);
    let err = decode(use_bomb.as_bytes(), None, None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);
}

#[test]
fn avif_returns_unsupported() {
    let avif = make_avif_header();
    assert_eq!(dimensions(&avif), None);
    let err = decode(&avif, Some("image/avif"), None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);

    let err_ct = decode(b"not-an-avif", Some("image/avif"), None).unwrap_err();
    assert_eq!(err_ct.kind, ErrorKind::Unsupported);
}

#[test]
fn decompression_bombs_rejected_before_allocation() {
    // Side > 16,384 px.
    let huge_png = make_png_with_ihdr(MAX_DIMENSION + 1, 1);
    assert_eq!(dimensions(&huge_png), None);
    assert_eq!(decode(&huge_png, None, None).unwrap_err().kind, ErrorKind::Memory);

    // Both sides <= 16,384 px, but pixels > 100,000,000 (11,000^2 = 121M).
    let huge_pixels_png = make_png_with_ihdr(11_000, 11_000);
    assert_eq!(dimensions(&huge_pixels_png), None);
    assert_eq!(
        decode(&huge_pixels_png, None, None).unwrap_err().kind,
        ErrorKind::Memory
    );

    let huge_bmp = make_bmp_with_dims(20_000, 20_000);
    assert_eq!(dimensions(&huge_bmp), None);
    assert_eq!(decode(&huge_bmp, None, None).unwrap_err().kind, ErrorKind::Memory);

    let neg_min_bmp = make_bmp_with_dims(10, i32::MIN);
    assert_eq!(dimensions(&neg_min_bmp), None);
    assert_eq!(decode(&neg_min_bmp, None, None).unwrap_err().kind, ErrorKind::Memory);

    let huge_gif = make_gif_with_dims(20_000, 20_000);
    assert_eq!(dimensions(&huge_gif), None);
    assert_eq!(decode(&huge_gif, None, None).unwrap_err().kind, ErrorKind::Memory);

    let huge_webp = make_webp_vp8x(20_000, 20_000);
    assert_eq!(dimensions(&huge_webp), None);
    assert_eq!(decode(&huge_webp, None, None).unwrap_err().kind, ErrorKind::Memory);

    let huge_jpg = make_jpeg_sof(20_000, 20_000);
    assert_eq!(dimensions(&huge_jpg), None);
    assert_eq!(decode(&huge_jpg, None, None).unwrap_err().kind, ErrorKind::Memory);

    let huge_svg = make_svg_simple(11_000, 11_000);
    assert_eq!(dimensions(&huge_svg), None);
    assert_eq!(decode(&huge_svg, None, None).unwrap_err().kind, ErrorKind::Memory);

    // Huge ICO lying in directory entry while embedded PNG header exceeds limits.
    let fake_png = make_png_with_ihdr(20_000, 20_000);
    let mut ico_png_bomb = Vec::new();
    ico_png_bomb.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico_png_bomb.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
    ico_png_bomb.extend_from_slice(&(fake_png.len() as u32).to_le_bytes());
    ico_png_bomb.extend_from_slice(&22u32.to_le_bytes());
    ico_png_bomb.extend_from_slice(&fake_png);
    assert_eq!(dimensions(&ico_png_bomb), None);
    assert_eq!(
        decode(&ico_png_bomb, None, None).unwrap_err().kind,
        ErrorKind::Memory
    );

    // Huge ICO lying in directory entry while embedded BMP header exceeds limits.
    let mut fake_dib = vec![0u8; 40];
    fake_dib[0..4].copy_from_slice(&40u32.to_le_bytes());
    fake_dib[4..8].copy_from_slice(&20_000i32.to_le_bytes());
    fake_dib[8..12].copy_from_slice(&40_000i32.to_le_bytes());
    let mut ico_bmp_bomb = Vec::new();
    ico_bmp_bomb.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico_bmp_bomb.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
    ico_bmp_bomb.extend_from_slice(&(fake_dib.len() as u32).to_le_bytes());
    ico_bmp_bomb.extend_from_slice(&22u32.to_le_bytes());
    ico_bmp_bomb.extend_from_slice(&fake_dib);
    assert_eq!(dimensions(&ico_bmp_bomb), None);
    assert_eq!(
        decode(&ico_bmp_bomb, None, None).unwrap_err().kind,
        ErrorKind::Memory
    );

    // Huge svg_size request.
    let small_svg = make_svg_simple(10, 10);
    assert_eq!(
        decode(&small_svg, None, Some(Size { w: 12_000.0, h: 12_000.0 }))
            .unwrap_err()
            .kind,
        ErrorKind::Memory
    );

    // Input > 50 MB.
    let oversized = vec![0u8; MAX_INPUT_BYTES + 1];
    assert_eq!(dimensions(&oversized), None);
    assert_eq!(decode(&oversized, None, None).unwrap_err().kind, ErrorKind::Memory);
}

#[test]
fn headers_only_dimensions_on_truncated_payload() {
    let png = make_png_with_ihdr(320, 240);
    assert_eq!(dimensions(&png), Some(Size { w: 320.0, h: 240.0 }));

    let jpg = make_jpeg_sof(640, 480);
    assert_eq!(dimensions(&jpg), Some(Size { w: 640.0, h: 480.0 }));

    let gif = make_gif_with_dims(100, 50);
    assert_eq!(dimensions(&gif), Some(Size { w: 100.0, h: 50.0 }));

    let webp = make_webp_vp8x(1920, 1080);
    assert_eq!(dimensions(&webp), Some(Size { w: 1920.0, h: 1080.0 }));

    let bmp = make_bmp_with_dims(800, -600); // top-down BMP
    assert_eq!(dimensions(&bmp), Some(Size { w: 800.0, h: 600.0 }));
}

#[test]
fn encode_rejects_bad_bitmaps() {
    let bad = Bitmap {
        width: 2,
        height: 2,
        rgba: vec![0; 3],
    };
    assert!(encode_png(&bad).is_err());
    assert!(encode_jpeg(&bad, 80).is_err());

    let zero = Bitmap {
        width: 0,
        height: 4,
        rgba: vec![],
    };
    assert!(encode_png(&zero).is_err());
    assert!(encode_jpeg(&zero, 80).is_err());
}

#[test]
fn content_type_fallback_and_bytes_win() {
    // Bytes win over wrong content type.
    let png = make_png(&solid_bitmap(2, 2, 1, 2, 3, 255));
    let bm = decode(&png, Some("image/svg+xml"), None).unwrap();
    assert_eq!(px(&bm, 0, 0), [1, 2, 3, 255]);

    // SVG detected via content_type when preceded by huge comment beyond sniff prefix.
    let mut svg = String::from("<!--");
    svg.push_str(&"x".repeat(70_000));
    svg.push_str(r#"--><svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="lime"/></svg>"#);
    let bm = decode(svg.as_bytes(), Some("image/svg+xml; charset=utf-8"), None).unwrap();
    assert_eq!((bm.width, bm.height), (4, 4));
    assert_eq!(px(&bm, 2, 2), [0, 255, 0, 255]);
}

#[test]
fn random_bytes_10000_rounds_no_panic() {
    // Deterministic xorshift64* PRNG with mixed magic prefixes to hit every decoder path.
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let next_u64 = |s: &mut u64| -> u64 {
        *s ^= *s >> 12;
        *s ^= *s << 25;
        *s ^= *s >> 27;
        s.wrapping_mul(0x2545_f491_4f6c_dd1d)
    };
    let prefixes: &[&[u8]] = &[
        b"",
        b"\x89PNG\r\n\x1a\n",
        b"\xFF\xD8\xFF",
        b"GIF89a",
        b"RIFF\x20\x00\x00\x00WEBP",
        b"BM",
        b"\x00\x00\x01\x00",
        b"\x00\x00\x00\x18ftypavif",
        b"<svg",
    ];
    let content_types = [
        None,
        Some("image/png"),
        Some("image/jpeg"),
        Some("image/gif"),
        Some("image/webp"),
        Some("image/bmp"),
        Some("image/x-icon"),
        Some("image/svg+xml"),
        Some("image/avif"),
        Some("application/octet-stream"),
    ];

    for round in 0..10_000usize {
        let prefix = prefixes[round % prefixes.len()];
        let tail_len = (next_u64(&mut state) % 128) as usize;
        let mut buf = Vec::with_capacity(prefix.len() + tail_len);
        buf.extend_from_slice(prefix);
        for _ in 0..tail_len {
            buf.push((next_u64(&mut state) & 0xFF) as u8);
        }
        let ct = content_types[round % content_types.len()];
        let _ = dimensions(&buf);
        let _ = decode(&buf, ct, None);
    }
}

#[test]
fn svg_text_renders_pixels_via_anvil_text() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="80" viewBox="0 0 200 80">
      <rect width="200" height="80" fill="#ffffff"/>
      <text x="20" y="50" font-family="sans-serif" font-size="32" font-weight="700" fill="#12263a">SVG</text>
    </svg>"##;
    let fonts = anvil_text::Fonts::with_fallback_only();
    let bm = crate::decode_svg_with_fonts(svg, None, &fonts).unwrap();
    assert_eq!((bm.width, bm.height), (200, 80));
    let mut dark_pixels = 0usize;
    for y in 15..60 {
        for x in 15..140 {
            let p = px(&bm, x, y);
            if p[0] < 100 && p[1] < 100 && p[2] < 120 && p[3] == 255 {
                dark_pixels += 1;
            }
        }
    }
    assert!(
        dark_pixels > 80,
        "expected visible SVG text pixels rendered via anvil-text, got only {dark_pixels}"
    );
}

#[test]
fn svg_viewbox_without_size_and_costly_blur_limits() {
    // viewBox without width/height resolves dimensions from viewBox and scales to target size.
    let vb_only = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" color="#cc2211">
      <rect x="2" y="2" width="20" height="20" fill="currentColor"/>
    </svg>"##;
    assert_eq!(dimensions(vb_only), Some(Size { w: 24.0, h: 24.0 }));
    let bm = decode(vb_only, None, Some(Size { w: 48.0, h: 48.0 })).unwrap();
    assert_eq!((bm.width, bm.height), (48, 48));
    assert!(approx_color(px(&bm, 24, 24), [0xcc, 0x22, 0x11], 4));

    // Normal small blur succeeds.
    let ok_blur = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40">
      <defs><filter id="b"><feGaussianBlur stdDeviation="2"/></filter></defs>
      <rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#b)"/>
    </svg>"##;
    let blurred = decode(ok_blur, None, None).unwrap();
    assert_eq!((blurred.width, blurred.height), (40, 40));

    // Huge Gaussian blur stdDeviation is rejected immediately as Memory.
    let huge_blur = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
      <defs><filter id="b"><feGaussianBlur stdDeviation="500"/></filter></defs>
      <rect x="10" y="10" width="180" height="180" fill="#ff0000" filter="url(#b)"/>
    </svg>"##;
    let err = decode(huge_blur, None, None).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);

    // Stacked blurs exceeding primitive limit are rejected immediately as Memory.
    let mut stacked = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><filter id="b">"##);
    for _ in 0..40 {
        stacked.push_str(r##"<feGaussianBlur stdDeviation="10"/>"##);
    }
    stacked.push_str(r##"</filter></defs><rect width="100" height="100" fill="red" filter="url(#b)"/></svg>"##);
    let err2 = decode(stacked.as_bytes(), None, None).unwrap_err();
    assert_eq!(err2.kind, ErrorKind::Memory);
}
