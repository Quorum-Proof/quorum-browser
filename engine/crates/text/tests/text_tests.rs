use anvil_text::{break_points, Fonts, GlyphImage};
use anvil_types::FontSpec;
use std::path::Path;
use std::sync::Arc;
use std::thread;

fn spec(families: &[&str], size: f32) -> FontSpec {
    FontSpec {
        families: families.iter().map(|s| (*s).to_owned()).collect(),
        size,
        weight: 400,
        italic: false,
        letter_spacing: 0.0,
        word_spacing: 0.0,
    }
}

/// Wraps a raw SFNT (TTF/OTF) in a valid WOFF 1.0 container (uncompressed table entries: compLength == origLength).
fn wrap_sfnt_as_woff1(sfnt: &[u8]) -> Vec<u8> {
    assert!(sfnt.len() >= 12);
    let flavor = &sfnt[0..4];
    let num_tables = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;

    struct Rec {
        tag: [u8; 4],
        checksum: u32,
        offset: usize,
        len: usize,
    }
    let mut recs = Vec::with_capacity(num_tables);
    for i in 0..num_tables {
        let base = 12 + i * 16;
        let tag = [sfnt[base], sfnt[base + 1], sfnt[base + 2], sfnt[base + 3]];
        let checksum = u32::from_be_bytes(sfnt[base + 4..base + 8].try_into().unwrap());
        let offset = u32::from_be_bytes(sfnt[base + 8..base + 12].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(sfnt[base + 12..base + 16].try_into().unwrap()) as usize;
        recs.push(Rec {
            tag,
            checksum,
            offset,
            len,
        });
    }

    let dir_offset = 44usize;
    let mut data_offset = dir_offset + num_tables * 20;
    let mut woff_dir = Vec::with_capacity(num_tables * 20);
    let mut table_blobs = Vec::new();
    let mut total_sfnt_size = 12 + num_tables * 16;

    for r in &recs {
        let padded_len = (r.len + 3) & !3;
        total_sfnt_size += padded_len;

        woff_dir.extend_from_slice(&r.tag);
        woff_dir.extend_from_slice(&(data_offset as u32).to_be_bytes());
        woff_dir.extend_from_slice(&(r.len as u32).to_be_bytes()); // compLength == origLength (raw)
        woff_dir.extend_from_slice(&(r.len as u32).to_be_bytes()); // origLength
        woff_dir.extend_from_slice(&r.checksum.to_be_bytes());

        table_blobs.extend_from_slice(&sfnt[r.offset..r.offset + r.len]);
        table_blobs.resize(table_blobs.len() + (padded_len - r.len), 0);
        data_offset += padded_len;
    }

    let total_woff_len = data_offset;
    let mut out = Vec::with_capacity(total_woff_len);
    out.extend_from_slice(b"wOFF");
    out.extend_from_slice(flavor);
    out.extend_from_slice(&(total_woff_len as u32).to_be_bytes());
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // reserved
    out.extend_from_slice(&(total_sfnt_size as u32).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // majorVersion
    out.extend_from_slice(&0u16.to_be_bytes()); // minorVersion
    out.extend_from_slice(&0u32.to_be_bytes()); // metaOffset
    out.extend_from_slice(&0u32.to_be_bytes()); // metaLength
    out.extend_from_slice(&0u32.to_be_bytes()); // metaOrigLength
    out.extend_from_slice(&0u32.to_be_bytes()); // privOffset
    out.extend_from_slice(&0u32.to_be_bytes()); // privLength
    out.extend_from_slice(&woff_dir);
    out.extend_from_slice(&table_blobs);
    out
}

fn sum_ink(img: &GlyphImage) -> u64 {
    if img.color {
        img.data.as_chunks::<4>().0.iter().map(|px| px[3] as u64).sum()
    } else {
        img.data.iter().map(|&a| a as u64).sum()
    }
}

fn row_centroid_x(img: &GlyphImage, row_start: u32, row_end: u32) -> f64 {
    let mut weighted = 0.0f64;
    let mut total = 0.0f64;
    for y in row_start..row_end.min(img.height) {
        for x in 0..img.width {
            let alpha = if img.color {
                img.data[((y * img.width + x) * 4 + 3) as usize] as f64
            } else {
                img.data[(y * img.width + x) as usize] as f64
            };
            weighted += (img.left as f64 + x as f64) * alpha;
            total += alpha;
        }
    }
    assert!(total > 0.0, "expected non-empty rows {row_start}..{row_end}");
    weighted / total
}

#[test]
fn fonts_is_send_and_sync_and_thread_safe() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Fonts>();

    let fonts = Fonts::new();
    let mut handles = Vec::new();
    for tid in 0..8 {
        let f = fonts.clone();
        handles.push(thread::spawn(move || {
            let fs = spec(&["sans-serif"], 16.0 + (tid % 4) as f32);
            for i in 0..25 {
                let text = format!("Thread {tid} iteration {i} مرحبا 日本語");
                let shaped = f.shape(&text, &fs, false);
                assert!(shaped.width > 0.0);
                assert!(!shaped.glyphs.is_empty());
                for g in shaped.glyphs.iter().take(4) {
                    let _ = f.glyph(g.font, g.id, fs.size, g.x.fract());
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("worker thread panicked");
    }
}

#[test]
fn bundled_fallback_under_1mb_and_renders_without_system_fonts() {
    let ttf_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/DejaVuSans.ttf");
    let license_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/DejaVuSans-LICENSE.txt");
    let meta = std::fs::metadata(&ttf_path).expect("bundled fallback font must exist");
    assert!(
        meta.len() < 1_000_000,
        "bundled fallback font must be < 1 MB, got {} bytes",
        meta.len()
    );
    assert!(
        license_path.exists() && std::fs::read_to_string(&license_path).unwrap().len() > 200,
        "bundled fallback license file must be present"
    );

    let fonts = Fonts::with_fallback_only();
    assert_eq!(fonts.face_count(), 1);

    let fs = spec(&["NonExistentFont123", "sans-serif"], 18.0);
    let shaped = fonts.shape("Hello Ω Привет שלום مرحبا ∑→", &fs, false);
    assert!(shaped.width > 100.0);
    assert!(shaped.ascent > 10.0);
    assert!(shaped.descent > 2.0);
    assert!(
        shaped.glyphs.iter().all(|g| g.id != 0),
        "bundled DejaVuSans should cover Latin, Greek, Cyrillic, Hebrew, Arabic, and math"
    );

    let first = shaped.glyphs[0];
    let img = fonts
        .glyph(first.font, first.id, fs.size, 0.0)
        .expect("bundled glyph must rasterize");
    assert!(!img.color);
    assert!(img.width > 0 && img.height > 0);
    assert!(sum_ink(&img) > 0);
}

#[test]
fn system_discovery_and_generic_families() {
    let fonts = Fonts::new();
    assert!(
        fonts.face_count() > 5,
        "expected system font discovery to find installed fonts, got {}",
        fonts.face_count()
    );

    let generics = [
        "serif",
        "sans-serif",
        "monospace",
        "system-ui",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
        "cursive",
        "fantasy",
    ];
    for g in generics {
        let s = fonts.shape("Hello World 123", &spec(&[g], 16.0), false);
        assert!(s.width > 40.0, "generic family {g} produced width {}", s.width);
        assert!(s.ascent > 0.0 && s.descent > 0.0, "generic family {g} missing metrics");
        assert!(s.glyphs.iter().all(|gl| gl.id != 0), "generic family {g} had .notdef");
    }

    // Monospace and ui-monospace must give equal advances for narrow 'i' and wide 'W'.
    for mono in ["monospace", "ui-monospace"] {
        let s_i = fonts.shape("i", &spec(&[mono], 16.0), false);
        let s_w = fonts.shape("W", &spec(&[mono], 16.0), false);
        assert!(
            (s_i.width - s_w.width).abs() < 0.05,
            "{mono} should have equal advance for i ({}) and W ({})",
            s_i.width,
            s_w.width
        );
    }

    // Serif and sans-serif must be proportional ('W' wider than 'i') and distinct from monospace.
    let serif = fonts.shape("iW", &spec(&["serif"], 16.0), false);
    let sans = fonts.shape("iW", &spec(&["sans-serif"], 16.0), false);
    let mono = fonts.shape("iW", &spec(&["monospace"], 16.0), false);
    assert!(serif.glyphs[1].advance > serif.glyphs[0].advance * 1.5);
    assert!(sans.glyphs[1].advance > sans.glyphs[0].advance * 1.5);
    assert_ne!(serif.glyphs[0].font, sans.glyphs[0].font);
    assert_ne!(sans.glyphs[0].font, mono.glyphs[0].font);
}

#[test]
fn metric_compatible_font_mapping() {
    let fonts = Fonts::new();

    // Arial -> metric-compatible with Liberation Sans (or Arial itself on macOS).
    let arial = fonts.shape("The quick brown fox 0123456789", &spec(&["Arial"], 16.0), false);
    let lib_sans = fonts.shape(
        "The quick brown fox 0123456789",
        &spec(&["Liberation Sans"], 16.0),
        false,
    );
    assert!(arial.width > 100.0);
    if Path::new("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf").exists() {
        assert!(
            (arial.width - lib_sans.width).abs() < 0.1,
            "Arial ({}) should match Liberation Sans ({})",
            arial.width,
            lib_sans.width
        );
    }

    // Times New Roman -> metric-compatible with Liberation Serif.
    let times = fonts.shape("Times New Roman Serif", &spec(&["Times New Roman"], 16.0), false);
    let lib_serif = fonts.shape("Times New Roman Serif", &spec(&["Liberation Serif"], 16.0), false);
    if Path::new("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf").exists() {
        assert!(
            (times.width - lib_serif.width).abs() < 0.1,
            "Times New Roman ({}) should match Liberation Serif ({})",
            times.width,
            lib_serif.width
        );
    }

    // Courier / Courier New -> monospaced metric-compatible with Liberation Mono.
    let courier_i = fonts.shape("i", &spec(&["Courier New"], 16.0), false);
    let courier_w = fonts.shape("W", &spec(&["Courier New"], 16.0), false);
    assert!((courier_i.width - courier_w.width).abs() < 0.05);

    // Helvetica -> metric-compatible sans-serif.
    let helv = fonts.shape("Helvetica Sample", &spec(&["Helvetica"], 16.0), false);
    assert!(helv.width > 60.0);
}

#[test]
fn weight_and_italic_matching_and_css4_rules() {
    let fonts = Fonts::new();
    let regular = fonts.shape("Hello Bold Italic", &spec(&["Arial"], 20.0), false);
    let bold = fonts.shape(
        "Hello Bold Italic",
        &FontSpec {
            weight: 700,
            ..spec(&["Arial"], 20.0)
        },
        false,
    );
    let italic = fonts.shape(
        "Hello Bold Italic",
        &FontSpec {
            italic: true,
            ..spec(&["Arial"], 20.0)
        },
        false,
    );
    let bold_italic = fonts.shape(
        "Hello Bold Italic",
        &FontSpec {
            weight: 700,
            italic: true,
            ..spec(&["Arial"], 20.0)
        },
        false,
    );

    assert_ne!(regular.glyphs[0].font, bold.glyphs[0].font);
    assert_ne!(regular.glyphs[0].font, italic.glyphs[0].font);
    assert_ne!(bold.glyphs[0].font, bold_italic.glyphs[0].font);
    assert_ne!(italic.glyphs[0].font, bold_italic.glyphs[0].font);
    assert!(bold.width > regular.width, "bold should be wider than regular");

    // Verify CSS Fonts 4 weight selection order using distinct registered web faces (300, 500, 800).
    let isolated = Fonts::with_fallback_only();
    let ttf = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/DejaVuSans.ttf")).unwrap();
    assert!(isolated.add_web_font("WeightRule", 300, false, ttf.clone()));
    assert!(isolated.add_web_font("WeightRule", 500, false, ttf.clone()));
    assert!(isolated.add_web_font("WeightRule", 800, false, ttf));

    let f300 = isolated.shape("A", &FontSpec { weight: 300, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    let f500 = isolated.shape("A", &FontSpec { weight: 500, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    let f800 = isolated.shape("A", &FontSpec { weight: 800, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    assert_ne!(f300, f500);
    assert_ne!(f500, f800);

    // CSS4: req=400 searches 400..=500 first -> picks 500!
    let f400 = isolated.shape("A", &FontSpec { weight: 400, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    assert_eq!(f400, f500, "CSS4: weight 400 should prefer 500 over 300");
    // CSS4: req=350 (<400) searches <=350 descending -> picks 300!
    let f350 = isolated.shape("A", &FontSpec { weight: 350, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    assert_eq!(f350, f300, "CSS4: weight 350 should prefer 300 over 500");
    // CSS4: req=600 (>500) searches >=600 ascending -> picks 800!
    let f600 = isolated.shape("A", &FontSpec { weight: 600, ..spec(&["WeightRule"], 16.0) }, false).glyphs[0].font;
    assert_eq!(f600, f800, "CSS4: weight 600 should prefer 800 over 500");
}

#[test]
fn variable_font_shaping_and_rasterization() {
    let var_path = Path::new("/usr/share/fonts/truetype/ubuntu/UbuntuSans[wdth,wght].ttf");
    if !var_path.exists() {
        // Also check macOS system variable font.
        let mac_var = Path::new("/System/Library/Fonts/SFNS.ttf");
        if !mac_var.exists() {
            return;
        }
    }

    let fonts = Fonts::new();
    let family = if var_path.exists() {
        "Ubuntu Sans"
    } else {
        ".SF NS"
    };

    let s_light = fonts.shape("HHHHH", &FontSpec { weight: 300, ..spec(&[family], 32.0) }, false);
    let s_reg = fonts.shape("HHHHH", &FontSpec { weight: 400, ..spec(&[family], 32.0) }, false);
    let s_bold = fonts.shape("HHHHH", &FontSpec { weight: 800, ..spec(&[family], 32.0) }, false);

    assert_ne!(s_light.glyphs[0].font, s_reg.glyphs[0].font);
    assert_ne!(s_reg.glyphs[0].font, s_bold.glyphs[0].font);
    assert!(
        s_bold.width > s_light.width,
        "variable font weight 800 ({}) should be wider than 300 ({})",
        s_bold.width,
        s_light.width
    );

    let img_light = fonts.glyph(s_light.glyphs[0].font, s_light.glyphs[0].id, 32.0, 0.0).unwrap();
    let img_bold = fonts.glyph(s_bold.glyphs[0].font, s_bold.glyphs[0].id, 32.0, 0.0).unwrap();
    // Rasterize default weight 400 *after* bold 800 on the same Fonts/ScaleContext to
    // prove variation coordinates never leak into default-weight glyphs.
    let img_reg_after_bold = fonts.glyph(s_reg.glyphs[0].font, s_reg.glyphs[0].id, 32.0, 0.0).unwrap();

    let fresh_fonts = Fonts::new();
    let fresh_reg = fresh_fonts.shape("HHHHH", &FontSpec { weight: 400, ..spec(&[family], 32.0) }, false);
    let img_reg_fresh = fresh_fonts
        .glyph(fresh_reg.glyphs[0].font, fresh_reg.glyphs[0].id, 32.0, 0.0)
        .unwrap();

    assert_eq!(
        img_reg_after_bold.data, img_reg_fresh.data,
        "default-weight 400 glyph rasterized after weight 800 must match a fresh context (no stale swash coords)"
    );
    assert!(
        sum_ink(&img_bold) > sum_ink(&img_reg_after_bold) && sum_ink(&img_reg_after_bold) > sum_ink(&img_light),
        "expected ink 800 ({}) > 400 ({}) > 300 ({})",
        sum_ink(&img_bold),
        sum_ink(&img_reg_after_bold),
        sum_ink(&img_light)
    );

    // Also prove variable WEB font works through add_web_font and does not leak bold into 400!
    if var_path.exists() {
        let isolated = Fonts::with_fallback_only();
        let bytes = std::fs::read(var_path).unwrap();
        assert!(isolated.add_web_font("WebVarSans", 400, false, bytes));
        let w800 = isolated.shape("Weight", &FontSpec { weight: 800, ..spec(&["WebVarSans"], 24.0) }, false);
        let w400 = isolated.shape("Weight", &FontSpec { weight: 400, ..spec(&["WebVarSans"], 24.0) }, false);
        let w300 = isolated.shape("Weight", &FontSpec { weight: 300, ..spec(&["WebVarSans"], 24.0) }, false);
        assert_ne!(w300.glyphs[0].font, w800.glyphs[0].font);
        assert_ne!(w400.glyphs[0].font, w800.glyphs[0].font);
        assert!(w800.width > w300.width);

        // Rasterize bold first, then default weight 400, then light 300.
        let g800 = isolated.glyph(w800.glyphs[0].font, w800.glyphs[0].id, 24.0, 0.0).unwrap();
        let g400 = isolated.glyph(w400.glyphs[0].font, w400.glyphs[0].id, 24.0, 0.0).unwrap();
        let g300 = isolated.glyph(w300.glyphs[0].font, w300.glyphs[0].id, 24.0, 0.0).unwrap();
        assert!(
            sum_ink(&g800) > sum_ink(&g400) && sum_ink(&g400) > sum_ink(&g300),
            "web variable font ink must strictly order 800 ({}) > 400 ({}) > 300 ({})",
            sum_ink(&g800),
            sum_ink(&g400),
            sum_ink(&g300)
        );
    }
}

#[test]
fn web_fonts_ttf_otf_woff_and_woff2() {
    let fonts = Fonts::with_fallback_only();
    let ttf_bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/DejaVuSans.ttf")).unwrap();

    // 1. TTF web font
    let before = fonts.shape("CacheInvalidation", &spec(&["MyWebTTF"], 16.0), false);
    assert!(fonts.add_web_font("MyWebTTF", 400, false, ttf_bytes.clone()));
    let after = fonts.shape("CacheInvalidation", &spec(&["MyWebTTF"], 16.0), false);
    assert_ne!(
        before.glyphs[0].font, after.glyphs[0].font,
        "add_web_font must invalidate shape cache and switch to the web font"
    );

    // 2. WOFF 1.0 web font (synthesized real WOFF1 container from TTF, matches TTF metrics identically)
    let woff1_bytes = wrap_sfnt_as_woff1(&ttf_bytes);
    assert!(fonts.add_web_font("MyWebWOFF1", 400, false, woff1_bytes));
    let w1 = fonts.shape("CacheInvalidation", &spec(&["MyWebWOFF1"], 16.0), false);
    assert!((w1.width - after.width).abs() < 0.01);
    assert!(fonts.glyph(w1.glyphs[0].font, w1.glyphs[0].id, 16.0, 0.0).is_some());

    // Also test a real zlib-compressed WOFF1 file if present on Linux.
    let real_woff1 = Path::new("/usr/share/novnc/app/styles/Orbitron700.woff");
    if real_woff1.exists() {
        let bytes = std::fs::read(real_woff1).unwrap();
        assert!(fonts.add_web_font("OrbitronWoff1", 700, false, bytes));
        let shaped = fonts.shape("ORBITRON 123", &FontSpec { weight: 700, ..spec(&["OrbitronWoff1"], 20.0) }, false);
        assert!(shaped.width > 50.0);
        assert!(fonts.glyph(shaped.glyphs[0].font, shaped.glyphs[0].id, 20.0, 0.0).is_some());
    }

    // 3. WOFF 2.0 web font (bundled Apache-2.0 RobotoSlab-Regular.woff2 test fixture)
    let woff2_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/RobotoSlab-Regular.woff2");
    let woff2_bytes = std::fs::read(woff2_path).expect("RobotoSlab WOFF2 fixture must exist");
    assert!(fonts.add_web_font("RobotoSlabWeb", 400, false, woff2_bytes));
    let w2 = fonts.shape("Roboto Slab WOFF2", &spec(&["RobotoSlabWeb"], 20.0), false);
    assert!(w2.width > 80.0);
    assert_ne!(w2.glyphs[0].font, before.glyphs[0].font);
    let w2_img = fonts.glyph(w2.glyphs[0].font, w2.glyphs[0].id, 20.0, 0.0).unwrap();
    assert!(sum_ink(&w2_img) > 0);

    // 4. OTF (CFF) web font
    let otf_path = Path::new("/usr/share/fonts/opentype/urw-base35/NimbusSans-Regular.otf");
    if otf_path.exists() {
        let otf_bytes = std::fs::read(otf_path).unwrap();
        assert!(fonts.add_web_font("NimbusOTF", 400, false, otf_bytes));
        let otf_shaped = fonts.shape("OpenType CFF Test", &spec(&["NimbusOTF"], 18.0), false);
        assert!(otf_shaped.width > 60.0);
        let otf_img = fonts.glyph(otf_shaped.glyphs[0].font, otf_shaped.glyphs[0].id, 18.0, 0.0).unwrap();
        assert!(sum_ink(&otf_img) > 0);
    }
}

#[test]
fn shaping_fallback_clusters_kerning_ligatures_spacing_and_rtl() {
    let fonts = Fonts::new();

    // 1. Per-character font fallback across Latin + Arabic + CJK + Emoji in one string.
    let mixed = "Hi مرحبا 日本 😀";
    let shaped_mixed = fonts.shape(mixed, &spec(&["Liberation Sans", "sans-serif"], 20.0), false);
    let distinct_fonts: std::collections::HashSet<u32> =
        shaped_mixed.glyphs.iter().map(|g| g.font).collect();
    assert!(
        distinct_fonts.len() >= 2,
        "mixed multi-script string should fall back across multiple fonts, got {:?}",
        distinct_fonts
    );
    assert!(
        shaped_mixed.glyphs.iter().all(|g| g.id != 0),
        "per-character fallback should cover every script without .notdef"
    );
    for g in &shaped_mixed.glyphs {
        assert!(
            mixed.is_char_boundary(g.cluster as usize),
            "cluster {} must be a valid UTF-8 char boundary",
            g.cluster
        );
    }

    // 2. Kerning: "AVAVAV" width < sum of individual character widths.
    let kern_font = spec(&["Liberation Sans", "DejaVu Sans"], 32.0);
    let kerned = fonts.shape("AVAVAV", &kern_font, false);
    let sum_individual: f32 = "AVAVAV"
        .chars()
        .map(|c| fonts.shape(&c.to_string(), &kern_font, false).width)
        .sum();
    assert!(
        kerned.width < sum_individual - 1.0,
        "kerning should tighten AVAVAV ({}) vs individual sum ({})",
        kerned.width,
        sum_individual
    );

    // 3. Ligatures: "fi fl" forms ligatures in Noto Serif / DejaVu Sans, and letter-spacing disables them.
    let liga_font = spec(&["Noto Serif", "DejaVu Sans"], 24.0);
    let with_liga = fonts.shape("fi fl", &liga_font, false);
    let no_liga = fonts.shape(
        "fi fl",
        &FontSpec {
            letter_spacing: 2.0,
            ..liga_font.clone()
        },
        false,
    );
    assert!(
        with_liga.glyphs.len() < 5,
        "expected fi/fl ligatures to reduce 5 chars to < 5 glyphs, got {}",
        with_liga.glyphs.len()
    );
    assert_eq!(
        no_liga.glyphs.len(),
        5,
        "non-zero letter-spacing should disable optional ligatures"
    );

    // 4. Letter spacing & word spacing.
    let base = fonts.shape("one two three", &spec(&["Arial"], 16.0), false);
    let ls = fonts.shape(
        "one two three",
        &FontSpec {
            letter_spacing: 3.0,
            ..spec(&["Arial"], 16.0)
        },
        false,
    );
    assert!(
        ((ls.width - base.width) - 13.0 * 3.0).abs() < 0.2,
        "letter_spacing=3 across 13 chars should add ~39px, got {}",
        ls.width - base.width
    );

    let ws = fonts.shape(
        "one two three",
        &FontSpec {
            word_spacing: 10.0,
            ..spec(&["Arial"], 16.0)
        },
        false,
    );
    assert!(
        ((ws.width - base.width) - 20.0).abs() < 0.2,
        "word_spacing=10 across 2 spaces should add ~20px, got {}",
        ws.width - base.width
    );

    // 5. RTL Arabic & mixed bidi Hebrew + digits.
    let arabic = "مرحبا بالعالم";
    let rtl_ar = fonts.shape(arabic, &spec(&["sans-serif"], 20.0), true);
    assert!(rtl_ar.width > 40.0);
    assert!(rtl_ar.glyphs.len() >= 8);
    // In visual left-to-right order, RTL clusters descend from end of string toward byte 0.
    assert!(
        rtl_ar.glyphs.first().unwrap().cluster > rtl_ar.glyphs.last().unwrap().cluster,
        "RTL Arabic clusters must run descending visually (first={}, last={})",
        rtl_ar.glyphs.first().unwrap().cluster,
        rtl_ar.glyphs.last().unwrap().cluster
    );

    let mixed_bidi = "שלום 123 עולם";
    let rtl_he = fonts.shape(mixed_bidi, &spec(&["serif"], 20.0), true);
    let digit_clusters: Vec<u32> = rtl_he
        .glyphs
        .iter()
        .filter(|g| {
            mixed_bidi[g.cluster as usize..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        })
        .map(|g| g.cluster)
        .collect();
    assert_eq!(digit_clusters.len(), 3);
    assert!(
        digit_clusters[0] < digit_clusters[1] && digit_clusters[1] < digit_clusters[2],
        "digits inside RTL run must stay LTR internally: {:?}",
        digit_clusters
    );
}

#[test]
fn raster_subpixel_color_emoji_synthetic_bold_and_slant() {
    let isolated = Fonts::with_fallback_only();

    // 1. 8-bit coverage + subpixel x shift.
    let reg = isolated.shape("H", &spec(&["sans-serif"], 18.0), false);
    let g = reg.glyphs[0];
    let img0 = isolated.glyph(g.font, g.id, 18.0, 0.0).unwrap();
    let img_half = isolated.glyph(g.font, g.id, 18.0, 0.5).unwrap();
    assert!(!img0.color);
    assert_eq!(img0.data.len(), (img0.width * img0.height) as usize);
    assert!(
        img0.data.iter().any(|&v| v > 0 && v < 255),
        "8-bit coverage should be anti-aliased"
    );
    assert_ne!(
        img0.data, img_half.data,
        "subpixel_x=0.5 must produce a distinct rasterization from 0.0"
    );
    let cx0 = row_centroid_x(&img0, 0, img0.height);
    let cx_half = row_centroid_x(&img_half, 0, img_half.height);
    assert!(
        (cx_half - cx0) > 0.25 && (cx_half - cx0) < 0.85,
        "subpixel_x=0.5 should shift centroid right by ~0.5px, got {}",
        cx_half - cx0
    );

    // 2. Synthetic bold (only Regular 400 DejaVuSans exists in `isolated`).
    let synth_bold = isolated.shape(
        "H",
        &FontSpec {
            weight: 700,
            ..spec(&["sans-serif"], 24.0)
        },
        false,
    );
    let reg24 = isolated.shape("H", &spec(&["sans-serif"], 24.0), false);
    assert_ne!(synth_bold.glyphs[0].font, reg24.glyphs[0].font);
    assert!(synth_bold.width > reg24.width);
    let img_reg24 = isolated.glyph(reg24.glyphs[0].font, reg24.glyphs[0].id, 24.0, 0.0).unwrap();
    let img_sbold = isolated
        .glyph(synth_bold.glyphs[0].font, synth_bold.glyphs[0].id, 24.0, 0.0)
        .unwrap();
    assert!(
        sum_ink(&img_sbold) > sum_ink(&img_reg24),
        "synthetic bold ink ({}) must exceed regular ink ({})",
        sum_ink(&img_sbold),
        sum_ink(&img_reg24)
    );

    // 3. Synthetic slant (only Upright DejaVuSans exists in `isolated`).
    let upright_i = isolated.shape("I", &spec(&["sans-serif"], 32.0), false);
    let slant_i = isolated.shape(
        "I",
        &FontSpec {
            italic: true,
            ..spec(&["sans-serif"], 32.0)
        },
        false,
    );
    assert_ne!(upright_i.glyphs[0].font, slant_i.glyphs[0].font);
    let img_slant = isolated
        .glyph(slant_i.glyphs[0].font, slant_i.glyphs[0].id, 32.0, 0.0)
        .unwrap();
    let top_cx = row_centroid_x(&img_slant, 0, (img_slant.height / 4).max(1));
    let bot_cx = row_centroid_x(&img_slant, (img_slant.height * 3 / 4).min(img_slant.height - 1), img_slant.height);
    assert!(
        top_cx > bot_cx + 2.0,
        "synthetic italic must lean top right of bottom (top_cx={top_cx:.2}, bot_cx={bot_cx:.2})"
    );

    // 4. Color emoji (Noto Color Emoji on Linux / Apple Color Emoji on macOS).
    let sys = Fonts::new();
    let emo = sys.shape("😀🚀", &spec(&["sans-serif"], 24.0), false);
    assert_eq!(emo.glyphs.len(), 2);
    let emo_img = sys
        .glyph(emo.glyphs[0].font, emo.glyphs[0].id, 24.0, 0.0)
        .expect("emoji glyph must rasterize");
    assert!(emo_img.color, "emoji glyph must set color=true");
    assert_eq!(
        emo_img.data.len(),
        (emo_img.width * emo_img.height * 4) as usize
    );
    assert!(
        emo_img.height >= 14 && emo_img.height <= 36,
        "emoji bitmap should be scaled near 24px, got {}x{}",
        emo_img.width,
        emo_img.height
    );
    let has_chroma = emo_img
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[3] > 20 && (px[0] != px[1] || px[1] != px[2]));
    assert!(has_chroma, "color emoji RGBA buffer should contain non-grayscale color pixels");
}

#[test]
fn caches_enforce_size_limits_and_hit() {
    let fonts = Fonts::with_cache_limits(false, 8, 8192, 8, 4096);
    let fs = spec(&["sans-serif"], 16.0);

    // Verify Arc pointer reuse on glyph cache hit.
    let s = fonts.shape("A", &fs, false);
    let g1 = fonts.glyph(s.glyphs[0].font, s.glyphs[0].id, 16.0, 0.0).unwrap();
    let g2 = fonts.glyph(s.glyphs[0].font, s.glyphs[0].id, 16.0, 0.0).unwrap();
    assert!(Arc::ptr_eq(&g1, &g2), "glyph cache hit should return identical Arc");

    // Push 40 distinct shaped strings and 40 distinct glyphs/sizes through tiny caches.
    for i in 0..40 {
        let txt = format!("Distinct line number {i}");
        let shaped = fonts.shape(&txt, &fs, false);
        let gl = shaped.glyphs[0];
        let _ = fonts.glyph(gl.font, gl.id, 12.0 + i as f32, (i % 4) as f32 * 0.25);
    }

    let stats = fonts.cache_stats();
    assert!(stats.shape_entries <= 8, "shape entries exceeded cap: {}", stats.shape_entries);
    assert!(stats.shape_bytes <= 8192, "shape bytes exceeded cap: {}", stats.shape_bytes);
    assert!(stats.glyph_entries <= 8, "glyph entries exceeded cap: {}", stats.glyph_entries);
    assert!(stats.glyph_bytes <= 4096, "glyph bytes exceeded cap: {}", stats.glyph_bytes);
}

#[test]
fn uax14_break_points() {
    assert_eq!(break_points(""), vec![]);

    let bp = break_points("hello world");
    assert!(bp.contains(&(6, false)), "expected soft break after space: {bp:?}");
    assert_eq!(bp.last(), Some(&(11, true)));

    let nl = break_points("a\nb");
    assert_eq!(nl, vec![(2, true), (3, true)]);

    let crlf = break_points("a\r\nb");
    assert_eq!(crlf, vec![(3, true), (4, true)]);

    // NBSP prohibits break.
    let nbsp = break_points("foo\u{00A0}bar");
    assert!(
        !nbsp.iter().any(|&(off, _)| off == 5),
        "NBSP must forbid break at offset 5: {nbsp:?}"
    );

    // Hyphen allows break right after '-'.
    let hyph = break_points("well-known");
    assert!(hyph.contains(&(5, false)), "expected hyphen break: {hyph:?}");

    // CJK allows breaks between ideographs.
    let cjk = break_points("日本語テスト");
    assert!(cjk.len() >= 4, "expected CJK line break opportunities: {cjk:?}");
}

#[test]
fn hostile_fonts_and_parameters_never_panic() {
    let fonts = Fonts::with_fallback_only();
    let real_ttf =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/DejaVuSans.ttf")).unwrap();

    // 1. Empty / short / random garbage / empty family name.
    assert!(!fonts.add_web_font("", 400, false, real_ttf.clone()));
    assert!(!fonts.add_web_font("   ", 400, false, real_ttf.clone()));
    assert!(!fonts.add_web_font("Bad", 400, false, vec![]));
    assert!(!fonts.add_web_font("Bad", 400, false, vec![0; 11]));
    assert!(!fonts.add_web_font("Bad", 400, false, b"not a font at all!!".to_vec()));
    assert!(!fonts.add_web_font("Bad", 400, false, vec![0xFF; 4096]));

    // 2. Truncated copies of a valid TTF.
    for cut in [12, 32, 128, 512, 4096, 32768] {
        assert!(
            !fonts.add_web_font("TruncTTF", 400, false, real_ttf[..cut].to_vec()),
            "truncated TTF ({cut} bytes) must be rejected"
        );
    }

    // 3. WOFF1 decompression bomb claiming 4 GiB uncompressed SFNT in 64 bytes.
    let mut woff1_bomb = vec![0u8; 64];
    woff1_bomb[0..4].copy_from_slice(b"wOFF");
    woff1_bomb[4..8].copy_from_slice(b"\x00\x01\x00\x00");
    woff1_bomb[8..12].copy_from_slice(&64u32.to_be_bytes());
    woff1_bomb[12..14].copy_from_slice(&1u16.to_be_bytes());
    woff1_bomb[16..20].copy_from_slice(&u32::MAX.to_be_bytes()); // 4 GiB claim
    assert!(!fonts.add_web_font("BombWOFF1", 400, false, woff1_bomb));

    // 4. WOFF2 decompression bomb claiming 512 MiB in 64 bytes.
    let mut woff2_bomb = vec![0u8; 64];
    woff2_bomb[0..4].copy_from_slice(b"wOF2");
    woff2_bomb[4..8].copy_from_slice(b"\x00\x01\x00\x00");
    woff2_bomb[8..12].copy_from_slice(&64u32.to_be_bytes());
    woff2_bomb[12..14].copy_from_slice(&1u16.to_be_bytes());
    woff2_bomb[16..20].copy_from_slice(&(512u32 * 1024 * 1024).to_be_bytes());
    woff2_bomb[20..24].copy_from_slice(&16u32.to_be_bytes());
    assert!(!fonts.add_web_font("BombWOFF2", 400, false, woff2_bomb));

    // 5. Corrupt WOFF2 payload (valid header, garbage brotli stream).
    let mut woff2_bad = vec![0u8; 96];
    woff2_bad[0..4].copy_from_slice(b"wOF2");
    woff2_bad[4..8].copy_from_slice(b"\x00\x01\x00\x00");
    woff2_bad[8..12].copy_from_slice(&96u32.to_be_bytes());
    woff2_bad[12..14].copy_from_slice(&4u16.to_be_bytes());
    woff2_bad[16..20].copy_from_slice(&1024u32.to_be_bytes());
    woff2_bad[20..24].copy_from_slice(&32u32.to_be_bytes());
    assert!(!fonts.add_web_font("BadWOFF2", 400, false, woff2_bad));

    // 6. Hostile TTC claiming 1_000_000 faces.
    let mut bad_ttc = vec![0u8; 64];
    bad_ttc[0..4].copy_from_slice(b"ttcf");
    bad_ttc[4..8].copy_from_slice(&0x00010000u32.to_be_bytes());
    bad_ttc[8..12].copy_from_slice(&1_000_000u32.to_be_bytes());
    assert!(!fonts.add_web_font("BadTTC", 400, false, bad_ttc));

    // 7. Corrupt WOFF1 with valid header + garbage zlib bytes.
    let mut woff1_bad = wrap_sfnt_as_woff1(&real_ttf);
    let mid = woff1_bad.len() / 2;
    for b in &mut woff1_bad[mid..mid + 256] {
        *b ^= 0xA5;
    }
    // Truncate to corrupt offsets too.
    woff1_bad.truncate(200);
    assert!(!fonts.add_web_font("BadWOFF1", 400, false, woff1_bad));

    // 8. Hostile FontSpec & glyph() arguments.
    let hostile_specs = [
        FontSpec { size: 0.0, ..spec(&["sans-serif"], 0.0) },
        FontSpec { size: -100.0, ..spec(&["sans-serif"], -100.0) },
        FontSpec { size: f32::NAN, ..spec(&["sans-serif"], f32::NAN) },
        FontSpec { size: f32::INFINITY, ..spec(&["sans-serif"], f32::INFINITY) },
        FontSpec {
            letter_spacing: f32::NAN,
            word_spacing: f32::NEG_INFINITY,
            weight: u16::MAX,
            ..spec(&[], 16.0)
        },
    ];
    for hs in &hostile_specs {
        let s = fonts.shape("Hostile params test", hs, false);
        assert!(s.width.is_finite());
        assert!(s.ascent.is_finite());
        assert!(s.descent.is_finite());
    }

    // Invalid font IDs, huge glyph IDs, huge/NaN sizes, NaN subpixel_x.
    assert!(fonts.glyph(u32::MAX, 1, 16.0, 0.0).is_none());
    let ok = fonts.shape("A", &spec(&["sans-serif"], 16.0), false);
    let fid = ok.glyphs[0].font;
    assert!(fonts.glyph(fid, u16::MAX, 16.0, 0.0).is_none());
    assert!(fonts.glyph(fid, ok.glyphs[0].id, 0.0, 0.0).is_none());
    assert!(fonts.glyph(fid, ok.glyphs[0].id, -5.0, 0.0).is_none());
    assert!(fonts.glyph(fid, ok.glyphs[0].id, f32::NAN, f32::NAN).is_none());
    assert!(fonts.glyph(fid, ok.glyphs[0].id, 1e9, 0.0).is_none());
    assert!(fonts.glyph(fid, ok.glyphs[0].id, 16.0, f32::INFINITY).is_some());

    // 9. Deterministic byte-mutation fuzzing of real TTF, WOFF1, and WOFF2 buffers:
    // corrupted fonts must either be rejected (false) or shape/rasterize without panicking.
    let woff2_bytes = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/RobotoSlab-Regular.woff2"),
    )
    .unwrap();
    let woff1_full = wrap_sfnt_as_woff1(&real_ttf);
    let seeds: [&[u8]; 3] = [&real_ttf, &woff1_full, &woff2_bytes];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for (kind_idx, base_buf) in seeds.iter().enumerate() {
        for trial in 0..30usize {
            let mut mutated = base_buf.to_vec();
            let flips = 1 + (trial % 8);
            for _ in 0..flips {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let pos = (state as usize) % mutated.len();
                mutated[pos] ^= ((state >> 24) as u8) | 1;
            }
            let fam = format!("FuzzFont_{kind_idx}_{trial}");
            if fonts.add_web_font(&fam, 400, false, mutated) {
                let shaped = fonts.shape("Hello fi AV 123", &spec(&[&fam], 16.0), false);
                assert!(shaped.width.is_finite());
                for g in shaped.glyphs.iter().take(4) {
                    let _ = fonts.glyph(g.font, g.id, 16.0, 0.25);
                }
            }
        }
    }
}

#[test]
fn bidi_levels_and_visual_reordering() {
    assert_eq!(anvil_text::bidi_levels("hello world", false), vec![0; 11]);
    assert!(anvil_text::bidi_levels("", true).is_empty());

    // RTL paragraph with embedded LTR isolate (LRI .. PDI).
    let s = "مرحبا \u{2066}Harbor North-4\u{2069} داخل";
    let lvls = anvil_text::bidi_levels(s, true);
    assert_eq!(lvls.len(), s.len());
    let h_pos = s.find("Harbor").unwrap();
    let d_pos = s.find("داخل").unwrap();
    assert_eq!(lvls[0] % 2, 1, "leading Arabic is odd (RTL)");
    assert_eq!(lvls[h_pos] % 2, 0, "isolated Latin is even (LTR)");
    assert_eq!(lvls[d_pos] % 2, 1, "trailing Arabic is odd (RTL)");

    // UAX #9 Rule L2: [RTL0, RTL1, LTR2, LTR3, RTL4] -> visual [RTL4, LTR2, LTR3, RTL1, RTL0].
    assert_eq!(anvil_text::reorder_visual_levels(&[1, 1, 2, 2, 1]), vec![4, 2, 3, 1, 0]);
    assert_eq!(anvil_text::reorder_visual_levels(&[0, 1, 1, 0]), vec![0, 2, 1, 3]);
}

#[test]
fn line_height_metrics_round_to_whole_pixels() {
    let fonts = Fonts::new();
    for size in [11.0f32, 13.0, 14.0, 15.0, 16.0, 18.0, 24.0] {
        for text in ["Hello world", "مرحبا 123", "Hello 😀 世界"] {
            let s = fonts.shape(text, &spec(&["sans-serif"], size), false);
            assert_eq!(s.ascent.fract(), 0.0, "ascent not integer for {size}px {text}: {}", s.ascent);
            assert_eq!(s.descent.fract(), 0.0, "descent not integer for {size}px {text}: {}", s.descent);
            assert_eq!(s.line_gap.fract(), 0.0, "line_gap not integer for {size}px {text}: {}", s.line_gap);
            assert_eq!((s.ascent + s.descent + s.line_gap).fract(), 0.0);
        }
    }
}
