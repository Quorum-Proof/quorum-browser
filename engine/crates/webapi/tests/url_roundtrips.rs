use anvil_dom::Document;
use anvil_types::{Error, ErrorKind, FetchCallback, Fetcher, Request, Value, Viewport};
use anvil_webapi::ops_net;
use anvil_webapi::Host;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

struct NoopFetcher;
impl Fetcher for NoopFetcher {
    fn fetch(&self, _req: Request, done: FetchCallback) {
        done(Err(Error::new(ErrorKind::Unsupported, "noop")));
    }
}

fn new_host() -> Rc<Host> {
    Host::new(
        Document::new(),
        "https://example.com/",
        Viewport::default(),
        Arc::new(NoopFetcher),
    )
}

fn parse(host: &Host, input: &str, base: Option<&str>) -> Option<BTreeMap<String, Value>> {
    let base_val = match base {
        Some(b) => Value::Str(b.into()),
        None => Value::Null,
    };
    match ops_net::url_parse(host, &[Value::Str(input.into()), base_val]).unwrap() {
        Value::Map(m) => Some(m),
        Value::Null => None,
        other => panic!("unexpected url_parse result: {other:?}"),
    }
}

fn set_part(host: &Host, href: &str, part: &str, value: &str) -> BTreeMap<String, Value> {
    match ops_net::url_set(
        host,
        &[
            Value::Str(href.into()),
            Value::Str(part.into()),
            Value::Str(value.into()),
        ],
    )
    .unwrap()
    {
        Value::Map(m) => m,
        other => {
            panic!("expected Value::Map for url_set({href:?}, {part:?}, {value:?}), got {other:?}")
        }
    }
}

fn get_str<'a>(m: &'a BTreeMap<String, Value>, key: &str) -> &'a str {
    m.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field '{key}' in {m:?}"))
}

fn assert_roundtrip_stable(host: &Host, parsed: &BTreeMap<String, Value>) {
    let href = get_str(parsed, "href");
    let reparsed = parse(host, href, None)
        .unwrap_or_else(|| panic!("serialized href failed to re-parse: {href:?}"));
    for key in [
        "href", "origin", "protocol", "username", "password", "host", "hostname", "port",
        "pathname", "search", "hash",
    ] {
        assert_eq!(
            get_str(&reparsed, key),
            get_str(parsed, key),
            "roundtrip mismatch on '{key}' for href {href:?}"
        );
    }
}

#[test]
fn file_drive_letters_and_path_roundtrips() {
    let host = new_host();

    let cases: &[(&str, Option<&str>, &str, &str, &str)] = &[
        ("file:///w|/m", None, "file:///w:/m", "", "/w:/m"),
        ("file:///w|m", None, "file:///w|m", "", "/w|m"),
        ("file:C|/m/", None, "file:///C:/m/", "", "/C:/m/"),
        ("file:/C|/", None, "file:///C:/", "", "/C:/"),
        ("file://C|/", None, "file:///C:/", "", "/C:/"),
        ("file:///./Y|", None, "file:///Y:", "", "/Y:"),
        (
            "C|",
            Some("file://host/dir/file"),
            "file://host/C:",
            "host",
            "/C:",
        ),
        (
            "C|/",
            Some("file://host/dir/file"),
            "file://host/C:/",
            "host",
            "/C:/",
        ),
        (
            "C|\n/",
            Some("file://host/dir/file"),
            "file://host/C:/",
            "host",
            "/C:/",
        ),
        (
            "C|\\",
            Some("file://host/dir/file"),
            "file://host/C:/",
            "host",
            "/C:/",
        ),
        (
            "C|a",
            Some("file://host/dir/file"),
            "file://host/dir/C|a",
            "host",
            "/dir/C|a",
        ),
        (
            "/c:/foo/bar",
            Some("file://host/path"),
            "file://host/c:/foo/bar",
            "host",
            "/c:/foo/bar",
        ),
        ("/", Some("file://h/C:/a/b"), "file://h/C:/", "h", "/C:/"),
        ("..", Some("file://x/C:/"), "file://x/C:/", "x", "/C:/"),
        (
            "file://localhost//a//../..//foo",
            None,
            "file://///foo",
            "",
            "///foo",
        ),
        ("file:////foo", None, "file:////foo", "", "//foo"),
        ("file:.//p", None, "file:////p", "", "//p"),
        ("file:/.//p", None, "file:////p", "", "//p"),
        ("file:\\\\//", None, "file:////", "", "//"),
        (
            "file://\\/localhost//cat",
            None,
            "file:////localhost//cat",
            "",
            "//localhost//cat",
        ),
        (
            "/////mouse",
            Some("file:///elephant"),
            "file://///mouse",
            "",
            "///mouse",
        ),
        (
            "//localhost//pig",
            Some("file://lion/"),
            "file:////pig",
            "",
            "//pig",
        ),
        (
            "/..//localhost//pig",
            Some("file://lion/"),
            "file://lion//localhost//pig",
            "lion",
            "//localhost//pig",
        ),
    ];

    for &(input, base, expected_href, expected_host, expected_path) in cases {
        let p = parse(&host, input, base)
            .unwrap_or_else(|| panic!("expected valid file URL for ({input:?}, {base:?})"));
        assert_eq!(
            get_str(&p, "href"),
            expected_href,
            "input={input:?} base={base:?}"
        );
        assert_eq!(
            get_str(&p, "host"),
            expected_host,
            "input={input:?} base={base:?}"
        );
        assert_eq!(
            get_str(&p, "pathname"),
            expected_path,
            "input={input:?} base={base:?}"
        );
        assert_eq!(
            get_str(&p, "origin"),
            "null",
            "file URL must keep opaque origin"
        );
        assert_roundtrip_stable(&host, &p);
    }

    // Non-file single-letter scheme is distinct from a Windows drive relative path.
    let c_scheme = parse(&host, "c:/foo", Some("http://example.org/foo/bar")).unwrap();
    assert_eq!(get_str(&c_scheme, "href"), "c:/foo");
    assert_eq!(get_str(&c_scheme, "protocol"), "c:");
    assert_eq!(get_str(&c_scheme, "pathname"), "/foo");
    assert_roundtrip_stable(&host, &c_scheme);
}

#[test]
fn standard_parsing_special_relative_opaque_and_percent_sets() {
    let host = new_host();

    let triple = parse(&host, "///test", Some("http://example.org/")).unwrap();
    assert_eq!(get_str(&triple, "href"), "http://test/");
    assert_eq!(get_str(&triple, "origin"), "http://test");
    assert_roundtrip_stable(&host, &triple);

    let triple_dots = parse(
        &host,
        "///example.org/../path/../../next",
        Some("http://example.org/"),
    )
    .unwrap();
    assert_eq!(get_str(&triple_dots, "href"), "http://example.org/next");
    assert_roundtrip_stable(&host, &triple_dots);

    // Backslash is not a relative-slash delimiter for non-special schemes.
    let non_spec_rel = parse(&host, "\\a", Some("foo://foo/a")).unwrap();
    assert_eq!(get_str(&non_spec_rel, "href"), "foo://foo/\\a");
    assert_roundtrip_stable(&host, &non_spec_rel);

    // Special vs non-special query percent-encoding for U+0027 (').
    let special_q = parse(&host, "https://host/?a='b'", None).unwrap();
    assert_eq!(get_str(&special_q, "search"), "?a=%27b%27");
    let non_special_q = parse(&host, "custom://host/?a='b'", None).unwrap();
    assert_eq!(get_str(&non_special_q, "search"), "?a='b'");

    // Path percent-encode set encodes U+005E (^).
    let caret_path = parse(&host, "https://host/a^b", None).unwrap();
    assert_eq!(get_str(&caret_path, "pathname"), "/a%5Eb");
    assert_roundtrip_stable(&host, &caret_path);

    // Opaque paths preserve trailing space before ? or # as %20 so clearing query/hash roundtrips.
    let op_q = parse(&host, "non-special:opaque  ?hi", None).unwrap();
    assert_eq!(get_str(&op_q, "href"), "non-special:opaque %20?hi");
    assert_eq!(get_str(&op_q, "pathname"), "opaque %20");
    assert_roundtrip_stable(&host, &op_q);

    let op_cleared = set_part(&host, get_str(&op_q, "href"), "search", "");
    assert_eq!(get_str(&op_cleared, "href"), "non-special:opaque %20");
    assert_roundtrip_stable(&host, &op_cleared);

    // Leading/trailing C0+space trimmed, embedded tabs/newlines stripped, but 0x7F is not trimmed.
    let trimmed = parse(&host, " \x01http://ex\tam\nple.com/p\r1 \x1f", None).unwrap();
    assert_eq!(get_str(&trimmed, "href"), "http://example.com/p1");
    assert!(parse(&host, "\x7fhttp://example.com/", None).is_none());

    // Null-host empty-leading-segment serialization (`/.//`) roundtrips cleanly.
    let slash_dot = parse(&host, "git:/.//a?q#r", None).unwrap();
    assert_eq!(get_str(&slash_dot, "href"), "git:/.//a?q#r");
    assert_eq!(get_str(&slash_dot, "pathname"), "//a");
    assert_roundtrip_stable(&host, &slash_dot);
}

#[test]
fn idna_interoperability_and_strict_host_validation() {
    let host = new_host();

    // Pure-ASCII domains (including xn-- labels) follow WHATWG non-strict ASCII fast path.
    for (input, expected_host) in [
        ("http://a.b.c.xn--pokxncvks", "a.b.c.xn--pokxncvks"),
        ("http://a.b.c.XN--pokxncvks", "a.b.c.xn--pokxncvks"),
        ("https://xn--ab-j1t/x", "xn--ab-j1t"),
        ("https://xn--a/x", "xn--a"),
        ("https://xn--/", "xn--"),
        ("file://xn--/p", "xn--"),
        ("https://xn--ls8h=/x", "xn--ls8h="),
        ("https://xn--1ug.example/x", "xn--1ug.example"),
        ("https://%78%6E--a/x", "xn--a"),
    ] {
        let p = parse(&host, input, None)
            .unwrap_or_else(|| panic!("expected ASCII IDNA URL to parse: {input:?}"));
        assert_eq!(get_str(&p, "hostname"), expected_host, "input={input:?}");
        assert_roundtrip_stable(&host, &p);
    }

    // Non-ASCII domains go through full UTS #46 conversion.
    for (input, expected_host) in [
        ("https://Bücher.de/x", "xn--bcher-kva.de"),
        ("https://faß.ExAmPlE/x", "xn--fa-hia.example"),
        ("https://%E4%BD%A0%E5%A5%BD你好/x", "xn--6qqa088eba"),
        ("https://a%C2%ADb/x", "ab"),
        ("https://<\u{0338}/x", "xn--gdh"),
        ("https://。/x", "."),
        ("https://127。0。0。1/x", "127.0.0.1"),
    ] {
        let p = parse(&host, input, None)
            .unwrap_or_else(|| panic!("expected Unicode IDNA URL to parse: {input:?}"));
        assert_eq!(get_str(&p, "hostname"), expected_host, "input={input:?}");
        assert_roundtrip_stable(&host, &p);
    }

    // Host checks must NEVER be relaxed: invalid hosts, forbidden domain bytes, invalid IPs,
    // and disallowed non-ASCII IDNA inputs must still fail.
    for bad in [
        "https://xn--a.ß/x",
        "https://xn---%-u4o.xn--gff52t/x",
        "https://a%25b.example/",
        "https://a%20b.example/",
        "https://\x1flookout.net/x",
        "https://\u{200d}.example/x",
        "https://\u{fffd}.com/x",
        "https://%C2%AD/",
        "https://％４１.com/",
        "https://example.com／foo/",
        "https://www.lookout.net：80/",
        "https://0.0x1000000/",
        "https://19a.168.0.1/",
        "https://[0:1:2:3:4:5:192.0.02.1]/",
        "https://[192.0.2.1::]/",
        "file://example:1/",
        "file://example%/",
        "javascript://test:test/%0a1",
        "http://user@/path",
        "http://:80/",
    ] {
        assert!(
            parse(&host, bad, None).is_none(),
            "host check was relaxed for invalid URL {bad:?}"
        );
    }
}

#[test]
fn setter_normalization_roundtrips() {
    let host = new_host();

    // Tab/newline stripping in setters (except username/password).
    let p = set_part(&host, "sc://x/", "host", "\t");
    assert_eq!(get_str(&p, "href"), "sc:///");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "https://host:8000/path", "host", "\ttest");
    assert_eq!(get_str(&p, "host"), "test:8000");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "https://host:8000/path", "protocol", "h\r\ntt\tps");
    assert_eq!(get_str(&p, "protocol"), "https:");

    let p = set_part(&host, "https://host/", "username", "a\tb\nc");
    assert_eq!(get_str(&p, "username"), "a%09b%0Ac");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "https://host/", "password", "p\rw");
    assert_eq!(get_str(&p, "password"), "p%0Dw");
    assert_roundtrip_stable(&host, &p);

    // Port setter edge cases: whitespace-only does not clear, digit prefix parses, 0 allowed.
    let p = set_part(&host, "https://domain.com:3000/", "port", "\n\n\t\t");
    assert_eq!(get_str(&p, "port"), "3000");

    let p = set_part(
        &host,
        "https://domain.com:3000/",
        "port",
        "\n\t80\n\t80\n\t",
    );
    assert_eq!(get_str(&p, "port"), "8080");

    let p = set_part(&host, "https://domain.com:3000/", "port", "4wpt");
    assert_eq!(get_str(&p, "port"), "4");

    let p = set_part(&host, "http://example.net:8080/", "port", "0");
    assert_eq!(get_str(&p, "port"), "0");
    assert_roundtrip_stable(&host, &p);

    // Host setter with empty or non-digit port updates hostname and preserves prior port.
    let p = set_part(
        &host,
        "http://example.net:8080/",
        "host",
        "example.com:invalid",
    );
    assert_eq!(get_str(&p, "host"), "example.com:8080");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(
        &host,
        "http://example.net:8080/test",
        "host",
        "[::1]:invalid",
    );
    assert_eq!(get_str(&p, "host"), "[::1]:8080");
    assert_roundtrip_stable(&host, &p);

    // File host/pathname setters and non-special null-host vs empty-host transitions.
    let p = set_part(&host, "file://y/", "host", "loc%41lhost");
    assert_eq!(get_str(&p, "href"), "file:///");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "file:///x", "hostname", "example.net");
    assert_eq!(get_str(&p, "href"), "file://example.net/x");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "file://monkey/", "pathname", "\\\\");
    assert_eq!(get_str(&p, "href"), "file://monkey//");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "non-spec:/.//p", "hostname", "h");
    assert_eq!(get_str(&p, "href"), "non-spec://h//p");
    assert_eq!(get_str(&p, "pathname"), "//p");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "non-spec:/.//p", "hostname", "");
    assert_eq!(get_str(&p, "href"), "non-spec:////p");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "foo:///some/path", "pathname", "");
    assert_eq!(get_str(&p, "href"), "foo://");
    assert_eq!(get_str(&p, "pathname"), "");
    assert_roundtrip_stable(&host, &p);

    let p = set_part(&host, "foo:/some/path", "pathname", "");
    assert_eq!(get_str(&p, "href"), "foo:/");
    assert_eq!(get_str(&p, "pathname"), "/");
    assert_roundtrip_stable(&host, &p);

    // Hostname setter must never accept a port or clear host when credentials/port exist.
    let p = set_part(
        &host,
        "http://example.net/path",
        "hostname",
        "example.com:8080",
    );
    assert_eq!(get_str(&p, "hostname"), "example.net");

    let p = set_part(&host, "sc://user@test/", "host", "");
    assert_eq!(get_str(&p, "href"), "sc://user@test/");

    let p = set_part(&host, "sc://test:12/", "hostname", "");
    assert_eq!(get_str(&p, "href"), "sc://test:12/");

    // Special <-> non-special protocol swaps and file credential/port guards are rejected.
    let p = set_part(&host, "http://test@example.net/", "protocol", "file");
    assert_eq!(get_str(&p, "protocol"), "http:");

    let p = set_part(&host, "https://example.net/", "protocol", "custom");
    assert_eq!(get_str(&p, "protocol"), "https:");

    let p = set_part(&host, "custom://example.net/", "protocol", "https");
    assert_eq!(get_str(&p, "protocol"), "custom:");
}

#[test]
fn origin_never_mixes_auth_or_opaque_schemes() {
    let host = new_host();

    let authed = parse(
        &host,
        "https://user:pass@a.b.c.xn--pokxncvks:8443/sec?x=1#y",
        None,
    )
    .unwrap();
    assert_eq!(
        get_str(&authed, "origin"),
        "https://a.b.c.xn--pokxncvks:8443"
    );
    assert_eq!(get_str(&authed, "username"), "user");
    assert_eq!(get_str(&authed, "password"), "pass");

    let blob_ok = parse(
        &host,
        "blob:https://user:pass@example.com:443/550e8400-e29b-41d4-a716-446655440000",
        None,
    )
    .unwrap();
    assert_eq!(get_str(&blob_ok, "origin"), "https://example.com");

    for opaque in [
        "file:///etc/hosts",
        "file://example.com/etc/hosts",
        "data:text/plain,hello",
        "javascript:void(0)",
        "about:blank",
        "mailto:user@example.com",
        "custom://user:pass@example.com:8080/path",
        "blob:ftp://example.com/id",
        "blob:ws://example.com/id",
        "blob:blob:https://example.com/id",
        "blob:http%3a//example.com/id",
    ] {
        let p = parse(&host, opaque, None).unwrap();
        assert_eq!(
            get_str(&p, "origin"),
            "null",
            "expected opaque origin 'null' for {opaque:?}"
        );
    }
}
