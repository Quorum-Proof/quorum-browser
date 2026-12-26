use anvil_types::{Error, ErrorKind, Result, Value};
use encoding_rs::{EncoderResult, Encoding, UTF_8};
use std::collections::BTreeMap;
use std::net::Ipv6Addr;

pub fn parse_url(input: &str, base: Option<&str>) -> Value {
    match parse_record(input, base) {
        Some(u) => u.to_value(),
        None => Value::Null,
    }
}

/// Only HTML's hyperlink parser supplies the document encoding. URL(), Fetch
/// and location setters always run the ordinary UTF-8 algorithm.
pub fn parse_document_url(input: &str, base: Option<&str>, label: &str) -> Value {
    let encoding = Encoding::for_label(label.as_bytes())
        .unwrap_or(UTF_8)
        .output_encoding();
    let base_record = match base {
        Some(b) => match basic_url_parse(b, None, None, None) {
            Some(u) => Some(u),
            None => return Value::Null,
        },
        None => None,
    };
    parse_with_encoding(input, base_record.as_ref(), None, None, encoding)
        .map_or(Value::Null, |u| u.to_value())
}

pub fn resolve_url_href(input: &str, base: Option<&str>) -> Value {
    match parse_record(input, base) {
        Some(u) => Value::Str(u.serialize()),
        None => Value::Null,
    }
}

pub fn set_url_part(href: &str, part: &str, value: &str) -> Result<Value> {
    let mut u = match basic_url_parse(href, None, None, None) {
        Some(u) => u,
        None => return Ok(Value::Null),
    };

    match part {
        "href" => return Ok(parse_url(value, None)),
        "protocol" => {
            let input = format!("{value}:");
            if let Some(updated) =
                basic_url_parse(&input, None, Some(u.clone()), Some(State::SchemeStart))
            {
                u = updated;
            }
        }
        "username" => {
            if !u.cannot_have_username_password_or_port() {
                u.username.clear();
                for c in value.chars() {
                    percent_encode_char(c, PercentEncodeSet::Userinfo, &mut u.username);
                }
            }
        }
        "password" => {
            if !u.cannot_have_username_password_or_port() {
                u.password.clear();
                for c in value.chars() {
                    percent_encode_char(c, PercentEncodeSet::Userinfo, &mut u.password);
                }
            }
        }
        "host" => {
            if !u.has_opaque_path() {
                if let Some(updated) =
                    basic_url_parse(value, None, Some(u.clone()), Some(State::Host))
                {
                    u = updated;
                }
            }
        }
        "hostname" => {
            if !u.has_opaque_path() {
                if let Some(updated) =
                    basic_url_parse(value, None, Some(u.clone()), Some(State::Hostname))
                {
                    u = updated;
                }
            }
        }
        "port" => {
            if !u.cannot_have_username_password_or_port() {
                if value.is_empty() {
                    u.port = None;
                } else if let Some(updated) =
                    basic_url_parse(value, None, Some(u.clone()), Some(State::Port))
                {
                    u = updated;
                }
            }
        }
        "pathname" => {
            if !u.has_opaque_path() {
                let mut candidate = u.clone();
                candidate.path = UrlPath::Segments(Vec::new());
                if let Some(updated) =
                    basic_url_parse(value, None, Some(candidate), Some(State::PathStart))
                {
                    u = updated;
                }
            }
        }
        "search" => {
            if value.is_empty() {
                u.query = None;
            } else {
                let input = value.strip_prefix('?').unwrap_or(value);
                let mut candidate = u.clone();
                candidate.query = Some(String::new());
                if let Some(updated) =
                    basic_url_parse(input, None, Some(candidate), Some(State::Query))
                {
                    u = updated;
                }
            }
        }
        "hash" => {
            if value.is_empty() {
                u.fragment = None;
            } else {
                let input = value.strip_prefix('#').unwrap_or(value);
                let mut candidate = u.clone();
                candidate.fragment = Some(String::new());
                if let Some(updated) =
                    basic_url_parse(input, None, Some(candidate), Some(State::Fragment))
                {
                    u = updated;
                }
            }
        }
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                format!("url_set: unknown URL part '{part}'"),
            ));
        }
    }

    Ok(u.to_value())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostValue {
    Domain(String),
    Ipv4(u32),
    Ipv6(Ipv6Addr),
    Opaque(String),
    Empty,
}

impl HostValue {
    fn serialize(&self) -> String {
        match self {
            HostValue::Domain(d) | HostValue::Opaque(d) => d.clone(),
            HostValue::Ipv4(addr) => format!(
                "{}.{}.{}.{}",
                (addr >> 24) & 0xff,
                (addr >> 16) & 0xff,
                (addr >> 8) & 0xff,
                addr & 0xff
            ),
            HostValue::Ipv6(addr) => url::Host::<String>::Ipv6(*addr).to_string(),
            HostValue::Empty => String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UrlPath {
    Opaque(String),
    Segments(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UrlRecord {
    scheme: String,
    username: String,
    password: String,
    host: Option<HostValue>,
    port: Option<u16>,
    path: UrlPath,
    query: Option<String>,
    fragment: Option<String>,
}

impl UrlRecord {
    fn new_empty() -> Self {
        Self {
            scheme: String::new(),
            username: String::new(),
            password: String::new(),
            host: None,
            port: None,
            path: UrlPath::Segments(Vec::new()),
            query: None,
            fragment: None,
        }
    }

    fn is_special(&self) -> bool {
        is_special_scheme(&self.scheme)
    }

    fn has_opaque_path(&self) -> bool {
        matches!(self.path, UrlPath::Opaque(_))
    }

    fn includes_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    fn cannot_have_username_password_or_port(&self) -> bool {
        self.host.is_none() || matches!(self.host, Some(HostValue::Empty)) || self.scheme == "file"
    }

    fn path_segments_is_empty(&self) -> bool {
        matches!(&self.path, UrlPath::Segments(segs) if segs.is_empty())
    }

    fn push_path_segment(&mut self, seg: String) {
        if let UrlPath::Segments(ref mut segs) = self.path {
            segs.push(seg);
        }
    }

    fn serialize_path(&self) -> String {
        match &self.path {
            UrlPath::Opaque(s) => s.clone(),
            UrlPath::Segments(segs) => {
                let mut out = String::new();
                for seg in segs {
                    out.push('/');
                    out.push_str(seg);
                }
                out
            }
        }
    }

    fn serialize(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.scheme);
        out.push(':');

        if let Some(ref host) = self.host {
            out.push_str("//");
            if self.includes_credentials() {
                out.push_str(&self.username);
                if !self.password.is_empty() {
                    out.push(':');
                    out.push_str(&self.password);
                }
                out.push('@');
            }
            out.push_str(&host.serialize());
            if let Some(port) = self.port {
                out.push(':');
                out.push_str(&port.to_string());
            }
        } else if let UrlPath::Segments(ref segs) = self.path {
            if segs.len() > 1 && segs[0].is_empty() {
                out.push_str("/.");
            }
        }

        out.push_str(&self.serialize_path());

        if let Some(ref q) = self.query {
            out.push('?');
            out.push_str(q);
        }
        if let Some(ref f) = self.fragment {
            out.push('#');
            out.push_str(f);
        }
        out
    }

    fn serialize_origin(&self) -> String {
        match self.scheme.as_str() {
            "blob" => {
                let path_str = self.serialize_path();
                match basic_url_parse(&path_str, None, None, None) {
                    Some(inner) if matches!(inner.scheme.as_str(), "http" | "https") => {
                        inner.serialize_origin()
                    }
                    _ => "null".to_string(),
                }
            }
            "ftp" | "http" | "https" | "ws" | "wss" => {
                let Some(ref host) = self.host else {
                    return "null".to_string();
                };
                let host_str = host.serialize();
                if host_str.is_empty() {
                    return "null".to_string();
                }
                match self.port {
                    Some(port) => format!("{}://{}:{}", self.scheme, host_str, port),
                    None => format!("{}://{}", self.scheme, host_str),
                }
            }
            _ => "null".to_string(),
        }
    }

    fn to_value(&self) -> Value {
        let mut m = BTreeMap::new();
        let hostname = self
            .host
            .as_ref()
            .map(HostValue::serialize)
            .unwrap_or_default();
        let port_str = self.port.map(|p| p.to_string()).unwrap_or_default();
        let host = if self.host.is_none() {
            String::new()
        } else if port_str.is_empty() {
            hostname.clone()
        } else {
            format!("{hostname}:{port_str}")
        };
        let search = match &self.query {
            Some(q) if !q.is_empty() => format!("?{q}"),
            _ => String::new(),
        };
        let hash = match &self.fragment {
            Some(f) if !f.is_empty() => format!("#{f}"),
            _ => String::new(),
        };

        m.insert("href".into(), Value::Str(self.serialize()));
        m.insert("protocol".into(), Value::Str(format!("{}:", self.scheme)));
        m.insert("username".into(), Value::Str(self.username.clone()));
        m.insert("password".into(), Value::Str(self.password.clone()));
        m.insert("host".into(), Value::Str(host));
        m.insert("hostname".into(), Value::Str(hostname));
        m.insert("port".into(), Value::Str(port_str));
        m.insert("pathname".into(), Value::Str(self.serialize_path()));
        m.insert("search".into(), Value::Str(search));
        m.insert("hash".into(), Value::Str(hash));
        m.insert("origin".into(), Value::Str(self.serialize_origin()));
        Value::Map(m)
    }
}

fn parse_record(input: &str, base: Option<&str>) -> Option<UrlRecord> {
    let base_record = match base {
        Some(b) => Some(basic_url_parse(b, None, None, None)?),
        None => None,
    };
    basic_url_parse(input, base_record.as_ref(), None, None)
}

fn is_special_scheme(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "file" | "http" | "https" | "ws" | "wss")
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "ftp" => Some(21),
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Hostname,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

#[derive(Clone, Copy)]
enum PercentEncodeSet {
    C0Control,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    Userinfo,
}

fn needs_percent_encode(b: u8, set: PercentEncodeSet) -> bool {
    if b <= 0x1F || b > 0x7E {
        return true;
    }
    match set {
        PercentEncodeSet::C0Control => false,
        PercentEncodeSet::Fragment => matches!(b, b' ' | b'"' | b'<' | b'>' | b'`'),
        PercentEncodeSet::Query => matches!(b, b' ' | b'"' | b'#' | b'<' | b'>'),
        PercentEncodeSet::SpecialQuery => matches!(b, b' ' | b'"' | b'#' | b'\'' | b'<' | b'>'),
        PercentEncodeSet::Path => matches!(
            b,
            b' ' | b'"' | b'#' | b'<' | b'>' | b'?' | b'^' | b'`' | b'{' | b'}'
        ),
        PercentEncodeSet::Userinfo => matches!(
            b,
            b' ' | b'"'
                | b'#'
                | b'/'
                | b':'
                | b';'
                | b'<'
                | b'='
                | b'>'
                | b'?'
                | b'@'
                | b'['
                | b'\\'
                | b']'
                | b'^'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
        ),
    }
}

fn push_percent_encoded_byte(byte: u8, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0x0f) as usize] as char);
}

fn percent_encode_char(c: char, set: PercentEncodeSet, out: &mut String) {
    let mut buf = [0u8; 4];
    percent_encode_bytes(c.encode_utf8(&mut buf).as_bytes(), set, out);
}

fn percent_encode_bytes(bytes: &[u8], set: PercentEncodeSet, out: &mut String) {
    for &b in bytes {
        if needs_percent_encode(b, set) {
            push_percent_encoded_byte(b, out);
        } else {
            out.push(b as char);
        }
    }
}

fn encode_query(
    mut input: &str,
    encoding: &'static Encoding,
    set: PercentEncodeSet,
    out: &mut String,
) {
    if encoding == UTF_8 {
        percent_encode_bytes(input.as_bytes(), set, out);
        return;
    }
    let mut encoder = encoding.new_encoder();
    let mut buffer = [0u8; 512];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(input, &mut buffer, true);
        percent_encode_bytes(&buffer[..written], set, out);
        input = &input[read..];
        match result {
            EncoderResult::InputEmpty => break,
            EncoderResult::OutputFull => continue,
            EncoderResult::Unmappable(c) => {
                out.push_str("%26%23");
                out.push_str(&(c as u32).to_string());
                out.push_str("%3B");
            }
        }
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn percent_decode_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' && i + 2 < input.len() {
            if let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn is_forbidden_host_char(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t'
            | '\n'
            | '\r'
            | ' '
            | '#'
            | '/'
            | ':'
            | '<'
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '|'
    )
}

fn is_forbidden_domain_byte(b: u8) -> bool {
    b <= 0x20
        || b == 0x7F
        || matches!(
            b,
            b'#' | b'%'
                | b'/'
                | b':'
                | b'<'
                | b'>'
                | b'?'
                | b'@'
                | b'['
                | b'\\'
                | b']'
                | b'^'
                | b'|'
        )
}

fn parse_ipv4_number(mut input: &str) -> std::result::Result<Option<u32>, ()> {
    if input.is_empty() {
        return Err(());
    }
    let mut radix = 10u32;
    if input.len() >= 2 && (input.starts_with("0x") || input.starts_with("0X")) {
        input = &input[2..];
        radix = 16;
    } else if input.len() >= 2 && input.starts_with('0') {
        input = &input[1..];
        radix = 8;
    }
    if input.is_empty() {
        return Ok(Some(0));
    }
    let valid = match radix {
        8 => input.bytes().all(|b| (b'0'..=b'7').contains(&b)),
        10 => input.bytes().all(|b| b.is_ascii_digit()),
        16 => input.bytes().all(|b| b.is_ascii_hexdigit()),
        _ => false,
    };
    if !valid {
        return Err(());
    }
    match u32::from_str_radix(input, radix) {
        Ok(n) => Ok(Some(n)),
        Err(_) => Ok(None),
    }
}

fn ends_in_a_number(input: &str) -> bool {
    let mut parts = input.rsplit('.');
    let last = match parts.next() {
        Some("") => match parts.next() {
            Some(prev) => prev,
            None => return false,
        },
        Some(part) => part,
        None => return false,
    };
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    parse_ipv4_number(last).is_ok()
}

fn parse_ipv4(input: &str) -> Option<u32> {
    let mut parts: Vec<&str> = input.split('.').collect();
    if parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in parts {
        match parse_ipv4_number(part) {
            Ok(Some(n)) => numbers.push(n),
            Ok(None) | Err(()) => return None,
        }
    }
    let last = numbers.pop()?;
    if numbers.iter().any(|&n| n > 255) {
        return None;
    }
    if last > (u32::MAX >> (8 * numbers.len() as u32)) {
        return None;
    }
    let mut ipv4 = last;
    for (idx, n) in numbers.iter().enumerate() {
        ipv4 += n << (8 * (3 - idx as u32));
    }
    Some(ipv4)
}

fn parse_host(input: &str, is_opaque: bool) -> Option<HostValue> {
    if input.starts_with('[') {
        if !input.ends_with(']') {
            return None;
        }
        return match url::Host::parse(input) {
            Ok(url::Host::Ipv6(addr)) => Some(HostValue::Ipv6(addr)),
            _ => None,
        };
    }

    if is_opaque {
        if input.chars().any(is_forbidden_host_char) {
            return None;
        }
        if input.is_empty() {
            return Some(HostValue::Empty);
        }
        let mut encoded = String::with_capacity(input.len());
        for c in input.chars() {
            percent_encode_char(c, PercentEncodeSet::C0Control, &mut encoded);
        }
        return Some(HostValue::Opaque(encoded));
    }

    if input.is_empty() {
        return None;
    }

    let decoded = percent_decode_bytes(input.as_bytes());
    if decoded.iter().all(|&b| b < 0x80) {
        if decoded.iter().any(|&b| is_forbidden_domain_byte(b)) {
            return None;
        }
        let ascii_domain: String = decoded
            .into_iter()
            .map(|b| (b as char).to_ascii_lowercase())
            .collect();
        if ascii_domain.is_empty() {
            return None;
        }
        if ends_in_a_number(&ascii_domain) {
            parse_ipv4(&ascii_domain).map(HostValue::Ipv4)
        } else {
            Some(HostValue::Domain(ascii_domain))
        }
    } else {
        match url::Host::parse(input) {
            Ok(url::Host::Domain(d)) if !d.is_empty() => Some(HostValue::Domain(d)),
            Ok(url::Host::Ipv4(addr)) => Some(HostValue::Ipv4(u32::from(addr))),
            Ok(url::Host::Ipv6(addr)) => Some(HostValue::Ipv6(addr)),
            _ => None,
        }
    }
}

fn is_windows_drive_letter_chars(a: char, b: char) -> bool {
    a.is_ascii_alphabetic() && matches!(b, ':' | '|')
}

fn is_windows_drive_letter_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && matches!(bytes[1], b':' | b'|')
}

fn is_normalized_windows_drive_letter_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn starts_with_windows_drive_letter(slice: &[char]) -> bool {
    slice.len() >= 2
        && is_windows_drive_letter_chars(slice[0], slice[1])
        && (slice.len() == 2 || matches!(slice[2], '/' | '\\' | '?' | '#'))
}

fn is_single_dot_path_segment(s: &str) -> bool {
    s == "." || s.eq_ignore_ascii_case("%2e")
}

fn is_double_dot_path_segment(s: &str) -> bool {
    s == ".."
        || s.eq_ignore_ascii_case(".%2e")
        || s.eq_ignore_ascii_case("%2e.")
        || s.eq_ignore_ascii_case("%2e%2e")
}

fn shorten_path(url: &mut UrlRecord) {
    let is_file = url.scheme == "file";
    if let UrlPath::Segments(ref mut segs) = url.path {
        if is_file && segs.len() == 1 && is_normalized_windows_drive_letter_str(&segs[0]) {
            return;
        }
        segs.pop();
    }
}

fn basic_url_parse(
    raw_input: &str,
    base: Option<&UrlRecord>,
    url_in: Option<UrlRecord>,
    state_override: Option<State>,
) -> Option<UrlRecord> {
    parse_with_encoding(raw_input, base, url_in, state_override, UTF_8)
}

fn parse_with_encoding(
    raw_input: &str,
    base: Option<&UrlRecord>,
    url_in: Option<UrlRecord>,
    state_override: Option<State>,
    query_encoding: &'static Encoding,
) -> Option<UrlRecord> {
    let (mut url, trimmed) = match url_in {
        Some(u) => (u, raw_input),
        None => (
            UrlRecord::new_empty(),
            raw_input.trim_matches(|c: char| c <= '\x20'),
        ),
    };

    let chars: Vec<char> = trimmed
        .chars()
        .filter(|&c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();

    let mut state = state_override.unwrap_or(State::SchemeStart);
    let mut buffer = String::new();
    let mut at_sign_seen = false;
    let mut inside_brackets = false;
    let mut password_token_seen = false;
    let mut pointer: isize = 0;

    while pointer <= chars.len() as isize {
        let idx = pointer as usize;
        let c = chars.get(idx).copied();
        let from_pointer = if idx < chars.len() {
            &chars[idx..]
        } else {
            &[]
        };
        let after_pointer = if idx + 1 < chars.len() {
            &chars[idx + 1..]
        } else {
            &[]
        };

        match state {
            State::SchemeStart => {
                if let Some(ch) = c {
                    if ch.is_ascii_alphabetic() {
                        buffer.push(ch.to_ascii_lowercase());
                        state = State::Scheme;
                    } else if state_override.is_none() {
                        state = State::NoScheme;
                        pointer -= 1;
                    } else {
                        return None;
                    }
                } else if state_override.is_none() {
                    state = State::NoScheme;
                    pointer -= 1;
                } else {
                    return None;
                }
            }
            State::Scheme => {
                if let Some(ch) = c {
                    if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.') {
                        buffer.push(ch.to_ascii_lowercase());
                    } else if ch == ':' {
                        if state_override.is_some() {
                            if url.is_special() && !is_special_scheme(&buffer) {
                                return Some(url);
                            }
                            if !url.is_special() && is_special_scheme(&buffer) {
                                return Some(url);
                            }
                            if (url.includes_credentials() || url.port.is_some())
                                && buffer == "file"
                            {
                                return Some(url);
                            }
                            if url.scheme == "file"
                                && matches!(url.host, None | Some(HostValue::Empty))
                            {
                                return Some(url);
                            }
                        }
                        url.scheme = std::mem::take(&mut buffer);
                        if state_override.is_some() {
                            if url.port.is_some() && url.port == default_port(&url.scheme) {
                                url.port = None;
                            }
                            return Some(url);
                        }
                        if url.scheme == "file" {
                            state = State::File;
                        } else if url.is_special() && base.is_some_and(|b| b.scheme == url.scheme) {
                            state = State::SpecialRelativeOrAuthority;
                        } else if url.is_special() {
                            state = State::SpecialAuthoritySlashes;
                        } else if after_pointer.first() == Some(&'/') {
                            state = State::PathOrAuthority;
                            pointer += 1;
                        } else {
                            url.path = UrlPath::Opaque(String::new());
                            state = State::OpaquePath;
                        }
                    } else if state_override.is_none() {
                        buffer.clear();
                        state = State::NoScheme;
                        pointer = -1;
                    } else {
                        return None;
                    }
                } else if state_override.is_none() {
                    buffer.clear();
                    state = State::NoScheme;
                    pointer = -1;
                } else {
                    return None;
                }
            }
            State::NoScheme => {
                let Some(b) = base else {
                    return None;
                };
                if b.has_opaque_path() && c != Some('#') {
                    return None;
                } else if b.has_opaque_path() && c == Some('#') {
                    url.scheme = b.scheme.clone();
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    url.fragment = Some(String::new());
                    state = State::Fragment;
                } else if b.scheme != "file" {
                    state = State::Relative;
                    pointer -= 1;
                } else {
                    state = State::File;
                    pointer -= 1;
                }
            }
            State::SpecialRelativeOrAuthority => {
                if c == Some('/') && after_pointer.first() == Some(&'/') {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    pointer += 1;
                } else {
                    state = State::Relative;
                    pointer -= 1;
                }
            }
            State::PathOrAuthority => {
                if c == Some('/') {
                    state = State::Authority;
                } else {
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::Relative => {
                let Some(b) = base else {
                    return None;
                };
                url.scheme = b.scheme.clone();
                if c == Some('/') || (url.is_special() && c == Some('\\')) {
                    state = State::RelativeSlash;
                } else {
                    url.username = b.username.clone();
                    url.password = b.password.clone();
                    url.host = b.host.clone();
                    url.port = b.port;
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    if c == Some('?') {
                        url.query = Some(String::new());
                        state = State::Query;
                    } else if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        url.query = None;
                        shorten_path(&mut url);
                        state = State::Path;
                        pointer -= 1;
                    }
                }
            }
            State::RelativeSlash => {
                let Some(b) = base else {
                    return None;
                };
                if url.is_special() && matches!(c, Some('/') | Some('\\')) {
                    state = State::SpecialAuthorityIgnoreSlashes;
                } else if c == Some('/') {
                    state = State::Authority;
                } else {
                    url.username = b.username.clone();
                    url.password = b.password.clone();
                    url.host = b.host.clone();
                    url.port = b.port;
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::SpecialAuthoritySlashes => {
                if c == Some('/') && after_pointer.first() == Some(&'/') {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    pointer += 1;
                } else {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    pointer -= 1;
                }
            }
            State::SpecialAuthorityIgnoreSlashes => {
                if !matches!(c, Some('/') | Some('\\')) {
                    state = State::Authority;
                    pointer -= 1;
                }
            }
            State::Authority => {
                if c == Some('@') {
                    if at_sign_seen {
                        buffer.insert_str(0, "%40");
                    }
                    at_sign_seen = true;
                    for cp in buffer.chars() {
                        if cp == ':' && !password_token_seen {
                            password_token_seen = true;
                            continue;
                        }
                        if password_token_seen {
                            percent_encode_char(cp, PercentEncodeSet::Userinfo, &mut url.password);
                        } else {
                            percent_encode_char(cp, PercentEncodeSet::Userinfo, &mut url.username);
                        }
                    }
                    buffer.clear();
                } else if c.is_none()
                    || matches!(c, Some('/') | Some('?') | Some('#'))
                    || (url.is_special() && c == Some('\\'))
                {
                    if at_sign_seen && buffer.is_empty() {
                        return None;
                    }
                    pointer -= (buffer.chars().count() as isize) + 1;
                    buffer.clear();
                    state = State::Host;
                } else if let Some(ch) = c {
                    buffer.push(ch);
                }
            }
            State::Host | State::Hostname => {
                if state_override.is_some() && url.scheme == "file" {
                    pointer -= 1;
                    state = State::FileHost;
                } else if c == Some(':') && !inside_brackets {
                    if buffer.is_empty() {
                        return None;
                    }
                    if state_override == Some(State::Hostname) {
                        return None;
                    }
                    let host = parse_host(&buffer, !url.is_special())?;
                    url.host = Some(host);
                    buffer.clear();
                    state = State::Port;
                } else if c.is_none()
                    || matches!(c, Some('/') | Some('?') | Some('#'))
                    || (url.is_special() && c == Some('\\'))
                {
                    pointer -= 1;
                    if url.is_special() && buffer.is_empty() {
                        return None;
                    }
                    if state_override.is_some()
                        && buffer.is_empty()
                        && (url.includes_credentials() || url.port.is_some())
                    {
                        return None;
                    }
                    let host = parse_host(&buffer, !url.is_special())?;
                    url.host = Some(host);
                    buffer.clear();
                    state = State::PathStart;
                    if state_override.is_some() {
                        return Some(url);
                    }
                } else {
                    if c == Some('[') {
                        inside_brackets = true;
                    } else if c == Some(']') {
                        inside_brackets = false;
                    }
                    if let Some(ch) = c {
                        buffer.push(ch);
                    }
                }
            }
            State::Port => {
                if let Some(ch) = c {
                    if ch.is_ascii_digit() {
                        buffer.push(ch);
                        pointer += 1;
                        continue;
                    }
                }
                if c.is_none()
                    || matches!(c, Some('/') | Some('?') | Some('#'))
                    || (url.is_special() && c == Some('\\'))
                    || state_override.is_some()
                {
                    if !buffer.is_empty() {
                        let Ok(port) = buffer.parse::<u16>() else {
                            // The host setter already committed a valid hostname
                            // before entering the port state. Only the port fails.
                            return (state_override == Some(State::Host)).then_some(url);
                        };
                        url.port = if default_port(&url.scheme) == Some(port) {
                            None
                        } else {
                            Some(port)
                        };
                        buffer.clear();
                        if state_override.is_some() {
                            return Some(url);
                        }
                    }
                    if state_override.is_some() {
                        return Some(url);
                    }
                    state = State::PathStart;
                    pointer -= 1;
                } else {
                    return None;
                }
            }
            State::File => {
                url.scheme = "file".to_string();
                url.host = Some(HostValue::Empty);
                if matches!(c, Some('/') | Some('\\')) {
                    state = State::FileSlash;
                } else if let Some(b) = base.filter(|b| b.scheme == "file") {
                    url.host = b.host.clone();
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    if c == Some('?') {
                        url.query = Some(String::new());
                        state = State::Query;
                    } else if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        url.query = None;
                        if !starts_with_windows_drive_letter(from_pointer) {
                            shorten_path(&mut url);
                        } else {
                            url.path = UrlPath::Segments(Vec::new());
                        }
                        state = State::Path;
                        pointer -= 1;
                    }
                } else {
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::FileSlash => {
                if matches!(c, Some('/') | Some('\\')) {
                    state = State::FileHost;
                } else {
                    if let Some(b) = base.filter(|b| b.scheme == "file") {
                        url.host = b.host.clone();
                        if !starts_with_windows_drive_letter(from_pointer) {
                            if let UrlPath::Segments(ref bsegs) = b.path {
                                if let Some(first) = bsegs.first() {
                                    if is_normalized_windows_drive_letter_str(first) {
                                        url.push_path_segment(first.clone());
                                    }
                                }
                            }
                        }
                    }
                    state = State::Path;
                    pointer -= 1;
                }
            }
            State::FileHost => {
                if c.is_none() || matches!(c, Some('/') | Some('\\') | Some('?') | Some('#')) {
                    pointer -= 1;
                    if state_override.is_none() && is_windows_drive_letter_str(&buffer) {
                        state = State::Path;
                    } else if buffer.is_empty() {
                        url.host = Some(HostValue::Empty);
                        if state_override.is_some() {
                            return Some(url);
                        }
                        state = State::PathStart;
                    } else {
                        let mut host = parse_host(&buffer, false)?;
                        if matches!(&host, HostValue::Domain(d) if d == "localhost") {
                            host = HostValue::Empty;
                        }
                        url.host = Some(host);
                        if state_override.is_some() {
                            return Some(url);
                        }
                        buffer.clear();
                        state = State::PathStart;
                    }
                } else if let Some(ch) = c {
                    buffer.push(ch);
                }
            }
            State::PathStart => {
                if url.is_special() {
                    state = State::Path;
                    if !matches!(c, Some('/') | Some('\\')) {
                        pointer -= 1;
                    }
                } else if state_override.is_none() && c == Some('?') {
                    url.query = Some(String::new());
                    state = State::Query;
                } else if state_override.is_none() && c == Some('#') {
                    url.fragment = Some(String::new());
                    state = State::Fragment;
                } else if c.is_some() {
                    state = State::Path;
                    if c != Some('/') {
                        pointer -= 1;
                    }
                } else if state_override.is_some() && url.host.is_none() {
                    url.push_path_segment(String::new());
                }
            }
            State::Path => {
                if c.is_none()
                    || c == Some('/')
                    || (url.is_special() && c == Some('\\'))
                    || (state_override.is_none() && matches!(c, Some('?') | Some('#')))
                {
                    let is_slash = c == Some('/') || (url.is_special() && c == Some('\\'));
                    if is_double_dot_path_segment(&buffer) {
                        shorten_path(&mut url);
                        if !is_slash {
                            url.push_path_segment(String::new());
                        }
                    } else if is_single_dot_path_segment(&buffer) && !is_slash {
                        url.push_path_segment(String::new());
                    } else if !is_single_dot_path_segment(&buffer) {
                        if url.scheme == "file"
                            && url.path_segments_is_empty()
                            && is_windows_drive_letter_str(&buffer)
                        {
                            let drive = buffer.as_bytes()[0] as char;
                            buffer.clear();
                            buffer.push(drive);
                            buffer.push(':');
                        }
                        url.push_path_segment(std::mem::take(&mut buffer));
                    }
                    buffer.clear();
                    if state_override.is_none() && c == Some('?') {
                        url.query = Some(String::new());
                        state = State::Query;
                    } else if state_override.is_none() && c == Some('#') {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                } else if let Some(ch) = c {
                    percent_encode_char(ch, PercentEncodeSet::Path, &mut buffer);
                }
            }
            State::OpaquePath => {
                if c == Some('?') {
                    url.query = Some(String::new());
                    state = State::Query;
                } else if c == Some('#') {
                    url.fragment = Some(String::new());
                    state = State::Fragment;
                } else if c == Some(' ') {
                    if let UrlPath::Opaque(ref mut p) = url.path {
                        if matches!(after_pointer.first(), Some(&'?') | Some(&'#')) {
                            p.push_str("%20");
                        } else {
                            p.push(' ');
                        }
                    }
                } else if let Some(ch) = c {
                    if let UrlPath::Opaque(ref mut p) = url.path {
                        percent_encode_char(ch, PercentEncodeSet::C0Control, p);
                    }
                }
            }
            State::Query => {
                if (state_override.is_none() && c == Some('#')) || c.is_none() {
                    let set = if url.is_special() {
                        PercentEncodeSet::SpecialQuery
                    } else {
                        PercentEncodeSet::Query
                    };
                    let encoding =
                        if url.is_special() && !matches!(url.scheme.as_str(), "ws" | "wss") {
                            query_encoding
                        } else {
                            UTF_8
                        };
                    let q = url.query.get_or_insert_with(String::new);
                    encode_query(&buffer, encoding, set, q);
                    buffer.clear();
                    if c == Some('#') && state_override.is_none() {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                } else if let Some(ch) = c {
                    buffer.push(ch);
                }
            }
            State::Fragment => {
                if let Some(ch) = c {
                    let f = url.fragment.get_or_insert_with(String::new);
                    percent_encode_char(ch, PercentEncodeSet::Fragment, f);
                }
            }
        }

        pointer += 1;
    }

    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field<'a>(v: &'a Value, key: &str) -> &'a str {
        let Value::Map(m) = v else {
            panic!("expected Value::Map, got {v:?}");
        };
        m.get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("missing string key '{key}' in {m:?}"))
    }

    #[test]
    fn html_query_encoding_never_changes_the_fragment_or_url_constructor() {
        let url = "https://example.org/?a=†&b=x#†";
        let big5 = parse_document_url(url, None, "big5");
        assert_eq!(field(&big5, "search"), "?a=%26%238224%3B&b=x");
        assert_eq!(field(&big5, "hash"), "#%E2%80%A0");
        assert_eq!(
            field(&parse_document_url(url, None, "windows-1252"), "search"),
            "?a=%86&b=x"
        );
        assert_eq!(field(&parse_url(url, None), "search"), "?a=%E2%80%A0&b=x");
    }

    #[test]
    fn file_drive_letters_and_slash_normalization() {
        let parsed = parse_url("file:///w|/m", None);
        assert_eq!(field(&parsed, "href"), "file:///w:/m");
        assert_eq!(field(&parsed, "pathname"), "/w:/m");
        assert_eq!(field(&parsed, "origin"), "null");

        let keep_pipe = parse_url("file:///w|m", None);
        assert_eq!(field(&keep_pipe, "href"), "file:///w|m");

        let bare_drive = parse_url("file:C|/m/", None);
        assert_eq!(field(&bare_drive, "href"), "file:///C:/m/");

        let host_drive = parse_url("file://C|/", None);
        assert_eq!(field(&host_drive, "href"), "file:///C:/");
        assert_eq!(field(&host_drive, "host"), "");

        let rel_drive = parse_url("C|/", Some("file://host/dir/file"));
        assert_eq!(field(&rel_drive, "href"), "file://host/C:/");
        assert_eq!(field(&rel_drive, "host"), "host");

        let rel_slash_preserves_drive = parse_url("/", Some("file://h/C:/a/b"));
        assert_eq!(field(&rel_slash_preserves_drive, "href"), "file://h/C:/");

        let dotdot_keeps_drive = parse_url("..", Some("file://x/C:/"));
        assert_eq!(field(&dotdot_keeps_drive, "href"), "file://x/C:/");

        let non_file_dotdot = parse_url("..", Some("abc://x/y/z/C:/"));
        assert_eq!(field(&non_file_dotdot, "href"), "abc://x/y/z/");

        let multi_slash = parse_url("file://localhost//a//../..//foo", None);
        assert_eq!(field(&multi_slash, "href"), "file://///foo");
        assert_eq!(field(&multi_slash, "pathname"), "///foo");

        let dot_slash_file = parse_url("file:/.//p", None);
        assert_eq!(field(&dot_slash_file, "href"), "file:////p");
        assert_eq!(field(&dot_slash_file, "pathname"), "//p");
    }

    #[test]
    fn special_relative_and_opaque_path_standard_rules() {
        let triple = parse_url("///test", Some("http://example.org/"));
        assert_eq!(field(&triple, "href"), "http://test/");
        assert_eq!(field(&triple, "host"), "test");

        let non_special_slash = parse_url("\\a", Some("foo://foo/a"));
        assert_eq!(field(&non_special_slash, "href"), "foo://foo/\\a");

        let opaque_space = parse_url("non-special:opaque  ?hi", None);
        assert_eq!(field(&opaque_space, "href"), "non-special:opaque %20?hi");
        assert_eq!(field(&opaque_space, "pathname"), "opaque %20");

        let opaque_tabs = parse_url("non-special:opaque \t\t  \t#hi", None);
        assert_eq!(field(&opaque_tabs, "href"), "non-special:opaque  %20#hi");

        let cleared_hash = set_url_part("data:space    #fragment", "hash", "").unwrap();
        assert_eq!(field(&cleared_hash, "href"), "data:space   %20");
        assert_eq!(field(&cleared_hash, "pathname"), "space   %20");

        let cleared_search = set_url_part("data:space ?query", "search", "").unwrap();
        assert_eq!(field(&cleared_search, "href"), "data:space%20");
    }

    #[test]
    fn idna_ascii_fast_path_and_non_ascii_uts46() {
        let ascii_xn = parse_url("http://a.b.c.XN--pokxncvks", None);
        assert_eq!(field(&ascii_xn, "href"), "http://a.b.c.xn--pokxncvks/");
        assert_eq!(field(&ascii_xn, "origin"), "http://a.b.c.xn--pokxncvks");

        let ascii_c1 = parse_url("https://xn--ab-j1t/x", None);
        assert_eq!(field(&ascii_c1, "hostname"), "xn--ab-j1t");

        let bare_xn = parse_url("https://xn--/", None);
        assert_eq!(field(&bare_xn, "hostname"), "xn--");

        let unicode_host = parse_url("https://Bücher.de/path", None);
        assert_eq!(field(&unicode_host, "hostname"), "xn--bcher-kva.de");

        let ignored_cp = parse_url("https://a%C2%ADb/", None);
        assert_eq!(field(&ignored_cp, "hostname"), "ab");

        // Mixed invalid punycode + non-ASCII must still fail UTS #46.
        assert_eq!(parse_url("https://xn--a.ß/x", None), Value::Null);
        // Forbidden domain code points must always fail, even in ASCII fast path.
        assert_eq!(
            parse_url("https://xn---%-u4o.xn--gff52t/x", None),
            Value::Null
        );
        assert_eq!(parse_url("https://\x1flookout.net/x", None), Value::Null);
        assert_eq!(parse_url("https://a%25b.com/", None), Value::Null);
        assert_eq!(parse_url("file://example:1/", None), Value::Null);
    }

    #[test]
    fn setter_normalization_and_stripping() {
        let empty_non_special = set_url_part("sc://x/", "host", "\t").unwrap();
        assert_eq!(field(&empty_non_special, "href"), "sc:///");
        assert_eq!(field(&empty_non_special, "host"), "");

        let host_tab = set_url_part("https://host:8000/path", "host", "\ttest").unwrap();
        assert_eq!(field(&host_tab, "host"), "test:8000");

        let host_c0_rejected = set_url_part("https://host:8000/path", "host", "\x1ftest").unwrap();
        assert_eq!(field(&host_c0_rejected, "host"), "host:8000");

        let opaque_c0_encoded = set_url_part("wpt++://host:8000/path", "host", "\x1ftest").unwrap();
        assert_eq!(field(&opaque_c0_encoded, "host"), "%1Ftest:8000");

        let user_keeps_tab = set_url_part("https://host/", "username", "\ttest").unwrap();
        assert_eq!(field(&user_keeps_tab, "username"), "%09test");

        let port_ws_only = set_url_part("https://domain.com:3000/", "port", "\n\n\t\t").unwrap();
        assert_eq!(field(&port_ws_only, "port"), "3000");

        let port_prefix = set_url_part("https://domain.com:3000/", "port", "4wpt").unwrap();
        assert_eq!(field(&port_prefix, "port"), "4");

        let non_spec_host = set_url_part("non-spec:/.//p", "hostname", "h").unwrap();
        assert_eq!(field(&non_spec_host, "href"), "non-spec://h//p");
        assert_eq!(field(&non_spec_host, "pathname"), "//p");

        let non_spec_empty_host = set_url_part("non-spec:/.//p", "hostname", "").unwrap();
        assert_eq!(field(&non_spec_empty_host, "href"), "non-spec:////p");

        let file_localhost = set_url_part("file://y/", "host", "loc%41lhost").unwrap();
        assert_eq!(field(&file_localhost, "href"), "file:///");

        let proto_default_port = set_url_part("http://foo.com:443/", "protocol", "https").unwrap();
        assert_eq!(field(&proto_default_port, "href"), "https://foo.com/");
        assert_eq!(field(&proto_default_port, "port"), "");
    }

    #[test]
    fn origin_and_auth_separation() {
        let authed = parse_url("https://alice:secret@example.com:8443/p", None);
        assert_eq!(field(&authed, "origin"), "https://example.com:8443");
        assert_eq!(field(&authed, "username"), "alice");
        assert_eq!(field(&authed, "password"), "secret");

        let blob_https = parse_url("blob:https://alice:pw@example.com:443/id-1", None);
        assert_eq!(field(&blob_https, "origin"), "https://example.com");

        let blob_ftp = parse_url("blob:ftp://example.com/id-1", None);
        assert_eq!(field(&blob_ftp, "origin"), "null");

        let resolved = resolve_url_href("../v2", Some("https://user:pw@example.com/v1/a"));
        assert_eq!(
            resolved,
            Value::Str("https://user:pw@example.com/v2".into())
        );
    }
}
