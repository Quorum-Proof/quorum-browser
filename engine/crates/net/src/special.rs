use anvil_types::{Error, ErrorKind, Response, Result};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use percent_encoding::percent_decode_str;

pub fn handle_special_scheme(raw_url: &str, max_body: usize) -> Option<Result<Response>> {
    let trimmed = raw_url.trim();
    let colon = trimmed.find(':')?;
    let scheme = &trimmed[..colon];
    if !scheme
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }

    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    if scheme.eq_ignore_ascii_case("file") {
        return Some(Err(Error::new(
            ErrorKind::Blocked,
            format!("file: URLs are refused: {trimmed}"),
        )));
    }
    if scheme.eq_ignore_ascii_case("about") {
        let rest = &trimmed[colon + 1..];
        let base = rest
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim();
        if base.eq_ignore_ascii_case("blank") {
            return Some(Ok(Response {
                url: "about:blank".into(),
                status: 200,
                headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
                body: Vec::new(),
            }));
        }
        return Some(Err(Error::new(
            ErrorKind::Unsupported,
            format!("unsupported about: URL: {trimmed}"),
        )));
    }
    if scheme.eq_ignore_ascii_case("data") {
        return Some(parse_data_url(trimmed, max_body));
    }

    Some(Err(Error::new(
        ErrorKind::Unsupported,
        format!("unsupported URL scheme: {}", scheme.to_ascii_lowercase()),
    )))
}

fn parse_data_url(raw: &str, max_body: usize) -> Result<Response> {
    let without_fragment = raw.split('#').next().unwrap_or(raw);
    let after_scheme = &without_fragment[5..];
    let (meta, payload) = after_scheme.split_once(',').ok_or_else(|| {
        Error::new(ErrorKind::Parse, "invalid data: URL: missing comma separator")
    })?;

    let mut is_base64 = false;
    let mut media_parts: Vec<&str> = Vec::new();
    let raw_parts: Vec<&str> = meta.split(';').collect();
    for (idx, part) in raw_parts.iter().enumerate() {
        let p = part.trim();
        if raw_parts.len() >= 2 && idx == raw_parts.len() - 1 && p.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if !p.is_empty() {
            media_parts.push(p);
        }
    }

    let content_type = if media_parts.is_empty() {
        "text/plain;charset=US-ASCII".to_string()
    } else if media_parts[0].contains('=') {
        format!("text/plain;{}", media_parts.join(";"))
    } else {
        media_parts.join(";")
    };

    let body = if is_base64 {
        let percent_decoded = percent_decode_str(payload).decode_utf8_lossy();
        let cleaned: String = percent_decoded
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        // Fast bound check before allocation: 4 base64 chars produce at most 3 bytes.
        let approx_len = (cleaned.len() / 4).saturating_mul(3);
        if approx_len > max_body.saturating_add(3) {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("data: URL decoded size exceeds max_body limit of {max_body} bytes"),
            ));
        }
        let decoded = STANDARD
            .decode(&cleaned)
            .or_else(|_| STANDARD_NO_PAD.decode(cleaned.trim_end_matches('=')))
            .map_err(|e| {
                Error::new(ErrorKind::Parse, format!("invalid base64 in data: URL: {e}"))
            })?;
        if decoded.len() > max_body {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("data: URL decoded size exceeds max_body limit of {max_body} bytes"),
            ));
        }
        decoded
    } else {
        let mut out = Vec::new();
        for b in percent_decode_str(payload) {
            if out.len() >= max_body {
                return Err(Error::new(
                    ErrorKind::Memory,
                    format!("data: URL size exceeds max_body limit of {max_body} bytes"),
                ));
            }
            out.push(b);
        }
        out
    };

    Ok(Response {
        url: raw.to_string(),
        status: 200,
        headers: vec![("content-type".into(), content_type)],
        body,
    })
}
