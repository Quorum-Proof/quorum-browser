use super::*;
use crate::cookies::{CookieJar, SameSiteContext};
use crate::{Client, Cookie, NetConfig, NetOptions};
use anvil_types::{BrowserCookie, ErrorKind, Fetcher, Request, ResourceKind};
use bytes::Bytes;
use http::{Response as HttpResponse, StatusCode};
use http_body_util::Full;
use std::sync::atomic::Ordering;
use url::Url;

#[test]
fn cookies_rfc6265bis_domain_path_expiry_public_suffix_and_prefixes() {
    let jar = CookieJar::new();
    let now = 1_800_000_000i64; // fixed reference time (Jan 2027)

    let u_sub = Url::parse("https://app.example.com/dir/page").unwrap();
    let u_other_sub = Url::parse("https://api.example.com/dir/sub").unwrap();
    let u_co_uk = Url::parse("https://evil.co.uk/").unwrap();
    let u_gh = Url::parse("https://foo.github.io/").unwrap();
    let u_http = Url::parse("http://app.example.com/dir/page").unwrap();

    // Public suffix cookies must be rejected!
    jar.store_cookie_at(&u_co_uk, "bad=1; Domain=co.uk", true, now);
    jar.store_cookie_at(&u_gh, "bad2=1; Domain=github.io", true, now);
    jar.store_cookie_at(&u_sub, "bad3=1; Domain=com", true, now);
    assert!(jar.snapshot().is_empty(), "public suffix cookies were stored!");

    // Domain cookie for example.com matches both app.example.com and api.example.com.
    jar.store_cookie_at(
        &u_sub,
        "shared=yes; Domain=example.com; Path=/; Max-Age=3600",
        true,
        now,
    );
    // Host-only cookie matches only app.example.com, default path /dir.
    jar.store_cookie_at(&u_sub, "hostonly=1; HttpOnly", true, now);
    // Longer path cookie sorts before shorter path cookie.
    jar.store_cookie_at(&u_sub, "deep=2; Path=/dir/page", true, now);
    // Path boundary check: /dir must NOT match /directory.
    let u_dir_prefix_trap = Url::parse("https://app.example.com/directory").unwrap();

    // Secure & prefixes rejected over HTTP.
    jar.store_cookie_at(&u_http, "sec=1; Secure", true, now);
    jar.store_cookie_at(&u_http, "__Secure-a=1; Secure", true, now);
    jar.store_cookie_at(&u_http, "__Host-a=1; Secure; Path=/", true, now);

    // __Secure- and __Host- rules over HTTPS.
    jar.store_cookie_at(&u_sub, "__Secure-ok=1; Secure", true, now);
    jar.store_cookie_at(&u_sub, "__Secure-missing-flag=1", true, now); // rejected
    jar.store_cookie_at(&u_sub, "__Host-ok=1; Secure; Path=/", true, now);
    jar.store_cookie_at(&u_sub, "__Host-bad-path=1; Secure; Path=/dir", true, now); // rejected
    jar.store_cookie_at(
        &u_sub,
        "__Host-bad-domain=1; Secure; Path=/; Domain=app.example.com",
        true,
        now,
    ); // rejected

    // SameSite=None without Secure rejected; with Secure accepted.
    jar.store_cookie_at(&u_sub, "ss_bad=1; SameSite=None", true, now);
    jar.store_cookie_at(&u_sub, "ss_ok=1; SameSite=None; Secure", true, now);
    jar.store_cookie_at(&u_sub, "ss_strict=1; SameSite=Strict", true, now);
    jar.store_cookie_at(&u_sub, "ss_default=1", true, now); // defaults to Lax

    // Verify stored names.
    let names: Vec<String> = jar.snapshot().into_iter().map(|c| c.name).collect();
    assert!(names.contains(&"shared".into()));
    assert!(names.contains(&"hostonly".into()));
    assert!(names.contains(&"deep".into()));
    assert!(names.contains(&"__Secure-ok".into()));
    assert!(names.contains(&"__Host-ok".into()));
    assert!(names.contains(&"ss_ok".into()));
    assert!(names.contains(&"ss_strict".into()));
    assert!(names.contains(&"ss_default".into()));
    assert!(!names.contains(&"sec".into()));
    assert!(!names.contains(&"__Secure-a".into()));
    assert!(!names.contains(&"__Host-a".into()));
    assert!(!names.contains(&"__Secure-missing-flag".into()));
    assert!(!names.contains(&"__Host-bad-path".into()));
    assert!(!names.contains(&"__Host-bad-domain".into()));
    assert!(!names.contains(&"ss_bad".into()));

    // Check path ordering and host-only scoping.
    let hdr_sub = jar
        .cookie_header_for_request(&u_sub, SameSiteContext::same_site())
        .unwrap();
    let deep_pos = hdr_sub.find("deep=2").unwrap();
    let hostonly_pos = hdr_sub.find("hostonly=1").unwrap();
    let shared_pos = hdr_sub.find("shared=yes").unwrap();
    assert!(deep_pos < hostonly_pos && hostonly_pos < shared_pos, "order: {hdr_sub}");

    // Other subdomain gets `shared` but NOT `hostonly` or `__Host-ok`.
    let hdr_api = jar
        .cookie_header_for_request(&u_other_sub, SameSiteContext::same_site())
        .unwrap();
    assert!(hdr_api.contains("shared=yes"));
    assert!(!hdr_api.contains("hostonly=1"));
    assert!(!hdr_api.contains("__Host-ok=1"));

    // /directory must NOT receive /dir cookie.
    let hdr_trap = jar
        .cookie_header_for_request(&u_dir_prefix_trap, SameSiteContext::same_site())
        .unwrap();
    assert!(!hdr_trap.contains("hostonly=1"));
    assert!(hdr_trap.contains("shared=yes"));

    // HTTP request to app.example.com must NOT receive Secure cookies.
    let hdr_http = jar
        .cookie_header_for_request(&u_http, SameSiteContext::same_site())
        .unwrap();
    assert!(!hdr_http.contains("__Secure-ok"));
    assert!(!hdr_http.contains("__Host-ok"));
    assert!(!hdr_http.contains("ss_ok"));
    assert!(hdr_http.contains("shared=yes"));

    // SameSite cross-site matrix:
    // 1. Cross-site top-level safe GET -> Lax & None sent; Strict NOT sent.
    let cs_nav = SameSiteContext {
        is_same_site: false,
        is_top_level_navigation: true,
        is_safe_method: true,
    };
    let hdr_cs_nav = jar.cookie_header_for_request(&u_sub, cs_nav).unwrap();
    assert!(hdr_cs_nav.contains("ss_ok=1"));
    assert!(hdr_cs_nav.contains("ss_default=1"));
    assert!(!hdr_cs_nav.contains("ss_strict=1"));

    // 2. Cross-site POST / Fetch -> ONLY None sent; Lax & Strict NOT sent.
    let cs_post = SameSiteContext {
        is_same_site: false,
        is_top_level_navigation: false,
        is_safe_method: false,
    };
    let hdr_cs_post = jar.cookie_header_for_request(&u_sub, cs_post).unwrap();
    assert!(hdr_cs_post.contains("ss_ok=1"));
    assert!(!hdr_cs_post.contains("ss_default=1"));
    assert!(!hdr_cs_post.contains("ss_strict=1"));

    // Max-Age=0 deletes existing cookie (and takes precedence over future Expires).
    jar.store_cookie_at(
        &u_sub,
        "deep=gone; Path=/dir/page; Expires=Wed, 09 Jun 2035 10:18:14 GMT; Max-Age=0",
        true,
        now,
    );
    let hdr_after_del = jar
        .cookie_header_for_request(&u_sub, SameSiteContext::same_site())
        .unwrap();
    assert!(!hdr_after_del.contains("deep="));

    // Past Expires deletes cookie.
    jar.store_cookie_at(
        &u_sub,
        "shared=old; Domain=example.com; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
        true,
        now,
    );
    assert!(!jar.snapshot().iter().any(|c| c.name == "shared"));
}

#[test]
fn cookies_end_to_end_https_script_and_httponly_protection() {
    let (srv, roots) = spawn_tls_server(
        vec!["127.0.0.1".into()],
        vec![b"http/1.1".to_vec()],
        |req| async move {
            match req.uri().path() {
                "/login" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", "/me")
                    .header("set-cookie", "sid=secret123; Secure; HttpOnly; Path=/")
                    .header("set-cookie", "theme=dark; Secure; Path=/")
                    .header("set-cookie", "__Host-csrf=xyz; Secure; Path=/")
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                "/me" => {
                    let c = req
                        .headers()
                        .get("cookie")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    text_resp(StatusCode::OK, c)
                }
                _ => text_resp(StatusCode::NOT_FOUND, "missing"),
            }
        },
    );

    let client = Client::new_for_test(
        NetConfig {
            allow_private: true,
            ..Default::default()
        },
        NetOptions::default(),
        Some(roots),
        None,
        None,
        None,
    )
    .expect("client");

    // Redirect sets cookies and sends them immediately on /me.
    let resp = client
        .fetch_blocking(Request::get(srv.https_url("/login"), ResourceKind::Document))
        .expect("login redirect");
    assert_eq!(resp.status, 200);
    let echoed = String::from_utf8(resp.body).unwrap();
    assert!(echoed.contains("sid=secret123"), "got: {echoed}");
    assert!(echoed.contains("theme=dark"), "got: {echoed}");
    assert!(echoed.contains("__Host-csrf=xyz"), "got: {echoed}");

    // cookies_for_script MUST omit HttpOnly `sid`!
    let js_cookies = client.cookies_for_script(&srv.https_url("/me"));
    assert!(!js_cookies.contains("sid="), "HttpOnly leaked to script: {js_cookies}");
    assert!(js_cookies.contains("theme=dark"), "got: {js_cookies}");
    assert!(js_cookies.contains("__Host-csrf=xyz"), "got: {js_cookies}");

    // Script cannot set an HttpOnly cookie OR overwrite an existing HttpOnly cookie!
    client.set_cookie_from_script(&srv.https_url("/me"), "sid=hacked; Path=/");
    client.set_cookie_from_script(&srv.https_url("/me"), "evil=1; HttpOnly; Path=/");
    client.set_cookie_from_script(&srv.https_url("/me"), "js_ok=42; Path=/");

    let all = client.cookies();
    assert_eq!(
        all.iter().find(|c| c.name == "sid").map(|c| c.value.as_str()),
        Some("secret123"),
        "script overwrote HttpOnly cookie!"
    );
    assert!(!all.iter().any(|c| c.name == "evil"), "script created HttpOnly cookie!");
    assert!(client
        .cookies_for_script(&srv.https_url("/me"))
        .contains("js_ok=42"));

    // End-to-end SameSite enforcement on HTTP requests with cross-site Origin header.
    let ss_srv = spawn_http_server(|req| async move {
        match req.uri().path() {
            "/set" => HttpResponse::builder()
                .status(StatusCode::OK)
                .header("set-cookie", "strict_c=1; SameSite=Strict; Path=/")
                .header("set-cookie", "lax_c=1; SameSite=Lax; Path=/")
                .body(Full::new(Bytes::from_static(b"ok")))
                .unwrap(),
            "/check" => {
                let c = req
                    .headers()
                    .get("cookie")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                text_resp(StatusCode::OK, c)
            }
            _ => text_resp(StatusCode::NOT_FOUND, "nope"),
        }
    });
    let ss_client = local_client();
    ss_client
        .fetch_blocking(Request::get(ss_srv.url("/set"), ResourceKind::Document))
        .unwrap();

    // Cross-site top-level Document GET: sends Lax, omits Strict.
    let mut cs_doc = Request::get(ss_srv.url("/check"), ResourceKind::Document);
    cs_doc
        .headers
        .push(("Referer".into(), "http://evil.example/page".into()));
    let r_doc = ss_client.fetch_blocking(cs_doc).unwrap();
    let doc_body = String::from_utf8(r_doc.body).unwrap();
    assert!(doc_body.contains("lax_c=1"), "expected lax_c on top-level GET: {doc_body}");
    assert!(!doc_body.contains("strict_c=1"), "strict_c leaked cross-site: {doc_body}");

    // Cross-site Fetch POST: omits BOTH Strict and Lax.
    let mut cs_post = Request::get(ss_srv.url("/check"), ResourceKind::Fetch);
    cs_post.method = "POST".into();
    cs_post
        .headers
        .push(("Origin".into(), "http://evil.example".into()));
    let r_post = ss_client.fetch_blocking(cs_post).unwrap();
    let post_body = String::from_utf8(r_post.body).unwrap();
    assert!(!post_body.contains("lax_c=1"), "lax_c leaked on cross-site POST: {post_body}");
    assert!(!post_body.contains("strict_c=1"), "strict_c leaked on cross-site POST: {post_body}");

    // set_cookies replaces jar cleanly.
    client.set_cookies(vec![Cookie {
        name: "manual".into(),
        value: "v1".into(),
        domain: "127.0.0.1".into(),
        path: "/".into(),
        expires: None,
        secure: false,
        http_only: false,
        same_site: "Lax".into(),
    }]);
    assert_eq!(client.cookies().len(), 1);
    assert_eq!(client.cookies()[0].name, "manual");
}

#[test]
fn cache_max_age_etag_last_modified_no_store_and_size_limit() {
    let srv = spawn_http_server(|req| async move {
        let path = req.uri().path();
        match path {
            "/max-age" => HttpResponse::builder()
                .status(StatusCode::OK)
                .header("cache-control", "max-age=60")
                .body(Full::new(Bytes::from_static(b"cached-body")))
                .unwrap(),
            "/etag" => {
                if req
                    .headers()
                    .get("if-none-match")
                    .and_then(|v| v.to_str().ok())
                    == Some("\"v1\"")
                {
                    return HttpResponse::builder()
                        .status(StatusCode::NOT_MODIFIED)
                        .header("etag", "\"v1\"")
                        .header("x-revalidated", "yes")
                        .body(Full::new(Bytes::new()))
                        .unwrap();
                }
                HttpResponse::builder()
                    .status(StatusCode::OK)
                    .header("cache-control", "no-cache")
                    .header("etag", "\"v1\"")
                    .body(Full::new(Bytes::from_static(b"etag-body")))
                    .unwrap()
            }
            "/last-mod" => {
                let lm = "Wed, 21 Oct 2025 07:28:00 GMT";
                if req
                    .headers()
                    .get("if-modified-since")
                    .and_then(|v| v.to_str().ok())
                    == Some(lm)
                {
                    return HttpResponse::builder()
                        .status(StatusCode::NOT_MODIFIED)
                        .header("last-modified", lm)
                        .body(Full::new(Bytes::new()))
                        .unwrap();
                }
                HttpResponse::builder()
                    .status(StatusCode::OK)
                    .header("cache-control", "no-cache")
                    .header("last-modified", lm)
                    .body(Full::new(Bytes::from_static(b"lm-body")))
                    .unwrap()
            }
            "/no-store" => HttpResponse::builder()
                .status(StatusCode::OK)
                .header("cache-control", "no-store, max-age=60")
                .body(Full::new(Bytes::from_static(b"fresh-only")))
                .unwrap(),
            p if p.starts_with("/item/") => HttpResponse::builder()
                .status(StatusCode::OK)
                .header("cache-control", "max-age=60")
                .body(Full::new(Bytes::from(vec![b'Z'; 100])))
                .unwrap(),
            _ => text_resp(StatusCode::OK, "ok"),
        }
    });

    let client = local_client();

    // 1. max-age serves 2nd request from cache (server hits stay 1).
    let r1 = client
        .fetch_blocking(Request::get(srv.url("/max-age"), ResourceKind::Fetch))
        .unwrap();
    let r2 = client
        .fetch_blocking(Request::get(srv.url("/max-age"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(r1.body, b"cached-body");
    assert_eq!(r2.body, b"cached-body");
    assert_eq!(srv.requests.load(Ordering::SeqCst), 1);

    // 2. POST invalidates cached entry for /max-age.
    let mut post_req = Request::get(srv.url("/max-age"), ResourceKind::Fetch);
    post_req.method = "POST".into();
    client.fetch_blocking(post_req).unwrap();
    assert_eq!(srv.requests.load(Ordering::SeqCst), 2);
    client
        .fetch_blocking(Request::get(srv.url("/max-age"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(
        srv.requests.load(Ordering::SeqCst),
        3,
        "POST should have invalidated cache"
    );

    // 3. ETag + 304 revalidation returns 200 with cached body and merged header.
    let e1 = client
        .fetch_blocking(Request::get(srv.url("/etag"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(e1.status, 200);
    assert_eq!(e1.body, b"etag-body");
    let e2 = client
        .fetch_blocking(Request::get(srv.url("/etag"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(e2.status, 200);
    assert_eq!(e2.body, b"etag-body");
    assert_eq!(e2.header("x-revalidated"), Some("yes"));

    // 4. Last-Modified + 304 revalidation.
    let l1 = client
        .fetch_blocking(Request::get(srv.url("/last-mod"), ResourceKind::Fetch))
        .unwrap();
    let l2 = client
        .fetch_blocking(Request::get(srv.url("/last-mod"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(l1.body, b"lm-body");
    assert_eq!(l2.status, 200);
    assert_eq!(l2.body, b"lm-body");

    // 5. no-store never caches.
    let before = srv.requests.load(Ordering::SeqCst);
    client
        .fetch_blocking(Request::get(srv.url("/no-store"), ResourceKind::Fetch))
        .unwrap();
    client
        .fetch_blocking(Request::get(srv.url("/no-store"), ResourceKind::Fetch))
        .unwrap();
    assert_eq!(srv.requests.load(Ordering::SeqCst), before + 2);

    // 6. Cache size limit enforces LRU eviction.
    let tiny_cache_client = local_client_with_opts(
        NetConfig {
            allow_private: true,
            ..Default::default()
        },
        NetOptions {
            cache_max_bytes: 550,
            ..Default::default()
        },
    );
    for i in 1..=4 {
        tiny_cache_client
            .fetch_blocking(Request::get(srv.url(&format!("/item/{i}")), ResourceKind::Fetch))
            .unwrap();
    }
    assert!(
        tiny_cache_client.state.cache.current_bytes() <= 550,
        "cache exceeded limit: {}",
        tiny_cache_client.state.cache.current_bytes()
    );
    assert!(
        tiny_cache_client.state.cache.len() < 4,
        "expected older entries to be evicted"
    );
}

#[test]
fn robots_txt_and_block_hosts_enforced() {
    let robots_hits = Arc::new(AtomicUsize::new(0));
    let rh = robots_hits.clone();
    let srv = spawn_http_server(move |req| {
        let rh = rh.clone();
        async move {
            match req.uri().path() {
                "/robots.txt" => {
                    rh.fetch_add(1, Ordering::SeqCst);
                    text_resp(
                        StatusCode::OK,
                        "User-Agent: *\nDisallow: /\n\nUser-Agent: Anvil\nDisallow: /private/\nAllow: /private/open\nDisallow: /*.secret$\n",
                    )
                }
                p => text_resp(StatusCode::OK, format!("page:{p}")),
            }
        }
    });

    let robots_client = Client::new(NetConfig {
        allow_private: true,
        obey_robots: true,
        ..Default::default()
    })
    .expect("robots client");

    // /private/secret disallowed by Anvil group.
    let e1 = robots_client
        .fetch_blocking(Request::get(srv.url("/private/secret"), ResourceKind::Document))
        .expect_err("robots should block /private/secret");
    assert_eq!(e1.kind, ErrorKind::Blocked, "got: {e1}");

    // /private/open explicitly allowed by longer Allow rule.
    let ok1 = robots_client
        .fetch_blocking(Request::get(srv.url("/private/open"), ResourceKind::Document))
        .expect("/private/open allowed");
    assert_eq!(ok1.body, b"page:/private/open");

    // Wildcard + $ anchor blocks /doc.secret, allows /doc.secret.txt.
    assert_eq!(
        robots_client
            .fetch_blocking(Request::get(srv.url("/doc.secret"), ResourceKind::Document))
            .expect_err("wildcard anchor")
            .kind,
        ErrorKind::Blocked
    );
    assert_eq!(
        robots_client
            .fetch_blocking(Request::get(
                srv.url("/doc.secret.txt"),
                ResourceKind::Document,
            ))
            .expect("non-anchored suffix ok")
            .status,
        200
    );

    // /robots.txt cached per origin (fetched only once).
    assert_eq!(robots_hits.load(Ordering::SeqCst), 1);

    // /robots.txt returning 404 allows all; 500 disallows all.
    let srv_404 = spawn_http_server(|req| async move {
        if req.uri().path() == "/robots.txt" {
            text_resp(StatusCode::NOT_FOUND, "no robots")
        } else {
            text_resp(StatusCode::OK, "allowed-404")
        }
    });
    assert_eq!(
        robots_client
            .fetch_blocking(Request::get(srv_404.url("/any"), ResourceKind::Document))
            .expect("404 robots allows")
            .body,
        b"allowed-404"
    );

    let srv_500 = spawn_http_server(|req| async move {
        if req.uri().path() == "/robots.txt" {
            text_resp(StatusCode::INTERNAL_SERVER_ERROR, "err")
        } else {
            text_resp(StatusCode::OK, "should-block")
        }
    });
    assert_eq!(
        robots_client
            .fetch_blocking(Request::get(srv_500.url("/any"), ResourceKind::Document))
            .expect_err("500 robots disallows")
            .kind,
        ErrorKind::Blocked
    );

    // With obey_robots=false, /private/secret succeeds.
    let no_robots_client = local_client();
    assert_eq!(
        no_robots_client
            .fetch_blocking(Request::get(srv.url("/private/secret"), ResourceKind::Document))
            .expect("robots disabled")
            .status,
        200
    );

    // block_hosts enforcement (exact, subdomain, wildcard, and on redirect).
    let srv2 = spawn_http_server(|_req| async { text_resp(StatusCode::OK, "ok") });
    let blocked_client = Client::new(NetConfig {
        allow_private: true,
        block_hosts: vec!["127.0.0.1".into(), "*.ads.example".into(), "tracker.test".into()],
        ..Default::default()
    })
    .expect("blocked client");

    assert_eq!(
        blocked_client
            .fetch_blocking(Request::get(srv2.url("/"), ResourceKind::Document))
            .expect_err("127.0.0.1 blocked")
            .kind,
        ErrorKind::Blocked
    );
    assert_eq!(srv2.requests.load(Ordering::SeqCst), 0);
    assert_eq!(
        blocked_client
            .fetch_blocking(Request::get("http://sub.ads.example/a", ResourceKind::Script))
            .expect_err("wildcard blocked")
            .kind,
        ErrorKind::Blocked
    );
    assert_eq!(
        blocked_client
            .fetch_blocking(Request::get("http://a.tracker.test/px", ResourceKind::Image))
            .expect_err("subdomain blocked")
            .kind,
        ErrorKind::Blocked
    );

    // Hostile robots.txt wildcard storm must finish instantaneously without backtracking blowup.
    let hostile_robots = format!("User-Agent: *\nDisallow: {}z$\n", "/*a".repeat(40));
    let policy = crate::robots::RobotsPolicy::parse(&hostile_robots);
    let long_path = format!("/{}/x", "a".repeat(200));
    assert!(policy.is_allowed("Anvil/0.0.1", &long_path));

    // Legacy RFC 6265bis cookie date formats & invalid date safety.
    assert!(crate::cookies::parse_cookie_date("Wed, 09 Jun 2021 10:18:14 GMT").is_some());
    assert!(crate::cookies::parse_cookie_date("Wednesday, 09-Jun-21 10:18:14 GMT").is_some());
    assert!(crate::cookies::parse_cookie_date("Wed Jun  9 10:18:14 2021").is_some());
    assert!(crate::cookies::parse_cookie_date("Feb 30 2025 00:00:00 GMT").is_none());
}

#[test]
fn two_clients_keep_separate_jars_and_driver_view_shows_httponly() {
    let srv = spawn_http_server(|req| async move {
        match req.uri().path() {
            "/login" => HttpResponse::builder()
                .status(StatusCode::OK)
                .header("set-cookie", "sid=only-a; Path=/; HttpOnly")
                .header("set-cookie", "theme=dark; Path=/")
                .body(Full::new(Bytes::from_static(b"ok")))
                .unwrap(),
            _ => {
                let c = req.headers().get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                text_resp(StatusCode::OK, c)
            }
        }
    });
    let a = local_client();
    let b = local_client();
    a.fetch_blocking(Request::get(srv.url("/login"), ResourceKind::Document)).unwrap();
    let sent_b = String::from_utf8(b.fetch_blocking(Request::get(srv.url("/echo"), ResourceKind::Fetch)).unwrap().body).unwrap();
    assert_eq!(sent_b, "", "client B sent client A's cookies");
    let sent_a = String::from_utf8(a.fetch_blocking(Request::get(srv.url("/echo"), ResourceKind::Fetch)).unwrap().body).unwrap();
    assert!(sent_a.contains("sid=only-a"), "got {sent_a}");

    // The driver sees HttpOnly cookies, with host-only domains for an IP host; scripts never do.
    let all = Fetcher::cookies(&a).unwrap();
    let sid = all.iter().find(|c| c.name == "sid").expect("sid in driver view");
    assert!(sid.http_only);
    assert_eq!(sid.domain, "127.0.0.1");
    assert!(!a.cookies_for_script(&srv.url("/")).contains("sid"));
    assert!(Fetcher::cookies(&b).unwrap().is_empty());

    // Round trip: put A's cookies into B, then clear A.
    Fetcher::set_cookies(&b, all.clone()).unwrap();
    let sent_b = String::from_utf8(b.fetch_blocking(Request::get(srv.url("/echo"), ResourceKind::Fetch)).unwrap().body).unwrap();
    assert!(sent_b.contains("sid=only-a"), "got {sent_b}");
    assert!(!b.cookies_for_script(&srv.url("/")).contains("sid"), "HttpOnly survived the copy as HttpOnly");
    Fetcher::set_cookies(&a, vec![]).unwrap();
    assert!(Fetcher::cookies(&a).unwrap().is_empty());

    // A leading dot makes a domain cookie; none makes a host-only one.
    Fetcher::set_cookies(&a, vec![
        BrowserCookie { name: "d".into(), value: "1".into(), domain: ".example.com".into(), path: "/".into(), ..Default::default() },
        BrowserCookie { name: "h".into(), value: "1".into(), domain: "example.com".into(), path: "/".into(), ..Default::default() },
    ]).unwrap();
    let got = Fetcher::cookies(&a).unwrap();
    assert_eq!(got.iter().find(|c| c.name == "d").unwrap().domain, ".example.com");
    assert_eq!(got.iter().find(|c| c.name == "h").unwrap().domain, "example.com");
    assert_eq!(a.cookies_for_script("http://sub.example.com/"), "d=1");
}

// One account's answer must never reach another, but a cookie alone must not turn the cache off.
#[test]
fn cache_is_kept_per_cookie_and_shared_only_when_public() {
    use anvil_types::fetch::{CacheMode, CredentialsMode, FetchMode, FetchPolicy, RedirectMode};
    let srv = spawn_http_server(|req| async move {
        let cookie = req.headers().get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("none").to_string();
        let ok = HttpResponse::builder().status(StatusCode::OK);
        match req.uri().path() {
            "/login-a" => ok.header("set-cookie", "sid=a; Path=/").body(Full::new(Bytes::new())).unwrap(),
            "/login-b" => ok.header("set-cookie", "sid=b; Path=/").body(Full::new(Bytes::new())).unwrap(),
            "/public.js" => ok.header("cache-control", "public, max-age=60").body(Full::new(Bytes::from("js"))).unwrap(),
            "/etag" if req.headers().contains_key("if-none-match") =>
                HttpResponse::builder().status(StatusCode::NOT_MODIFIED).body(Full::new(Bytes::new())).unwrap(),
            "/etag" => ok.header("cache-control", "no-cache").header("etag", "\"1\"").body(Full::new(Bytes::from(cookie))).unwrap(),
            _ => ok.header("cache-control", "max-age=60").body(Full::new(Bytes::from(cookie))).unwrap(),
        }
    });
    let client = Client::new(NetConfig { allow_private: true, ..NetConfig::default() }).unwrap();
    // The body, and how many requests reached the server.
    let get = |path: &str| {
        let before = srv.requests.load(Ordering::SeqCst);
        let r = client.fetch_blocking(Request::get(srv.url(path), ResourceKind::Script)).unwrap();
        (String::from_utf8(r.body).unwrap(), srv.requests.load(Ordering::SeqCst) - before)
    };
    assert_eq!(get("/me"), ("none".into(), 1));
    assert_eq!(get("/me"), ("none".into(), 0));
    get("/login-a");
    assert_eq!(get("/me"), ("sid=a".into(), 1), "an answer for a visitor without a cookie must not be reused");
    assert_eq!(get("/me"), ("sid=a".into(), 0), "the same cookie must hit the cache");
    assert_eq!(get("/public.js").1, 1);
    assert_eq!(get("/etag"), ("sid=a".into(), 1));
    assert_eq!(get("/etag"), ("sid=a".into(), 1));
    get("/login-b");
    assert_eq!(get("/me"), ("sid=b".into(), 1), "the last account's answer must not be reused");
    assert_eq!(get("/etag"), ("sid=b".into(), 1), "nor confirmed by a 304");
    assert_eq!(get("/public.js").1, 0, "public answers survive a changed cookie");

    // The same address without cookies, as fetch(url, {credentials: 'omit'}) asks for it.
    let origin = srv.url("").trim_end_matches('/').to_string();
    let mut req = Request::get(srv.url("/me"), ResourceKind::Fetch);
    req.fetch_policy = Some(FetchPolicy { client_origin: origin, mode: FetchMode::Cors, credentials: CredentialsMode::Omit,
        redirect: RedirectMode::Follow, cache: CacheMode::ForceCache, needs_preflight: false });
    assert_eq!(client.fetch_blocking(req).unwrap().body, b"none");

    // Answers to a request with an Authorization header stay out.
    for _ in 0..2 {
        let before = srv.requests.load(Ordering::SeqCst);
        let mut req = Request::get(srv.url("/auth"), ResourceKind::Script);
        req.headers.push(("Authorization".into(), "Bearer x".into()));
        client.fetch_blocking(req).unwrap();
        assert_eq!(srv.requests.load(Ordering::SeqCst) - before, 1);
    }
}
