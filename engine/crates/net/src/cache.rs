use anvil_types::Response;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

pub const DEFAULT_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CachedEntry {
    pub response: Response,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub vary_headers: Vec<(String, Option<String>)>,
    pub fresh_until: Instant,
    pub no_cache: bool,
    pub byte_size: usize,
    pub last_used: u64,
}

pub enum CacheLookup {
    Fresh(Response),
    Stale(CachedEntry),
    Miss,
}

#[derive(Debug, Default)]
pub struct CacheControl {
    pub no_store: bool,
    pub no_cache: bool,
    pub public: bool,
    pub max_age: Option<u64>,
}

pub fn parse_cache_control(headers: &[(String, String)]) -> CacheControl {
    let mut cc = CacheControl::default();
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("cache-control") {
            continue;
        }
        for raw_dir in split_header_directives(v) {
            let dir = raw_dir.trim();
            if dir.is_empty() {
                continue;
            }
            let (name, val) = match dir.split_once('=') {
                Some((n, v)) => (n.trim(), Some(v.trim().trim_matches('"'))),
                None => (dir, None),
            };
            if name.eq_ignore_ascii_case("no-store") {
                cc.no_store = true;
            } else if name.eq_ignore_ascii_case("no-cache") {
                cc.no_cache = true;
            } else if name.eq_ignore_ascii_case("public") {
                cc.public = true;
            } else if name.eq_ignore_ascii_case("max-age") {
                if let Some(s) = val {
                    if let Ok(secs) = s.parse::<u64>() {
                        cc.max_age = Some(secs);
                    }
                }
            }
        }
    }
    cc
}

fn split_header_directives(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut start = 0;
    for (idx, b) in input.bytes().enumerate() {
        match b {
            b'"' => in_quotes = !in_quotes,
            b',' if !in_quotes => {
                out.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    out.push(&input[start..]);
    out
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn compute_fresh_until(headers: &[(String, String)], cc: &CacheControl, now: Instant) -> Instant {
    if cc.no_cache {
        return now;
    }
    let age_secs = header_value(headers, "age")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);

    if let Some(max_age) = cc.max_age {
        let remaining = max_age.saturating_sub(age_secs);
        return now + Duration::from_secs(remaining);
    }

    if let Some(expires_str) = header_value(headers, "expires") {
        if let Ok(exp_time) = httpdate::parse_http_date(expires_str.trim()) {
            let base = header_value(headers, "date")
                .and_then(|d| httpdate::parse_http_date(d.trim()).ok())
                .unwrap_or_else(SystemTime::now);
            if let Ok(delta) = exp_time.duration_since(base) {
                let remaining = delta.as_secs().saturating_sub(age_secs);
                return now + Duration::from_secs(remaining);
            }
        }
    }

    now
}

fn extract_vary(
    resp_headers: &[(String, String)],
    req_headers: &[(String, String)],
) -> Option<Vec<(String, Option<String>)>> {
    let mut varied = Vec::new();
    for (k, v) in resp_headers {
        if !k.eq_ignore_ascii_case("vary") {
            continue;
        }
        for part in v.split(',') {
            let name = part.trim().to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            if name == "*" {
                return None;
            }
            // Decoded responses are normalized independent of Accept-Encoding.
            if name == "accept-encoding" {
                continue;
            }
            let req_val = header_value(req_headers, &name).map(str::to_string);
            varied.push((name, req_val));
        }
    }
    Some(varied)
}

fn vary_matches(
    vary_headers: &[(String, Option<String>)],
    req_headers: &[(String, String)],
) -> bool {
    vary_headers.iter().all(|(name, stored_val)| {
        let cur = header_value(req_headers, name).map(str::to_string);
        &cur == stored_val
    })
}

fn estimate_entry_size(key: &str, resp: &Response) -> usize {
    let headers_bytes: usize = resp
        .headers
        .iter()
        .map(|(k, v)| k.len() + v.len() + 16)
        .sum();
    key.len() + resp.url.len() + resp.body.len() + headers_bytes
}

fn is_cacheable_status(status: u16) -> bool {
    matches!(status, 200 | 203 | 204 | 300 | 301 | 404 | 410)
}

struct CacheState {
    entries: HashMap<String, CachedEntry>,
    current_bytes: usize,
    max_bytes: usize,
    tick: u64,
}

pub struct HttpCache {
    inner: Mutex<CacheState>,
}

impl HttpCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(CacheState {
                entries: HashMap::new(),
                current_bytes: 0,
                max_bytes,
                tick: 0,
            }),
        }
    }

    pub fn lookup(&self, url: &str, req_headers: &[(String, String)]) -> CacheLookup {
        let req_cc = parse_cache_control(req_headers);
        if req_cc.no_store {
            return CacheLookup::Miss;
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.max_bytes == 0 {
            return CacheLookup::Miss;
        }
        guard.tick += 1;
        let tick = guard.tick;

        let Some(entry) = guard.entries.get_mut(url) else {
            return CacheLookup::Miss;
        };
        if !vary_matches(&entry.vary_headers, req_headers) {
            return CacheLookup::Miss;
        }
        entry.last_used = tick;

        let now = Instant::now();
        let force_revalidate = req_cc.no_cache || req_cc.max_age == Some(0) || entry.no_cache;
        if !force_revalidate && now < entry.fresh_until {
            return CacheLookup::Fresh(entry.response.clone());
        }

        if entry.etag.is_some() || entry.last_modified.is_some() {
            CacheLookup::Stale(entry.clone())
        } else {
            CacheLookup::Miss
        }
    }

    pub fn store(&self, url: &str, req_headers: &[(String, String)], resp: &Response) {
        if !is_cacheable_status(resp.status) {
            return;
        }
        let req_cc = parse_cache_control(req_headers);
        let resp_cc = parse_cache_control(&resp.headers);
        if req_cc.no_store || resp_cc.no_store {
            self.invalidate(url);
            return;
        }

        let Some(mut vary_headers) = extract_vary(&resp.headers, req_headers) else {
            return;
        };
        // Few servers name Cookie in Vary, so an answer is only for the cookies it was asked with,
        // unless the server calls it public.
        if !resp_cc.public {
            vary_headers.push(("cookie".into(), header_value(req_headers, "cookie").map(str::to_string)));
        }

        let etag = header_value(&resp.headers, "etag").map(|s| s.trim().to_string());
        let last_modified =
            header_value(&resp.headers, "last-modified").map(|s| s.trim().to_string());
        let now = Instant::now();
        let fresh_until = compute_fresh_until(&resp.headers, &resp_cc, now);

        let has_freshness = fresh_until > now && !resp_cc.no_cache;
        let has_validator = etag.is_some() || last_modified.is_some();
        if !has_freshness && !has_validator {
            return;
        }

        let byte_size = estimate_entry_size(url, resp);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.max_bytes == 0 || byte_size > guard.max_bytes {
            if let Some(old) = guard.entries.remove(url) {
                guard.current_bytes = guard.current_bytes.saturating_sub(old.byte_size);
            }
            return;
        }

        if let Some(old) = guard.entries.remove(url) {
            guard.current_bytes = guard.current_bytes.saturating_sub(old.byte_size);
        }

        while guard.current_bytes.saturating_add(byte_size) > guard.max_bytes {
            let lru_key = guard
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            match lru_key {
                Some(k) => {
                    if let Some(evicted) = guard.entries.remove(&k) {
                        guard.current_bytes = guard.current_bytes.saturating_sub(evicted.byte_size);
                    }
                }
                None => break,
            }
        }

        guard.tick += 1;
        let tick = guard.tick;
        guard.current_bytes = guard.current_bytes.saturating_add(byte_size);
        guard.entries.insert(
            url.to_string(),
            CachedEntry {
                response: resp.clone(),
                etag,
                last_modified,
                vary_headers,
                fresh_until,
                no_cache: resp_cc.no_cache,
                byte_size,
                last_used: tick,
            },
        );
    }

    pub fn revalidate_304(
        &self,
        url: &str,
        req_headers: &[(String, String)],
        stale: &CachedEntry,
        not_modified_headers: &[(String, String)],
    ) -> Response {
        let mut merged_headers = stale.response.headers.clone();
        for (nk, nv) in not_modified_headers {
            if nk.eq_ignore_ascii_case("content-length")
                || nk.eq_ignore_ascii_case("content-encoding")
                || nk.eq_ignore_ascii_case("transfer-encoding")
            {
                continue;
            }
            if let Some(slot) = merged_headers
                .iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(nk))
            {
                slot.1 = nv.clone();
            } else {
                merged_headers.push((nk.clone(), nv.clone()));
            }
        }

        let refreshed = Response {
            url: stale.response.url.clone(),
            status: stale.response.status,
            headers: merged_headers,
            body: stale.response.body.clone(),
        };
        self.store(url, req_headers, &refreshed);
        refreshed
    }

    pub fn invalidate(&self, url: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = guard.entries.remove(url) {
            guard.current_bytes = guard.current_bytes.saturating_sub(old.byte_size);
        }
    }

    #[cfg(test)]
    pub fn current_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current_bytes
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }
}
