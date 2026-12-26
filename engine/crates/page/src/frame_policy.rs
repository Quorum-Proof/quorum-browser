//! Conservative subset for HTTP children. Every ancestor must share the
//! top-level origin. A response is checked before its document is committed.
use crate::urls;
use anvil_types::{Error, ErrorKind, Response, Result};

pub(crate) fn check(parent: &str, response: &Response) -> Result<()> {
    if parent == "null" || urls::origin(&response.url) != parent {
        return Err(Error::new(ErrorKind::Blocked, "frame left the enclosing origin"));
    }
    let mut ancestors_policy = false;
    for (_, header) in response
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-security-policy"))
    {
        for policy in header.split(',') {
            for directive in policy.split(';') {
                let mut parts = directive.split_ascii_whitespace();
                if !parts
                    .next()
                    .is_some_and(|key| key.eq_ignore_ascii_case("frame-ancestors"))
                {
                    continue;
                }
                ancestors_policy = true;
                if !parts.any(|source| {
                    source.eq_ignore_ascii_case("'self'")
                        || source == "*"
                        || source.trim_end_matches('/').eq_ignore_ascii_case(parent)
                }) {
                    return Err(Error::new(
                        ErrorKind::Blocked,
                        "frame-ancestors did not authorize embedding",
                    ));
                }
                break;
            }
        }
    }
    if !ancestors_policy
        && response
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("x-frame-options"))
            .flat_map(|(_, v)| v.split(','))
            .any(|v| !v.trim().eq_ignore_ascii_case("sameorigin"))
    {
        return Err(Error::new(
            ErrorKind::Blocked,
            "X-Frame-Options did not authorize embedding",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_enforced_policies_must_allow_the_actual_parent() {
        let mut r = Response {
            url: "https://site.test/editor".into(),
            status: 200,
            headers: vec![],
            body: vec![],
        };
        let parent = "https://site.test";
        assert!(check(parent, &r).is_ok());
        assert!(check("https://other.test", &r).is_err());
        r.headers
            .push(("X-Frame-Options".into(), "SAMEORIGIN, DENY".into()));
        assert!(check(parent, &r).is_err());
        r.headers.push((
            "Content-Security-Policy".into(),
            "default-src 'none'; FRAME-ANCESTORS 'self'".into(),
        ));
        assert!(check(parent, &r).is_ok());
        r.headers.push((
            "content-security-policy".into(),
            "frame-ancestors * , frame-ancestors 'none'".into(),
        ));
        assert!(check(parent, &r).is_err());
    }
}
