use super::*;
use crate::guard::is_private_ip;
use crate::{Client, NetConfig, NetOptions};
use anvil_types::{ErrorKind, Fetcher, Request, ResourceKind};
use bytes::Bytes;
use http::{Response as HttpResponse, StatusCode};
use http_body_util::Full;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn private_ip_guard_covers_ipv4_ipv6_and_mapped_forms() {
    let blocked = [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "10.255.255.254",
        "100.64.0.1",
        "100.127.255.254",
        "127.0.0.1",
        "127.255.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.254",
        "192.0.0.1",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.0.1",
        "192.168.255.254",
        "198.18.0.1",
        "198.19.255.254",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::ffff:192.168.1.1",
        "::127.0.0.1",
        "::ffff:0:127.0.0.1",
        "64:ff9b::127.0.0.1",
        "64:ff9b::10.0.0.1",
        "64:ff9b:1::1",
        "100::1",
        "2001::1",
        "2001:2::1",
        "2001:db8::1",
        "2002:7f00:1::1",
        "2002:0a00:1::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
    ];
    for s in blocked {
        let ip: IpAddr = s.parse().unwrap_or_else(|e| panic!("bad test IP {s}: {e}"));
        assert!(is_private_ip(ip), "expected {s} to be blocked as private");
    }

    let allowed = [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "172.15.255.255",
        "172.32.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "2606:2800:220:1:248:1893:25c8:1946",
        "::ffff:93.184.216.34",
        "64:ff9b::93.184.216.34",
    ];
    for s in allowed {
        let ip: IpAddr = s.parse().unwrap();
        assert!(!is_private_ip(ip), "expected public IP {s} to be allowed");
    }
}

#[test]
fn private_guard_blocks_direct_redirect_and_dns_rebinding() {
    let secret_srv = spawn_http_server(|_req| async { text_resp(StatusCode::OK, "TOP_SECRET") });
    let secret_addr = secret_srv.addr;

    // 1. Default client (allow_private=false) blocks direct loopback, IPv6, and mapped IPv6.
    let strict_client = Client::new(NetConfig::default()).expect("strict client");
    for url in [
        secret_srv.url("/"),
        format!("http://localhost:{}/", secret_addr.port()),
        format!("http://[::1]:{}/", secret_addr.port()),
        format!("http://[::ffff:127.0.0.1]:{}/", secret_addr.port()),
        format!("http://[::ffff:7f00:1]:{}/", secret_addr.port()),
        format!("http://2130706433:{}/", secret_addr.port()),
        format!("http://0x7f000001:{}/", secret_addr.port()),
        format!("http://127.1:{}/", secret_addr.port()),
        "http://169.254.169.254/latest/meta-data/".to_string(),
    ] {
        let err = strict_client
            .fetch_blocking(Request::get(url.clone(), ResourceKind::Fetch))
            .expect_err(&format!("{url} must be blocked"));
        assert_eq!(err.kind, ErrorKind::Blocked, "for {url}, got: {err}");
    }
    assert_eq!(secret_srv.requests.load(Ordering::SeqCst), 0);

    // 2. Simulated public server redirects to private IP and to a DNS-rebinding host.
    let secret_url = secret_srv.url("/secret");
    let public_srv = spawn_http_server(move |req| {
        let secret_url = secret_url.clone();
        async move {
            match req.uri().path() {
                "/redir-ip" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", secret_url)
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                "/redir-rebind" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("connection", "close")
                    .header("location", format!("http://rebind.test:{}/steal", req.uri().port_u16().unwrap_or(80)))
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                "/redir-dual" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", "http://dual.test/steal")
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                _ => text_resp(StatusCode::OK, "public-ok"),
            }
        }
    });
    let pub_addr = public_srv.addr;

    let mut dns_map = HashMap::new();
    dns_map.insert("public.test".into(), vec![vec![pub_addr]]);
    // Lookup #1 for rebind.test returns simulated public server; Lookup #2 rebinds to secret_addr!
    dns_map.insert(
        "rebind.test".into(),
        vec![vec![pub_addr], vec![secret_addr]],
    );
    // Dual-record DNS returns both allowed and private IP -> must block!
    dns_map.insert(
        "dual.test".into(),
        vec![vec![
            pub_addr,
            SocketAddr::new("::ffff:127.0.0.1".parse().unwrap(), secret_addr.port()),
        ]],
    );
    let resolver = Arc::new(ScriptedResolver::new(dns_map));

    let guarded_client = Client::new_for_test(
        NetConfig {
            allow_private: false,
            ..Default::default()
        },
        NetOptions::default(),
        None,
        Some(resolver.clone()),
        Some(pub_addr),
        None,
    )
    .expect("guarded client");

    // Redirect from public server to literal 127.0.0.1:secret_port -> Blocked!
    let e_ip = guarded_client
        .fetch_blocking(Request::get(
            format!("http://public.test:{}/redir-ip", pub_addr.port()),
            ResourceKind::Document,
        ))
        .expect_err("redirect to private IP must be blocked");
    assert_eq!(e_ip.kind, ErrorKind::Blocked, "got: {e_ip}");

    // DNS rebinding across redirect: hop 1 hits pub_addr (Connection: close), hop 2 resolves to secret_addr -> Blocked!
    let calls_before = resolver.call_count();
    let e_rebind = guarded_client
        .fetch_blocking(Request::get(
            format!("http://rebind.test:{}/redir-rebind", pub_addr.port()),
            ResourceKind::Document,
        ))
        .expect_err("DNS rebinding on redirect must be blocked");
    assert_eq!(e_rebind.kind, ErrorKind::Blocked, "got: {e_rebind}");
    // Exactly 1 DNS lookup per hop (no double-resolve TOCTOU window).
    assert_eq!(resolver.call_count() - calls_before, 2);

    // Dual-record DNS containing IPv4-mapped loopback -> Blocked!
    let e_dual = guarded_client
        .fetch_blocking(Request::get(
            format!("http://public.test:{}/redir-dual", pub_addr.port()),
            ResourceKind::Document,
        ))
        .expect_err("dual-record private IP must be blocked");
    assert_eq!(e_dual.kind, ErrorKind::Blocked, "got: {e_dual}");

    assert_eq!(
        secret_srv.requests.load(Ordering::SeqCst),
        0,
        "secret private server must NEVER receive a request"
    );
}

#[test]
fn proxies_http_https_and_socks5() {
    let plain_target = spawn_http_server(|req| async move {
        text_resp(StatusCode::OK, format!("plain:{}", req.uri().path()))
    });
    let (tls_target, target_roots) = spawn_tls_server(
        vec!["127.0.0.1".into()],
        vec![b"http/1.1".to_vec()],
        |req| async move { text_resp(StatusCode::OK, format!("tls:{}", req.uri().path())) },
    );

    // 1. HTTP proxy with Basic auth (tests both plain HTTP forwarding and HTTPS CONNECT tunnel).
    let expected_basic = "Basic YWxpY2U6c2VjcmV0"; // alice:secret
    let http_proxy = spawn_http_proxy(Some(expected_basic.into()), None);
    let http_proxy_client = Client::new_for_test(
        NetConfig {
            allow_private: true,
            proxy: Some(format!("http://alice:secret@{}", http_proxy.addr)),
            ..Default::default()
        },
        NetOptions::default(),
        Some(target_roots.clone()),
        None,
        None,
        None,
    )
    .expect("http proxy client");

    let r_http = http_proxy_client
        .fetch_blocking(Request::get(
            plain_target.url("/via-http-proxy"),
            ResourceKind::Fetch,
        ))
        .expect("http over http proxy");
    assert_eq!(r_http.body, b"plain:/via-http-proxy");

    let r_https = http_proxy_client
        .fetch_blocking(Request::get(
            tls_target.https_url("/via-connect"),
            ResourceKind::Fetch,
        ))
        .expect("https over http proxy CONNECT");
    assert_eq!(r_https.body, b"tls:/via-connect");

    // 2. HTTPS proxy (outer TLS + inner HTTP forwarding and inner HTTPS CONNECT double-TLS).
    let proxy_tls = generate_test_tls(vec!["127.0.0.1".into()], vec![b"http/1.1".to_vec()]);
    let https_proxy = spawn_http_proxy(None, Some(proxy_tls.server_config));
    // Combine CA roots for both proxy and target in test RootCertStore.
    // Since both use separate test CAs, use the same CA material by checking each individually or merging certs.
    // Merge proxy_tls and target_tls cleanly using a single shared test CA:
    let shared_tls = generate_test_tls(vec!["127.0.0.1".into()], vec![b"http/1.1".to_vec()]);
    let https_proxy2 = spawn_http_proxy(None, Some(shared_tls.server_config.clone()));
    drop(https_proxy);

    // Spawn HTTPS target sharing the same test CA root so both outer & inner TLS verify strictly!
    let acceptor = tokio_rustls::TlsAcceptor::from(shared_tls.server_config);
    let rt_tls = tokio::runtime::Runtime::new().unwrap();
    let shared_target_addr = rt_tls.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acc = acceptor.clone();
                tokio::spawn(async move {
                    if let Ok(tls) = acc.accept(stream).await {
                        let io = hyper_util::rt::TokioIo::new(tls);
                        let svc = hyper::service::service_fn(|req: http::Request<hyper::body::Incoming>| async move {
                            Ok::<_, std::convert::Infallible>(text_resp(
                                StatusCode::OK,
                                format!("double-tls:{}", req.uri().path()),
                            ))
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .serve_connection(io, svc)
                            .await;
                    }
                });
            }
        });
        addr
    });

    let https_proxy_client = Client::new_for_test(
        NetConfig {
            allow_private: true,
            proxy: Some(format!("https://{}", https_proxy2.addr)),
            ..Default::default()
        },
        NetOptions::default(),
        Some(shared_tls.roots),
        None,
        None,
        None,
    )
    .expect("https proxy client");

    let r_hp_plain = https_proxy_client
        .fetch_blocking(Request::get(
            plain_target.url("/via-https-proxy"),
            ResourceKind::Fetch,
        ))
        .expect("http via https proxy");
    assert_eq!(r_hp_plain.body, b"plain:/via-https-proxy");

    let r_hp_tls = https_proxy_client
        .fetch_blocking(Request::get(
            format!("https://{shared_target_addr}/inner"),
            ResourceKind::Fetch,
        ))
        .expect("https via https proxy double-TLS");
    assert_eq!(r_hp_tls.body, b"double-tls:/inner");

    // 3. SOCKS5 proxy with RFC 1929 username/password auth (both socks5:// and socks5h://).
    let socks_proxy = spawn_socks5_proxy(Some(("bob".into(), "pw123".into())));
    let socks_client = Client::new_for_test(
        NetConfig {
            allow_private: true,
            proxy: Some(format!("socks5://bob:pw123@{}", socks_proxy.addr)),
            ..Default::default()
        },
        NetOptions::default(),
        Some(target_roots),
        None,
        None,
        None,
    )
    .expect("socks5 client");

    let r_s5_plain = socks_client
        .fetch_blocking(Request::get(
            plain_target.url("/via-socks5"),
            ResourceKind::Fetch,
        ))
        .expect("http over socks5");
    assert_eq!(r_s5_plain.body, b"plain:/via-socks5");

    let r_s5_tls = socks_client
        .fetch_blocking(Request::get(
            tls_target.https_url("/via-socks5-tls"),
            ResourceKind::Fetch,
        ))
        .expect("https over socks5");
    assert_eq!(r_s5_tls.body, b"tls:/via-socks5-tls");

    // socks5h:// delegates hostname resolution to the proxy.
    let socks5h_client = Client::new(NetConfig {
        allow_private: true,
        proxy: Some(format!("socks5h://bob:pw123@{}", socks_proxy.addr)),
        ..Default::default()
    })
    .expect("socks5h client");
    let r_s5h = socks5h_client
        .fetch_blocking(Request::get(
            format!("http://socks-alias.test:{}/remote-dns", plain_target.addr.port()),
            ResourceKind::Fetch,
        ))
        .expect("socks5h remote DNS");
    assert_eq!(r_s5h.body, b"plain:/remote-dns");

    // Invalid proxy scheme fails fast in Client::new.
    let bad_proxy = Client::new(NetConfig {
        proxy: Some("ftp://127.0.0.1:21".into()),
        ..Default::default()
    });
    assert!(bad_proxy.is_err());
    assert_eq!(bad_proxy.err().unwrap().kind, ErrorKind::Unsupported);
}

#[test]
fn callback_runs_exactly_once_on_success_error_panic_and_shutdown() {
    // 1. Panic inside fetch still invokes callback exactly once with ErrorKind::Other.
    let panic_client = Client::new_for_test(
        NetConfig {
            allow_private: true,
            ..Default::default()
        },
        NetOptions::default(),
        None,
        None,
        None,
        Some("http://panic.test".into()),
    )
    .expect("panic test client");

    let panic_calls = Arc::new(AtomicUsize::new(0));
    let pc = panic_calls.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    panic_client.fetch(
        Request::get("http://panic.test/boom", ResourceKind::Fetch),
        Box::new(move |res| {
            pc.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(res);
        }),
    );
    let panic_res = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("panic callback must fire");
    let panic_err = panic_res.expect_err("panic must return error");
    assert_eq!(panic_err.kind, ErrorKind::Other);
    assert!(
        panic_err.message.contains("panic"),
        "expected panic cause, got: {panic_err}"
    );
    assert_eq!(panic_calls.load(Ordering::SeqCst), 1);

    // 2. Dropping Client while multiple slow requests are in flight runs EVERY callback exactly once.
    let slow_srv = spawn_http_server(|_req| async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        text_resp(StatusCode::OK, "never")
    });

    let client = local_client();
    let shutdown_calls = Arc::new(AtomicUsize::new(0));
    let mut receivers = Vec::new();
    for i in 0..4 {
        let sc = shutdown_calls.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut req = Request::get(slow_srv.url(&format!("/hang/{i}")), ResourceKind::Fetch);
        req.timeout_ms = 30_000;
        client.fetch(
            req,
            Box::new(move |res| {
                sc.fetch_add(1, Ordering::SeqCst);
                let _ = tx.send(res);
            }),
        );
        receivers.push(rx);
    }

    // Give spawned tasks a moment to enter the network wait, then drop Client.
    std::thread::sleep(Duration::from_millis(80));
    drop(client);

    for rx in receivers {
        let res = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("shutdown callback must fire");
        let err = res.expect_err("shutdown must return error");
        assert_eq!(err.kind, ErrorKind::Other, "got: {err}");
    }
    assert_eq!(shutdown_calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn dropping_client_inside_async_runtime_does_not_panic() {
    let client = local_client();
    let resp = client
        .fetch_blocking(Request::get("about:blank", ResourceKind::Document))
        .expect("about:blank");
    assert_eq!(resp.status, 200);
    drop(client);
}

#[test]
#[ignore]
fn live_https_example_com() {
    let client = Client::new(NetConfig::default()).expect("default client with platform roots");
    let resp = client
        .fetch_blocking(Request::get("https://example.com", ResourceKind::Document))
        .expect("GET https://example.com");
    assert_eq!(resp.status, 200);
    assert!(
        resp.url.starts_with("https://example.com"),
        "unexpected final url: {}",
        resp.url
    );
    let html = String::from_utf8_lossy(&resp.body);
    assert!(
        html.contains("Example Domain"),
        "expected Example Domain in body, got {} bytes",
        resp.body.len()
    );
}
