use anvil_lab::base64;
use anvil_lab::image_diff::{compare_images, CompareConfig, RgbaImage};
use anvil_lab::report::{render_html, LabReport, LabSummary, PageReport};
use anvil_lab::runner::split_command_template;
use anvil_lab::server::FixtureServer;
use anvil_lab::sha1;
use anvil_lab::text_diff::{compare_text, normalize_whitespace};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn raw_http_get(port: u16, path: &str, extra_headers: &[(&str, &str)]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect fixture server");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header terminator");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = raw[split + 4..].to_vec();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .expect("http status code");
    (status, head, body)
}

fn pages_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pages")
}

#[test]
fn base64_roundtrip_and_invalid_rejected() {
    for sample in [&b""[..], b"a", b"ab", b"abc", b"hello anvil lab 1280x720!"] {
        let enc = base64::encode(sample);
        let dec = base64::decode(&enc).unwrap();
        assert_eq!(dec, sample);
    }
    assert!(base64::decode("abc").is_err());
    assert!(base64::decode("****").is_err());
}

#[test]
fn sha1_rfc6455_test_vector() {
    let key = concat!("dGhlIHNhbXBsZSBub25jZQ==", "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"); // RFC 6455 example and public GUID
    let accept = base64::encode(&sha1::digest(key.as_bytes()));
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[test]
fn server_static_mime_and_traversal_blocked() {
    let srv = FixtureServer::start(pages_dir()).unwrap();
    let port = srv.addr().port();

    let (st, head, body) = raw_http_get(port, "/01-text-headings.html", &[]);
    assert_eq!(st, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/html"));
    assert!(String::from_utf8_lossy(&body).contains("Heading Level 1"));

    let (st_font, head_font, font_bytes) = raw_http_get(port, "/assets/anvil-blocks.ttf", &[]);
    assert_eq!(st_font, 200);
    assert!(head_font.to_ascii_lowercase().contains("font/ttf"));
    assert!(font_bytes.len() > 1000);

    let (st_trav, _, _) = raw_http_get(port, "/../Cargo.toml", &[]);
    assert_eq!(st_trav, 403);

    let (st_enc_trav, _, _) = raw_http_get(port, "/%2e%2e/Cargo.toml", &[]);
    assert_eq!(st_enc_trav, 403);

    let (st_404, _, _) = raw_http_get(port, "/does-not-exist.html", &[]);
    assert_eq!(st_404, 404);
}

#[test]
fn server_status_redirect_slow_json_and_cookie() {
    let srv = FixtureServer::start(pages_dir()).unwrap();
    let port = srv.addr().port();

    assert_eq!(raw_http_get(port, "/status/418", &[]).0, 418);
    assert_eq!(raw_http_get(port, "/status/204", &[]).0, 204);
    assert_eq!(raw_http_get(port, "/status/999", &[]).0, 400);
    assert_eq!(raw_http_get(port, "/status/nope", &[]).0, 400);

    let (st_r, head_r, _) = raw_http_get(port, "/redirect?code=301&to=/json", &[]);
    assert_eq!(st_r, 301);
    assert!(head_r.contains("Location: /json"));

    let (st_chain, head_chain, _) = raw_http_get(port, "/redirect?hops=3&to=/json", &[]);
    assert_eq!(st_chain, 302);
    assert!(head_chain.contains("hops=2"));

    assert_eq!(raw_http_get(port, "/redirect?to=https://example.com", &[]).0, 400);
    assert_eq!(raw_http_get(port, "/redirect?to=//evil.test", &[]).0, 400);
    assert_eq!(raw_http_get(port, "/redirect?to=/ok%0d%0aX-Bad:1", &[]).0, 400);

    let t0 = Instant::now();
    let (st_slow, _, _) = raw_http_get(port, "/slow?ms=60", &[]);
    assert_eq!(st_slow, 200);
    assert!(t0.elapsed() >= Duration::from_millis(50));

    let (st_json, _, body_json) = raw_http_get(port, "/json?mode=items", &[]);
    assert_eq!(st_json, 200);
    let parsed: serde_json::Value = serde_json::from_slice(&body_json).unwrap();
    assert_eq!(parsed["items"].as_array().unwrap().len(), 6);

    let (st_ck, head_ck, body_ck) = raw_http_get(
        port,
        "/cookie?name=lab_tok&value=abc123",
        &[("Cookie", "prev=yes")],
    );
    assert_eq!(st_ck, 200);
    assert!(head_ck.contains("Set-Cookie: lab_tok=abc123"));
    let ck_json: serde_json::Value = serde_json::from_slice(&body_ck).unwrap();
    assert_eq!(ck_json["received_cookie"], "prev=yes");

    assert_eq!(raw_http_get(port, "/cookie?name=bad%0d%0a&value=1", &[]).0, 400);
}

fn solid_img(w: u32, h: u32, rgba: [u8; 4]) -> RgbaImage {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        px.extend_from_slice(&rgba);
    }
    RgbaImage::from_rgba(w, h, px).unwrap()
}

fn paint_rect(img: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, rgba: [u8; 4]) {
    for y in y0..y1.min(img.height) {
        for x in x0..x1.min(img.width) {
            let i = ((y * img.width + x) as usize) * 4;
            img.pixels[i..i + 4].copy_from_slice(&rgba);
        }
    }
}

#[test]
fn image_diff_identical_tolerance_shift_and_planted_change() {
    let mut base = solid_img(160, 120, [255, 255, 255, 255]);
    // Thin vertical glyph-like strokes to simulate dense text.
    for row in (16..104).step_by(12) {
        for col in (16..144).step_by(6) {
            paint_rect(&mut base, col, row, col + 2, row + 7, [20, 30, 40, 255]);
        }
    }
    let cfg = CompareConfig {
        channel_tol: 8,
        shift_radius: 2,
    };

    let same = compare_images(&base, &base, cfg).unwrap();
    assert_eq!(same.metrics.pixel_match_pct, 100.0);
    assert_eq!(same.metrics.exact_match_pct, 100.0);
    assert_eq!(same.metrics.structural_score_pct, 100.0);
    assert_eq!(same.metrics.diff_pixels, 0);

    // Subtle 4-unit jitter absorbed by tolerance 8.
    let mut jitter = base.clone();
    for i in (0..jitter.pixels.len()).step_by(4) {
        jitter.pixels[i] = jitter.pixels[i].saturating_sub(4);
    }
    let jit_cmp = compare_images(&base, &jitter, cfg).unwrap();
    assert_eq!(jit_cmp.metrics.pixel_match_pct, 100.0);
    assert!(jit_cmp.metrics.exact_match_pct < 100.0);

    // Shift strokes by 2px right: raw pixel match drops sharply while structural forgives it.
    let mut shifted = solid_img(160, 120, [255, 255, 255, 255]);
    for row in (16..104).step_by(12) {
        for col in (16..144).step_by(6) {
            paint_rect(&mut shifted, col + 2, row, col + 4, row + 7, [20, 30, 40, 255]);
        }
    }
    let sh_cmp = compare_images(&base, &shifted, cfg).unwrap();
    assert!(
        sh_cmp.metrics.pixel_match_pct < 85.0,
        "expected raw pixel drop, got {}",
        sh_cmp.metrics.pixel_match_pct
    );
    assert!(
        sh_cmp.metrics.structural_score_pct > sh_cmp.metrics.pixel_match_pct + 10.0,
        "expected structural ({}) to forgive 2px shift far better than pixel ({})",
        sh_cmp.metrics.structural_score_pct,
        sh_cmp.metrics.pixel_match_pct
    );

    // Planted solid red block change: both metrics drop clearly.
    let mut planted = base.clone();
    paint_rect(&mut planted, 20, 20, 120, 75, [220, 30, 30, 255]);
    let pl_cmp = compare_images(&base, &planted, cfg).unwrap();
    assert!(pl_cmp.metrics.pixel_match_pct < 75.0);
    assert!(pl_cmp.metrics.structural_score_pct < 75.0);
    assert!(RgbaImage::decode_png(&pl_cmp.diff_png).is_ok());

    // Dimension mismatch handled safely without panic.
    let small = solid_img(80, 60, [255, 255, 255, 255]);
    let mm = compare_images(&base, &small, cfg).unwrap();
    assert!(!mm.metrics.dimension_match);
    assert!(mm.metrics.pixel_match_pct < 30.0);

    // Hostile corrupt/truncated PNG returns Err.
    assert!(RgbaImage::decode_png(b"not a png at all").is_err());
    assert!(RgbaImage::decode_png(&pl_cmp.diff_png[..20]).is_err());
}

#[test]
fn text_diff_latin_cjk_rtl_and_missing() {
    assert_eq!(normalize_whitespace("  hello \n\t  world\u{00A0}!  "), "hello world !");

    let eq = compare_text("Harbor   Clear\n12 knots", Some("Harbor Clear 12 knots"));
    assert!(eq.provided);
    assert!(eq.exact_match);
    assert_eq!(eq.similarity_pct, 100.0);

    let diff = compare_text(
        "The north pier is open for vessels",
        Some("The south pier is closed for maintenance"),
    );
    assert!(!diff.exact_match);
    assert!(diff.similarity_pct > 20.0 && diff.similarity_pct < 85.0);

    // Chinese text without spaces still yields meaningful similarity.
    let cjk_same = compare_text("清晨的海港十分安静", Some("清晨的海港十分安静"));
    assert_eq!(cjk_same.similarity_pct, 100.0);
    let cjk_diff = compare_text("清晨的海港十分安静", Some("夜晚的码头非常热闹"));
    assert!(cjk_diff.similarity_pct < 50.0);

    let rtl = compare_text("تقرير الميناء الصباحي", Some("تقرير الميناء الصباحي"));
    assert!(rtl.exact_match);

    let missing = compare_text("some visible text", None);
    assert!(!missing.provided);
    assert!(!missing.exact_match);
    assert_eq!(missing.similarity_pct, 0.0);
}

#[test]
fn command_template_tokenizer_handles_quotes_and_rejects_bad() {
    let args = split_command_template("my-bin --flag \"two words\" --out='{out}'").unwrap();
    assert_eq!(args, vec!["my-bin", "--flag", "two words", "--out={out}"]);
    assert!(split_command_template("unclosed \"quote").is_err());
    assert!(split_command_template("   ").is_err());
}

#[test]
fn pages_suite_has_at_least_40_self_contained_pages() {
    let dir = pages_dir();
    let mut html_files = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("html") {
            let content = std::fs::read_to_string(&path).unwrap();
            // No external asset fetches allowed (xmlns SVG URI is fine).
            for bad in ["src=\"http", "src='http", "href=\"http", "href='http", "url(http"] {
                assert!(
                    !content.contains(bad),
                    "external reference '{bad}' in {}",
                    path.display()
                );
            }
            html_files.push(path);
        }
    }
    assert!(
        html_files.len() >= 40,
        "expected >= 40 test pages, found {}",
        html_files.len()
    );
}

#[test]
fn report_html_embeds_pngs_and_escapes_errors() {
    let png = solid_img(4, 4, [10, 20, 30, 255]).encode_png().unwrap();
    let report = LabReport {
        viewport_width: 1280,
        viewport_height: 720,
        channel_tol: 8,
        shift_radius: 2,
        concurrency: 4,
        sut_cmd: "chrome-cdp".into(),
        ref_pages_dir: "pages".into(),
        sut_pages_dir: "pages".into(),
        summary: LabSummary {
            total_pages: 2,
            compared_pages: 1,
            error_pages: 1,
            avg_pixel_match_pct: 100.0,
            min_pixel_match_pct: 100.0,
            avg_structural_score_pct: 100.0,
            min_structural_score_pct: 100.0,
            avg_text_match_pct: 100.0,
            text_compared_pages: 1,
            min_text_match_pct: 100.0,
        },
        pages: vec![
            PageReport {
                page: "01-ok.html".into(),
                ref_url: "http://127.0.0.1:1/01-ok.html".into(),
                sut_url: "http://127.0.0.1:1/01-ok.html".into(),
                status: "ok".into(),
                error: None,
                elapsed_ms: 12,
                image: None,
                text: None,
                ref_png: Some(png.clone()),
                sut_png: Some(png.clone()),
                diff_png: Some(png),
            },
            PageReport {
                page: "02-err.html".into(),
                ref_url: "http://127.0.0.1:1/02-err.html".into(),
                sut_url: "http://127.0.0.1:1/02-err.html".into(),
                status: "error".into(),
                error: Some("<script>alert(1)</script>".into()),
                elapsed_ms: 5,
                image: None,
                text: None,
                ref_png: None,
                sut_png: None,
                diff_png: None,
            },
        ],
    };
    let html = render_html(&report);
    assert!(html.contains("data:image/png;base64,"));
    assert!(html.contains("Reference (Chrome)"));
    assert!(html.contains("Under Test"));
    assert!(html.contains("Difference"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
}
