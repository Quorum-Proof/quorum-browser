//! A page must not reach the owner's own machines, however the address is spelled.
use anvil_net::{Client, NetConfig};
use anvil_types::{ErrorKind, Fetcher, Request, ResourceKind};

#[test]
fn every_spelling_of_a_private_address_is_blocked() {
    // A real listener, so "connection refused" can't pass for "blocked".
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let client = Client::new(NetConfig::default()).unwrap();
    for host in ["127.0.0.1", "localhost", "LOCALHOST.", "2130706433", "0x7f000001", "0177.0.0.1", "127.1", "0.0.0.0", "[::1]", "[::]", "[::ffff:127.0.0.1]", "[::ffff:7f00:1]", "[64:ff9b::7f00:1]", "a@127.0.0.1", "127.0.0.1.",
                 "10.0.0.228", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.117.128.88", "[fd00::1]", "[fe80::1]"] {
        let mut req = Request::get(format!("http://{host}:{port}/"), ResourceKind::Document);
        req.timeout_ms = 3000;
        let err = client.fetch_blocking(req).err().unwrap_or_else(|| panic!("{host} was fetched"));
        assert_eq!(err.kind, ErrorKind::Blocked, "{host}: {err}");
    }
    assert!(l.accept().is_err(), "something connected");
}
