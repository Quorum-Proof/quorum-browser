use crate::guard::normalize_host;
use crate::Cookie;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

const MAX_TOTAL_COOKIES: usize = 3_000;
const MAX_COOKIES_PER_DOMAIN: usize = 180;
const MAX_COOKIE_NAME_VAL_BYTES: usize = 4_096;
const MAX_ATTR_VALUE_BYTES: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

impl SameSite {
    pub fn as_str(self) -> &'static str {
        match self {
            SameSite::Strict => "Strict",
            SameSite::Lax => "Lax",
            SameSite::None => "None",
        }
    }

    pub fn parse_attr(val: &str) -> Self {
        if val.eq_ignore_ascii_case("strict") {
            SameSite::Strict
        } else if val.eq_ignore_ascii_case("none") {
            SameSite::None
        } else {
            SameSite::Lax
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SameSiteContext {
    pub is_same_site: bool,
    pub is_top_level_navigation: bool,
    pub is_safe_method: bool,
}

impl SameSiteContext {
    pub fn same_site() -> Self {
        Self {
            is_same_site: true,
            is_top_level_navigation: true,
            is_safe_method: true,
        }
    }
}

#[derive(Debug, Clone)]
struct StoredCookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    expires: Option<i64>,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
    host_only: bool,
    creation_seq: u64,
    last_access_seq: u64,
}

impl StoredCookie {
    fn to_public(&self) -> Cookie {
        Cookie {
            name: self.name.clone(),
            value: self.value.clone(),
            domain: self.domain.clone(),
            path: self.path.clone(),
            expires: self.expires,
            secure: self.secure,
            http_only: self.http_only,
            same_site: self.same_site.as_str().to_string(),
        }
    }

    fn is_expired(&self, now: i64) -> bool {
        self.expires.is_some_and(|exp| exp <= now)
    }
}

#[derive(Default)]
struct JarState {
    cookies: Vec<StoredCookie>,
    seq: u64,
}

pub struct CookieJar {
    inner: Mutex<JarState>,
}

impl Default for CookieJar {
    fn default() -> Self {
        Self::new()
    }
}

impl CookieJar {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(JarState::default()),
        }
    }

    pub fn store_from_http(&self, url: &Url, header_val: &str) {
        self.store_cookie_at(url, header_val, true, now_unix_secs());
    }

    pub fn store_from_script(&self, url: &Url, header_val: &str) {
        self.store_cookie_at(url, header_val, false, now_unix_secs());
    }

    pub fn cookie_header_for_request(&self, url: &Url, ctx: SameSiteContext) -> Option<String> {
        let pairs = self.matching_cookies_at(url, true, ctx, now_unix_secs());
        if pairs.is_empty() {
            None
        } else {
            Some(pairs.join("; "))
        }
    }

    pub fn cookies_for_script(&self, url_str: &str) -> String {
        let Ok(url) = Url::parse(url_str) else {
            return String::new();
        };
        if !matches!(url.scheme(), "http" | "https") {
            return String::new();
        }
        let pairs = self.matching_cookies_at(
            &url,
            false,
            SameSiteContext::same_site(),
            now_unix_secs(),
        );
        pairs.join("; ")
    }

    pub fn snapshot(&self) -> Vec<Cookie> {
        let now = now_unix_secs();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cookies.retain(|c| !c.is_expired(now));
        guard.cookies.iter().map(StoredCookie::to_public).collect()
    }

    pub fn replace_all(&self, cookies: Vec<Cookie>) {
        let now = now_unix_secs();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cookies.clear();
        for c in cookies {
            if c.expires.is_some_and(|exp| exp <= now) {
                continue;
            }
            let raw_domain = c.domain.trim();
            if raw_domain.is_empty() {
                continue;
            }
            let explicit_dot = raw_domain.starts_with('.');
            let domain = normalize_host(raw_domain.trim_start_matches('.'));
            if domain.is_empty() {
                continue;
            }
            let is_ip = domain.parse::<IpAddr>().is_ok();
            let host_only = if is_ip || is_public_suffix(&domain) {
                if explicit_dot && !is_ip {
                    continue;
                }
                true
            } else {
                false
            };
            let path = if c.path.starts_with('/') {
                c.path
            } else {
                "/".to_string()
            };
            let same_site = if c.same_site.is_empty() {
                SameSite::Lax
            } else {
                SameSite::parse_attr(&c.same_site)
            };
            if same_site == SameSite::None && !c.secure {
                continue;
            }
            guard.seq += 1;
            let seq = guard.seq;
            guard.cookies.retain(|existing| {
                !(existing.name == c.name && existing.domain == domain && existing.path == path)
            });
            guard.cookies.push(StoredCookie {
                name: c.name,
                value: c.value,
                domain,
                path,
                expires: c.expires,
                secure: c.secure,
                http_only: c.http_only,
                same_site,
                host_only,
                creation_seq: seq,
                last_access_seq: seq,
            });
        }
        enforce_limits(&mut guard.cookies, now);
    }

    /// The whole jar for the driving client, HttpOnly cookies included. Domain cookies get a leading dot.
    pub fn snapshot_browser(&self) -> Vec<anvil_types::BrowserCookie> {
        let now = now_unix_secs();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cookies.retain(|c| !c.is_expired(now));
        guard.cookies.iter().map(|c| anvil_types::BrowserCookie {
            name: c.name.clone(),
            value: c.value.clone(),
            domain: if c.host_only { c.domain.clone() } else { format!(".{}", c.domain) },
            path: c.path.clone(),
            expires: c.expires,
            http_only: c.http_only,
            secure: c.secure,
            same_site: c.same_site.as_str().to_string(),
        }).collect()
    }

    /// Replaces the jar. A domain without a leading dot makes a host-only cookie, as in Chrome.
    pub fn replace_browser(&self, cookies: Vec<anvil_types::BrowserCookie>) {
        let host_only: Vec<(String, String, String)> = cookies.iter()
            .filter(|c| !c.domain.trim().starts_with('.'))
            .map(|c| (c.name.clone(), normalize_host(c.domain.trim()), c.path.clone()))
            .collect();
        self.replace_all(cookies.into_iter().map(|c| Cookie {
            name: c.name, value: c.value, domain: c.domain, path: c.path, expires: c.expires,
            secure: c.secure, http_only: c.http_only, same_site: c.same_site,
        }).collect());
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for c in guard.cookies.iter_mut() {
            if host_only.iter().any(|(n, d, p)| *n == c.name && *d == c.domain && (*p == c.path || !p.starts_with('/'))) {
                c.host_only = true;
            }
        }
    }

    pub(crate) fn store_cookie_at(&self, url: &Url, header_val: &str, from_http: bool, now: i64) {
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let Some(raw_host) = url.host_str() else {
            return;
        };
        let req_host = normalize_host(raw_host);
        if req_host.is_empty() {
            return;
        }
        let is_secure_origin = url.scheme() == "https";

        let Some(parsed) = parse_set_cookie(header_val, now) else {
            return;
        };

        // RFC 6265bis §5.7 step 11: Secure cookies require a secure origin.
        if parsed.secure && !is_secure_origin {
            return;
        }

        // RFC 6265bis §5.7 step 12: Non-HTTP APIs (document.cookie) cannot set HttpOnly cookies.
        if parsed.http_only && !from_http {
            return;
        }

        // RFC 6265bis §5.7 step 15: SameSite=None requires Secure.
        if parsed.same_site == SameSite::None && !parsed.secure {
            return;
        }

        // Domain attribute & public suffix validation (RFC 6265bis §5.7 steps 5-6).
        let (domain, host_only, had_domain_attr) = match parsed.domain_attr {
            Some(dom) if !dom.is_empty() => {
                if is_public_suffix(&dom) {
                    if dom == req_host {
                        (req_host.clone(), true, true)
                    } else {
                        return;
                    }
                } else if domain_matches(&req_host, &dom) {
                    let is_ip = req_host.parse::<IpAddr>().is_ok();
                    (dom, is_ip, true)
                } else {
                    return;
                }
            }
            _ => (req_host.clone(), true, false),
        };

        let path = parsed
            .path_attr
            .unwrap_or_else(|| default_cookie_path(url.path()));

        // Cookie prefix rules (RFC 6265bis §5.7 steps 13-14, ASCII case-insensitive).
        let lower_name = parsed.name.to_ascii_lowercase();
        if lower_name.starts_with("__secure-") {
            if !parsed.secure || !is_secure_origin {
                return;
            }
        } else if lower_name.starts_with("__host-")
            && (!parsed.secure || !is_secure_origin || had_domain_attr || path != "/")
        {
            return;
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cookies.retain(|c| !c.is_expired(now));

        let existing_idx = guard
            .cookies
            .iter()
            .position(|c| c.name == parsed.name && c.domain == domain && c.path == path);

        // Non-HTTP APIs cannot overwrite an existing HttpOnly cookie.
        if let Some(idx) = existing_idx {
            if !from_http && guard.cookies[idx].http_only {
                return;
            }
        }

        // Non-secure origins cannot overwrite an existing Secure cookie (RFC 6265bis §5.7).
        if !is_secure_origin {
            if let Some(idx) = existing_idx {
                if guard.cookies[idx].secure {
                    return;
                }
            }
        }

        // If expired (e.g. Max-Age=0 or past Expires), delete existing and stop.
        if parsed.expires.is_some_and(|exp| exp <= now) {
            if let Some(idx) = existing_idx {
                guard.cookies.remove(idx);
            }
            return;
        }

        guard.seq += 1;
        let seq = guard.seq;
        let creation_seq = if let Some(idx) = existing_idx {
            let old = guard.cookies.remove(idx);
            old.creation_seq
        } else {
            seq
        };

        guard.cookies.push(StoredCookie {
            name: parsed.name,
            value: parsed.value,
            domain,
            path,
            expires: parsed.expires,
            secure: parsed.secure,
            http_only: parsed.http_only,
            same_site: parsed.same_site,
            host_only,
            creation_seq,
            last_access_seq: seq,
        });

        enforce_limits(&mut guard.cookies, now);
    }

    fn matching_cookies_at(
        &self,
        url: &Url,
        for_http: bool,
        ctx: SameSiteContext,
        now: i64,
    ) -> Vec<String> {
        let Some(raw_host) = url.host_str() else {
            return Vec::new();
        };
        let req_host = normalize_host(raw_host);
        let req_path = url.path();
        let is_secure = url.scheme() == "https";

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cookies.retain(|c| !c.is_expired(now));
        guard.seq += 1;
        let access_seq = guard.seq;

        let mut matched_indices: Vec<usize> = Vec::new();
        for (idx, c) in guard.cookies.iter().enumerate() {
            if c.secure && !is_secure {
                continue;
            }
            if c.http_only && !for_http {
                continue;
            }
            let dom_ok = if c.host_only {
                req_host == c.domain
            } else {
                domain_matches(&req_host, &c.domain)
            };
            if !dom_ok || !path_matches(req_path, &c.path) {
                continue;
            }
            if for_http && !ctx.is_same_site {
                match c.same_site {
                    SameSite::Strict => continue,
                    SameSite::Lax => {
                        if !(ctx.is_top_level_navigation && ctx.is_safe_method) {
                            continue;
                        }
                    }
                    SameSite::None => {}
                }
            }
            matched_indices.push(idx);
        }

        // RFC 6265bis §5.8.3 sort order: longer path first, then earlier creation time.
        matched_indices.sort_by(|&a, &b| {
            let ca = &guard.cookies[a];
            let cb = &guard.cookies[b];
            cb.path
                .len()
                .cmp(&ca.path.len())
                .then_with(|| ca.creation_seq.cmp(&cb.creation_seq))
        });

        let mut out = Vec::with_capacity(matched_indices.len());
        for idx in matched_indices {
            let c = &mut guard.cookies[idx];
            c.last_access_seq = access_seq;
            if c.name.is_empty() {
                out.push(c.value.clone());
            } else {
                out.push(format!("{}={}", c.name, c.value));
            }
        }
        out
    }
}

struct ParsedSetCookie {
    name: String,
    value: String,
    expires: Option<i64>,
    domain_attr: Option<String>,
    path_attr: Option<String>,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
}

fn contains_ctl(s: &str) -> bool {
    s.bytes()
        .any(|b| (b <= 0x1f && b != b'\t') || b == 0x7f)
}

fn parse_set_cookie(raw: &str, now: i64) -> Option<ParsedSetCookie> {
    if contains_ctl(raw) {
        return None;
    }

    let (pair, rest) = match raw.split_once(';') {
        Some((p, r)) => (p, Some(r)),
        None => (raw, None),
    };

    let (name, value) = match pair.split_once('=') {
        Some((n, v)) => (
            n.trim_matches(|c| c == ' ' || c == '\t'),
            v.trim_matches(|c| c == ' ' || c == '\t'),
        ),
        None => ("", pair.trim_matches(|c| c == ' ' || c == '\t')),
    };

    if name.is_empty() && value.is_empty() {
        return None;
    }
    if name.is_empty() {
        let low_val = value.to_ascii_lowercase();
        if low_val.starts_with("__secure-") || low_val.starts_with("__host-") || value.contains('=')
        {
            return None;
        }
    }
    if name.len().saturating_add(value.len()) > MAX_COOKIE_NAME_VAL_BYTES {
        return None;
    }

    let mut expires_attr: Option<i64> = None;
    let mut max_age_attr: Option<i64> = None;
    let mut domain_attr: Option<String> = None;
    let mut path_attr: Option<String> = None;
    let mut secure = false;
    let mut http_only = false;
    let mut same_site = SameSite::Lax;

    if let Some(attrs) = rest {
        for attr in attrs.split(';') {
            let attr = attr.trim_matches(|c| c == ' ' || c == '\t');
            if attr.is_empty() {
                continue;
            }
            let (k, v) = match attr.split_once('=') {
                Some((k, v)) => (
                    k.trim_matches(|c| c == ' ' || c == '\t'),
                    v.trim_matches(|c| c == ' ' || c == '\t'),
                ),
                None => (attr, ""),
            };
            if v.len() > MAX_ATTR_VALUE_BYTES {
                continue;
            }
            if k.eq_ignore_ascii_case("expires") {
                if let Some(ts) = parse_cookie_date(v) {
                    expires_attr = Some(ts);
                }
            } else if k.eq_ignore_ascii_case("max-age") {
                if let Some(delta) = parse_max_age(v) {
                    max_age_attr = Some(if delta <= 0 {
                        i64::MIN / 2
                    } else {
                        now.saturating_add(delta)
                    });
                }
            } else if k.eq_ignore_ascii_case("domain") {
                if !v.is_empty() {
                    let stripped = v.strip_prefix('.').unwrap_or(v);
                    if !stripped.is_empty() && !stripped.starts_with('.') {
                        domain_attr = Some(normalize_host(stripped));
                    }
                }
            } else if k.eq_ignore_ascii_case("path") {
                if v.starts_with('/') {
                    path_attr = Some(v.to_string());
                }
            } else if k.eq_ignore_ascii_case("secure") {
                secure = true;
            } else if k.eq_ignore_ascii_case("httponly") {
                http_only = true;
            } else if k.eq_ignore_ascii_case("samesite") {
                same_site = SameSite::parse_attr(v);
            }
        }
    }

    // RFC 6265bis §5.6.2: Max-Age takes precedence over Expires.
    let expires = max_age_attr.or(expires_attr);

    Some(ParsedSetCookie {
        name: name.to_string(),
        value: value.to_string(),
        expires,
        domain_attr,
        path_attr,
        secure,
        http_only,
        same_site,
    })
}

fn parse_max_age(v: &str) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    let bytes = v.as_bytes();
    let start = if bytes[0] == b'-' { 1 } else { 0 };
    if start >= bytes.len() || !bytes[start..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    match v.parse::<i64>() {
        Ok(n) => Some(n),
        Err(_) => {
            if bytes[0] == b'-' {
                Some(-1)
            } else {
                Some(i64::MAX / 2)
            }
        }
    }
}

pub fn is_public_suffix(domain: &str) -> bool {
    let norm = normalize_host(domain);
    if norm.is_empty() || norm.parse::<IpAddr>().is_ok() {
        return false;
    }
    psl::suffix(norm.as_bytes()).is_some_and(|s| s.as_bytes() == norm.as_bytes())
}

/// Schemeful site tuple per RFC 6265bis (scheme + registrable eTLD+1 domain, or exact host for IPs).
pub fn site_key(url: &Url) -> Option<(String, String)> {
    let host = normalize_host(url.host_str()?);
    if host.is_empty() {
        return None;
    }
    let reg = if host.parse::<IpAddr>().is_ok() {
        host
    } else if let Some(dom) = psl::domain(host.as_bytes()) {
        std::str::from_utf8(dom.as_bytes())
            .map(str::to_string)
            .unwrap_or(host)
    } else {
        host
    };
    Some((url.scheme().to_ascii_lowercase(), reg))
}

pub fn domain_matches(host: &str, domain: &str) -> bool {
    if host == domain {
        return true;
    }
    if host.parse::<IpAddr>().is_ok() || domain.parse::<IpAddr>().is_ok() {
        return false;
    }
    host.len() > domain.len() + 1
        && host.ends_with(domain)
        && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
}

pub fn default_cookie_path(req_path: &str) -> String {
    if req_path.is_empty() || !req_path.starts_with('/') {
        return "/".to_string();
    }
    match req_path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => req_path[..idx].to_string(),
    }
}

pub fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if req_path == cookie_path {
        return true;
    }
    if !req_path.starts_with(cookie_path) {
        return false;
    }
    cookie_path.ends_with('/') || req_path.as_bytes().get(cookie_path.len()) == Some(&b'/')
}

fn enforce_limits(cookies: &mut Vec<StoredCookie>, now: i64) {
    cookies.retain(|c| !c.is_expired(now));

    // Per-domain cap: evict oldest accessed cookies for domains exceeding MAX_COOKIES_PER_DOMAIN.
    let mut domain_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for c in cookies.iter() {
        *domain_counts.entry(c.domain.clone()).or_insert(0) += 1;
    }
    for (dom, count) in domain_counts {
        if count > MAX_COOKIES_PER_DOMAIN {
            let mut to_remove = count - MAX_COOKIES_PER_DOMAIN;
            let mut indices: Vec<(usize, u64)> = cookies
                .iter()
                .enumerate()
                .filter(|(_, c)| c.domain == dom)
                .map(|(i, c)| (i, c.last_access_seq))
                .collect();
            indices.sort_by_key(|&(_, seq)| seq);
            let mut drop_set: Vec<usize> = indices
                .into_iter()
                .take(to_remove)
                .map(|(i, _)| i)
                .collect();
            drop_set.sort_unstable_by(|a, b| b.cmp(a));
            for idx in drop_set {
                cookies.remove(idx);
                to_remove -= 1;
                if to_remove == 0 {
                    break;
                }
            }
        }
    }

    if cookies.len() > MAX_TOTAL_COOKIES {
        let excess = cookies.len() - MAX_TOTAL_COOKIES;
        let mut indices: Vec<(usize, u64)> = cookies
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c.last_access_seq))
            .collect();
        indices.sort_by_key(|&(_, seq)| seq);
        let mut drop_set: Vec<usize> = indices
            .into_iter()
            .take(excess)
            .map(|(i, _)| i)
            .collect();
        drop_set.sort_unstable_by(|a, b| b.cmp(a));
        for idx in drop_set {
            cookies.remove(idx);
        }
    }
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// RFC 6265bis §5.1.1 cookie-date parser.
pub fn parse_cookie_date(input: &str) -> Option<i64> {
    let mut found_time: Option<(u32, u32, u32)> = None;
    let mut found_day: Option<u32> = None;
    let mut found_month: Option<u32> = None;
    let mut found_year: Option<i32> = None;

    for token in split_cookie_date_tokens(input) {
        if found_time.is_none() {
            if let Some(t) = parse_hms_token(token) {
                found_time = Some(t);
                continue;
            }
        }
        if found_day.is_none() {
            if let Some(d) = parse_leading_digits(token, 1, 2) {
                found_day = Some(d);
                continue;
            }
        }
        if found_month.is_none() {
            if let Some(m) = parse_month_token(token) {
                found_month = Some(m);
                continue;
            }
        }
        if found_year.is_none() {
            if let Some(y) = parse_leading_digits(token, 2, 4) {
                found_year = Some(y as i32);
            }
        }
    }

    let (hour, minute, second) = found_time?;
    let day = found_day?;
    let month = found_month?;
    let mut year = found_year?;

    if (70..=99).contains(&year) {
        year += 1900;
    } else if (0..=69).contains(&year) {
        year += 2000;
    }

    if year < 1601 || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    if day > days_in_month(year, month) {
        return None;
    }

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + (hour as i64) * 3_600 + (minute as i64) * 60 + (second as i64))
}

fn is_cookie_delimiter(b: u8) -> bool {
    b == 0x09
        || (0x20..=0x2f).contains(&b)
        || (0x3b..=0x40).contains(&b)
        || (0x5b..=0x60).contains(&b)
        || (0x7b..=0x7e).contains(&b)
}

fn split_cookie_date_tokens(s: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && is_cookie_delimiter(bytes[i]) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !is_cookie_delimiter(bytes[i]) {
            i += 1;
        }
        if start < i {
            tokens.push(&s[start..i]);
        }
    }
    tokens
}

fn parse_hms_token(token: &str) -> Option<(u32, u32, u32)> {
    let mut parts = token.splitn(3, ':');
    let h_str = parts.next()?;
    let m_str = parts.next()?;
    let s_rest = parts.next()?;
    if !(1..=2).contains(&h_str.len())
        || !(1..=2).contains(&m_str.len())
        || !h_str.bytes().all(|b| b.is_ascii_digit())
        || !m_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let s_digits: String = s_rest.chars().take_while(char::is_ascii_digit).collect();
    if !(1..=2).contains(&s_digits.len()) {
        return None;
    }
    // RFC 6265bis §5.1.1: if anything follows the seconds digits, it must be a non-digit.
    let after = &s_rest[s_digits.len()..];
    if after.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((
        h_str.parse().ok()?,
        m_str.parse().ok()?,
        s_digits.parse().ok()?,
    ))
}

fn parse_leading_digits(token: &str, min_len: usize, max_len: usize) -> Option<u32> {
    let digit_count = token.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count < min_len || digit_count > max_len {
        return None;
    }
    token[..digit_count].parse().ok()
}

fn parse_month_token(token: &str) -> Option<u32> {
    if token.len() < 3 || !token.is_char_boundary(3) {
        return None;
    }
    let prefix = &token[..3];
    if prefix.eq_ignore_ascii_case("jan") {
        Some(1)
    } else if prefix.eq_ignore_ascii_case("feb") {
        Some(2)
    } else if prefix.eq_ignore_ascii_case("mar") {
        Some(3)
    } else if prefix.eq_ignore_ascii_case("apr") {
        Some(4)
    } else if prefix.eq_ignore_ascii_case("may") {
        Some(5)
    } else if prefix.eq_ignore_ascii_case("jun") {
        Some(6)
    } else if prefix.eq_ignore_ascii_case("jul") {
        Some(7)
    } else if prefix.eq_ignore_ascii_case("aug") {
        Some(8)
    } else if prefix.eq_ignore_ascii_case("sep") {
        Some(9)
    } else if prefix.eq_ignore_ascii_case("oct") {
        Some(10)
    } else if prefix.eq_ignore_ascii_case("nov") {
        Some(11)
    } else if prefix.eq_ignore_ascii_case("dec") {
        Some(12)
    } else {
        None
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 0,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's civil-to-days algorithm).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = (year as i64) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}
