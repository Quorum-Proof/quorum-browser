use crate::cache::{CacheLookup, HttpCache};
use crate::cookies::{site_key, CookieJar, SameSiteContext};
use crate::decode::{decode_body, parse_content_encodings, read_body_limited};
use crate::guard::{check_host_blocked, normalize_host};
use crate::proxy::{ProxyConfig, ProxyKind};
use crate::robots::{origin_key, path_and_query, robots_url_for, RobotsCache, RobotsPolicy};
use crate::special::handle_special_scheme;
use crate::transport::{classify_hyper_client_error, GuardedConnector};
use crate::NetConfig;
use anvil_types::fetch::{check_cors_headers, CacheMode, CredentialsMode, FetchMode, FetchPolicy, RedirectMode};
use anvil_types::{Error, ErrorKind, FetchCallback, Request, ResourceKind, Response, Result};
use bytes::Bytes;
use http::header::{HeaderName, HeaderValue};
use http::{Method, Uri};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client as HyperClient;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use url::Url;

const MAX_REDIRECTS: usize = 20;
const MAX_ROBOTS_REDIRECTS: usize = 5;
const MAX_REDIRECT_DRAIN_BYTES: usize = 64 * 1024;
const COMPRESSED_WIRE_SLACK: usize = 64 * 1024;

pub type HyperHttpClient = HyperClient<GuardedConnector, Full<Bytes>>;

pub struct CallbackGuard {
    done: Option<FetchCallback>,
}

impl CallbackGuard {
    pub fn new(done: FetchCallback) -> Self {
        Self { done: Some(done) }
    }

    pub fn finish(mut self, result: Result<Response>) {
        if let Some(cb) = self.done.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb(result)));
        }
    }
}

impl Drop for CallbackGuard {
    fn drop(&mut self) {
        if let Some(cb) = self.done.take() {
            let msg = if std::thread::panicking() {
                "fetch aborted due to internal panic"
            } else {
                "fetch aborted due to client shutdown or cancellation"
            };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cb(Err(Error::new(ErrorKind::Other, msg)))
            }));
        }
    }
}

pub struct EngineState {
    pub config: NetConfig,
    pub proxy: Option<ProxyConfig>,
    pub hyper: HyperHttpClient,
    pub cookies: CookieJar,
    pub cache: HttpCache,
    pub robots: RobotsCache,
    pub host_limits: Mutex<HashMap<(String, u16), Arc<Semaphore>>>,
    #[cfg(test)]
    pub panic_on_url_prefix: Option<String>,
}

impl EngineState {
    fn host_semaphore(&self, host: &str, port: u16) -> Arc<Semaphore> {
        let key = (normalize_host(host), port);
        let permits = self.config.max_per_host.max(1);
        let mut guard = self.host_limits.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > 2048 {
            guard.retain(|_, sem| Arc::strong_count(sem) > 1);
        }
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(Semaphore::new(permits)))
            .clone()
    }
}

// Fetch header values are WebIDL ByteStrings. The same conversion is needed
// during validation and on the wire, before any UTF-8 encoding can change them.
fn wire_header(name: &str, value: &str, byte_string: bool) -> Result<HeaderValue> {
    let parsed = if byte_string && !value.is_ascii() {
        let bytes = value.chars().map(|c| u8::try_from(c as u32))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| Error::new(ErrorKind::Parse, "header is not a ByteString"))?;
        HeaderValue::from_bytes(&bytes)
    } else {
        HeaderValue::from_str(value)
    };
    parsed.map_err(|e| Error::new(ErrorKind::Parse, format!("invalid header value for '{name}': {e}")))
}

pub async fn execute_fetch(state: Arc<EngineState>, req: Request) -> Result<Response> {
    #[cfg(test)]
    if let Some(prefix) = &state.panic_on_url_prefix {
        if req.url.starts_with(prefix.as_str()) {
            panic!("injected test panic for {}", req.url);
        }
    }

    if let Some(special) = handle_special_scheme(&req.url, state.config.max_body) {
        return special;
    }

    let initial_url = Url::parse(req.url.trim()).map_err(|e| {
        Error::new(ErrorKind::Parse, format!("invalid URL '{}': {e}", req.url))
    })?;
    if !matches!(initial_url.scheme(), "http" | "https") {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("unsupported URL scheme: {}", initial_url.scheme()),
        ));
    }

    let method = Method::from_bytes(req.method.trim().as_bytes()).map_err(|e| {
        Error::new(
            ErrorKind::Parse,
            format!("invalid HTTP method '{}': {e}", req.method),
        )
    })?;

    // Validate caller headers upfront.
    let mut headers: Vec<(String, String)> = Vec::with_capacity(req.headers.len());
    for (k, v) in req.headers {
        HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
            Error::new(ErrorKind::Parse, format!("invalid header name '{k}': {e}"))
        })?;
        wire_header(&k, &v, req.fetch_policy.is_some())?;
        headers.push((k, v));
    }

    let total_timeout = Duration::from_millis(req.timeout_ms.max(1));
    let deadline = Instant::now() + total_timeout;

    match tokio::time::timeout(
        total_timeout,
        fetch_http(
            state,
            initial_url,
            method,
            headers,
            req.body,
            req.kind,
            req.fetch_policy,
            deadline,
            false,
            MAX_REDIRECTS,
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(_) => Err(Error::new(
            ErrorKind::Timeout,
            format!("request timed out after {}ms", req.timeout_ms),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_http(
    state: Arc<EngineState>,
    initial_url: Url,
    initial_method: Method,
    initial_headers: Vec<(String, String)>,
    initial_body: Option<Vec<u8>>,
    kind: ResourceKind,
    policy: Option<FetchPolicy>,
    deadline: Instant,
    is_robots_fetch: bool,
    max_redirects: usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response>> + Send>> {
    Box::pin(async move {
        let mut current_url = initial_url;
        let mut method = initial_method;
        let mut carried_headers = initial_headers;
        let mut body = initial_body;

        let initiator_site = match policy.as_ref() {
            Some(p) => Url::parse(&p.client_origin).ok().as_ref().and_then(site_key),
            None => extract_initiator_site(&carried_headers, &current_url),
        };
        let mut ever_cross_site = initiator_site
            .as_ref()
            .zip(site_key(&current_url).as_ref())
            .is_some_and(|(a, b)| a != b);

        let mut hops = 0usize;
        let cache_mode = policy.as_ref().map_or(CacheMode::Default, |p| p.cache);
        let mut crossed_origin = false;

        loop {
            if let Some(p) = &policy {
                crossed_origin |= current_url.origin().ascii_serialization() != p.client_origin;
                if crossed_origin && p.mode == FetchMode::SameOrigin {
                    return Err(Error::new(ErrorKind::Blocked, "cross-origin request in same-origin mode"));
                }
                if !current_url.username().is_empty() || current_url.password().is_some() {
                    return Err(Error::new(ErrorKind::Blocked, "request URL contains credentials"));
                }
                current_url.set_fragment(None);
            }
            let use_cookies = !is_robots_fetch && policy.as_ref().is_none_or(|p| match p.credentials {
                CredentialsMode::Omit => false,
                CredentialsMode::SameOrigin => !crossed_origin,
                CredentialsMode::Include => true,
            });
            let host = current_url.host_str().ok_or_else(|| {
                Error::new(
                    ErrorKind::Parse,
                    format!("URL missing host: {current_url}"),
                )
            })?;
            let port = current_url.port_or_known_default().unwrap_or(80);

            check_host_blocked(host, &state.config.block_hosts)?;

            if state.config.obey_robots && !is_robots_fetch {
                enforce_robots(&state, &current_url, deadline).await?;
            }

            let cur_site = site_key(&current_url);
            let is_same_site = !ever_cross_site && initiator_site.as_ref().zip(cur_site.as_ref())
                .map_or(policy.is_none(), |(a, b)| a == b);
            let ss_ctx = SameSiteContext {
                is_same_site,
                is_top_level_navigation: kind == ResourceKind::Document,
                is_safe_method: matches!(method, Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE),
            };
            let jar_cookie = if use_cookies {
                state.cookies.cookie_header_for_request(&current_url, ss_ctx)
            } else {
                None
            };
            let can_use_cache = !is_robots_fetch && method == Method::GET && cache_mode != CacheMode::NoStore
                && !has_header(&carried_headers, "authorization");
            // The headers as sent, jar cookies included: the cache compares them to keep accounts apart.
            let mut keyed_headers = carried_headers.clone();
            if let Some(jar_cookie) = &jar_cookie {
                add_cookie(&mut keyed_headers, jar_cookie);
            }
            let mut stale_entry = None;
            let mut sent_auto_conditional = false;

            if can_use_cache && cache_mode != CacheMode::Reload {
                let mut cache_headers = keyed_headers.clone();
                if cache_mode == CacheMode::NoCache {
                    cache_headers.push(("cache-control".into(), "max-age=0".into()));
                }
                match state.cache.lookup(current_url.as_str(), &cache_headers) {
                    CacheLookup::Fresh(resp) => return Ok(resp),
                    CacheLookup::Stale(entry) => {
                        if !entry.no_cache && matches!(cache_mode, CacheMode::ForceCache | CacheMode::OnlyIfCached) {
                            return Ok(entry.response);
                        }
                        stale_entry = Some(entry);
                    }
                    CacheLookup::Miss => {}
                }
            }
            if cache_mode == CacheMode::OnlyIfCached {
                return Err(Error::new(ErrorKind::Http, "only-if-cached request missed cache"));
            }

            let mut hop_headers = carried_headers.clone();
            if matches!(cache_mode, CacheMode::NoStore | CacheMode::Reload) {
                for name in ["cache-control", "pragma"] {
                    if !has_header(&hop_headers, name) {
                        hop_headers.push((name.into(), "no-cache".into()));
                    }
                }
            } else if cache_mode == CacheMode::NoCache && !has_header(&hop_headers, "cache-control") {
                hop_headers.push(("cache-control".into(), "max-age=0".into()));
            }
            if !has_header(&hop_headers, "user-agent") {
                hop_headers.push(("user-agent".into(), state.config.user_agent.clone()));
            }
            if !has_header(&hop_headers, "accept-encoding") {
                hop_headers.push((
                    "accept-encoding".into(),
                    "gzip, br, zstd, deflate".into(),
                ));
            }

            let caller_supplied_conditional = has_header(&carried_headers, "if-none-match")
                || has_header(&carried_headers, "if-modified-since");
            if let Some(ref stale) = stale_entry {
                if !caller_supplied_conditional {
                    if let Some(ref etag) = stale.etag {
                        hop_headers.push(("if-none-match".into(), etag.clone()));
                        sent_auto_conditional = true;
                    }
                    if let Some(ref lm) = stale.last_modified {
                        hop_headers.push(("if-modified-since".into(), lm.clone()));
                        sent_auto_conditional = true;
                    }
                }
            }

            // Attach Proxy-Authorization only for plain HTTP forwarded via HTTP/HTTPS proxy.
            if current_url.scheme() == "http" {
                if let Some(ref proxy) = state.proxy {
                    if matches!(proxy.kind, ProxyKind::Http | ProxyKind::Https) {
                        if let Some(auth) = proxy.basic_auth_header() {
                            if !has_header(&hop_headers, "proxy-authorization") {
                                hop_headers.push(("proxy-authorization".into(), auth));
                            }
                        }
                    }
                }
            }

            if let Some(jar_cookie) = &jar_cookie {
                add_cookie(&mut hop_headers, jar_cookie);
            }

            let mut wire_url = current_url.clone();
            wire_url.set_fragment(None);
            let uri = wire_url.as_str().parse::<Uri>().map_err(|e| {
                Error::new(
                    ErrorKind::Parse,
                    format!("failed converting URL '{current_url}' to HTTP URI: {e}"),
                )
            })?;

            let mut builder = http::Request::builder().method(method.clone()).uri(uri);
            for (k, v) in &hop_headers {
                builder = builder.header(k.as_str(), wire_header(k, v, policy.is_some())?);
            }
            if policy.is_some() && (body.is_some() || matches!(method, Method::POST | Method::PUT)) {
                builder = builder.header("content-length", body.as_ref().map_or(0, Vec::len));
            }
            let req_bytes = body.as_deref().map(Bytes::copy_from_slice).unwrap_or_default();
            let hyper_req = builder.body(Full::new(req_bytes)).map_err(|e| {
                Error::new(ErrorKind::Parse, format!("failed building HTTP request: {e}"))
            })?;

            // Enforce max_per_host concurrency per (host, port), bounded by remaining timeout.
            let sem = state.host_semaphore(host, port);
            let permit = {
                let remaining = remaining_until(deadline)?;
                tokio::time::timeout(remaining, sem.acquire_owned())
                    .await
                    .map_err(|_| {
                        Error::new(ErrorKind::Timeout, "timed out waiting for per-host slot")
                    })?
                    .map_err(|_| Error::new(ErrorKind::Other, "per-host semaphore closed"))?
            };

            let send_remaining = remaining_until(deadline)?;
            let hyper_resp = tokio::time::timeout(send_remaining, state.hyper.request(hyper_req))
                .await
                .map_err(|_| {
                    Error::new(
                        ErrorKind::Timeout,
                        format!("timed out waiting for HTTP response from {current_url}"),
                    )
                })?
                .map_err(classify_hyper_client_error)?;

            let status = hyper_resp.status().as_u16();
            let mut resp_headers: Vec<(String, String)> =
                Vec::with_capacity(hyper_resp.headers().len());
            for (k, v) in hyper_resp.headers() {
                let val_str = if policy.is_some() && !v.as_bytes().is_ascii() {
                    v.as_bytes().iter().copied().map(char::from).collect()
                } else {
                    String::from_utf8_lossy(v.as_bytes()).into_owned()
                };
                if k.as_str().eq_ignore_ascii_case("set-cookie") && use_cookies {
                    state.cookies.store_from_http(&current_url, &val_str);
                }
                resp_headers.push((k.as_str().to_string(), val_str));
            }

            // Conditional cache revalidation hit.
            if status == 304 && sent_auto_conditional {
                if let Some(ref stale) = stale_entry {
                    drop(hyper_resp);
                    drop(permit);
                    let refreshed = state.cache.revalidate_304(
                        current_url.as_str(),
                        &keyed_headers,
                        stale,
                        &resp_headers,
                    );
                    return Ok(refreshed);
                }
            }

            // Redirect handling (301, 302, 303, 307, 308 with Location header).
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if let Some(location) = header_value(&resp_headers, "location").map(str::to_string) {
                    if let Some(p) = &policy {
                        if crossed_origin && p.mode == FetchMode::Cors {
                            check_cors_headers(&resp_headers, &p.client_origin, p.credentials)?;
                        }
                        match p.redirect {
                            RedirectMode::Error => return Err(Error::new(ErrorKind::Blocked, "redirect refused by request")),
                            RedirectMode::Manual => return Ok(Response { url: current_url.into(), ..Response::default() }),
                            RedirectMode::Follow => {}
                        }
                    }
                    if hops >= max_redirects {
                        drop(hyper_resp);
                        drop(permit);
                        return Err(Error::new(
                            ErrorKind::Http,
                            format!("too many redirects (limit {max_redirects})"),
                        ));
                    }

                    // Drain small redirect bodies so HTTP/1.1 keep-alive connections stay reusable.
                    drain_redirect_body(hyper_resp.into_body(), deadline).await;
                    drop(permit);

                    let next_url = current_url.join(location.trim()).map_err(|e| {
                        Error::new(
                            ErrorKind::Parse,
                            format!("invalid redirect Location '{location}': {e}"),
                        )
                    })?;

                    if next_url.scheme().eq_ignore_ascii_case("file") {
                        return Err(Error::new(
                            ErrorKind::Blocked,
                            format!("redirect to file: URL refused: {next_url}"),
                        ));
                    }
                    if !matches!(next_url.scheme(), "http" | "https") {
                        return Err(Error::new(
                            ErrorKind::Blocked,
                            format!("redirect to disallowed scheme '{}' refused", next_url.scheme()),
                        ));
                    }

                    // RFC 9110 / Fetch method & body transitions.
                    match status {
                        301 | 302 => {
                            if method == Method::POST {
                                method = Method::GET;
                                body = None;
                                strip_body_headers(&mut carried_headers);
                            }
                        }
                        303 => {
                            if method != Method::GET && method != Method::HEAD {
                                method = Method::GET;
                                body = None;
                                strip_body_headers(&mut carried_headers);
                            }
                        }
                        307 | 308 => {}
                        _ => {}
                    }

                    // Drop sensitive headers on cross-origin redirect; strip Referer on HTTPS->HTTP downgrade.
                    if !same_origin(&current_url, &next_url) {
                        strip_headers(
                            &mut carried_headers,
                            &["authorization", "proxy-authorization"],
                        );
                        if let Some(p) = &policy {
                            // Never forward a path or a previous origin's preflight
                            // approval across an origin boundary. A further change
                            // in a CORS chain requires redirect-tainted origin state.
                            strip_headers(&mut carried_headers, &["referer", "origin"]);
                            if crossed_origin || p.mode == FetchMode::SameOrigin
                                || (p.mode == FetchMode::Cors && p.needs_preflight) {
                                return Err(Error::new(ErrorKind::Blocked, "redirect requires a new origin check"));
                            }
                            if p.mode == FetchMode::Cors || !matches!(method, Method::GET | Method::HEAD) {
                                carried_headers.push(("origin".into(), p.client_origin.clone()));
                            }
                        }
                    }
                    if current_url.scheme() == "https" && next_url.scheme() == "http" {
                        strip_headers(&mut carried_headers, &["referer"]);
                    }
                    strip_headers(&mut carried_headers, &["host", "cookie"]);

                    if site_key(&current_url) != site_key(&next_url) {
                        ever_cross_site = true;
                    }

                    current_url = next_url;
                    hops += 1;
                    continue;
                }
            }

            let encodings = parse_content_encodings(&resp_headers);
            let max_body = state.config.max_body;

            // Early reject uncompressed responses advertising Content-Length > max_body.
            if encodings.is_empty() && method != Method::HEAD && !matches!(status, 204 | 304) {
                if let Some(cl) = header_value(&resp_headers, "content-length")
                    .and_then(|v| v.trim().parse::<u64>().ok())
                {
                    if cl > max_body as u64 {
                        drop(hyper_resp);
                        drop(permit);
                        return Err(Error::new(
                            ErrorKind::Memory,
                            format!(
                                "response Content-Length ({cl} bytes) exceeds max_body limit of {max_body} bytes"
                            ),
                        ));
                    }
                }
            }

            let wire_limit = if encodings.is_empty() {
                max_body
            } else {
                max_body.saturating_add(COMPRESSED_WIRE_SLACK)
            };

            let read_remaining = remaining_until(deadline)?;
            let raw_body = if method == Method::HEAD || matches!(status, 204 | 304) {
                Vec::new()
            } else {
                tokio::time::timeout(
                    read_remaining,
                    read_body_limited(hyper_resp.into_body(), wire_limit),
                )
                .await
                .map_err(|_| {
                    Error::new(
                        ErrorKind::Timeout,
                        format!("timed out reading response body from {current_url}"),
                    )
                })??
            };
            drop(permit);

            let decoded_body = if method == Method::HEAD || matches!(status, 204 | 304) {
                raw_body
            } else {
                decode_body(raw_body, &encodings, max_body)?
            };

            if !encodings.is_empty() && method != Method::HEAD && !matches!(status, 204 | 304) {
                resp_headers.retain(|(k, _)| {
                    !k.eq_ignore_ascii_case("content-encoding")
                        && !k.eq_ignore_ascii_case("content-length")
                });
                resp_headers.push(("content-length".into(), decoded_body.len().to_string()));
            }

            let response = Response {
                url: current_url.to_string(),
                status,
                headers: resp_headers,
                body: decoded_body,
            };

            if !is_robots_fetch {
                if can_use_cache && !has_header(&response.headers, "set-cookie") {
                    state
                        .cache
                        .store(current_url.as_str(), &keyed_headers, &response);
                } else if matches!(
                    method,
                    Method::POST | Method::PUT | Method::DELETE | Method::PATCH
                ) && (200..400).contains(&status)
                {
                    state.cache.invalidate(current_url.as_str());
                }
            }

            return Ok(response);
        }
    })
}

fn add_cookie(headers: &mut Vec<(String, String)>, cookie: &str) {
    match headers.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("cookie")) {
        Some((_, sent)) if !sent.is_empty() => {
            sent.push_str("; ");
            sent.push_str(cookie);
        }
        Some((_, sent)) => sent.push_str(cookie),
        None => headers.push(("cookie".into(), cookie.into())),
    }
}

async fn enforce_robots(state: &Arc<EngineState>, target_url: &Url, deadline: Instant) -> Result<()> {
    let Some(origin) = origin_key(target_url) else {
        return Ok(());
    };
    let policy = if let Some(cached) = state.robots.get(&origin) {
        cached
    } else {
        let Some(robots_url) = robots_url_for(target_url) else {
            return Ok(());
        };
        let fetched = fetch_http(
            state.clone(),
            robots_url,
            Method::GET,
            Vec::new(),
            None,
            ResourceKind::Other,
            None,
            deadline,
            true,
            MAX_ROBOTS_REDIRECTS,
        )
        .await;
        let policy = match fetched {
            Ok(resp) => match resp.status {
                200..=299 => RobotsPolicy::parse(&String::from_utf8_lossy(&resp.body)),
                400..=499 => RobotsPolicy::AllowAll,
                500..=599 => RobotsPolicy::DisallowAll,
                _ => RobotsPolicy::AllowAll,
            },
            Err(err) => {
                if matches!(err.kind, ErrorKind::Blocked | ErrorKind::Timeout) {
                    return Err(err);
                }
                return Err(Error::new(
                    ErrorKind::Blocked,
                    format!("failed to fetch robots.txt for {origin}: {err}"),
                ));
            }
        };
        state.robots.insert(origin, policy.clone());
        policy
    };

    let pq = path_and_query(target_url);
    if !policy.is_allowed(&state.config.user_agent, &pq) {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("URL disallowed by robots.txt: {target_url}"),
        ));
    }
    Ok(())
}

async fn drain_redirect_body(mut body: hyper::body::Incoming, deadline: Instant) {
    let Ok(remaining) = remaining_until(deadline) else {
        return;
    };
    let cap = remaining.min(Duration::from_millis(100));
    let _ = tokio::time::timeout(cap, async {
        let mut drained = 0usize;
        while let Some(Ok(frame)) = body.frame().await {
            if let Some(data) = frame.data_ref() {
                drained = drained.saturating_add(data.len());
                if drained > MAX_REDIRECT_DRAIN_BYTES {
                    break;
                }
            }
        }
    })
    .await;
}

fn remaining_until(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| Error::new(ErrorKind::Timeout, "request timeout exceeded"))
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str().map(normalize_host) == b.host_str().map(normalize_host)
        && a.port_or_known_default() == b.port_or_known_default()
}

fn extract_initiator_site(headers: &[(String, String)], req_url: &Url) -> Option<(String, String)> {
    for name in ["origin", "referer"] {
        if let Some(val) = header_value(headers, name) {
            if let Ok(parsed) = Url::parse(val.trim()) {
                if let Some(site) = site_key(&parsed) {
                    return Some(site);
                }
            }
        }
    }
    site_key(req_url)
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn strip_headers(headers: &mut Vec<(String, String)>, names: &[&str]) {
    headers.retain(|(k, _)| !names.iter().any(|n| k.eq_ignore_ascii_case(n)));
}

fn strip_body_headers(headers: &mut Vec<(String, String)>) {
    strip_headers(
        headers,
        &[
            "content-length",
            "content-type",
            "content-encoding",
            "content-language",
            "content-location",
        ],
    );
}
