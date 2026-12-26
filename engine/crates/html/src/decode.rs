use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252, X_USER_DEFINED};

const META_PRESCAN_LIMIT: usize = 1024;

/// Decodes raw HTML bytes into a Rust `String`:
/// 1. BOM (UTF-8, UTF-16LE, UTF-16BE) — highest priority per WHATWG Encoding Standard.
/// 2. `Content-Type` header `charset` parameter.
/// 3. `<meta charset>` or `<meta http-equiv="content-type" content="...charset=...">` in the first 1024 bytes.
/// 4. UTF-8 if the entire byte stream is valid UTF-8, otherwise windows-1252.
pub(crate) fn decode_bytes(bytes: &[u8], content_type: Option<&str>) -> (String, &'static str) {
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (cow, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return (cow.into_owned(), enc.name());
    }

    if let Some(enc) = content_type.and_then(extract_charset_from_content_type) {
        let (cow, _) = enc.decode_without_bom_handling(bytes);
        return (cow.into_owned(), enc.name());
    }

    let head = &bytes[..bytes.len().min(META_PRESCAN_LIMIT)];
    if let Some(enc) = prescan_meta_charset(head) {
        let (cow, _) = enc.decode_without_bom_handling(bytes);
        return (cow.into_owned(), enc.name());
    }

    let (cow, had_errors) = UTF_8.decode_without_bom_handling(bytes);
    if !had_errors {
        (cow.into_owned(), UTF_8.name())
    } else {
        let (win, _) = WINDOWS_1252.decode_without_bom_handling(bytes);
        (win.into_owned(), WINDOWS_1252.name())
    }
}

/// Extracts the encoding named by the first `charset` parameter in an HTTP Content-Type header.
fn extract_charset_from_content_type(content_type: &str) -> Option<&'static Encoding> {
    let bytes = content_type.as_bytes();
    let mut i = bytes.iter().position(|&b| b == b';')?;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b';' || is_http_ws(bytes[i])) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b';' {
            i += 1;
        }
        let name = trim_ascii_ws(&bytes[name_start..i]);
        if i >= bytes.len() || bytes[i] == b';' {
            continue;
        }
        i += 1; // skip '='
        while i < bytes.len() && is_http_ws(bytes[i]) {
            i += 1;
        }

        let value: Vec<u8> = if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            i += 1;
            let mut v = Vec::new();
            while i < bytes.len() {
                if bytes[i] == b'\\' && quote == b'"' && i + 1 < bytes.len() {
                    v.push(bytes[i + 1]);
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    v.push(bytes[i]);
                    i += 1;
                }
            }
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            v
        } else {
            let val_start = i;
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            trim_ascii_ws(&bytes[val_start..i]).to_vec()
        };

        if name.eq_ignore_ascii_case(b"charset") {
            return Encoding::for_label(&value);
        }
    }
    None
}

/// WHATWG HTML §13.2.3.2 "prescan a byte stream to determine its encoding".
pub(crate) fn prescan_meta_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }

        // Comment: <!-- ... -->
        if bytes[i..].starts_with(b"<!--") {
            let search_from = i + 2;
            match find_subslice(&bytes[search_from..], b"-->") {
                Some(rel) => i = search_from + rel + 3,
                None => break,
            }
            continue;
        }

        // <meta ...>
        if i + 5 < bytes.len()
            && bytes[i + 1..i + 5].eq_ignore_ascii_case(b"meta")
            && is_meta_delim(bytes[i + 5])
        {
            i += 6;
            let mut seen: Vec<Vec<u8>> = Vec::new();
            let mut got_pragma = false;
            let mut need_pragma: Option<bool> = None;
            let mut charset: Option<&'static Encoding> = None;

            while let Some((name, value)) = get_attribute(bytes, &mut i) {
                if seen.iter().any(|s| s == &name) {
                    continue;
                }
                if name == b"http-equiv" {
                    if value.eq_ignore_ascii_case(b"content-type") {
                        got_pragma = true;
                    }
                } else if name == b"content" {
                    if charset.is_none() {
                        if let Some(enc) = extract_charset_from_meta_content(&value) {
                            charset = Some(enc);
                            need_pragma = Some(true);
                        }
                    }
                } else if name == b"charset" {
                    charset = Encoding::for_label(&value);
                    need_pragma = Some(false);
                }
                seen.push(name);
            }

            if let (Some(needs), Some(enc)) = (need_pragma, charset) {
                if !needs || got_pragma {
                    return Some(map_meta_encoding(enc));
                }
            }
            continue;
        }

        // Other start or end tag: <tag ...> or </tag ...>
        let is_start_tag = i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphabetic();
        let is_end_tag = i + 2 < bytes.len()
            && bytes[i + 1] == b'/'
            && bytes[i + 2].is_ascii_alphabetic();
        if is_start_tag || is_end_tag {
            i += if is_end_tag { 3 } else { 2 };
            while i < bytes.len() && !is_html_ws(bytes[i]) && bytes[i] != b'>' {
                i += 1;
            }
            while get_attribute(bytes, &mut i).is_some() {}
            continue;
        }

        // <! ...>, </ ...>, <? ...>
        if i + 1 < bytes.len() && matches!(bytes[i + 1], b'!' | b'/' | b'?') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'>' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }

        i += 1;
    }

    None
}

fn map_meta_encoding(enc: &'static Encoding) -> &'static Encoding {
    if enc == UTF_16BE || enc == UTF_16LE {
        UTF_8
    } else if enc == X_USER_DEFINED {
        WINDOWS_1252
    } else {
        enc
    }
}

/// WHATWG §13.2.3.2 "get an attribute".
fn get_attribute(bytes: &[u8], pos: &mut usize) -> Option<(Vec<u8>, Vec<u8>)> {
    while *pos < bytes.len() && is_meta_delim(bytes[*pos]) {
        *pos += 1;
    }
    if *pos >= bytes.len() || bytes[*pos] == b'>' {
        return None;
    }

    let mut name = Vec::new();
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b == b'=' && !name.is_empty() {
            break;
        }
        if is_html_ws(b) || b == b'/' || b == b'>' {
            break;
        }
        name.push(b.to_ascii_lowercase());
        *pos += 1;
    }

    while *pos < bytes.len() && is_html_ws(bytes[*pos]) {
        *pos += 1;
    }
    if *pos >= bytes.len() || bytes[*pos] != b'=' {
        return Some((name, Vec::new()));
    }

    *pos += 1; // skip '='
    while *pos < bytes.len() && is_html_ws(bytes[*pos]) {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return None;
    }

    let mut value = Vec::new();
    let b = bytes[*pos];
    if b == b'"' || b == b'\'' {
        let quote = b;
        *pos += 1;
        while *pos < bytes.len() {
            if bytes[*pos] == quote {
                *pos += 1;
                return Some((name, value));
            }
            value.push(bytes[*pos].to_ascii_lowercase());
            *pos += 1;
        }
        // Unclosed quote before end of prescan buffer.
        return None;
    }

    if b == b'>' {
        return Some((name, value));
    }

    while *pos < bytes.len() && !is_html_ws(bytes[*pos]) && bytes[*pos] != b'>' {
        value.push(bytes[*pos].to_ascii_lowercase());
        *pos += 1;
    }
    if *pos >= bytes.len() {
        // Unquoted value cut off at end of prescan buffer.
        return None;
    }
    Some((name, value))
}

/// WHATWG "algorithm for extracting a character encoding from a meta element".
fn extract_charset_from_meta_content(val: &[u8]) -> Option<&'static Encoding> {
    let mut pos = 0;
    while pos + 7 <= val.len() {
        let rel = find_ascii_ci(&val[pos..], b"charset")?;
        pos += rel + 7;
        while pos < val.len() && is_html_ws(val[pos]) {
            pos += 1;
        }
        if pos >= val.len() {
            return None;
        }
        if val[pos] != b'=' {
            continue;
        }
        pos += 1;
        while pos < val.len() && is_html_ws(val[pos]) {
            pos += 1;
        }
        if pos >= val.len() {
            return None;
        }
        let label = if val[pos] == b'"' || val[pos] == b'\'' {
            let quote = val[pos];
            pos += 1;
            let start = pos;
            let end_rel = val[start..].iter().position(|&b| b == quote)?;
            &val[start..start + end_rel]
        } else {
            let start = pos;
            while pos < val.len() && !is_html_ws(val[pos]) && val[pos] != b';' {
                pos += 1;
            }
            &val[start..pos]
        };
        return Encoding::for_label(label);
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    haystack
        .windows(needle_lower.len())
        .position(|w| w.eq_ignore_ascii_case(needle_lower))
}

fn is_html_ws(b: u8) -> bool {
    matches!(b, 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

fn is_http_ws(b: u8) -> bool {
    matches!(b, 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

fn is_meta_delim(b: u8) -> bool {
    is_html_ws(b) || b == b'/'
}

fn trim_ascii_ws(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if is_http_ws(first) {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if is_http_ws(last) {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}
