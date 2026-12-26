use anvil_dom::Document;
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::*;
use anvil_webapi::ops_net;
use anvil_webapi::{Host, HostEvent};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

struct MockFetcher {
    requests: Mutex<Vec<Request>>,
    handler: Box<dyn Fn(&Request) -> Result<Response> + Send + Sync>,
    cookies: Mutex<Vec<String>>,
}

impl MockFetcher {
    fn new(handler: impl Fn(&Request) -> Result<Response> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            handler: Box::new(handler),
            cookies: Mutex::new(Vec::new()),
        })
    }
}

impl Fetcher for MockFetcher {
    fn fetch(&self, req: Request, done: FetchCallback) {
        let res = (self.handler)(&req);
        self.requests.lock().unwrap().push(req);
        done(res);
    }
    fn cookies_for_script(&self, url: &str) -> String {
        format!("{url}|{}", self.cookies.lock().unwrap().join("; "))
    }
    fn set_cookie_from_script(&self, url: &str, cookie: &str) {
        self.cookies.lock().unwrap().push(format!("{url}={cookie}"));
    }
}

struct DeferredFetcher {
    pending: Mutex<Vec<(Request, FetchCallback)>>,
}

impl DeferredFetcher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: Mutex::new(Vec::new()),
        })
    }
    fn complete_next(&self, res: Result<Response>) {
        let (_, cb) = self.pending.lock().unwrap().remove(0);
        cb(res);
    }
    fn count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }
}

impl Fetcher for DeferredFetcher {
    fn fetch(&self, req: Request, done: FetchCallback) {
        self.pending.lock().unwrap().push((req, done));
    }
}

fn opts(pairs: &[(&str, Value)]) -> Value {
    let mut m = BTreeMap::new();
    for (k, v) in pairs {
        m.insert((*k).to_string(), v.clone());
    }
    Value::Map(m)
}

#[test]
fn registry_has_all_documented_net_ops() {
    let expected: BTreeSet<&str> = [
        "fetch",
        "fetch_abort",
        "cookie",
        "set_cookie",
        "url_parse",
        "url_set",
    ]
    .into_iter()
    .collect();
    let actual: BTreeSet<&str> = ops_net::OPS.iter().map(|(n, _)| *n).collect();
    assert_eq!(actual.len(), ops_net::OPS.len());
    assert_eq!(actual, expected);

    let host = Host::new(
        Document::new(),
        "https://example.com/",
        Viewport::default(),
        MockFetcher::new(|_| Ok(Response::default())),
    );
    let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
    ops_net::register(&mut rt, &host);
}

#[test]
fn same_origin_fetch_resolves_url_counts_in_flight_and_strips_set_cookie() {
    let fetcher = MockFetcher::new(|req| {
        Ok(Response {
            url: req.url.clone(),
            status: 200,
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Custom".into(), "visible".into()),
                ("Set-Cookie".into(), "secret=1; HttpOnly".into()),
            ],
            body: b"{}".to_vec(),
        })
    });
    let host = Host::new(
        Document::new(),
        "https://example.com/app/index.html",
        Viewport::default(),
        fetcher.clone(),
    );

    ops_net::fetch(
        &host,
        &[
            Value::Num(1.0),
            opts(&[
                ("url", Value::Str("../api/items?q=1".into())),
                ("method", Value::Str("post".into())),
                ("body", Value::Str("payload".into())),
                (
                    "headers",
                    Value::List(vec![Value::List(vec![
                        Value::Str("X-Req".into()),
                        Value::Str("ok".into()),
                    ])]),
                ),
            ]),
        ],
    )
    .unwrap();

    assert_eq!(host.in_flight.get(), 1);
    let reqs = fetcher.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url, "https://example.com/api/items?q=1");
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].body.as_deref(), Some(b"payload".as_slice()));
    assert_eq!(reqs[0].kind, ResourceKind::Fetch);

    let HostEvent::FetchDone { id, result } = host.events_rx.try_recv().unwrap();
    assert_eq!(id, 1);
    let resp = result.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("x-custom"), Some("visible"));
    assert_eq!(resp.header("set-cookie"), None);
}

#[test]
fn cross_origin_simple_cors_and_header_filtering() {
    let fetcher = MockFetcher::new(|req| {
        let acao = if req.url.contains("/allow-star") {
            Some("*")
        } else if req.url.contains("/allow-exact") {
            Some("https://app.example.com")
        } else if req.url.contains("/wrong-origin") {
            Some("https://other.example.com")
        } else {
            None
        };
        let mut headers = vec![
            ("Content-Type".into(), "text/plain".into()),
            ("X-Hidden".into(), "secret".into()),
            ("X-Exposed".into(), "public".into()),
            ("Set-Cookie".into(), "bad=1".into()),
        ];
        if let Some(v) = acao {
            headers.push(("Access-Control-Allow-Origin".into(), v.into()));
            headers.push(("Access-Control-Expose-Headers".into(), "X-Exposed, Set-Cookie".into()));
        }
        Ok(Response {
            url: req.url.clone(),
            status: 200,
            headers,
            body: b"ok".to_vec(),
        })
    });
    let host = Host::new(
        Document::new(),
        "https://app.example.com/page",
        Viewport::default(),
        fetcher.clone(),
    );

    // 1. Missing ACAO -> blocked
    ops_net::fetch(&host, &[Value::Num(1.0), opts(&[("url", Value::Str("https://api.other.test/no-acao".into()))])]).unwrap();
    let HostEvent::FetchDone { id: 1, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);

    // 2. Wrong ACAO -> blocked
    ops_net::fetch(&host, &[Value::Num(2.0), opts(&[("url", Value::Str("https://api.other.test/wrong-origin".into()))])]).unwrap();
    let HostEvent::FetchDone { id: 2, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);

    // 3. ACAO '*' -> allowed, only safelisted + exposed headers survive, never Set-Cookie
    ops_net::fetch(&host, &[Value::Num(3.0), opts(&[("url", Value::Str("https://api.other.test/allow-star".into()))])]).unwrap();
    let HostEvent::FetchDone { id: 3, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    let resp = result.unwrap();
    assert_eq!(resp.header("content-type"), Some("text/plain"));
    assert_eq!(resp.header("x-exposed"), Some("public"));
    assert_eq!(resp.header("x-hidden"), None);
    assert_eq!(resp.header("set-cookie"), None);

    // 4. Credentials 'include' with ACAO '*' -> blocked
    ops_net::fetch(
        &host,
        &[
            Value::Num(4.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/allow-star".into())),
                ("credentials", Value::Str("include".into())),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 4, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);

    // 5. Non-Fetch kind (image) bypasses CORS
    ops_net::fetch(
        &host,
        &[
            Value::Num(5.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/no-acao".into())),
                ("kind", Value::Str("image".into())),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 5, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap().status, 200);

    // Verify Origin header was sent on cross-origin Fetch
    let reqs = fetcher.requests.lock().unwrap();
    assert!(reqs[0]
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("origin") && v == "https://app.example.com"));
}

#[test]
fn cross_origin_preflight_pass_and_fail_and_redirect_guard() {
    let fetcher = MockFetcher::new(|req| {
        if req.method == "OPTIONS" {
            let allow_hdrs = if req.url.contains("/allow-all") {
                "X-Token"
            } else {
                "*"
            };
            return Ok(Response {
                url: req.url.clone(),
                status: 204,
                headers: vec![
                    ("Access-Control-Allow-Origin".into(), "*".into()),
                    ("Access-Control-Allow-Methods".into(), "DELETE, PUT".into()),
                    ("Access-Control-Allow-Headers".into(), allow_hdrs.into()),
                ],
                body: vec![],
            });
        }
        if req.url.contains("/redir-cross") {
            return Ok(Response {
                url: "https://evil.test/secret".into(),
                status: 200,
                headers: vec![],
                body: b"secret".to_vec(),
            });
        }
        Ok(Response {
            url: req.url.clone(),
            status: 200,
            headers: vec![("Access-Control-Allow-Origin".into(), "*".into())],
            body: b"deleted".to_vec(),
        })
    });

    let host = Host::new(
        Document::new(),
        "https://app.example.com/",
        Viewport::default(),
        fetcher.clone(),
    );

    // Preflight passes for DELETE + X-Token
    ops_net::fetch(
        &host,
        &[
            Value::Num(1.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/allow-all".into())),
                ("method", Value::Str("DELETE".into())),
                (
                    "headers",
                    Value::List(vec![Value::List(vec![
                        Value::Str("X-Token".into()),
                        Value::Str("abc".into()),
                    ])]),
                ),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 1, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap().body, b"deleted");
    {
        let reqs = fetcher.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "OPTIONS");
        assert_eq!(reqs[1].method, "DELETE");
    }

    // Authorization cannot be matched by wildcard '*' in ACAH
    ops_net::fetch(
        &host,
        &[
            Value::Num(2.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/wildcard".into())),
                (
                    "headers",
                    Value::List(vec![Value::List(vec![
                        Value::Str("Authorization".into()),
                        Value::Str("Bearer tok".into()),
                    ])]),
                ),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 2, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);

    // Same-origin request that redirects cross-origin without ACAO is blocked
    ops_net::fetch(
        &host,
        &[
            Value::Num(3.0),
            opts(&[("url", Value::Str("/redir-cross".into()))]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 3, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);
}

#[test]
fn fetch_abort_cancels_once_and_rejects_bad_requests() {
    let fetcher = DeferredFetcher::new();
    let host = Host::new(
        Document::new(),
        "https://example.com/",
        Viewport::default(),
        fetcher.clone(),
    );

    ops_net::fetch(&host, &[Value::Num(7.0), opts(&[("url", Value::Str("/slow".into()))])]).unwrap();
    assert_eq!(host.in_flight.get(), 1);
    assert_eq!(fetcher.count(), 1);

    // Duplicate active id fails
    assert!(
        ops_net::fetch(&host, &[Value::Num(7.0), opts(&[("url", Value::Str("/other".into()))])])
            .is_err()
    );

    // Abort sends AbortError immediately
    ops_net::fetch_abort(&host, &[Value::Num(7.0)]).unwrap();
    let HostEvent::FetchDone { id: 7, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert!(result.unwrap_err().message.contains("AbortError"));

    // Late completion from network thread does not produce a duplicate event
    fetcher.complete_next(Ok(Response {
        url: "https://example.com/slow".into(),
        status: 200,
        headers: vec![],
        body: b"late".to_vec(),
    }));
    assert!(host.events_rx.try_recv().is_err());

    // Aborting unknown id is a no-op
    ops_net::fetch_abort(&host, &[Value::Num(999.0)]).unwrap();

    // Bad fetch args / blocked schemes / forbidden methods / GET with body / CRLF injection
    assert!(ops_net::fetch(&host, &[Value::Num(10.0), opts(&[("url", Value::Str("file:///etc/passwd".into()))])]).is_err());
    assert!(ops_net::fetch(&host, &[Value::Num(11.0), opts(&[("url", Value::Str("javascript:alert(1)".into()))])]).is_err());
    assert!(ops_net::fetch(&host, &[Value::Num(12.0), opts(&[("url", Value::Str("/x".into())), ("method", Value::Str("TRACE".into()))])]).is_err());
    assert!(ops_net::fetch(&host, &[Value::Num(13.0), opts(&[("url", Value::Str("/x".into())), ("method", Value::Str("GET".into())), ("body", Value::Str("x".into()))])]).is_err());
    assert!(ops_net::fetch(&host, &[Value::Num(14.0), opts(&[("url", Value::Str("/x".into())), ("headers", Value::List(vec![Value::List(vec![Value::Str("X-Bad".into()), Value::Str("a\r\nb".into())])]))])]).is_err());
}

#[test]
fn cookies_and_url_parse_set() {
    let fetcher = MockFetcher::new(|_| Ok(Response::default()));
    let host = Host::new(
        Document::new(),
        "https://example.com/page",
        Viewport::default(),
        fetcher,
    );

    ops_net::set_cookie(&host, &[Value::Str("a=1".into())]).unwrap();
    assert_eq!(
        ops_net::cookie(&host, &[]).unwrap(),
        Value::Str("https://example.com/page|https://example.com/page=a=1".into())
    );

    // Opaque origin ignores cookies
    *host.url.borrow_mut() = "about:blank".into();
    ops_net::set_cookie(&host, &[Value::Str("b=2".into())]).unwrap();
    assert_eq!(ops_net::cookie(&host, &[]).unwrap(), Value::Str(String::new()));

    // url_parse
    let Value::Map(p) = ops_net::url_parse(
        &host,
        &[
            Value::Str("sub/page?a=1#top".into()),
            Value::Str("https://user:pass@example.com:8443/dir/index.html".into()),
        ],
    )
    .unwrap()
    else {
        panic!("expected map");
    };
    assert_eq!(p.get("protocol"), Some(&Value::Str("https:".into())));
    assert_eq!(p.get("username"), Some(&Value::Str("user".into())));
    assert_eq!(p.get("password"), Some(&Value::Str("pass".into())));
    assert_eq!(p.get("host"), Some(&Value::Str("example.com:8443".into())));
    assert_eq!(p.get("hostname"), Some(&Value::Str("example.com".into())));
    assert_eq!(p.get("port"), Some(&Value::Str("8443".into())));
    assert_eq!(p.get("pathname"), Some(&Value::Str("/dir/sub/page".into())));
    assert_eq!(p.get("search"), Some(&Value::Str("?a=1".into())));
    assert_eq!(p.get("hash"), Some(&Value::Str("#top".into())));
    assert_eq!(p.get("origin"), Some(&Value::Str("https://example.com:8443".into())));

    // Default port omitted, empty ? and # become ""
    let Value::Map(p2) = ops_net::url_parse(
        &host,
        &[Value::Str("https://example.com:443/?#".into()), Value::Null],
    )
    .unwrap()
    else {
        panic!("expected map");
    };
    assert_eq!(p2.get("port"), Some(&Value::Str("".into())));
    assert_eq!(p2.get("host"), Some(&Value::Str("example.com".into())));
    assert_eq!(p2.get("search"), Some(&Value::Str("".into())));
    assert_eq!(p2.get("hash"), Some(&Value::Str("".into())));

    // Invalid URL returns Null
    assert_eq!(
        ops_net::url_parse(&host, &[Value::Str("://not-a-url".into()), Value::Null]).unwrap(),
        Value::Null
    );

    // url_set updates components including IPv6 host
    let mut href = "https://example.com/old".to_string();
    for (part, val, expected_field, expected_val) in [
        ("protocol", "http:", "protocol", "http:"),
        ("username", "alice", "username", "alice"),
        ("password", "pw", "password", "pw"),
        ("host", "[::1]:9090", "host", "[::1]:9090"),
        ("pathname", "/new/path", "pathname", "/new/path"),
        ("search", "k=v", "search", "?k=v"),
        ("hash", "sec", "hash", "#sec"),
        ("port", "", "port", ""),
    ] {
        let Value::Map(m) = ops_net::url_set(
            &host,
            &[
                Value::Str(href.clone()),
                Value::Str(part.into()),
                Value::Str(val.into()),
            ],
        )
        .unwrap()
        else {
            panic!("expected map for part {part}");
        };
        assert_eq!(
            m.get(expected_field),
            Some(&Value::Str(expected_val.into())),
            "failed on part {part}"
        );
        href = m.get("href").unwrap().as_str().unwrap().to_string();
    }

    assert!(ops_net::url_set(
        &host,
        &[
            Value::Str("https://example.com/".into()),
            Value::Str("bogus".into()),
            Value::Str("x".into()),
        ]
    )
    .is_err());

    // Hostname commits before the port state. A bad port retains the old port.
    let Value::Map(updated) = ops_net::url_set(
        &host,
        &[
            Value::Str("https://example.com:8080/a".into()),
            Value::Str("host".into()),
            Value::Str("other.test:99999".into()),
        ],
    )
    .unwrap()
    else {
        panic!("expected map");
    };
    assert_eq!(updated.get("host"), Some(&Value::Str("other.test:8080".into())));
    assert_eq!(updated.get("href"), Some(&Value::Str("https://other.test:8080/a".into())));
    assert!(matches!(ops_net::url_parse(&host, &[Value::Str("https://other.test:99999/a".into())]).unwrap(), Value::Null));
}

#[test]
fn cors_multiple_acao_modes_empty_url_and_abort_during_preflight() {
    let fetcher = MockFetcher::new(|req| {
        if req.url.contains("/dup-acao") {
            return Ok(Response {
                url: req.url.clone(),
                status: 200,
                headers: vec![
                    ("Access-Control-Allow-Origin".into(), "*".into()),
                    ("Access-Control-Allow-Origin".into(), "https://app.example.com".into()),
                ],
                body: b"dup".to_vec(),
            });
        }
        Ok(Response {
            url: req.url.clone(),
            status: 200,
            headers: vec![("X-Secret".into(), "1".into())],
            body: b"body".to_vec(),
        })
    });
    let host = Host::new(
        Document::new(),
        "https://app.example.com/page",
        Viewport::default(),
        fetcher.clone(),
    );

    // Empty URL resolves to current page URL
    ops_net::fetch(&host, &[Value::Num(1.0), opts(&[("url", Value::Str("".into()))])]).unwrap();
    let HostEvent::FetchDone { id: 1, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap().url, "https://app.example.com/page");

    // Duplicate Access-Control-Allow-Origin headers are rejected
    ops_net::fetch(&host, &[Value::Num(2.0), opts(&[("url", Value::Str("https://api.other.test/dup-acao".into()))])]).unwrap();
    let HostEvent::FetchDone { id: 2, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);

    // mode: "same-origin" blocks cross-origin without hitting fetcher
    let before_count = fetcher.requests.lock().unwrap().len();
    ops_net::fetch(
        &host,
        &[
            Value::Num(3.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/any".into())),
                ("mode", Value::Str("same-origin".into())),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 3, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Blocked);
    assert_eq!(fetcher.requests.lock().unwrap().len(), before_count);

    // mode: "no-cors" yields opaque response (status 0, empty body and headers)
    ops_net::fetch(
        &host,
        &[
            Value::Num(4.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/opaque".into())),
                ("mode", Value::Str("no-cors".into())),
            ]),
        ],
    )
    .unwrap();
    let HostEvent::FetchDone { id: 4, result } = host.events_rx.try_recv().unwrap() else { panic!() };
    let opaque = result.unwrap();
    assert_eq!(opaque.status, 0);
    assert!(opaque.body.is_empty());
    assert!(opaque.headers.is_empty());

    // Abort during preflight stops the second request from ever being dispatched
    let deferred = DeferredFetcher::new();
    let host2 = Host::new(
        Document::new(),
        "https://app.example.com/",
        Viewport::default(),
        deferred.clone(),
    );
    ops_net::fetch(
        &host2,
        &[
            Value::Num(1.0),
            opts(&[
                ("url", Value::Str("https://api.other.test/del".into())),
                ("method", Value::Str("DELETE".into())),
            ]),
        ],
    )
    .unwrap();
    assert_eq!(deferred.count(), 1);
    ops_net::fetch_abort(&host2, &[Value::Num(1.0)]).unwrap();
    let HostEvent::FetchDone { id: 1, result } = host2.events_rx.try_recv().unwrap() else { panic!() };
    assert!(result.unwrap_err().message.contains("AbortError"));

    // Completing preflight after abort must NOT dispatch actual DELETE
    deferred.complete_next(Ok(Response {
        url: "https://api.other.test/del".into(),
        status: 204,
        headers: vec![
            ("Access-Control-Allow-Origin".into(), "*".into()),
            ("Access-Control-Allow-Methods".into(), "DELETE".into()),
        ],
        body: vec![],
    }));
    assert_eq!(deferred.count(), 0);
    assert!(host2.events_rx.try_recv().is_err());
}
