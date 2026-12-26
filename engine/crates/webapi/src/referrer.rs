//! The document policy is the default for Fetch when the caller did not
//! specify a per-request policy. Header lists use their last known token.
use crate::Host;
use anvil_dom::Document;
use anvil_types::Response;

const OPTIONS: &[&str] = &[
    "no-referrer",
    "no-referrer-when-downgrade",
    "origin",
    "origin-when-cross-origin",
    "same-origin",
    "strict-origin",
    "strict-origin-when-cross-origin",
    "unsafe-url",
];
fn token(input: &str) -> Option<&'static str> {
    OPTIONS
        .iter()
        .copied()
        .find(|policy| policy.eq_ignore_ascii_case(input.trim()))
}
pub fn from_response(response: &Response) -> &'static str {
    response
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("referrer-policy"))
        .flat_map(|(_, value)| value.split(','))
        .filter_map(token)
        .next_back()
        .unwrap_or("")
}
pub(crate) fn default_for(host: &Host) -> &'static str {
    let d = host.doc.borrow();
    let version = d.version();
    if let Some((cached, policy)) = host.meta_referrer.get() {
        if version == cached {
            return policy;
        }
    }
    let mut chosen = host.header_referrer.get();
    for node in d.find_by_tag(Document::ROOT, "meta", true) {
        if d.attr(node, "name")
            .is_some_and(|s| s.eq_ignore_ascii_case("referrer"))
        {
            if let Some(policy) = d.attr(node, "content").and_then(token) {
                chosen = policy
            }
        }
    }
    host.meta_referrer.set(Some((version, chosen)));
    chosen
}
#[test]
fn last_known_token() {
    let mut r = Response::default();
    r.headers.push((
        "ReFerRer-Policy".into(),
        "same-origin, NO-REFERRER, future".into(),
    ));
    assert_eq!(from_response(&r), "no-referrer");
    r.headers.push(("referrer-policy".into(), "origin".into()));
    assert_eq!(from_response(&r), "origin");
}
