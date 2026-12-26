use anvil_types::*;
use std::collections::BTreeSet;
use url::{Origin, Url};

pub use anvil_types::fetch::{CredentialsMode, FetchMode};

pub fn is_valid_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.'
                        | b'^' | b'_' | b'`' | b'|' | b'~'
                )
        })
}

pub fn normalize_method(raw: &str) -> Result<String> {
    if !is_valid_http_token(raw) {
        return Err(Error::new(
            ErrorKind::Script,
            format!("fetch: invalid HTTP method '{raw}'"),
        ));
    }
    let upper = raw.to_ascii_uppercase();
    if matches!(upper.as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("fetch: forbidden HTTP method '{raw}'"),
        ));
    }
    Ok(match upper.as_str() {
        "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" => upper,
        _ => raw.to_string(),
    })
}

pub fn is_valid_header_value(v: &str) -> bool {
    v.chars().all(|c| !matches!(c, '\r' | '\n' | '\0') && c <= '\u{ff}')
}

pub fn forbidden_override(name: &str, value: &str) -> bool {
    if !matches!(name.to_ascii_lowercase().as_str(), "x-http-method" | "x-http-method-override" | "x-method-override") {
        return false;
    }
    let mut quoted = false;
    let mut escaped = false;
    let mut start = 0;
    for (i, b) in value.bytes().chain([b',']).enumerate() {
        if escaped { escaped = false; continue; }
        match b {
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b',' if !quoted => {
                let token = value[start..i].trim_matches([' ', '\t']);
                if ["CONNECT", "TRACE", "TRACK"].iter().any(|m| token.eq_ignore_ascii_case(m)) {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    false
}

pub fn is_forbidden_request_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("proxy-")
        || lower.starts_with("sec-")
        || matches!(
            lower.as_str(),
            "accept-charset"
                | "accept-encoding"
                | "access-control-request-headers"
                | "access-control-request-method"
                | "connection"
                | "content-length"
                | "cookie"
                | "cookie2"
                | "date"
                | "dnt"
                | "expect"
                | "host"
                | "keep-alive"
                | "origin"
                | "referer"
                | "set-cookie"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "via"
        )
}

pub fn is_same_origin(a: &Origin, b: &Origin) -> bool {
    matches!((a, b), (Origin::Tuple(..), Origin::Tuple(..)) if a == b)
}

pub fn is_cors_safelisted_method(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "POST")
}

fn is_cors_safelisted_content_type(val: &str) -> bool {
    let essence = val.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("application/x-www-form-urlencoded")
        || essence.eq_ignore_ascii_case("multipart/form-data")
        || essence.eq_ignore_ascii_case("text/plain")
}

pub fn is_cors_safelisted_request_header(name: &str, value: &str) -> bool {
    if value.chars().count() > 128 {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let unsafe_byte = |b: u8| matches!(b, 0..=8 | 10..=31 | 127 | b'"' | b'(' | b')' | b':' | b'<' | b'>' | b'?' | b'@' | b'[' | b'\\' | b']' | b'{' | b'}');
    match lower.as_str() {
        "accept" => !value.bytes().any(unsafe_byte),
        "accept-language" | "content-language" => value.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "content-type" => !value.bytes().any(unsafe_byte) && is_cors_safelisted_content_type(value),
        "range" => {
            let Some((start, end)) = value.strip_prefix("bytes=").and_then(|s| s.split_once('-')) else { return false };
            if !start.bytes().chain(end.bytes()).all(|b| b.is_ascii_digit()) { return false; }
            let Ok(start) = start.parse::<u64>() else { return false };
            end.is_empty() || end.parse::<u64>().is_ok_and(|n| n >= start)
        }
        _ => false,
    }
}

/// Returns non-safelisted header names (sorted lowercase) if CORS preflight is required.
pub fn preflight_headers_if_needed(
    method: &str,
    headers: &[(String, String)],
) -> Option<Vec<String>> {
    let mut unsafe_headers = BTreeSet::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("origin") {
            continue;
        }
        if !is_cors_safelisted_request_header(k, v) {
            unsafe_headers.insert(k.to_ascii_lowercase());
        }
    }
    if !is_cors_safelisted_method(method) || !unsafe_headers.is_empty() {
        Some(unsafe_headers.into_iter().collect())
    } else {
        None
    }
}

fn header_list_contains(header_val: &str, needle_ci: &str) -> bool {
    header_val
        .split(',')
        .map(str::trim)
        .any(|item| item.eq_ignore_ascii_case(needle_ci))
}

fn header_list_has_wildcard(header_val: &str) -> bool {
    header_val.split(',').map(str::trim).any(|item| item == "*")
}

fn collect_header_values<'a>(resp: &'a Response, name: &str) -> Vec<&'a str> {
    resp.headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

pub fn check_cors_origin_headers(
    resp: &Response,
    origin_str: &str,
    credentials: CredentialsMode,
) -> Result<()> {
    anvil_types::fetch::check_cors_headers(&resp.headers, origin_str, credentials)
}

pub fn validate_preflight_response(
    resp: &Response,
    origin_str: &str,
    method: &str,
    requested_headers: &[String],
    credentials: CredentialsMode,
) -> Result<()> {
    if !(200..=299).contains(&resp.status) {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("CORS preflight failed with HTTP status {}", resp.status),
        ));
    }
    check_cors_origin_headers(resp, origin_str, credentials)?;

    if !is_cors_safelisted_method(method) {
        let acam = collect_header_values(resp, "access-control-allow-methods").join(",");
        let allow_wildcard =
            credentials != CredentialsMode::Include && header_list_has_wildcard(&acam);
        let allowed = allow_wildcard || acam.split(',').map(str::trim).any(|m| m == method);
        if !allowed {
            return Err(Error::new(
                ErrorKind::Blocked,
                format!("CORS preflight: method '{method}' not allowed"),
            ));
        }
    }

    if !requested_headers.is_empty() {
        let acah = collect_header_values(resp, "access-control-allow-headers").join(",");
        let allow_wildcard =
            credentials != CredentialsMode::Include && header_list_has_wildcard(&acah);
        for h in requested_headers {
            // Per Fetch spec, Authorization cannot be covered by wildcard '*'.
            let ok = if h == "authorization" {
                header_list_contains(&acah, h)
            } else {
                allow_wildcard || header_list_contains(&acah, h)
            };
            if !ok {
                return Err(Error::new(
                    ErrorKind::Blocked,
                    format!("CORS preflight: header '{h}' not allowed"),
                ));
            }
        }
    }
    Ok(())
}

fn is_forbidden_response_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

fn is_cors_safelisted_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache-control"
            | "content-language"
            | "content-length"
            | "content-type"
            | "expires"
            | "last-modified"
            | "pragma"
    )
}

pub fn apply_response_cors(
    mut resp: Response,
    page_origin: &Origin,
    origin_str: &str,
    initial_same_origin: bool,
    mode: FetchMode,
    credentials: CredentialsMode,
) -> Result<Response> {
    let final_same_origin = if !initial_same_origin {
        false
    } else if resp.url.is_empty() {
        true
    } else {
        match Url::parse(&resp.url) {
            Ok(final_url) => is_same_origin(page_origin, &final_url.origin()),
            Err(_) => false,
        }
    };

    if final_same_origin {
        resp.headers.retain(|(k, _)| !is_forbidden_response_header(k));
        return Ok(resp);
    }

    match mode {
        FetchMode::SameOrigin => Err(Error::new(
            ErrorKind::Blocked,
            "CORS: cross-origin response blocked in same-origin mode",
        )),
        FetchMode::NoCors => Ok(Response {
            url: String::new(),
            status: 0,
            headers: vec![],
            body: vec![],
        }),
        FetchMode::Cors => {
            check_cors_origin_headers(&resp, origin_str, credentials)?;
            let exposed = collect_header_values(&resp, "access-control-expose-headers").join(",");
            let expose_all =
                credentials != CredentialsMode::Include && header_list_has_wildcard(&exposed);
            resp.headers.retain(|(k, _)| {
                if is_forbidden_response_header(k) {
                    return false;
                }
                is_cors_safelisted_response_header(k)
                    || expose_all
                    || header_list_contains(&exposed, k)
            });
            Ok(resp)
        }
    }
}
