//! Judges lane output without needing Chrome as a reference.

use crate::png_check;
use crate::{Job, Verdict, Want};

const MIN_VISIBLE_CHARS: usize = 40;
const MIN_RATIO_RAW_THRESHOLD: usize = 1_024;
const MIN_TEXT_RATIO: f64 = 0.01;
const LARGE_RAW_THRESHOLD: usize = 4_096;
const LARGE_RAW_MIN_VISIBLE: usize = 120;
const APP_SHELL_MAX_VISIBLE: usize = 200;
const JS_WALL_MAX_VISIBLE: usize = 500;
const GENERIC_BLOCK_MAX_VISIBLE: usize = 2_500;

pub fn judge_output(job: &Job, bytes: &[u8]) -> Verdict {
    if job.want == Want::Screenshot {
        return png_check::judge_screenshot(bytes);
    }

    if bytes.is_empty() {
        return Verdict::Failed("empty output".to_string());
    }
    if looks_binary(bytes) {
        return Verdict::Failed("binary output received for text job".to_string());
    }

    let raw = String::from_utf8_lossy(bytes);
    let raw_len = raw.len();

    match job.want {
        Want::Html => judge_html(job, &raw, raw_len),
        Want::Text | Want::Markdown => judge_text(job, &raw, raw_len),
        Want::Screenshot => unreachable!(),
    }
}

#[derive(Default)]
struct HtmlInfo {
    title: String,
    visible: String,
    noscript: String,
    shell_id: Option<String>,
}

pub fn extract_visible_text(html: &str) -> String {
    scan_html(html).visible
}

fn judge_html(job: &Job, raw: &str, raw_len: usize) -> Verdict {
    let info = scan_html(raw);
    let raw_lower = raw.to_ascii_lowercase();
    let title_lower = info.title.to_ascii_lowercase();
    let visible_lower = info.visible.to_ascii_lowercase();
    let noscript_lower = info.noscript.to_ascii_lowercase();
    let visible_len = info.visible.chars().count();

    if let Some(reason) = detect_blocked(&raw_lower, &title_lower, &visible_lower, visible_len) {
        return Verdict::Blocked(reason);
    }

    if raw.trim().is_empty() {
        return Verdict::Failed("empty output".to_string());
    }

    if let Some(reason) = detect_js_required(&visible_lower, &noscript_lower, visible_len) {
        return Verdict::Thin(reason);
    }

    if let Some(shell) = info.shell_id {
        if visible_len < APP_SHELL_MAX_VISIBLE {
            return Verdict::Thin(format!("empty app shell (#{shell}, {visible_len} visible chars)"));
        }
    }

    if visible_len == 0 {
        return Verdict::Thin("no visible text".to_string());
    }
    if visible_len < MIN_VISIBLE_CHARS {
        return Verdict::Thin(format!("tiny visible text ({visible_len} chars)"));
    }
    if raw_len >= LARGE_RAW_THRESHOLD && visible_len < LARGE_RAW_MIN_VISIBLE {
        return Verdict::Thin(format!(
            "tiny visible text ({visible_len} chars) for {raw_len}-byte page"
        ));
    }
    if raw_len >= MIN_RATIO_RAW_THRESHOLD && (visible_len as f64) / (raw_len as f64) < MIN_TEXT_RATIO
    {
        return Verdict::Thin(format!(
            "visible text ratio too low ({visible_len} chars / {raw_len} bytes)"
        ));
    }

    if let Some(missing) = missing_required(&job.must_contain, &info.visible, raw, true) {
        return Verdict::Thin(format!("missing required content: {missing}"));
    }

    Verdict::Good
}

fn judge_text(job: &Job, raw: &str, _raw_len: usize) -> Verdict {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Verdict::Failed("empty output".to_string());
    }
    let visible = collapse_whitespace(trimmed);
    let visible_len = visible.chars().count();
    let visible_lower = visible.to_ascii_lowercase();

    if let Some(reason) = detect_blocked("", "", &visible_lower, visible_len) {
        return Verdict::Blocked(reason);
    }
    if let Some(reason) = detect_js_required(&visible_lower, "", visible_len) {
        return Verdict::Thin(reason);
    }
    if visible_len < MIN_VISIBLE_CHARS {
        return Verdict::Thin(format!("tiny text output ({visible_len} chars)"));
    }
    if let Some(missing) = missing_required(&job.must_contain, &visible, raw, false) {
        return Verdict::Thin(format!("missing required content: {missing}"));
    }
    Verdict::Good
}

fn missing_required<'a>(
    required: &'a [String],
    visible: &str,
    raw: &str,
    allow_tag_match: bool,
) -> Option<&'a str> {
    for needle in required {
        if needle.is_empty() {
            continue;
        }
        let found = if allow_tag_match && needle.contains('<') && needle.contains('>') {
            raw.contains(needle.as_str())
        } else {
            visible.contains(needle.as_str())
        };
        if !found {
            return Some(needle.as_str());
        }
    }
    None
}

fn detect_blocked(
    raw_lower: &str,
    title_lower: &str,
    visible_lower: &str,
    visible_len: usize,
) -> Option<String> {
    const TITLE_MARKERS: &[&str] = &[
        "just a moment...",
        "attention required! | cloudflare",
        "checking your browser",
        "access denied",
        "bot detection",
        "security check",
        "verify you are human",
        "ddos-guard",
        "robot or human?",
    ];
    for marker in TITLE_MARKERS {
        if title_lower.contains(marker) {
            return Some(format!("bot wall title: {marker}"));
        }
    }

    const HTML_MARKERS: &[(&str, &str)] = &[
        ("/cdn-cgi/challenge-platform/", "cloudflare challenge platform"),
        ("challenges.cloudflare.com/turnstile", "cloudflare turnstile"),
        ("id=\"cf-challenge", "cloudflare challenge form"),
        ("id='cf-challenge", "cloudflare challenge form"),
        ("id=\"challenge-form\"", "challenge form"),
        ("id=\"challenge-running\"", "challenge running"),
        ("id=\"challenge-stage\"", "challenge stage"),
        ("cf-browser-verification", "cloudflare browser verification"),
        ("px-captcha", "perimeterx captcha"),
        ("incapsula incident id", "incapsula block"),
        ("request unsuccessful. incapsula", "incapsula block"),
        ("geo.captcha-delivery.com", "datadome captcha"),
        ("captcha-delivery.com/captcha", "datadome captcha"),
        ("arkoselabs.com/fc", "arkose captcha"),
    ];
    if !raw_lower.is_empty() {
        for (marker, label) in HTML_MARKERS {
            if raw_lower.contains(marker) {
                return Some((*label).to_string());
            }
        }
        // Widget markers only mean a bot wall on interstitial-sized pages.
        if visible_len <= GENERIC_BLOCK_MAX_VISIBLE {
            const WIDGET_MARKERS: &[(&str, &str)] = &[
                ("class=\"g-recaptcha\"", "recaptcha challenge"),
                ("class='g-recaptcha'", "recaptcha challenge"),
                ("class=\"h-captcha\"", "hcaptcha challenge"),
                ("class='h-captcha'", "hcaptcha challenge"),
                ("hcaptcha.com/1/api.js", "hcaptcha challenge"),
                ("google.com/recaptcha/api.js", "recaptcha challenge"),
            ];
            for (marker, label) in WIDGET_MARKERS {
                if raw_lower.contains(marker) {
                    return Some((*label).to_string());
                }
            }
        }
    }

    const STRICT_PHRASES: &[&str] = &[
        "enable javascript and cookies to continue",
        "checking your browser before accessing",
        "our systems have detected unusual traffic",
        "unusual traffic from your computer",
        "please verify you are a human",
        "sorry, you have been blocked",
        "access to this page has been denied",
        "press & hold to confirm",
        "press and hold to confirm",
    ];
    for phrase in STRICT_PHRASES {
        if visible_lower.contains(phrase) {
            return Some(format!("bot wall phrase: {phrase}"));
        }
    }

    if visible_len <= GENERIC_BLOCK_MAX_VISIBLE {
        const INTERSTITIAL_PHRASES: &[&str] = &[
            "verify you are human",
            "prove you are human",
            "confirm you are not a robot",
            "i am not a robot",
            "complete the captcha",
            "solve the captcha",
            "you have been blocked",
            "access denied",
            "edgesuite.net",
            "cloudflare ray id",
            "bot detection",
            "automated access",
        ];
        for phrase in INTERSTITIAL_PHRASES {
            if visible_lower.contains(phrase) {
                return Some(format!("blocked page: {phrase}"));
            }
        }
    }

    None
}

fn detect_js_required(
    visible_lower: &str,
    noscript_lower: &str,
    visible_len: usize,
) -> Option<String> {
    const PHRASES: &[&str] = &[
        "you need to enable javascript to run this app",
        "please enable javascript",
        "enable javascript to continue",
        "enable javascript to view",
        "javascript is required",
        "javascript must be enabled",
        "this site requires javascript",
        "this app requires javascript",
        "browser does not support javascript",
    ];
    if visible_len < JS_WALL_MAX_VISIBLE {
        for phrase in PHRASES {
            if visible_lower.contains(phrase) || noscript_lower.contains(phrase) {
                return Some(format!("requires JavaScript: {phrase}"));
            }
        }
    }
    None
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(4096)];
    let nul_count = sample.iter().filter(|&&b| b == 0).count();
    if nul_count > 0 && nul_count * 20 >= sample.len() {
        return true;
    }
    if sample.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
        || sample.starts_with(&[0xff, 0xd8, 0xff])
        || sample.starts_with(b"%PDF-")
    {
        return true;
    }
    false
}

fn scan_html(html: &str) -> HtmlInfo {
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut info = HtmlInfo::default();
    let mut title_raw = String::new();
    let mut visible_raw = String::new();
    let mut noscript_raw = String::new();

    let mut skip_tag: Option<&'static [u8]> = None;
    let mut in_head = false;
    let mut in_title = false;
    let mut in_noscript = false;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if bytes[i..].starts_with(b"<!--") {
                i += 4;
                if let Some(end) = find_subslice(&bytes[i..], b"-->") {
                    i += end + 3;
                } else {
                    break;
                }
                continue;
            }
            if bytes[i..].starts_with(b"<!") || bytes[i..].starts_with(b"<?") {
                i += 2;
                if let Some(end) = bytes[i..].iter().position(|&b| b == b'>') {
                    i += end + 1;
                } else {
                    break;
                }
                continue;
            }

            let tag_start = i + 1;
            let Some(tag_end_rel) = find_tag_end(&bytes[tag_start..]) else {
                break;
            };
            let tag_inner = &bytes[tag_start..tag_start + tag_end_rel];
            i = tag_start + tag_end_rel + 1;

            let (is_close, name_raw, attrs) = split_tag(tag_inner);
            let name = name_raw.to_ascii_lowercase();

            if let Some(active) = skip_tag {
                if is_close && name == active {
                    skip_tag = None;
                }
                continue;
            }

            if in_noscript {
                if is_close && name.as_slice() == b"noscript" {
                    in_noscript = false;
                }
                continue;
            }

            if is_close {
                match name.as_slice() {
                    b"head" => in_head = false,
                    b"title" => in_title = false,
                    _ => {}
                }
                if is_block_tag(&name) {
                    visible_raw.push(' ');
                }
                continue;
            }

            match name.as_slice() {
                b"script" => {
                    skip_tag = Some(b"script");
                    continue;
                }
                b"style" => {
                    skip_tag = Some(b"style");
                    continue;
                }
                b"template" => {
                    skip_tag = Some(b"template");
                    continue;
                }
                b"svg" => {
                    skip_tag = Some(b"svg");
                    continue;
                }
                b"noscript" => {
                    in_noscript = true;
                    continue;
                }
                b"head" => {
                    in_head = true;
                    continue;
                }
                b"title" => {
                    in_title = true;
                    continue;
                }
                b"body" => {
                    in_head = false;
                    continue;
                }
                _ => {}
            }

            if info.shell_id.is_none() {
                if let Some(shell) = detect_app_shell_tag(&name, attrs) {
                    info.shell_id = Some(shell);
                }
            }
            if is_block_tag(&name) {
                visible_raw.push(' ');
            }
            continue;
        }

        let next_lt = bytes[i..]
            .iter()
            .position(|&b| b == b'<')
            .map(|p| i + p)
            .unwrap_or(bytes.len());
        let text = &html[i..next_lt];
        i = next_lt;

        if in_title {
            title_raw.push_str(text);
        } else if in_noscript {
            noscript_raw.push_str(text);
            noscript_raw.push(' ');
        } else if skip_tag.is_none() && !in_head {
            visible_raw.push_str(text);
        }
    }

    info.title = collapse_whitespace(&decode_entities(&title_raw));
    info.visible = collapse_whitespace(&decode_entities(&visible_raw));
    info.noscript = collapse_whitespace(&decode_entities(&noscript_raw));
    info
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_tag_end(bytes: &[u8]) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

fn split_tag(inner: &[u8]) -> (bool, &[u8], &[u8]) {
    let trimmed = inner.strip_prefix(b"/");
    let (is_close, rest) = match trimmed {
        Some(r) => (true, trim_ascii_start(r)),
        None => (false, trim_ascii_start(inner)),
    };
    let name_end = rest
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'/')
        .unwrap_or(rest.len());
    (is_close, &rest[..name_end], &rest[name_end..])
}

fn trim_ascii_start(mut b: &[u8]) -> &[u8] {
    while let Some(&first) = b.first() {
        if first.is_ascii_whitespace() {
            b = &b[1..];
        } else {
            break;
        }
    }
    b
}

fn is_block_tag(name: &[u8]) -> bool {
    matches!(
        name,
        b"p" | b"div"
            | b"br"
            | b"hr"
            | b"li"
            | b"tr"
            | b"td"
            | b"th"
            | b"h1"
            | b"h2"
            | b"h3"
            | b"h4"
            | b"h5"
            | b"h6"
            | b"section"
            | b"article"
            | b"header"
            | b"footer"
            | b"main"
            | b"nav"
            | b"blockquote"
            | b"pre"
    )
}

fn detect_app_shell_tag(name: &[u8], attrs: &[u8]) -> Option<String> {
    if name == b"app-root" {
        return Some("app-root".to_string());
    }
    if !matches!(name, b"div" | b"main" | b"section") {
        return None;
    }
    let attrs_str = std::str::from_utf8(attrs).ok()?;
    let lower = attrs_str.to_ascii_lowercase();
    if lower.contains("data-reactroot") {
        return Some("data-reactroot".to_string());
    }
    let id = extract_attr_value(&lower, "id")?;
    match id {
        "root" | "app" | "__next" | "__nuxt" | "svelte" | "mount" => Some(id.to_string()),
        _ => None,
    }
}

fn extract_attr_value<'a>(attrs_lower: &'a str, target: &str) -> Option<&'a str> {
    let bytes = attrs_lower.as_bytes();
    let target_bytes = target.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let name = &bytes[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            let v = &attrs_lower[start..i];
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            &attrs_lower[start..i]
        };
        if name == target_bytes {
            return Some(val.trim());
        }
    }
    None
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&p| p <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}
