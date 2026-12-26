#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Ico,
    Avif,
    Svg,
}

const MAX_SVG_SNIFF_BYTES: usize = 64 * 1024;

pub(crate) fn detect(bytes: &[u8], content_type: Option<&str>) -> Option<Format> {
    sniff_bytes(bytes).or_else(|| content_type.and_then(from_content_type))
}

pub(crate) fn sniff_bytes(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some(Format::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(Format::Gif);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(Format::Webp);
    }
    if bytes.starts_with(b"\x00\x00\x01\x00") {
        return Some(Format::Ico);
    }
    if is_avif_ftyp(bytes) {
        return Some(Format::Avif);
    }
    if bytes.starts_with(b"BM") {
        return Some(Format::Bmp);
    }
    if looks_like_svg(bytes) {
        return Some(Format::Svg);
    }
    None
}

fn is_avif_ftyp(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let major = &bytes[8..12];
    if major == b"avif" || major == b"avis" {
        return true;
    }
    if major == b"mif1" || major == b"msf1" {
        let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        let end = box_size.min(bytes.len()).min(128);
        if end >= 20 {
            let compat = &bytes[16..end];
            for brand in compat.as_chunks::<4>().0 {
                if brand == b"avif" || brand == b"avis" {
                    return true;
                }
            }
        }
    }
    false
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let limit = bytes.len().min(MAX_SVG_SNIFF_BYTES);
    let mut s = &bytes[..limit];
    if s.starts_with(b"\xEF\xBB\xBF") {
        s = &s[3..];
    }
    // Skip whitespace, XML declarations, comments, and doctypes to find the root tag.
    loop {
        let ws = s
            .iter()
            .position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(s.len());
        s = &s[ws..];
        if s.is_empty() {
            return false;
        }
        if s.starts_with(b"<?") {
            let Some(end) = find_bytes(s, b"?>") else {
                return false;
            };
            s = &s[end + 2..];
        } else if s.starts_with(b"<!--") {
            let Some(end) = find_bytes(s, b"-->") else {
                return false;
            };
            s = &s[end + 3..];
        } else if starts_with_ignore_ascii_case(s, b"<!doctype") {
            let mut depth = 0usize;
            let mut end = None;
            for (i, &b) in s.iter().enumerate() {
                match b {
                    b'[' => depth += 1,
                    b']' => depth = depth.saturating_sub(1),
                    b'>' if depth == 0 => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                return false;
            };
            let decl = &s[..end];
            if contains_ignore_ascii_case(decl, b"svg") {
                return true;
            }
            s = &s[end + 1..];
        } else if s.len() >= 4 && s[0] == b'<' && s[1..4].eq_ignore_ascii_case(b"svg") {
            return match s.get(4) {
                None => true,
                Some(b) => matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'),
            };
        } else {
            return false;
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn starts_with_ignore_ascii_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

pub(crate) fn from_content_type(content_type: &str) -> Option<Format> {
    let mime = content_type
        .split(';')
        .next()
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some(Format::Png),
        "image/jpeg" | "image/jpg" => Some(Format::Jpeg),
        "image/gif" => Some(Format::Gif),
        "image/webp" => Some(Format::Webp),
        "image/bmp" | "image/x-ms-bmp" | "image/x-bmp" => Some(Format::Bmp),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(Format::Ico),
        "image/avif" => Some(Format::Avif),
        "image/svg+xml" => Some(Format::Svg),
        _ => None,
    }
}
