use anvil_dom::Document;
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::*;
use anvil_webapi::ops_misc::{self, STORAGE_LIMIT_BYTES};
use anvil_webapi::{Geometry, Host};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

struct NoopFetcher;
impl Fetcher for NoopFetcher {
    fn fetch(&self, _req: Request, done: FetchCallback) {
        done(Err(Error::new(ErrorKind::Unsupported, "noop")));
    }
}

/// Mock Geometry that mutably borrows `host.doc` on every call to prove ops drop RefCell borrows first.
struct ReentrantGeometry {
    host: std::rc::Weak<Host>,
}

impl Geometry for ReentrantGeometry {
    fn bounds(&self, n: NodeId) -> Option<Rect> {
        let h = self.host.upgrade().unwrap();
        let _doc_mut = h.doc.borrow_mut();
        if n == NodeId(1) {
            Some(Rect::new(10.0, 20.0, 300.0, 40.0))
        } else {
            None
        }
    }
    fn computed(&self, n: NodeId, prop: &str) -> Option<String> {
        let h = self.host.upgrade().unwrap();
        let _doc_mut = h.doc.borrow_mut();
        if n == NodeId(1) && prop == "display" {
            Some("block".into())
        } else {
            None
        }
    }
    fn page_size(&self) -> Size {
        let h = self.host.upgrade().unwrap();
        let _doc_mut = h.doc.borrow_mut();
        Size { w: 2000.0, h: 3000.0 }
    }
    fn element_from_point(&self, p: Point) -> Option<NodeId> {
        let h = self.host.upgrade().unwrap();
        let _doc_mut = h.doc.borrow_mut();
        if p.x >= 10.0 && p.y >= 20.0 {
            Some(NodeId(1))
        } else {
            None
        }
    }
}

fn new_host() -> Rc<Host> {
    let mut doc = Document::new();
    let div = doc.create_element("div");
    doc.append(Document::ROOT, div);
    Host::new(
        doc,
        "https://example.com/start",
        Viewport {
            width: 1280.0,
            height: 720.0,
            scale: 2.0,
        },
        Arc::new(NoopFetcher),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn registry_has_all_documented_misc_ops() {
    let expected: BTreeSet<&str> = [
        "timer_start", "timer_stop", "now", "time_origin", "console",
        "location", "navigate", "history_set", "history_go", "dialog",
        "viewport", "scroll", "scroll_to", "page_size",
        "rect", "computed", "from_point", "media",
        "storage_get", "storage_set", "storage_remove", "storage_clear", "storage_keys",
        "random_bytes", "digest", "text_encode", "text_decode", "atob", "btoa",
    ]
    .into_iter()
    .collect();
    let actual: BTreeSet<&str> = ops_misc::OPS.iter().map(|(n, _)| *n).collect();
    assert_eq!(actual.len(), ops_misc::OPS.len());
    assert_eq!(actual, expected);

    let host = new_host();
    let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
    ops_misc::register(&mut rt, &host);
}

#[test]
fn timers_time_and_console() {
    let host = new_host();
    let t0 = ops_misc::now(&host, &[]).unwrap().as_num().unwrap();
    assert!(t0 >= 0.0);
    let origin = ops_misc::time_origin(&host, &[]).unwrap().as_num().unwrap();
    assert!(origin > 1_700_000_000_000.0);

    ops_misc::timer_start(&host, &[Value::Num(1.0), Value::Num(100.0), Value::Bool(false)]).unwrap();
    ops_misc::timer_start(&host, &[Value::Num(2.0), Value::Num(-50.0), Value::Bool(true)]).unwrap();
    ops_misc::timer_start(&host, &[Value::Num(1.0), Value::Num(250.0), Value::Bool(true)]).unwrap(); // replaces id 1
    {
        let timers = host.timers.borrow();
        assert_eq!(timers.len(), 2);
        let t1 = timers.iter().find(|t| t.id == 1).unwrap();
        assert_eq!(t1.repeat_ms, Some(250.0));
        let t2 = timers.iter().find(|t| t.id == 2).unwrap();
        assert_eq!(t2.repeat_ms, Some(0.0));
    }
    ops_misc::timer_stop(&host, &[Value::Num(1.0)]).unwrap();
    assert_eq!(host.timers.borrow().len(), 1);

    // Console
    ops_misc::console(&host, &[Value::Str("warn".into()), Value::Str("watch out".into())]).unwrap();
    let log = host.console.borrow();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].level, "warn");
    assert_eq!(log[0].text, "watch out");
}

#[test]
fn location_navigate_and_history_same_origin() {
    let host = new_host();
    assert_eq!(
        ops_misc::location(&host, &[]).unwrap(),
        Value::Str("https://example.com/start".into())
    );

    ops_misc::navigate(&host, &[Value::Str("/next?a=1".into())]).unwrap();
    assert_eq!(
        host.navigate_to.borrow().as_deref(),
        Some("https://example.com/next?a=1")
    );
    assert!(ops_misc::navigate(&host, &[Value::Str("file:///etc/hosts".into())]).is_err());

    // history_set same-origin succeeds
    ops_misc::history_set(&host, &[Value::Str("/state/2#h".into())]).unwrap();
    assert_eq!(
        ops_misc::location(&host, &[]).unwrap(),
        Value::Str("https://example.com/state/2#h".into())
    );

    // history_set cross-origin fails with Blocked
    assert_eq!(
        ops_misc::history_set(&host, &[Value::Str("https://evil.test/steal".into())])
            .unwrap_err()
            .kind,
        ErrorKind::Blocked
    );
}

#[test]
fn viewport_scroll_geometry_and_no_refcell_reentrancy_panic() {
    let host = new_host();
    let Value::Map(vp) = ops_misc::viewport(&host, &[]).unwrap() else { panic!() };
    assert_eq!(vp.get("width"), Some(&Value::Num(1280.0)));
    assert_eq!(vp.get("height"), Some(&Value::Num(720.0)));
    assert_eq!(vp.get("scale"), Some(&Value::Num(2.0)));

    // Without Geometry attached
    assert_eq!(ops_misc::rect(&host, &[Value::Num(1.0)]).unwrap(), Value::Null);
    assert_eq!(ops_misc::computed(&host, &[Value::Num(1.0), Value::Str("display".into())]).unwrap(), Value::Null);
    assert_eq!(ops_misc::from_point(&host, &[Value::Num(15.0), Value::Num(25.0)]).unwrap(), Value::Null);

    // Attach ReentrantGeometry that mutably borrows host.doc on every call
    *host.geometry.borrow_mut() = Some(Rc::new(ReentrantGeometry {
        host: Rc::downgrade(&host),
    }));

    let Value::Map(r) = ops_misc::rect(&host, &[Value::Num(1.0)]).unwrap() else { panic!() };
    assert_eq!(r.get("x"), Some(&Value::Num(10.0)));
    assert_eq!(r.get("y"), Some(&Value::Num(20.0)));
    assert_eq!(r.get("w"), Some(&Value::Num(300.0)));
    assert_eq!(r.get("h"), Some(&Value::Num(40.0)));

    assert_eq!(
        ops_misc::computed(&host, &[Value::Num(1.0), Value::Str("display".into())]).unwrap(),
        Value::Str("block".into())
    );
    assert_eq!(
        ops_misc::from_point(&host, &[Value::Num(15.0), Value::Num(25.0)]).unwrap(),
        Value::Num(1.0)
    );
    assert_eq!(
        ops_misc::from_point(&host, &[Value::Num(0.0), Value::Num(0.0)]).unwrap(),
        Value::Null
    );

    let Value::Map(ps) = ops_misc::page_size(&host, &[]).unwrap() else { panic!() };
    assert_eq!(ps.get("w"), Some(&Value::Num(2000.0)));
    assert_eq!(ps.get("h"), Some(&Value::Num(3000.0)));

    // scroll_to clamps to [0, page_size - viewport]
    ops_misc::scroll_to(&host, &[Value::Num(9999.0), Value::Num(-10.0)]).unwrap();
    let Value::Map(sc) = ops_misc::scroll(&host, &[]).unwrap() else { panic!() };
    assert_eq!(sc.get("x"), Some(&Value::Num(720.0))); // 2000 - 1280
    assert_eq!(sc.get("y"), Some(&Value::Num(0.0)));

    // Bad node IDs fail cleanly even with geometry
    assert_eq!(
        ops_misc::rect(&host, &[Value::Num(999.0)]).unwrap_err().kind,
        ErrorKind::NotFound
    );
    assert_eq!(
        ops_misc::computed(&host, &[Value::Num(999.0), Value::Str("color".into())])
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );

    // media returns bool and checks args
    assert!(matches!(
        ops_misc::media(&host, &[Value::Str("(min-width: 600px)".into())]).unwrap(),
        Value::Bool(_)
    ));
    assert!(ops_misc::media(&host, &[Value::Num(1.0)]).is_err());
}

#[test]
fn storage_areas_crud_and_5mb_quota() {
    let host = new_host();
    let local = Value::Str("local".into());
    let session = Value::Str("session".into());

    assert_eq!(ops_misc::storage_get(&host, &[local.clone(), Value::Str("k".into())]).unwrap(), Value::Null);
    ops_misc::storage_set(&host, &[local.clone(), Value::Str("b".into()), Value::Str("2".into())]).unwrap();
    ops_misc::storage_set(&host, &[local.clone(), Value::Str("a".into()), Value::Str("1".into())]).unwrap();
    ops_misc::storage_set(&host, &[session.clone(), Value::Str("a".into()), Value::Str("sess".into())]).unwrap();

    assert_eq!(ops_misc::storage_get(&host, &[local.clone(), Value::Str("a".into())]).unwrap(), Value::Str("1".into()));
    assert_eq!(ops_misc::storage_get(&host, &[session.clone(), Value::Str("a".into())]).unwrap(), Value::Str("sess".into()));
    assert_eq!(
        ops_misc::storage_keys(&host, &[local.clone()]).unwrap(),
        Value::List(vec![Value::Str("a".into()), Value::Str("b".into())])
    );

    ops_misc::storage_remove(&host, &[local.clone(), Value::Str("a".into())]).unwrap();
    assert_eq!(ops_misc::storage_get(&host, &[local.clone(), Value::Str("a".into())]).unwrap(), Value::Null);
    ops_misc::storage_clear(&host, &[local.clone()]).unwrap();
    assert_eq!(ops_misc::storage_keys(&host, &[local.clone()]).unwrap(), Value::List(vec![]));

    // Invalid area rejected
    assert!(ops_misc::storage_get(&host, &[Value::Str("other".into()), Value::Str("k".into())]).is_err());

    // Exact 5 MB boundary passes; 5 MB + 1 byte returns QuotaExceededError
    let key = "k";
    let exact_val = "x".repeat(STORAGE_LIMIT_BYTES - key.len());
    ops_misc::storage_set(&host, &[local.clone(), Value::Str(key.into()), Value::Str(exact_val)]).unwrap();

    // Overwriting existing key with same size still fits (no double-counting!)
    let exact_val2 = "y".repeat(STORAGE_LIMIT_BYTES - key.len());
    ops_misc::storage_set(&host, &[local.clone(), Value::Str(key.into()), Value::Str(exact_val2)]).unwrap();

    // Adding even 1 extra byte fails with QuotaExceededError
    let err = ops_misc::storage_set(&host, &[local.clone(), Value::Str("z".into()), Value::Str("".into())])
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);
    assert!(err.message.contains("QuotaExceededError"));

    // Session area has its own independent 5 MB budget
    ops_misc::storage_set(&host, &[session, Value::Str("ok".into()), Value::Str("yes".into())]).unwrap();
}

#[test]
fn random_bytes_and_sha_digests() {
    let host = new_host();

    let Value::Bytes(empty) = ops_misc::random_bytes(&host, &[Value::Num(0.0)]).unwrap() else { panic!() };
    assert!(empty.is_empty());

    let Value::Bytes(a) = ops_misc::random_bytes(&host, &[Value::Num(32.0)]).unwrap() else { panic!() };
    let Value::Bytes(b) = ops_misc::random_bytes(&host, &[Value::Num(32.0)]).unwrap() else { panic!() };
    assert_eq!(a.len(), 32);
    assert_ne!(a, b);

    let Value::Bytes(max) = ops_misc::random_bytes(&host, &[Value::Num(65536.0)]).unwrap() else { panic!() };
    assert_eq!(max.len(), 65536);

    let err = ops_misc::random_bytes(&host, &[Value::Num(65537.0)]).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);
    assert!(err.message.contains("QuotaExceededError"));

    // NIST FIPS 180-4 test vectors for "abc"
    let abc = Value::Bytes(Arc::new(b"abc".to_vec()));
    let cases = [
        ("SHA-1", "a9993e364706816aba3e25717850c26c9cd0d89d"),
        ("sha-256", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (
            "SHA-384",
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        ),
        (
            "SHA-512",
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        ),
    ];
    for (alg, expected_hex) in cases {
        let Value::Bytes(d) = ops_misc::digest(&host, &[Value::Str(alg.into()), abc.clone()]).unwrap() else {
            panic!("expected bytes for {alg}");
        };
        assert_eq!(hex(&d), expected_hex, "digest mismatch for {alg}");
    }

    // List-of-byte-numbers input also works
    let Value::Bytes(d) = ops_misc::digest(
        &host,
        &[
            Value::Str("SHA-256".into()),
            Value::List(vec![Value::Num(97.0), Value::Num(98.0), Value::Num(99.0)]),
        ],
    )
    .unwrap()
    else {
        panic!();
    };
    assert_eq!(
        hex(&d),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    assert_eq!(
        ops_misc::digest(&host, &[Value::Str("MD5".into()), abc])
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
}

#[test]
fn text_encode_decode_and_base64() {
    let host = new_host();

    let Value::Bytes(enc) = ops_misc::text_encode(&host, &[Value::Str("hi café 🚀".into())]).unwrap() else {
        panic!();
    };
    assert_eq!(
        ops_misc::text_decode(&host, &[Value::Bytes(enc), Value::Str("utf-8".into()), Value::Bool(true)]).unwrap(),
        Value::Str("hi café 🚀".into())
    );

    // UTF-8 BOM stripped by default
    let with_bom = Value::Bytes(Arc::new(vec![0xEF, 0xBB, 0xBF, b'o', b'k']));
    assert_eq!(
        ops_misc::text_decode(&host, &[with_bom, Value::Str("utf-8".into()), Value::Bool(false)]).unwrap(),
        Value::Str("ok".into())
    );

    // Invalid UTF-8: replacement when fatal=false, error when fatal=true
    let bad_utf8 = Value::Bytes(Arc::new(vec![b'a', 0xFF, b'b']));
    assert_eq!(
        ops_misc::text_decode(&host, &[bad_utf8.clone(), Value::Str("utf-8".into()), Value::Bool(false)]).unwrap(),
        Value::Str("a\u{FFFD}b".into())
    );
    assert_eq!(
        ops_misc::text_decode(&host, &[bad_utf8, Value::Str("utf-8".into()), Value::Bool(true)])
            .unwrap_err()
            .kind,
        ErrorKind::Parse
    );

    // windows-1252 and UTF-16LE
    let w1252 = Value::Bytes(Arc::new(vec![0x80])); // Euro sign in windows-1252
    assert_eq!(
        ops_misc::text_decode(&host, &[w1252, Value::Str("latin1".into()), Value::Bool(false)]).unwrap(),
        Value::Str("€".into())
    );
    let utf16 = Value::Bytes(Arc::new(vec![0xFF, 0xFE, b'A', 0x00, b'B', 0x00]));
    assert_eq!(
        ops_misc::text_decode(&host, &[utf16, Value::Str("utf-16le".into()), Value::Bool(true)]).unwrap(),
        Value::Str("AB".into())
    );

    // Unknown and replacement encodings rejected
    assert!(ops_misc::text_decode(&host, &[Value::Bytes(Arc::new(vec![])), Value::Str("nope".into()), Value::Bool(false)]).is_err());
    assert!(ops_misc::text_decode(&host, &[Value::Bytes(Arc::new(vec![])), Value::Str("csiso2022kr".into()), Value::Bool(false)]).is_err());

    // btoa & atob RFC 4648 + Latin-1 full byte round-trip + forgiving whitespace/unpadded
    assert_eq!(ops_misc::btoa(&host, &[Value::Str("foobar".into())]).unwrap(), Value::Str("Zm9vYmFy".into()));
    assert_eq!(ops_misc::btoa(&host, &[Value::Str("f".into())]).unwrap(), Value::Str("Zg==".into()));
    assert_eq!(ops_misc::atob(&host, &[Value::Str(" Z m 9 v \n Y m F y ".into())]).unwrap(), Value::Str("foobar".into()));
    assert_eq!(ops_misc::atob(&host, &[Value::Str("Zg".into())]).unwrap(), Value::Str("f".into()));

    let all_latin1: String = (0u8..=255u8).map(char::from).collect();
    let encoded = ops_misc::btoa(&host, &[Value::Str(all_latin1.clone())]).unwrap();
    let decoded = ops_misc::atob(&host, &[encoded]).unwrap();
    assert_eq!(decoded, Value::Str(all_latin1));

    // Invalid btoa/atob inputs
    assert!(ops_misc::btoa(&host, &[Value::Str("🚀".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("a".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("ab=".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("a===".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("====".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("ab=c".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("!!!".into())]).is_err());
    assert!(ops_misc::atob(&host, &[Value::Str("🚀".into())]).is_err());

    // Truncated UTF-16LE with fatal=true fails
    let odd_utf16 = Value::Bytes(Arc::new(vec![0x41]));
    assert_eq!(
        ops_misc::text_decode(&host, &[odd_utf16, Value::Str("utf-16le".into()), Value::Bool(true)])
            .unwrap_err()
            .kind,
        ErrorKind::Parse
    );
}

#[test]
fn hostile_console_and_timer_floods_are_bounded() {
    let host = new_host();
    for i in 0..15_000 {
        ops_misc::console(&host, &[Value::Str("log".into()), Value::Str(i.to_string())]).unwrap();
    }
    assert!(host.console.borrow().len() <= ops_misc::MAX_CONSOLE);

    for i in 0..ops_misc::MAX_TIMERS as u32 {
        ops_misc::timer_start(&host, &[Value::Num(i as f64), Value::Num(1000.0), Value::Bool(false)])
            .unwrap();
    }
    let err = ops_misc::timer_start(
        &host,
        &[Value::Num(ops_misc::MAX_TIMERS as f64), Value::Num(1000.0), Value::Bool(false)],
    )
    .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Memory);
}
