use super::*;
use crate::AllowHost;
use anvil_types::{Fetcher, Request, ResourceKind};
use std::time::{Duration, Instant};

fn hosts(list: &[&str]) -> Vec<AllowHost> {
    list.iter().map(|h| AllowHost::parse(h).unwrap_or_else(|e| panic!("{h}: {e}"))).collect()
}

fn client(allow: &[&str], dns: &[(&str, &[&str])]) -> Client {
    let map = dns
        .iter()
        .map(|(name, ips)| (name.to_string(), vec![ips.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), 0)).collect()]))
        .collect();
    Client::new_for_test(
        NetConfig { allow_hosts: hosts(allow), ..Default::default() },
        NetOptions { connect_timeout_ms: 120, ..Default::default() },
        None,
        Some(Arc::new(ScriptedResolver::new(map))),
        None,
        None,
    )
    .expect("client")
}

fn outcome(client: &Client, url: &str) -> std::result::Result<Vec<u8>, ErrorKind> {
    let mut req = Request::get(url.to_string(), ResourceKind::Document);
    req.timeout_ms = 3000;
    client.fetch_blocking(req).map(|r| r.body).map_err(|e| e.kind)
}

#[test]
fn one_exact_host_and_nothing_that_could_mean_more() {
    for (raw, shown) in [
        ("erp-staging.example.com", "erp-staging.example.com"),
        ("ERP-Staging.Example.COM.:8443", "erp-staging.example.com:8443"),
        ("erp_dev", "erp_dev"),
        ("10.20.0.15", "10.20.0.15"),
        ("10.20.0.15:443", "10.20.0.15:443"),
        ("0x0a14000f:8443", "10.20.0.15:8443"),
        ("[fd12::5]", "[fd12::5]"),
        ("[FD12:0::5]:8443", "[fd12::5]:8443"),
        ("[::ffff:10.20.0.15]:8443", "10.20.0.15:8443"),
        ("127.0.0.1:8443", "127.0.0.1:8443"),
        ("localhost:8443", "localhost:8443"),
        ("[::1]:8443", "[::1]:8443"),
        ("93.184.216.34", "93.184.216.34"),
    ] {
        assert_eq!(AllowHost::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}")).to_string(), shown);
    }
    for raw in [
        "", " ", "*", "*.example.com", "10.0.0.0/8", "10.20.0.1-10.20.0.9", "https://erp.example.com", "erp.example.com/path", "user@erp.example.com",
        "erp.example.com:", "erp.example.com:0", "erp.example.com:65536", "erp.example.com:+443", "erp.example.com:44x", ":8443", ".", "fd12::5", "fd12::5:8443", "[fd12::5", "[fd12::5]:x",
        "a,b", "a b", "erp.example.com\n", "10.20.0.300",
        // This computer needs a port, and never the owner's Chrome.
        "localhost", "127.0.0.1", "[::1]", "2130706433", "app.localhost", "127.0.0.1:9222", "localhost:9222", "[::1]:9222",
        // Never opened, whoever asks.
        "169.254.169.254", "169.254.169.254:80", "0xa9fea9fe", "2852039166", "[::ffff:169.254.169.254]", "[::ffff:a9fe:a9fe]:80", "[64:ff9b::a9fe:a9fe]", "[2002:a9fe:a9fe::1]", "169.254.170.2", "169.254.7.7",
        "100.100.100.200", "168.63.129.16", "192.0.0.192", "[fd00:ec2::254]", "[fd20:ce::254]", "[fe80::1]", "0.0.0.0", "[::]", "224.0.0.1", "255.255.255.255", "192.0.2.1", "198.18.0.1",
        "metadata.google.internal", "METADATA.google.internal.", "metadata", "instance-data.ec2.internal",
    ] {
        assert!(AllowHost::parse(raw).is_err(), "{raw:?} was accepted");
    }
}

#[test]
fn a_named_private_host_is_dialed_and_its_neighbors_are_not() {
    // 10.20.0.x does not answer here. Anything but Blocked means the guard let it dial.
    let dns: &[(&str, &[&str])] = &[("erp.corp", &["10.20.0.15"]), ("erp.corp.", &["10.20.0.15"]), ("hr.corp", &["10.20.0.16"]), ("wide.erp.corp", &["10.20.0.15"]), ("v6.corp", &["fd12::5"]), ("vpn.corp", &["100.80.1.2"])];
    let c = client(&["erp.corp:8443", "v6.corp", "vpn.corp", "192.168.7.7", "[fd12::9]:8443"], dns);
    for url in ["http://erp.corp:8443/", "http://ERP.corp.:8443/", "http://v6.corp/", "http://vpn.corp:81/", "http://192.168.7.7/", "http://192.168.7.7:81/", "http://[fd12::9]:8443/"] {
        let got = outcome(&c, url).expect_err("nothing listens there");
        assert!(matches!(got, ErrorKind::Timeout | ErrorKind::Connect), "{url}: {got:?}");
    }
    for url in ["http://erp.corp/", "http://erp.corp:8444/", "http://hr.corp:8443/", "http://wide.erp.corp:8443/", "http://10.20.0.15:8443/", "http://192.168.7.8/", "http://[fd12::9]/", "http://[fd12::5]/", "http://localhost:8443/", "http://127.0.0.1:8443/"] {
        assert_eq!(outcome(&c, url), Err(ErrorKind::Blocked), "{url}");
    }
    let none = client(&[], dns);
    assert_eq!(outcome(&none, "http://erp.corp:8443/"), Err(ErrorKind::Blocked));
}

#[test]
fn a_named_host_cannot_be_pointed_somewhere_worse() {
    let secret = spawn_http_server(|_req| async { text_resp(StatusCode::OK, "this computer") });
    let port = secret.addr.port();
    let name = format!("erp.corp:{port}");
    for ips in [
        &["127.0.0.1"][..], &["::1"], &["::ffff:127.0.0.1"], &["10.20.0.15", "127.0.0.1"], &["169.254.169.254"], &["10.20.0.15", "169.254.169.254"], &["::ffff:169.254.169.254"],
        &["fd00:ec2::254"], &["fd20:ce::254"], &["100.100.100.200"], &["168.63.129.16"], &["169.254.7.7"], &["fe80::1"], &["0.0.0.0"], &["64:ff9b::a00:1"], &["224.0.0.1"],
    ] {
        let c = client(&[&name], &[("erp.corp", ips)]);
        assert_eq!(outcome(&c, &format!("http://erp.corp:{port}/")), Err(ErrorKind::Blocked), "{ips:?}");
    }
    assert_eq!(secret.requests.load(Ordering::SeqCst), 0);
}

#[test]
fn a_local_test_server_opens_by_port_and_a_redirect_does_not_carry_the_permission() {
    let other = spawn_http_server(|_req| async { text_resp(StatusCode::OK, "other") });
    let away = other.url("/");
    let harness = spawn_http_server(move |req| {
        let away = away.clone();
        async move {
            if req.uri().path() == "/away" {
                return HttpResponse::builder().status(StatusCode::FOUND).header("location", away).body(Full::new(Bytes::new())).unwrap();
            }
            text_resp(StatusCode::OK, "harness")
        }
    });
    let port = harness.addr.port();
    let c = client(&[&format!("127.0.0.1:{port}")], &[]);
    assert_eq!(outcome(&c, &harness.url("/")), Ok(b"harness".to_vec()));
    assert_eq!(outcome(&c, &harness.url("/away")), Err(ErrorKind::Blocked));
    assert_eq!(outcome(&c, &other.url("/")), Err(ErrorKind::Blocked));
    assert_eq!(outcome(&c, &format!("http://localhost:{port}/")), Err(ErrorKind::Blocked), "only the spelling that was named");
    let by_name = client(&[&format!("localhost:{port}")], &[("localhost", &["127.0.0.1"])]);
    assert_eq!(outcome(&by_name, &format!("http://localhost:{port}/")), Ok(b"harness".to_vec()));
    assert_eq!(other.requests.load(Ordering::SeqCst), 0);
}

#[test]
fn metadata_stays_closed_even_when_every_private_address_is_open() {
    let c = Client::new_for_test(
        NetConfig { allow_private: true, allow_hosts: hosts(&["erp.corp"]), ..Default::default() },
        NetOptions { connect_timeout_ms: 120, ..Default::default() },
        None,
        Some(Arc::new(ScriptedResolver::new(HashMap::from([("erp.corp".into(), vec![vec![SocketAddr::new("169.254.169.254".parse().unwrap(), 0)]])])))),
        None,
        None,
    )
    .unwrap();
    let began = Instant::now();
    for url in ["http://169.254.169.254/latest/meta-data/", "http://[::ffff:169.254.169.254]/", "http://2852039166/", "http://[fd00:ec2::254]/", "http://168.63.129.16/", "http://erp.corp/"] {
        assert_eq!(outcome(&c, url), Err(ErrorKind::Blocked), "{url}");
    }
    assert!(began.elapsed() < Duration::from_millis(100), "refused before any connection was tried");
}

#[test]
fn metadata_names_are_refused_before_a_proxy_can_look_them_up() {
    // With socks5h, or with every private address open, the proxy resolves the name. The address
    // check never sees where it leads, so the name itself has to be refused here.
    let socks = spawn_socks5_proxy(None);
    let http = spawn_http_proxy(None, None);
    for (proxy, allow_private) in [
        (format!("socks5h://{}", socks.addr), false),
        (format!("socks5h://{}", socks.addr), true),
        (format!("http://{}", http.addr), true),
    ] {
        let c = Client::new(NetConfig { allow_private, proxy: Some(proxy.clone()), ..Default::default() }).expect("client");
        for host in ["metadata.google.internal", "METADATA.Google.Internal.", "metadata.goog", "metadata", "instance-data", "instance-data.ec2.internal"] {
            for scheme in ["http", "https"] {
                let url = format!("{scheme}://{host}/latest/meta-data/");
                assert_eq!(outcome(&c, &url), Err(ErrorKind::Blocked), "{url} through {proxy}, allow_private {allow_private}");
            }
        }
    }
}
