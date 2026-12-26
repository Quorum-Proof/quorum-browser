//! URL helpers: resolving, fragments, origins and `data:` URLs.
use anvil_dom::Document;
use anvil_types::*;
use std::cell::RefCell;
use url::Url;

thread_local! {
    static PENDING_MODULEPRELOADS: RefCell<(u64, Vec<String>)> = const { RefCell::new((u64::MAX, Vec::new())) };
}

pub(crate) fn take_modulepreloads() -> Vec<String> {
    PENDING_MODULEPRELOADS.with(|cell| std::mem::take(&mut cell.borrow_mut().1))
}

pub(crate) fn clear_modulepreloads() {
    PENDING_MODULEPRELOADS.with(|cell| {
        let mut guard = cell.borrow_mut();
        guard.0 = u64::MAX;
        guard.1.clear();
    });
}

/// Resolves `href` against `base` the way a link does. None if it can't be made absolute.
pub fn resolve(base: &str, href: &str) -> Option<String> {
    let href = href.trim_matches(|c: char| c.is_ascii_whitespace());
    match Url::parse(base) {
        Ok(b) => b.join(href).ok().map(String::from),
        Err(_) => Url::parse(href).ok().map(String::from),
    }
}

/// The document's base URL: the first `<base href>` resolved against the document URL.
pub fn base_url(doc: &Document, doc_url: &str) -> String {
    let base = doc
        .first_base_href(Document::ROOT)
        .and_then(|h| resolve(doc_url, h))
        .unwrap_or_else(|| doc_url.to_string());
    if doc.has_modulepreload() {
        let sig = doc.version().wrapping_mul(31).wrapping_add(doc.len() as u64);
        PENDING_MODULEPRELOADS.with(|cell| {
            let mut guard = cell.borrow_mut();
            if guard.0 != sig {
                guard.0 = sig;
                let hrefs = doc.modulepreload_hrefs(Document::ROOT);
                for h in hrefs {
                    if let Some(u) = resolve(&base, h) {
                        if !is_data(&u) && !guard.1.contains(&u) {
                            guard.1.push(u);
                        }
                    }
                }
            }
        });
    }
    base
}

pub fn is_data(u: &str) -> bool { u.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) }
pub fn without_fragment(u: &str) -> &str { u.split('#').next().unwrap_or(u) }
pub fn fragment(u: &str) -> Option<&str> { u.split_once('#').map(|(_, f)| f) }

pub fn origin(u: &str) -> String {
    Url::parse(u).map(|u| u.origin().ascii_serialization()).unwrap_or_else(|_| "null".into())
}

fn hex(b: u8) -> Option<u8> {
    match b { b'0'..=b'9' => Some(b - b'0'), b'a'..=b'f' => Some(b - b'a' + 10), b'A'..=b'F' => Some(b - b'A' + 10), _ => None }
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) { out.push(h << 4 | l); i += 3; continue }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Standard or URL-safe base64; whitespace is skipped. None on a bad character.
pub fn base64_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62, b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    Some(out)
}

/// Decodes a `data:` URL into a 200 response.
pub fn data_url(u: &str) -> Result<Response> {
    let rest = u.get(5..).filter(|_| u[..5].eq_ignore_ascii_case("data:")).ok_or_else(|| Error::new(ErrorKind::Parse, "not a data: URL"))?;
    let rest = without_fragment(rest);
    let (meta, data) = rest.split_once(',').ok_or_else(|| Error::new(ErrorKind::Parse, "data: URL without a comma"))?;
    let (mime, b64) = match meta.strip_suffix(";base64").or_else(|| meta.strip_suffix(";BASE64")) { Some(m) => (m, true), None => (meta, false) };
    let raw = percent_decode(data);
    let body = if b64 { base64_decode(&raw).ok_or_else(|| Error::new(ErrorKind::Parse, "bad base64 in data: URL"))? } else { raw };
    let ct = if mime.trim().is_empty() { "text/plain;charset=US-ASCII".to_string() } else { mime.trim().to_string() };
    Ok(Response { url: u.to_string(), status: 200, headers: vec![("content-type".into(), ct)], body })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn resolves_and_decodes() {
        assert_eq!(resolve("https://a.test/x/y.html", "../z?q=1").unwrap(), "https://a.test/z?q=1");
        assert_eq!(resolve("about:blank", "https://b.test/").unwrap(), "https://b.test/");
        assert_eq!(data_url("data:text/html,%3Cb%3Ehi").unwrap().body, b"<b>hi");
        assert_eq!(data_url("data:;base64,aGVsbG8=").unwrap().body, b"hello");
        assert!(data_url("data:;base64,@@@").is_err());
        assert_eq!(percent_decode("%4"), b"%4");
        assert_eq!(origin("https://a.test:8443/p"), "https://a.test:8443");
    }
}
