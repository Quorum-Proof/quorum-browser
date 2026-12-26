//! Cookies between DevTools JSON and a browser context's jar.
use crate::proto::*;
use anvil_types::{BrowserContext, BrowserCookie};
use serde_json::{json, Value as J};

/// Most cookies one `setCookies` call may carry.
const MAX_SET: usize = 3_000;

pub fn to_cdp(c: &BrowserCookie) -> J {
    let expires = c.expires.map_or(-1.0, |e| e as f64);
    json!({"name": c.name, "value": c.value, "domain": c.domain, "path": c.path, "expires": expires,
        "size": c.name.len() + c.value.len(), "httpOnly": c.http_only, "secure": c.secure, "session": c.expires.is_none(),
        "sameSite": if c.same_site.is_empty() { "Lax" } else { c.same_site.as_str() }, "priority": "Medium", "sameParty": false,
        "sourceScheme": if c.secure { "Secure" } else { "NonSecure" }, "sourcePort": -1})
}

/// One `CookieParam`. With only `url`, the cookie is host-only for that URL's host, as in Chrome.
pub fn from_cdp(p: &J) -> Result<BrowserCookie, CdpError> {
    let name = need_str(p, "name")?.to_string();
    let value = p_str(p, "value").unwrap_or("").to_string();
    let url = p_str(p, "url").and_then(|u| url::Url::parse(u).ok());
    let domain = match (p_str(p, "domain"), &url) {
        (Some(d), _) if !d.is_empty() => d.to_string(),
        (_, Some(u)) => u.host_str().unwrap_or("").to_string(),
        _ => return Err(CdpError::invalid("Invalid parameters: cookie needs a url or a domain")),
    };
    if domain.trim_start_matches('.').is_empty() { return Err(CdpError::invalid("Invalid parameters: empty cookie domain")); }
    let path = match (p_str(p, "path"), &url) {
        (Some(x), _) if x.starts_with('/') => x.to_string(),
        (_, Some(u)) => { let p = u.path(); p[..p.rfind('/').unwrap_or(0).max(1)].to_string() }
        _ => "/".to_string(),
    };
    let expires = p_f64(p, "expires").filter(|e| e.is_finite() && *e > 0.0).map(|e| e.min(i64::MAX as f64 / 2.0) as i64);
    Ok(BrowserCookie { name, value, domain, path, expires, http_only: p_bool(p, "httpOnly"), secure: p_bool(p, "secure"),
        same_site: p_str(p, "sameSite").unwrap_or("").to_string() })
}

/// Adds or overwrites cookies with the same name, domain and path.
pub fn merge(ctx: &dyn BrowserContext, add: &J) -> Result<(), CdpError> {
    let list = add.as_array().ok_or_else(|| CdpError::invalid("Invalid parameters: cookies: array expected"))?;
    if list.len() > MAX_SET { return Err(CdpError::invalid(format!("Invalid parameters: at most {MAX_SET} cookies at once"))); }
    let new: Vec<BrowserCookie> = list.iter().map(from_cdp).collect::<Result<_, _>>()?;
    let mut all = ctx.cookies()?;
    all.retain(|c| !new.iter().any(|n| n.name == c.name && n.domain == c.domain && n.path == c.path));
    all.extend(new);
    ctx.set_cookies(all)?;
    Ok(())
}

/// Whether a cookie would be sent to `url`.
pub fn matches_url(c: &BrowserCookie, url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    let Some(host) = u.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let d = c.domain.to_ascii_lowercase();
    let domain_ok = match d.strip_prefix('.') {
        Some(base) => host == base || host.ends_with(&format!(".{base}")),
        None => host == d,
    };
    let path = u.path();
    let path_ok = path == c.path || (path.starts_with(&c.path) && (c.path.ends_with('/') || path[c.path.len()..].starts_with('/')));
    domain_ok && path_ok && (!c.secure || u.scheme() == "https" || host == "localhost" || host == "127.0.0.1")
}

/// `Network.deleteCookies`: by name, narrowed by url, domain and path when given.
pub fn delete(ctx: &dyn BrowserContext, p: &J) -> Result<(), CdpError> {
    let name = need_str(p, "name")?;
    let url = p_str(p, "url");
    let domain = p_str(p, "domain");
    let path = p_str(p, "path");
    let mut all = ctx.cookies()?;
    all.retain(|c| {
        let hit = c.name == name
            && url.map_or(true, |u| matches_url(c, u))
            && domain.map_or(true, |d| c.domain.trim_start_matches('.') == d.trim_start_matches('.'))
            && path.map_or(true, |x| c.path == x);
        !hit
    });
    ctx.set_cookies(all)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn param_conversion_and_url_matching() {
        let c = from_cdp(&json!({"name": "a", "value": "1", "url": "http://127.0.0.1:8080/app/page"})).unwrap();
        assert_eq!((c.domain.as_str(), c.path.as_str(), c.expires), ("127.0.0.1", "/app", None));
        assert!(matches_url(&c, "http://127.0.0.1:8080/app/x"));
        assert!(!matches_url(&c, "http://127.0.0.1:8080/apple"));
        assert!(!matches_url(&c, "http://localhost:8080/app/x"));
        let d = from_cdp(&json!({"name": "b", "domain": ".example.com", "path": "/", "secure": true, "expires": 2e9})).unwrap();
        assert!(matches_url(&d, "https://www.example.com/"));
        assert!(!matches_url(&d, "http://www.example.com/"));
        assert!(!matches_url(&d, "https://badexample.com/"));
        assert_eq!(d.expires, Some(2_000_000_000));
        let j = to_cdp(&d);
        assert_eq!(j["session"], false);
        assert_eq!(j["expires"], 2e9);
        assert!(from_cdp(&json!({"name": "c"})).is_err());
        assert!(from_cdp(&json!({"value": "c", "domain": "x"})).is_err());
    }
}
