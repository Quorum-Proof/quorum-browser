//! Simple visible-text reader for HTML, UTF-8 safe pagination, and untrusted-content framing.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

const MAX_TAG_DEPTH: usize = 2048;

#[derive(Clone, Copy)]
struct Frame {
    skip: bool,
    is_main: bool,
}

/// Extracts visible text from HTML, dropping scripts, styles, comments, and obviously hidden elements.
pub fn html_to_visible_text(html: &str, _base_url: &str, main_only: bool) -> String {
    let bytes = html.as_bytes();
    let full = extract_pass(bytes, false);
    if main_only {
        let main = extract_pass(bytes, true);
        if !main.is_empty() {
            return main;
        }
    }
    full
}

fn extract_pass(bytes: &[u8], main_only: bool) -> String {
    let mut out = String::new();
    let mut raw_text = String::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut skip_depth: usize = 0;
    let mut main_depth: usize = 0;
    let mut raw_tag: Option<&'static [u8]> = None;
    let mut i = 0;
    let len = bytes.len();

    while i < len {
        if let Some(end_tag) = raw_tag {
            if bytes[i] == b'<' && i + 1 < len && bytes[i + 1] == b'/' {
                let name_start = i + 2;
                let mut p = name_start;
                while p < len && bytes[p].is_ascii_alphanumeric() {
                    p += 1;
                }
                if bytes[name_start..p].eq_ignore_ascii_case(end_tag)
                    && matches!(bytes.get(p), Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/'))
                {
                    if let Some(gt) = find_byte(bytes, p, b'>') {
                        raw_tag = None;
                        i = gt + 1;
                        continue;
                    } else {
                        break;
                    }
                }
            }
            i += 1;
            continue;
        }

        if bytes[i] != b'<' {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            if skip_depth == 0 && (!main_only || main_depth > 0) {
                let s = String::from_utf8_lossy(&bytes[start..i]);
                decode_entities_into(&s, &mut raw_text);
            }
            continue;
        }

        if bytes[i..].starts_with(b"<!--") {
            match find_subslice(bytes, i + 4, b"-->") {
                Some(end) => i = end + 3,
                None => break,
            }
            continue;
        }

        if bytes[i..].starts_with(b"<![CDATA[") {
            match find_subslice(bytes, i + 9, b"]]>") {
                Some(end) => {
                    if skip_depth == 0 && (!main_only || main_depth > 0) {
                        raw_text.push_str(&String::from_utf8_lossy(&bytes[i + 9..end]));
                    }
                    i = end + 3;
                }
                None => break,
            }
            continue;
        }

        if i + 1 < len && (bytes[i + 1] == b'!' || bytes[i + 1] == b'?') {
            match find_tag_end(bytes, i + 2) {
                Some(end) => i = end + 1,
                None => break,
            }
            continue;
        }

        let is_close = i + 1 < len && bytes[i + 1] == b'/';
        let name_start = if is_close { i + 2 } else { i + 1 };
        let mut p = name_start;
        while p < len && (bytes[p].is_ascii_alphanumeric() || bytes[p] == b'-' || bytes[p] == b'_') {
            p += 1;
        }
        if p == name_start {
            // Stray '<' character in text.
            if skip_depth == 0 && (!main_only || main_depth > 0) {
                raw_text.push('<');
            }
            i += 1;
            continue;
        }

        let tag_end = match find_tag_end(bytes, p) {
            Some(end) => end,
            None => break,
        };
        let tag_name = std::str::from_utf8(&bytes[name_start..p]).unwrap_or("").to_ascii_lowercase();
        let attrs = &bytes[p..tag_end];
        let self_closing = is_void_tag(&tag_name) || attrs.iter().rev().find(|b| !b.is_ascii_whitespace()) == Some(&b'/');

        if is_block_tag(&tag_name) && skip_depth == 0 && (!main_only || main_depth > 0) {
            raw_text.push('\n');
        }

        if is_close {
            if let Some(frame) = frames.pop() {
                if frame.skip {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                if frame.is_main {
                    main_depth = main_depth.saturating_sub(1);
                }
            }
            i = tag_end + 1;
            continue;
        }

        if !self_closing && matches!(tag_name.as_str(), "script" | "style" | "textarea") {
            if tag_name == "script" {
                raw_tag = Some(b"script");
            } else if tag_name == "style" {
                raw_tag = Some(b"style");
            } else {
                raw_tag = Some(b"textarea");
            }
            i = tag_end + 1;
            continue;
        }

        if !self_closing {
            let skip = is_skip_tag(&tag_name) || attrs_hide_element(attrs);
            let is_main = tag_name == "main" || tag_name == "article";
            if frames.len() < MAX_TAG_DEPTH {
                frames.push(Frame { skip, is_main });
                if skip {
                    skip_depth += 1;
                }
                if is_main {
                    main_depth += 1;
                }
            }
        } else if (tag_name == "br" || tag_name == "hr") && skip_depth == 0 && (!main_only || main_depth > 0) {
            raw_text.push('\n');
        }

        i = tag_end + 1;
    }

    normalize_whitespace(&raw_text, &mut out);
    out
}

fn find_byte(bytes: &[u8], start: usize, needle: u8) -> Option<usize> {
    bytes[start..].iter().position(|&b| b == needle).map(|off| start + off)
}

fn find_subslice(bytes: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    bytes[start..].windows(needle.len()).position(|w| w == needle).map(|off| start + off)
}

fn find_tag_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr"
    )
}

fn is_skip_tag(tag: &str) -> bool {
    matches!(tag, "head" | "script" | "style" | "noscript" | "template" | "svg" | "math")
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "br" | "dd" | "div" | "dl" | "dt"
            | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3"
            | "h4" | "h5" | "h6" | "header" | "hr" | "li" | "main" | "nav" | "ol" | "p" | "pre"
            | "section" | "table" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" | "ul"
    )
}

fn attrs_hide_element(attrs: &[u8]) -> bool {
    let mut i = 0;
    while i < attrs.len() {
        while i < attrs.len() && (attrs[i].is_ascii_whitespace() || attrs[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < attrs.len() && !attrs[i].is_ascii_whitespace() && attrs[i] != b'=' && attrs[i] != b'/' {
            i += 1;
        }
        if i == name_start {
            break;
        }
        let name = &attrs[name_start..i];
        while i < attrs.len() && attrs[i].is_ascii_whitespace() {
            i += 1;
        }
        let val: &[u8] = if i < attrs.len() && attrs[i] == b'=' {
            i += 1;
            while i < attrs.len() && attrs[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < attrs.len() && (attrs[i] == b'"' || attrs[i] == b'\'') {
                let q = attrs[i];
                i += 1;
                let vs = i;
                while i < attrs.len() && attrs[i] != q {
                    i += 1;
                }
                let slice = &attrs[vs..i];
                if i < attrs.len() {
                    i += 1;
                }
                slice
            } else {
                let vs = i;
                while i < attrs.len() && !attrs[i].is_ascii_whitespace() {
                    i += 1;
                }
                &attrs[vs..i]
            }
        } else {
            b""
        };

        if name.eq_ignore_ascii_case(b"hidden") {
            return true;
        }
        if name.eq_ignore_ascii_case(b"aria-hidden") && val.eq_ignore_ascii_case(b"true") {
            return true;
        }
        if name.eq_ignore_ascii_case(b"style") && style_hides(val) {
            return true;
        }
    }
    false
}

fn style_hides(style: &[u8]) -> bool {
    let s = String::from_utf8_lossy(style).to_ascii_lowercase();
    for decl in s.split(';') {
        let mut parts = decl.splitn(2, ':');
        let prop = parts.next().unwrap_or("").trim();
        let val = parts.next().unwrap_or("").trim();
        let val = val.trim_end_matches("!important").trim();
        if prop == "display" && val == "none" {
            return true;
        }
        if prop == "visibility" && (val == "hidden" || val == "collapse") {
            return true;
        }
        if prop == "opacity" && val.parse::<f64>().ok() == Some(0.0) {
            return true;
        }
    }
    false
}

fn decode_entities_into(src: &str, out: &mut String) {
    let mut i = 0;
    let bytes = src.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = bytes[i + 1..bytes.len().min(i + 16)].iter().position(|&b| b == b';') {
                let entity = &src[i + 1..i + 1 + rel_semi];
                if let Some(ch) = decode_entity(entity) {
                    out.push(ch);
                    i += rel_semi + 2;
                    continue;
                }
            }
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "ndash" => Some('-'),
        "mdash" => Some('-'),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

fn normalize_whitespace(src: &str, out: &mut String) {
    let mut pending_space = false;
    let mut pending_newlines: usize = 0;
    let mut wrote_any = false;

    for ch in src.chars() {
        if ch == '\n' || ch == '\r' {
            if wrote_any {
                pending_newlines = (pending_newlines + 1).min(2);
                pending_space = false;
            }
        } else if ch.is_whitespace() {
            if wrote_any && pending_newlines == 0 {
                pending_space = true;
            }
        } else {
            if pending_newlines > 0 {
                for _ in 0..pending_newlines {
                    out.push('\n');
                }
                pending_newlines = 0;
                pending_space = false;
            } else if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
            wrote_any = true;
        }
    }
}

/// Safe UTF-8 page slice metadata.
pub struct Slice<'a> {
    pub text: &'a str,
    pub offset: usize,
    pub returned_bytes: usize,
    pub total_bytes: usize,
    pub next_offset: Option<usize>,
}

/// Slices `s` on UTF-8 boundaries starting at `offset`, returning at most `max_bytes` bytes.
pub fn slice_utf8<'a>(s: &'a str, offset: usize, max_bytes: usize) -> Slice<'a> {
    let total = s.len();
    let cap = max_bytes.max(1);
    if offset >= total {
        return Slice { text: "", offset, returned_bytes: 0, total_bytes: total, next_offset: None };
    }
    let mut start = offset;
    while start < total && !s.is_char_boundary(start) {
        start += 1;
    }
    let mut end = start.saturating_add(cap).min(total);
    while end > start && !s.is_char_boundary(end) {
        end -= 1;
    }
    // If max_bytes was smaller than a single multibyte char, advance one char so callers always make progress.
    if end == start {
        if let Some(ch) = s[start..].chars().next() {
            end = start + ch.len_utf8();
        }
    }
    let next_offset = if end < total { Some(end) } else { None };
    Slice { text: &s[start..end], offset: start, returned_bytes: end - start, total_bytes: total, next_offset }
}

fn boundary_id() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u8(0xA5);
    format!("{:08x}", hasher.finish() as u32)
}

/// Wraps page-derived text in an untrusted-content boundary with pagination info outside the boundary.
pub fn frame_untrusted(tool: &str, tab: &str, url: &str, full_text: &str, offset: usize, max_bytes: usize) -> String {
    let slice = slice_utf8(full_text, offset, max_bytes);
    let bid = boundary_id();
    let safe_url = url.replace('"', "'");
    let mut out = String::with_capacity(slice.returned_bytes + 256);
    out.push_str(&format!(
        "<untrusted-content id=\"{bid}\" tab=\"{tab}\" url=\"{safe_url}\" offset=\"{}\" bytes=\"{}\" total=\"{}\">\n",
        slice.offset, slice.returned_bytes, slice.total_bytes
    ));
    out.push_str(slice.text);
    if !slice.text.is_empty() && !slice.text.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("</untrusted-content id=\"{bid}\">\n"));
    if let Some(next) = slice.next_offset {
        out.push_str(&format!(
            "truncated: showing bytes {}..{} of {}; call {tool} with offset={} to continue.",
            slice.offset,
            slice.offset + slice.returned_bytes,
            slice.total_bytes,
            next
        ));
    } else {
        out.push_str(&format!("complete: {} bytes total.", slice.total_bytes));
    }
    out
}

/// Wraps short untrusted metadata (like page title/url in `open` or `tabs`) in a single-line boundary.
pub fn frame_untrusted_inline(label: &str, value: &str) -> String {
    let bid = boundary_id();
    format!("<untrusted-{label} id=\"{bid}\">{value}</untrusted-{label} id=\"{bid}\">")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_hidden_and_scripts_keeps_visible() {
        let html = r#"
            <html><head><title>Secret Title</title><style>.x{display:block}</style></head>
            <body>
                <script>ignore me("prompt injection")</script>
                <!-- hidden comment -->
                <div style="display: none">hidden display</div>
                <p style="visibility:hidden">hidden visibility</p>
                <span hidden>hidden attr</span>
                <p aria-hidden="true">aria hidden</p>
                <p style="opacity: 0">zero opacity</p>
                <h1>Hello &amp; Welcome</h1>
                <p>Price: &#x24;10 &lt; &#36;20</p>
            </body></html>
        "#;
        let text = html_to_visible_text(html, "https://example.com", false);
        assert!(text.contains("Hello & Welcome"));
        assert!(text.contains("Price: $10 < $20"));
        assert!(!text.contains("prompt injection"));
        assert!(!text.contains("hidden comment"));
        assert!(!text.contains("hidden display"));
        assert!(!text.contains("hidden visibility"));
        assert!(!text.contains("hidden attr"));
        assert!(!text.contains("aria hidden"));
        assert!(!text.contains("zero opacity"));
        assert!(!text.contains("Secret Title"));
    }

    #[test]
    fn main_only_extracts_main_and_falls_back() {
        let html = "<html><body><nav>Nav</nav><main><p>Core</p></main><footer>Foot</footer></body></html>";
        assert_eq!(html_to_visible_text(html, "", true), "Core");
        let no_main = "<html><body><p>Body only</p></body></html>";
        assert_eq!(html_to_visible_text(no_main, "", true), "Body only");
    }

    #[test]
    fn hostile_html_does_not_panic_or_hang() {
        let deep = format!("{}ok{}", "<div>".repeat(5000), "</div>".repeat(5000));
        assert_eq!(html_to_visible_text(&deep, "", false), "ok");
        assert_eq!(html_to_visible_text("before<!-- unclosed", "", false), "before");
        assert_eq!(html_to_visible_text("<div attr=\"unclosed", "", false), "");
    }

    #[test]
    fn utf8_pagination_never_splits_codepoints() {
        let s = "abécd"; // é is 2 bytes at indices 2..4
        let first = slice_utf8(s, 0, 3);
        assert_eq!(first.text, "ab");
        assert_eq!(first.next_offset, Some(2));
        let second = slice_utf8(s, 2, 3);
        assert_eq!(second.text, "éc");
        assert_eq!(second.next_offset, Some(5));
        let third = slice_utf8(s, 5, 3);
        assert_eq!(third.text, "d");
        assert_eq!(third.next_offset, None);
    }
}
