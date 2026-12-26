use super::*;
use crate::{Client, NetConfig, NetOptions};
use anvil_types::{ErrorKind, Fetcher, Request, ResourceKind};
use bytes::Bytes;
use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
use flate2::Compression;
use http::{Response as HttpResponse, StatusCode, Version};
use http_body_util::Full;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

#[test]
fn http1_get_post_headers_and_connection_reuse() {
    let srv = spawn_http_server(|req| async move {
        let method = req.method().as_str().to_string();
        let custom = req
            .headers()
            .get("x-test")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let ua = req
            .headers()
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body_str = String::from_utf8_lossy(&req.into_body()).into_owned();
        text_resp(StatusCode::OK, format!("{method}|{custom}|{ua}|{body_str}"))
    });

    let client = local_client();
    for i in 0..3 {
        let mut req = Request::get(srv.url("/echo"), ResourceKind::Fetch);
        req.method = if i == 1 { "POST".into() } else { "GET".into() };
        req.headers.push(("X-Test".into(), format!("val-{i}")));
        if i == 1 {
            req.body = Some(b"hello-post".to_vec());
        }
        let resp = client.fetch_blocking(req).expect("http1 fetch");
        assert_eq!(resp.status, 200);
        let text = String::from_utf8(resp.body).unwrap();
        assert!(text.contains(&format!("val-{i}")), "got: {text}");
        assert!(text.contains("Anvil/"), "default UA missing: {text}");
        if i == 1 {
            assert!(text.starts_with("POST|") && text.ends_with("|hello-post"));
        }
    }
    assert_eq!(srv.requests.load(Ordering::SeqCst), 3);
    assert_eq!(
        srv.connections.load(Ordering::SeqCst),
        1,
        "expected HTTP/1.1 keep-alive connection reuse"
    );
}

#[test]
fn https_http2_negotiation_and_connection_reuse() {
    let seen_h2 = Arc::new(AtomicUsize::new(0));
    let seen_h2_srv = seen_h2.clone();
    let (srv, roots) = spawn_tls_server(
        vec!["127.0.0.1".into()],
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        move |req| {
            let seen_h2_srv = seen_h2_srv.clone();
            async move {
                if req.version() == Version::HTTP_2 {
                    seen_h2_srv.fetch_add(1, Ordering::SeqCst);
                }
                text_resp(StatusCode::OK, format!("{:?}", req.version()))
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
    .expect("tls test client");

    for _ in 0..3 {
        let resp = client
            .fetch_blocking(Request::get(srv.https_url("/h2"), ResourceKind::Document))
            .expect("https h2 fetch");
        assert_eq!(resp.status, 200);
        assert_eq!(String::from_utf8_lossy(&resp.body), "HTTP/2.0");
    }
    assert_eq!(seen_h2.load(Ordering::SeqCst), 3);
    assert_eq!(
        srv.connections.load(Ordering::SeqCst),
        1,
        "expected single pooled HTTP/2 connection"
    );
}

#[test]
fn tls_rejects_untrusted_and_hostname_mismatch() {
    // 1. Production Client::new must reject self-signed certs with ErrorKind::Tls.
    let (srv, _) = spawn_tls_server(
        vec!["127.0.0.1".into()],
        vec![b"http/1.1".to_vec()],
        |_req| async { text_resp(StatusCode::OK, "secret") },
    );
    let prod_client = Client::new(NetConfig {
        allow_private: true,
        ..Default::default()
    })
    .expect("prod client");

    let err = prod_client
        .fetch_blocking(Request::get(srv.https_url("/"), ResourceKind::Document))
        .expect_err("self-signed cert must be rejected");
    assert_eq!(err.kind, ErrorKind::Tls, "unexpected error: {err}");

    // 2. Even with a trusted CA, a certificate for the wrong hostname must fail with ErrorKind::Tls.
    let (wrong_host_srv, roots) = spawn_tls_server(
        vec!["other-host.example".into()],
        vec![b"http/1.1".to_vec()],
        |_req| async { text_resp(StatusCode::OK, "secret") },
    );
    let test_client = Client::new_for_test(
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
    .expect("test client");

    let err2 = test_client
        .fetch_blocking(Request::get(
            wrong_host_srv.https_url("/"),
            ResourceKind::Document,
        ))
        .expect_err("hostname mismatch must be rejected");
    assert_eq!(err2.kind, ErrorKind::Tls, "unexpected error: {err2}");
}

#[test]
fn max_per_host_limits_concurrent_requests() {
    let srv = spawn_http_server(|_req| async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        text_resp(StatusCode::OK, "ok")
    });

    let client = Arc::new(
        Client::new(NetConfig {
            allow_private: true,
            max_per_host: 2,
            ..Default::default()
        })
        .expect("client"),
    );

    let mut handles = Vec::new();
    for i in 0..6 {
        let c = client.clone();
        let url = srv.url(&format!("/work/{i}"));
        handles.push(std::thread::spawn(move || {
            let resp = c
                .fetch_blocking(Request::get(url, ResourceKind::Fetch))
                .expect("concurrent request should succeed");
            assert_eq!(resp.status, 200);
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(srv.requests.load(Ordering::SeqCst), 6);
    assert!(
        srv.max_concurrent.load(Ordering::SeqCst) <= 2,
        "peak concurrency {} exceeded max_per_host=2",
        srv.max_concurrent.load(Ordering::SeqCst)
    );
}

#[test]
fn compression_gzip_brotli_zstd_deflate_and_chained() {
    let payload = "Anvil compression payload repeated! ".repeat(200);
    let payload_bytes = payload.as_bytes().to_vec();

    let srv = spawn_http_server(move |req| {
        let data = payload_bytes.clone();
        async move {
            let path = req.uri().path();
            match path {
                "/gzip" => {
                    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(&data).unwrap();
                    let out = enc.finish().unwrap();
                    HttpResponse::builder()
                        .header("content-encoding", "gzip")
                        .body(Full::new(Bytes::from(out)))
                        .unwrap()
                }
                "/br" => {
                    let mut out = Vec::new();
                    {
                        let mut enc = brotli::CompressorWriter::new(&mut out, 4096, 4, 22);
                        enc.write_all(&data).unwrap();
                    }
                    HttpResponse::builder()
                        .header("content-encoding", "br")
                        .body(Full::new(Bytes::from(out)))
                        .unwrap()
                }
                "/zstd" => {
                    let out = zstd::stream::encode_all(&data[..], 3).unwrap();
                    HttpResponse::builder()
                        .header("content-encoding", "zstd")
                        .body(Full::new(Bytes::from(out)))
                        .unwrap()
                }
                "/deflate-zlib" => {
                    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(&data).unwrap();
                    let out = enc.finish().unwrap();
                    HttpResponse::builder()
                        .header("content-encoding", "deflate")
                        .body(Full::new(Bytes::from(out)))
                        .unwrap()
                }
                "/deflate-raw" => {
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(&data).unwrap();
                    let out = enc.finish().unwrap();
                    HttpResponse::builder()
                        .header("content-encoding", "deflate")
                        .body(Full::new(Bytes::from(out)))
                        .unwrap()
                }
                "/chained" => {
                    // First gzip, then brotli -> header "gzip, br"
                    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
                    gz.write_all(&data).unwrap();
                    let gz_bytes = gz.finish().unwrap();
                    let mut br_out = Vec::new();
                    {
                        let mut enc = brotli::CompressorWriter::new(&mut br_out, 4096, 4, 22);
                        enc.write_all(&gz_bytes).unwrap();
                    }
                    HttpResponse::builder()
                        .header("content-encoding", "gzip, br")
                        .body(Full::new(Bytes::from(br_out)))
                        .unwrap()
                }
                "/unsupported" => HttpResponse::builder()
                    .header("content-encoding", "lz4")
                    .body(Full::new(Bytes::from_static(b"xxxx")))
                    .unwrap(),
                "/corrupt-gzip" => HttpResponse::builder()
                    .header("content-encoding", "gzip")
                    .body(Full::new(Bytes::from_static(b"not valid gzip bytes")))
                    .unwrap(),
                _ => text_resp(StatusCode::NOT_FOUND, "missing"),
            }
        }
    });

    let client = local_client();
    for path in [
        "/gzip",
        "/br",
        "/zstd",
        "/deflate-zlib",
        "/deflate-raw",
        "/chained",
    ] {
        let resp = client
            .fetch_blocking(Request::get(srv.url(path), ResourceKind::Fetch))
            .unwrap_or_else(|e| panic!("failed {path}: {e}"));
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, payload.as_bytes(), "decoded mismatch for {path}");
        assert!(
            resp.header("content-encoding").is_none(),
            "content-encoding should be stripped after decoding for {path}"
        );
    }

    let unsup = client
        .fetch_blocking(Request::get(srv.url("/unsupported"), ResourceKind::Fetch))
        .expect_err("unsupported encoding must error");
    assert_eq!(unsup.kind, ErrorKind::Unsupported);

    let corrupt = client
        .fetch_blocking(Request::get(srv.url("/corrupt-gzip"), ResourceKind::Fetch))
        .expect_err("corrupt gzip must error");
    assert_eq!(corrupt.kind, ErrorKind::Http);
}

#[test]
fn oversized_and_bombs_return_memory_error_kind() {
    let zeros = vec![0u8; 1024 * 1024];

    let mut gz_enc = GzEncoder::new(Vec::new(), Compression::fast());
    gz_enc.write_all(&zeros).unwrap();
    let gz_bomb = Bytes::from(gz_enc.finish().unwrap());

    let mut br_vec = Vec::new();
    {
        let mut br_enc = brotli::CompressorWriter::new(&mut br_vec, 4096, 1, 22);
        br_enc.write_all(&zeros).unwrap();
    }
    let br_bomb = Bytes::from(br_vec);

    let zstd_bomb = Bytes::from(zstd::stream::encode_all(&zeros[..], 1).unwrap());

    let mut def_enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    def_enc.write_all(&zeros).unwrap();
    let def_bomb = Bytes::from(def_enc.finish().unwrap());

    let plain_big = Bytes::from(vec![b'A'; 10_000]);

    let srv = spawn_http_server(move |req| {
        let gz_bomb = gz_bomb.clone();
        let br_bomb = br_bomb.clone();
        let zstd_bomb = zstd_bomb.clone();
        let def_bomb = def_bomb.clone();
        let plain_big = plain_big.clone();
        async move {
            match req.uri().path() {
                "/plain" => text_resp(StatusCode::OK, plain_big),
                "/gz-bomb" => HttpResponse::builder()
                    .header("content-encoding", "gzip")
                    .body(Full::new(gz_bomb))
                    .unwrap(),
                "/br-bomb" => HttpResponse::builder()
                    .header("content-encoding", "br")
                    .body(Full::new(br_bomb))
                    .unwrap(),
                "/zstd-bomb" => HttpResponse::builder()
                    .header("content-encoding", "zstd")
                    .body(Full::new(zstd_bomb))
                    .unwrap(),
                "/deflate-bomb" => HttpResponse::builder()
                    .header("content-encoding", "deflate")
                    .body(Full::new(def_bomb))
                    .unwrap(),
                _ => text_resp(StatusCode::OK, "ok"),
            }
        }
    });

    // Also test a raw chunked oversized server (no Content-Length header).
    let chunked_srv = spawn_raw_tcp_server(|mut s| async move {
        let mut buf = [0u8; 512];
        let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await;
        let chunk = format!("{:x}\r\n{}\r\n", 2048, "X".repeat(2048));
        for _ in 0..10 {
            if s.write_all(chunk.as_bytes()).await.is_err() {
                break;
            }
        }
        let _ = s.write_all(b"0\r\n\r\n").await;
    });

    let client = Client::new(NetConfig {
        allow_private: true,
        max_body: 4096,
        ..Default::default()
    })
    .expect("client");

    for path in ["/plain", "/gz-bomb", "/br-bomb", "/zstd-bomb", "/deflate-bomb"] {
        let err = client
            .fetch_blocking(Request::get(srv.url(path), ResourceKind::Fetch))
            .expect_err(&format!("{path} must fail"));
        assert_eq!(err.kind, ErrorKind::Memory, "wrong kind for {path}: {err}");
    }

    let chunked_err = client
        .fetch_blocking(Request::get(
            format!("http://{}/chunked", chunked_srv.addr),
            ResourceKind::Fetch,
        ))
        .expect_err("oversized chunked body must fail");
    assert_eq!(chunked_err.kind, ErrorKind::Memory, "got: {chunked_err}");
}

#[test]
fn cutoff_and_malformed_responses_fail_cleanly() {
    // 1. Cut-off mid-body (promises 5000 bytes, sends 5 and closes).
    let cutoff_body = spawn_raw_tcp_server(|mut s| async move {
        let mut buf = [0u8; 512];
        let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\nhello")
            .await;
        let _ = s.shutdown().await;
    });

    // 2. Cut-off mid-headers (closes immediately after TCP accept).
    let cutoff_hdr = spawn_raw_tcp_server(|mut s| async move {
        let mut buf = [0u8; 512];
        let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nX-Half: ").await;
        let _ = s.shutdown().await;
    });

    // 3. Garbage non-HTTP bytes.
    let garbage = spawn_raw_tcp_server(|mut s| async move {
        let mut buf = [0u8; 512];
        let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
        let _ = s.write_all(b"NOT_HTTP_GARBAGE\r\n\r\n").await;
        let _ = s.shutdown().await;
    });

    let client = local_client();

    let err1 = client
        .fetch_blocking(Request::get(
            format!("http://{}/", cutoff_body.addr),
            ResourceKind::Fetch,
        ))
        .expect_err("truncated body must error");
    assert!(
        matches!(err1.kind, ErrorKind::Http | ErrorKind::Io),
        "unexpected kind for truncated body: {err1}"
    );

    let err2 = client
        .fetch_blocking(Request::get(
            format!("http://{}/", cutoff_hdr.addr),
            ResourceKind::Fetch,
        ))
        .expect_err("truncated headers must error");
    assert!(
        matches!(err2.kind, ErrorKind::Http | ErrorKind::Io),
        "unexpected kind for truncated headers: {err2}"
    );

    let err3 = client
        .fetch_blocking(Request::get(
            format!("http://{}/", garbage.addr),
            ResourceKind::Fetch,
        ))
        .expect_err("garbage response must error");
    assert_eq!(err3.kind, ErrorKind::Http, "unexpected kind: {err3}");
}

#[test]
fn total_and_connect_timeouts_return_timeout() {
    // 1. Slow response body -> total timeout.
    let slow_srv = spawn_http_server(|_req| async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        text_resp(StatusCode::OK, "too late")
    });
    let client = local_client();
    let mut req = Request::get(slow_srv.url("/slow"), ResourceKind::Fetch);
    req.timeout_ms = 150;
    let start = Instant::now();
    let err = client.fetch_blocking(req).expect_err("slow request must time out");
    assert_eq!(err.kind, ErrorKind::Timeout, "got: {err}");
    assert!(start.elapsed() < Duration::from_secs(2));

    // 2. Stalled TLS handshake -> connect timeout (shorter than total timeout).
    let blackhole_tls = spawn_raw_tcp_server(|s| async move {
        // Keep the socket alive without speaking TLS so handshake hangs until connect timeout.
        let _keep_open = s;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let fast_connect_client = local_client_with_opts(
        NetConfig {
            allow_private: true,
            ..Default::default()
        },
        NetOptions {
            connect_timeout_ms: 150,
            ..Default::default()
        },
    );
    let mut req2 = Request::get(
        format!("https://{}/", blackhole_tls.addr),
        ResourceKind::Document,
    );
    req2.timeout_ms = 5_000;
    let start2 = Instant::now();
    let err2 = fast_connect_client
        .fetch_blocking(req2)
        .expect_err("stalled handshake must hit connect timeout");
    assert_eq!(err2.kind, ErrorKind::Timeout, "got: {err2}");
    assert!(
        err2.message.contains("connect timeout"),
        "expected connect timeout cause, got: {err2}"
    );
    assert!(start2.elapsed() < Duration::from_secs(2));
}

#[test]
fn error_kinds_reflect_real_causes() {
    let client = local_client();

    // DNS failure
    let dns_err = client
        .fetch_blocking(Request::get(
            "http://nonexistent-host-anvil-test.invalid/",
            ResourceKind::Fetch,
        ))
        .expect_err("nonexistent domain must fail");
    assert_eq!(dns_err.kind, ErrorKind::Dns, "got: {dns_err}");

    // Connection refused (bind ephemeral port then immediately drop listener)
    let dead_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let conn_err = client
        .fetch_blocking(Request::get(
            format!("http://127.0.0.1:{dead_port}/"),
            ResourceKind::Fetch,
        ))
        .expect_err("closed port must fail");
    assert_eq!(conn_err.kind, ErrorKind::Connect, "got: {conn_err}");

    // Invalid URL / bad header / bad method -> Parse
    let url_err = client
        .fetch_blocking(Request::get("not a valid url", ResourceKind::Fetch))
        .expect_err("bad URL must fail");
    assert_eq!(url_err.kind, ErrorKind::Parse, "got: {url_err}");

    let mut bad_hdr = Request::get("http://127.0.0.1:80/", ResourceKind::Fetch);
    bad_hdr.headers.push(("Bad Header\r\n".into(), "x".into()));
    let hdr_err = client.fetch_blocking(bad_hdr).expect_err("bad header");
    assert_eq!(hdr_err.kind, ErrorKind::Parse, "got: {hdr_err}");
}
