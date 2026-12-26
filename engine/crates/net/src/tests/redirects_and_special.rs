use super::*;
use crate::{Client, NetConfig};
use anvil_types::{ErrorKind, Fetcher, Request, ResourceKind};
use bytes::Bytes;
use http::{Response as HttpResponse, StatusCode};
use http_body_util::Full;

#[test]
fn redirects_method_changes_and_final_url() {
    let srv = spawn_http_server(|req| async move {
        let path = req.uri().path().to_string();
        let method = req.method().as_str().to_string();
        let ct = req
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body_str = String::from_utf8_lossy(&req.into_body()).into_owned();
        match path.as_str() {
            "/r301" => HttpResponse::builder()
                .status(StatusCode::MOVED_PERMANENTLY)
                .header("location", "/target")
                .body(Full::new(Bytes::new()))
                .unwrap(),
            "/r302" => HttpResponse::builder()
                .status(StatusCode::FOUND)
                .header("location", "/target")
                .body(Full::new(Bytes::new()))
                .unwrap(),
            "/r303" => HttpResponse::builder()
                .status(StatusCode::SEE_OTHER)
                .header("location", "/target")
                .body(Full::new(Bytes::new()))
                .unwrap(),
            "/r307" => HttpResponse::builder()
                .status(StatusCode::TEMPORARY_REDIRECT)
                .header("location", "/target")
                .body(Full::new(Bytes::new()))
                .unwrap(),
            "/r308" => HttpResponse::builder()
                .status(StatusCode::PERMANENT_REDIRECT)
                .header("location", "/target")
                .body(Full::new(Bytes::new()))
                .unwrap(),
            "/target" => text_resp(StatusCode::OK, format!("{method}|{ct}|{body_str}")),
            _ => text_resp(StatusCode::NOT_FOUND, "missing"),
        }
    });

    let client = local_client();

    let send = |path: &str, method: &str, body: Option<&[u8]>| {
        let mut req = Request::get(srv.url(path), ResourceKind::Fetch);
        req.method = method.into();
        if let Some(b) = body {
            req.headers
                .push(("Content-Type".into(), "application/json".into()));
            req.body = Some(b.to_vec());
        }
        client.fetch_blocking(req).expect("redirect request")
    };

    // 301 & 302: POST -> GET, body & content-type dropped.
    let r301 = send("/r301", "POST", Some(b"{\"a\":1}"));
    assert_eq!(r301.url, srv.url("/target"));
    assert_eq!(String::from_utf8(r301.body).unwrap(), "GET||");

    let r302_post = send("/r302", "POST", Some(b"{\"a\":1}"));
    assert_eq!(String::from_utf8(r302_post.body).unwrap(), "GET||");

    // 302 with PUT keeps PUT + body.
    let r302_put = send("/r302", "PUT", Some(b"payload"));
    assert_eq!(
        String::from_utf8(r302_put.body).unwrap(),
        "PUT|application/json|payload"
    );

    // 303: PUT -> GET, body dropped; HEAD stays HEAD.
    let r303_put = send("/r303", "PUT", Some(b"payload"));
    assert_eq!(String::from_utf8(r303_put.body).unwrap(), "GET||");
    let r303_head = send("/r303", "HEAD", None);
    assert_eq!(r303_head.status, 200);
    assert!(r303_head.body.is_empty());

    // 307 & 308: POST preserved with body & content-type.
    let r307 = send("/r307", "POST", Some(b"keep-me"));
    assert_eq!(
        String::from_utf8(r307.body).unwrap(),
        "POST|application/json|keep-me"
    );
    let r308 = send("/r308", "POST", Some(b"keep-me-308"));
    assert_eq!(
        String::from_utf8(r308.body).unwrap(),
        "POST|application/json|keep-me-308"
    );
}

#[test]
fn redirect_drops_authorization_cross_origin_but_keeps_same_origin() {
    let srv_b = spawn_http_server(|req| async move {
        let auth = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("NONE")
            .to_string();
        text_resp(StatusCode::OK, auth)
    });

    let srv_b_url = srv_b.url("/dest");
    let srv_a = spawn_http_server(move |req| {
        let srv_b_url = srv_b_url.clone();
        async move {
            match req.uri().path() {
                "/same" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", "/local-dest")
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                "/local-dest" => {
                    let auth = req
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("NONE")
                        .to_string();
                    text_resp(StatusCode::OK, auth)
                }
                "/cross" => HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", srv_b_url)
                    .body(Full::new(Bytes::new()))
                    .unwrap(),
                _ => text_resp(StatusCode::NOT_FOUND, "missing"),
            }
        }
    });

    let client = local_client();

    let mut same_req = Request::get(srv_a.url("/same"), ResourceKind::Fetch);
    same_req
        .headers
        .push(("Authorization".into(), "Bearer top-secret".into()));
    let same_resp = client.fetch_blocking(same_req).expect("same origin redirect");
    assert_eq!(String::from_utf8(same_resp.body).unwrap(), "Bearer top-secret");

    let mut cross_req = Request::get(srv_a.url("/cross"), ResourceKind::Fetch);
    cross_req
        .headers
        .push(("Authorization".into(), "Bearer top-secret".into()));
    let cross_resp = client
        .fetch_blocking(cross_req)
        .expect("cross origin redirect");
    assert_eq!(
        String::from_utf8(cross_resp.body).unwrap(),
        "NONE",
        "Authorization header leaked across origins!"
    );
}

#[test]
fn redirect_max_20_and_loop_protection() {
    let srv = spawn_http_server(|req| async move {
        let path = req.uri().path();
        if path == "/loop-a" {
            return HttpResponse::builder()
                .status(StatusCode::FOUND)
                .header("location", "/loop-b")
                .body(Full::new(Bytes::new()))
                .unwrap();
        }
        if path == "/loop-b" {
            return HttpResponse::builder()
                .status(StatusCode::FOUND)
                .header("location", "/loop-a")
                .body(Full::new(Bytes::new()))
                .unwrap();
        }
        if let Some(rest) = path.strip_prefix("/hop/") {
            if let Ok(n) = rest.parse::<usize>() {
                if n == 0 {
                    return text_resp(StatusCode::OK, "done");
                }
                return HttpResponse::builder()
                    .status(StatusCode::FOUND)
                    .header("location", format!("/hop/{}", n - 1))
                    .body(Full::new(Bytes::new()))
                    .unwrap();
            }
        }
        text_resp(StatusCode::NOT_FOUND, "nope")
    });

    let client = local_client();

    // 20 hops succeeds.
    let ok20 = client
        .fetch_blocking(Request::get(srv.url("/hop/20"), ResourceKind::Document))
        .expect("20 redirects should succeed");
    assert_eq!(ok20.body, b"done");

    // 21 hops fails with Http error.
    let err21 = client
        .fetch_blocking(Request::get(srv.url("/hop/21"), ResourceKind::Document))
        .expect_err("21 redirects must fail");
    assert_eq!(err21.kind, ErrorKind::Http, "got: {err21}");

    // Infinite loop fails cleanly without hanging.
    let loop_err = client
        .fetch_blocking(Request::get(srv.url("/loop-a"), ResourceKind::Document))
        .expect_err("redirect loop must fail");
    assert_eq!(loop_err.kind, ErrorKind::Http, "got: {loop_err}");
}

#[test]
fn redirect_to_file_or_data_refused() {
    let srv = spawn_http_server(|req| async move {
        let loc = match req.uri().path() {
            "/to-file" => "file:///etc/passwd",
            "/to-data" => "data:text/plain,hello",
            _ => "/",
        };
        HttpResponse::builder()
            .status(StatusCode::FOUND)
            .header("location", loc)
            .body(Full::new(Bytes::new()))
            .unwrap()
    });
    let client = local_client();

    let e1 = client
        .fetch_blocking(Request::get(srv.url("/to-file"), ResourceKind::Document))
        .expect_err("redirect to file: must be blocked");
    assert_eq!(e1.kind, ErrorKind::Blocked, "got: {e1}");

    let e2 = client
        .fetch_blocking(Request::get(srv.url("/to-data"), ResourceKind::Document))
        .expect_err("redirect to data: must be blocked");
    assert_eq!(e2.kind, ErrorKind::Blocked, "got: {e2}");
}

#[test]
fn special_schemes_data_about_blank_file_and_unknown() {
    let client = Client::new(NetConfig {
        allow_private: true,
        max_body: 64,
        ..Default::default()
    })
    .expect("client");

    // about:blank
    let blank = client
        .fetch_blocking(Request::get("about:blank", ResourceKind::Document))
        .expect("about:blank");
    assert_eq!(blank.status, 200);
    assert_eq!(blank.url, "about:blank");
    assert!(blank.body.is_empty());
    assert_eq!(blank.header("content-type"), Some("text/html; charset=utf-8"));

    // data: percent-encoded default media type
    let d1 = client
        .fetch_blocking(Request::get("data:,Hello%2C%20Anvil%21", ResourceKind::Fetch))
        .expect("plain data url");
    assert_eq!(d1.status, 200);
    assert_eq!(d1.header("content-type"), Some("text/plain;charset=US-ASCII"));
    assert_eq!(d1.body, b"Hello, Anvil!");

    // data: base64 with charset and fragment
    let d2 = client
        .fetch_blocking(Request::get(
            "data:text/html;charset=utf-8;base64, PGgxPkhpPC9oMT4= #ignored",
            ResourceKind::Document,
        ))
        .expect("base64 data url");
    assert_eq!(d2.status, 200);
    assert_eq!(d2.header("content-type"), Some("text/html;charset=utf-8"));
    assert_eq!(d2.body, b"<h1>Hi</h1>");

    // data: exceeding max_body (64 bytes)
    let big_data = format!("data:,{}", "A".repeat(100));
    let big_err = client
        .fetch_blocking(Request::get(big_data, ResourceKind::Fetch))
        .expect_err("oversized data URL must fail");
    assert_eq!(big_err.kind, ErrorKind::Memory, "got: {big_err}");

    // data: malformed (missing comma / bad base64)
    assert_eq!(
        client
            .fetch_blocking(Request::get("data:text/plain", ResourceKind::Fetch))
            .expect_err("missing comma")
            .kind,
        ErrorKind::Parse
    );
    assert_eq!(
        client
            .fetch_blocking(Request::get("data:;base64,!!!notbase64!!!", ResourceKind::Fetch))
            .expect_err("bad base64")
            .kind,
        ErrorKind::Parse
    );

    // file: ALWAYS refused even when allow_private is true
    let file_err = client
        .fetch_blocking(Request::get("file:///etc/passwd", ResourceKind::Document))
        .expect_err("file: URL must be refused");
    assert_eq!(file_err.kind, ErrorKind::Blocked, "got: {file_err}");

    // Unknown scheme
    let ftp_err = client
        .fetch_blocking(Request::get("ftp://example.com/a", ResourceKind::Fetch))
        .expect_err("ftp must be unsupported");
    assert_eq!(ftp_err.kind, ErrorKind::Unsupported, "got: {ftp_err}");
}
