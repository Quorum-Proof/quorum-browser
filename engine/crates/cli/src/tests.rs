use crate::args::{self, Command, PageCmd, PageOptions};
use crate::lanes_cfg;
use crate::output;
use crate::run::{self, Deps, Extracted};
use anvil_lanes::{Attempt, Job, Outcome, Verdict, Want};
use anvil_sandbox::Enforced;
use anvil_types::{
    ConsoleMessage, Error, ErrorKind, LoadReport, NodeId, PageApi, Point, Rect, Result, Value,
    Viewport, WaitUntil,
};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::rc::Rc;

fn os_args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(|s| OsString::from(*s)).collect()
}

struct FakePage {
    report: Result<LoadReport>,
    title: String,
    html: String,
    png: Result<Vec<u8>>,
    eval_val: Result<Value>,
    seen_wait: Option<WaitUntil>,
    seen_timeout: Option<u64>,
    seen_full_page: Option<bool>,
    seen_eval: Option<String>,
}

impl Default for FakePage {
    fn default() -> Self {
        Self {
            report: Ok(LoadReport {
                url: "https://example.com/".into(),
                status: 200,
                settled: true,
                script_errors: vec![],
                failed_requests: vec![],
                console: vec![ConsoleMessage {
                    level: "log".into(),
                    text: "ready".into(),
                }],
                elapsed_ms: 42,
            }),
            title: "Example Domain".into(),
            html: "<html><body><h1>Hello</h1></body></html>".into(),
            png: Ok(vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
            eval_val: Ok(Value::Str("Example Domain".into())),
            seen_wait: None,
            seen_timeout: None,
            seen_full_page: None,
            seen_eval: None,
        }
    }
}

struct SharedFakePage(Rc<RefCell<FakePage>>);

impl PageApi for SharedFakePage {
    fn goto(&mut self, _url: &str, wait: WaitUntil, timeout_ms: u64) -> Result<LoadReport> {
        let mut inner = self.0.borrow_mut();
        inner.seen_wait = Some(wait);
        inner.seen_timeout = Some(timeout_ms);
        inner.report.clone()
    }
    fn set_content(&mut self, html: &str, base_url: &str) -> Result<LoadReport> {
        let mut inner = self.0.borrow_mut();
        inner.html = html.into();
        Ok(LoadReport {
            url: base_url.into(),
            status: 200,
            settled: true,
            ..Default::default()
        })
    }
    fn url(&self) -> String {
        self.0
            .borrow()
            .report
            .as_ref()
            .map(|r| r.url.clone())
            .unwrap_or_default()
    }
    fn title(&self) -> String {
        self.0.borrow().title.clone()
    }
    fn html(&self) -> String {
        self.0.borrow().html.clone()
    }
    fn eval(&mut self, source: &str) -> Result<Value> {
        let mut inner = self.0.borrow_mut();
        inner.seen_eval = Some(source.into());
        inner.eval_val.clone()
    }
    fn pump(&mut self, _max_ms: u64) -> Result<bool> {
        Ok(true)
    }
    fn query(&self, _selector: &str) -> Result<Vec<NodeId>> {
        Ok(vec![])
    }
    fn bounds(&mut self, _node: NodeId) -> Result<Option<Rect>> {
        Ok(None)
    }
    fn click(&mut self, _at: Point) -> Result<()> {
        Ok(())
    }
    fn type_text(&mut self, _text: &str) -> Result<()> {
        Ok(())
    }
    fn press(&mut self, _key: &str) -> Result<()> {
        Ok(())
    }
    fn scroll_to(&mut self, _at: Point) -> Result<()> {
        Ok(())
    }
    fn set_viewport(&mut self, _v: Viewport) -> Result<()> {
        Ok(())
    }
    fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>> {
        let mut inner = self.0.borrow_mut();
        inner.seen_full_page = Some(full_page);
        inner.png.clone()
    }
}

fn run_with_fake(
    argv: &[&str],
    page: Rc<RefCell<FakePage>>,
    sandbox: Enforced,
) -> (i32, Vec<u8>, String) {
    let seen_opts: RefCell<Option<PageOptions>> = RefCell::new(None);
    let sandbox_calls = Cell::new(0usize);
    let deps = Deps {
        enter_sandbox: &|_| {
            sandbox_calls.set(sandbox_calls.get() + 1);
            Ok(sandbox.clone())
        },
        make_page: &|opts, _| {
            *seen_opts.borrow_mut() = Some(opts.clone());
            Ok(Box::new(SharedFakePage(Rc::clone(&page))))
        },
        extract: &|kind, html, base_url, _view, main_only| match kind {
            PageCmd::Text => Ok(Extracted::Text(format!("TEXT(main={main_only}):{html}"))),
            PageCmd::Markdown => Ok(Extracted::Text(format!("MD(main={main_only}):{html}"))),
            PageCmd::Snapshot => Ok(Extracted::Text(format!("SNAP:{base_url}"))),
            PageCmd::Links => Ok(Extracted::Json(json!([{"href": base_url}]))),
            PageCmd::Tables => Ok(Extracted::Json(json!([{"rows": 1}]))),
            _ => Err(Error::new(ErrorKind::Unsupported, "unexpected")),
        },
        run_lanes: &|_, _| {
            Err(Error::new(ErrorKind::Unsupported, "lanes not configured"))
        },
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(os_args(argv), &deps, &mut out, &mut err);
    (code, out, String::from_utf8_lossy(&err).into_owned())
}

#[test]
fn parse_all_page_options() {
    let cmd = args::parse_args(os_args(&[
        "anvil",
        "markdown",
        "-o",
        "/tmp/out.md",
        "--viewport",
        "1440x900",
        "--scale",
        "2.5",
        "--full-page",
        "--wait",
        "settled",
        "--timeout",
        "15s",
        "--no-scripts",
        "--main-only",
        "--proxy",
        "http://127.0.0.1:8080",
        "--allow-private",
        "--user-agent",
        "TestBot/1.0",
        "--json",
        "https://example.com/a",
    ]))
    .expect("should parse");
    match cmd {
        Command::Page {
            kind,
            url,
            expr,
            opts,
        } => {
            assert_eq!(kind, PageCmd::Markdown);
            assert_eq!(url, "https://example.com/a");
            assert_eq!(expr, None);
            assert_eq!(opts.output.unwrap().to_string_lossy(), "/tmp/out.md");
            assert_eq!(opts.viewport.width, 1440.0);
            assert_eq!(opts.viewport.height, 900.0);
            assert_eq!(opts.viewport.scale, 2.5);
            assert!(opts.full_page);
            assert_eq!(opts.wait, WaitUntil::Settled);
            assert_eq!(opts.timeout_ms, 15_000);
            assert!(!opts.scripts);
            assert!(opts.main_only);
            assert_eq!(opts.proxy.as_deref(), Some("http://127.0.0.1:8080"));
            assert!(opts.allow_private);
            assert_eq!(opts.user_agent.as_deref(), Some("TestBot/1.0"));
            assert!(opts.json);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn parse_eval_with_dash_expr() {
    let cmd = args::parse_args(os_args(&[
        "anvil",
        "eval",
        "https://example.com",
        "--",
        "-1 + 2",
    ]))
    .expect("eval parses");
    match cmd {
        Command::Page { kind, expr, .. } => {
            assert_eq!(kind, PageCmd::Eval);
            assert_eq!(expr.as_deref(), Some("-1 + 2"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn rejects_port_9222_and_hostile_inputs() {
    let bad_cases: &[&[&str]] = &[
        &["anvil"],
        &["anvil", "bogus"],
        &["anvil", "html"],
        &["anvil", "html", "not-a-url"],
        &["anvil", "html", "javascript:alert(1)"],
        &["anvil", "html", "--viewport", "999999999x10", "https://example.com"],
        &["anvil", "html", "--viewport", "0x720", "https://example.com"],
        &["anvil", "html", "--scale", "NaN", "https://example.com"],
        &["anvil", "html", "--scale", "99", "https://example.com"],
        &["anvil", "html", "--wait", "forever", "https://example.com"],
        &["anvil", "html", "--timeout", "0", "https://example.com"],
        &["anvil", "html", "--timeout", "99999999999999999999999", "https://example.com"],
        &["anvil", "html", "--timeout", "5000000s", "https://example.com"],
        &["anvil", "html", "-o"],
        &["anvil", "eval", "https://example.com"],
        &["anvil", "eval", "https://example.com", "   "],
        &["anvil", "serve", "--port", "9222"],
        &["anvil", "serve", "--port=9222"],
        &["anvil", "serve", "--port", "0"],
        &["anvil", "serve", "--port", "70000"],
        &["anvil", "open", "--want", "pdf", "https://example.com"],
        &["anvil", "version", "extra"],
        &["anvil", "mcp", "--port", "9477"],
    ];
    for case in bad_cases {
        let res = args::parse_args(os_args(case));
        assert!(res.is_err(), "expected error for {case:?}, got {res:?}");
    }
}

#[cfg(unix)]
#[test]
fn rejects_non_utf8_arg_without_panic() {
    use std::os::unix::ffi::OsStringExt;
    let args = vec![
        OsString::from("anvil"),
        OsString::from("html"),
        OsString::from_vec(vec![0xff, 0xfe]),
    ];
    assert!(args::parse_args(args).is_err());
}

#[test]
fn version_loads_nothing() {
    let called = Cell::new(false);
    let deps = Deps {
        enter_sandbox: &|_| {
            called.set(true);
            Ok(Enforced::default())
        },
        make_page: &|_, _| {
            called.set(true);
            Err(Error::new(ErrorKind::Other, "should not be called"))
        },
        extract: &|_, _, _, _, _| {
            called.set(true);
            Err(Error::new(ErrorKind::Other, "should not be called"))
        },
        run_lanes: &|_, _| {
            called.set(true);
            Err(Error::new(ErrorKind::Other, "should not be called"))
        },
        serve_cdp: &|_, _| {
            called.set(true);
            Ok(())
        },
        serve_mcp: &|| {
            called.set(true);
            Ok(())
        },
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(os_args(&["anvil", "version"]), &deps, &mut out, &mut err);
    assert_eq!(code, 0);
    assert!(!called.get(), "version must not touch sandbox, net, page, or lanes");
    assert!(String::from_utf8_lossy(&out).contains("anvil "));
}

#[test]
fn exit_codes_and_incomplete_report() {
    // 0: clean load
    let p = Rc::new(RefCell::new(FakePage::default()));
    let (code, out, err) = run_with_fake(
        &["anvil", "html", "https://example.com"],
        p,
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 0);
    assert!(err.is_empty(), "full sandbox should not warn: {err}");
    assert_eq!(
        String::from_utf8_lossy(&out).trim(),
        "<html><body><h1>Hello</h1></body></html>"
    );

    // 3: unsettled load
    let p = Rc::new(RefCell::new(FakePage {
        report: Ok(LoadReport {
            url: "https://example.com/".into(),
            status: 200,
            settled: false,
            script_errors: vec!["boom".into()],
            failed_requests: vec!["https://example.com/a.js".into()],
            console: vec![],
            elapsed_ms: 99,
        }),
        ..Default::default()
    }));
    let (code, out, err) = run_with_fake(
        &["anvil", "html", "--json", "https://example.com"],
        p,
        Enforced::default(),
    );
    assert_eq!(code, 3);
    assert!(err.contains("warning: sandbox is not fully in force"));
    assert!(err.contains("did not settle"));
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    assert_eq!(parsed["status"], 200);
    assert_eq!(parsed["settled"], false);
    assert_eq!(parsed["script_errors"][0], "boom");
    assert_eq!(parsed["failed_requests"][0], "https://example.com/a.js");
    assert!(parsed["timings"]["load_ms"].is_u64());

    // 1: HTTP 404 still emits content and returns 1
    let p = Rc::new(RefCell::new(FakePage {
        report: Ok(LoadReport {
            url: "https://example.com/missing".into(),
            status: 404,
            settled: true,
            ..Default::default()
        }),
        html: "<p>not found</p>".into(),
        ..Default::default()
    }));
    let (code, out, err) = run_with_fake(
        &["anvil", "html", "https://example.com/missing"],
        p,
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 1);
    assert!(String::from_utf8_lossy(&out).contains("not found"));
    assert!(err.contains("404"));

    // 1: goto returns error
    let p = Rc::new(RefCell::new(FakePage {
        report: Err(Error::new(ErrorKind::Blocked, "loopback blocked")),
        ..Default::default()
    }));
    let (code, _out, err) = run_with_fake(
        &["anvil", "html", "http://127.0.0.1:8080"],
        p,
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 1);
    assert!(err.contains("--allow-private"));

    // 2: usage error
    let p = Rc::new(RefCell::new(FakePage::default()));
    let (code, _out, err) = run_with_fake(&["anvil", "serve", "--port", "9222"], p, Enforced::default());
    assert_eq!(code, 2);
    assert!(err.contains("9222"));
}

#[test]
fn sandbox_failure_stops_before_loading_page() {
    let page_created = Cell::new(false);
    let deps = Deps {
        enter_sandbox: &|_| Err(Error::new(ErrorKind::Unsupported, "sandbox init failed")),
        make_page: &|_, _| {
            page_created.set(true);
            Ok(Box::new(SharedFakePage(Rc::new(RefCell::new(FakePage::default())))))
        },
        extract: &|_, _, _, _, _| Ok(Extracted::Text(String::new())),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(
        os_args(&["anvil", "text", "https://example.com"]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 1);
    assert!(!page_created.get(), "must not create page if sandbox fails");
    assert!(String::from_utf8_lossy(&err).contains("sandbox init failed"));
}

#[test]
fn output_file_and_screenshot_json() {
    let dir = std::env::temp_dir().join(format!("anvil-cli-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let png_path = dir.join("shot.png");
    let png_str = png_path.to_string_lossy().into_owned();

    let p = Rc::new(RefCell::new(FakePage::default()));
    let (code, out, _err) = run_with_fake(
        &[
            "anvil",
            "screenshot",
            "--full-page",
            "--json",
            "-o",
            &png_str,
            "https://example.com",
        ],
        Rc::clone(&p),
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 0);
    assert_eq!(p.borrow().seen_full_page, Some(true));
    let written = std::fs::read(&png_path).expect("png written");
    assert_eq!(&written[..4], b"\x89PNG");
    let report: serde_json::Value = serde_json::from_slice(&out).expect("json report");
    assert_eq!(report["content_type"], "image/png");
    assert_eq!(report["bytes"], 8);
    assert_eq!(report["output_file"], png_str);
    assert!(report.get("content_base64").is_none());

    // Without -o, --json includes base64
    let (code2, out2, _) = run_with_fake(
        &["anvil", "screenshot", "--json", "https://example.com"],
        p,
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code2, 0);
    let report2: serde_json::Value = serde_json::from_slice(&out2).expect("json report");
    assert_eq!(report2["content_base64"], output::base64_encode(b"\x89PNG\r\n\x1a\n"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extract_and_eval_commands_work() {
    let p = Rc::new(RefCell::new(FakePage {
        eval_val: Ok(Value::Map(BTreeMap::from([
            ("num".into(), Value::Num(f64::NAN)),
            ("ok".into(), Value::Bool(true)),
        ]))),
        ..Default::default()
    }));

    let (code, out, _) = run_with_fake(
        &["anvil", "markdown", "--main-only", "https://example.com"],
        Rc::clone(&p),
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 0);
    assert!(String::from_utf8_lossy(&out).starts_with("MD(main=true):"));

    let (code, out, _) = run_with_fake(
        &["anvil", "links", "https://example.com"],
        Rc::clone(&p),
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 0);
    let links: serde_json::Value = serde_json::from_slice(&out).expect("links json");
    assert_eq!(links[0]["href"], "https://example.com/");

    let (code, out, _) = run_with_fake(
        &["anvil", "eval", "--json", "https://example.com", "({ok:true})"],
        Rc::clone(&p),
        Enforced {
            files: true,
            syscalls: true,
            detail: String::new(),
        },
    );
    assert_eq!(code, 0);
    assert_eq!(p.borrow().seen_eval.as_deref(), Some("({ok:true})"));
    let report: serde_json::Value = serde_json::from_slice(&out).expect("eval json");
    assert!(report["data"]["num"].is_null());
    assert_eq!(report["data"]["ok"], true);
}

#[test]
fn open_reports_winning_engine_and_handles_fallback() {
    let seen_job: RefCell<Option<Job>> = RefCell::new(None);
    let deps = Deps {
        enter_sandbox: &|_| Ok(Enforced::default()),
        make_page: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|job, lanes| {
            *seen_job.borrow_mut() = Some(job.clone());
            assert!(!lanes.is_empty());
            Ok(Outcome {
                ok: true,
                lane: Some("chromium".into()),
                attempts: vec![
                    Attempt {
                        lane: "anvil".into(),
                        verdict: Verdict::Thin("empty body".into()),
                        ms: 12,
                        peak_mb: 14.0,
                    },
                    Attempt {
                        lane: "chromium".into(),
                        verdict: Verdict::Good,
                        ms: 180,
                        peak_mb: 210.5,
                    },
                ],
                body: b"# Hello".to_vec(),
            })
        },
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(
        os_args(&[
            "anvil",
            "open",
            "--want",
            "markdown",
            "--must-contain",
            "Hello",
            "--json",
            "https://example.com",
        ]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0);
    let err_s = String::from_utf8_lossy(&err);
    assert!(err_s.contains("Engine answered: chromium (180 ms)"), "{err_s}");
    assert!(err_s.contains("tried anvil: thin (empty body)"), "{err_s}");
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["lane"], "chromium");
    assert_eq!(parsed["content"], "# Hello");
    assert_eq!(seen_job.borrow().as_ref().unwrap().must_contain, vec!["Hello"]);
    assert_eq!(seen_job.borrow().as_ref().unwrap().want, Want::Markdown);
}

#[test]
fn open_failure_exits_1_and_corrupt_lanes_exits_2() {
    let dir = std::env::temp_dir().join(format!("anvil-lanes-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bad_file = dir.join("bad.json");
    std::fs::write(&bad_file, "{not valid json").unwrap();
    let bad_str = bad_file.to_string_lossy().into_owned();

    let deps = Deps {
        enter_sandbox: &|_| Ok(Enforced::default()),
        make_page: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|_, _| {
            Ok(Outcome {
                ok: false,
                lane: None,
                attempts: vec![Attempt {
                    lane: "anvil".into(),
                    verdict: Verdict::Failed("unsupported".into()),
                    ms: 1,
                    peak_mb: 2.0,
                }],
                body: vec![],
            })
        },
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(
        os_args(&["anvil", "open", "--lanes", &bad_str, "https://example.com"]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 2);

    out.clear();
    err.clear();
    let code = run::execute(
        os_args(&["anvil", "open", "https://example.com"]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 1);
    assert!(String::from_utf8_lossy(&err).contains("Engine answered: none"));

    assert!(lanes_cfg::parse_lanes("lane = []", "empty").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_reports_checks_as_json_and_plain() {
    let deps = Deps {
        enter_sandbox: &|_| {
            Ok(Enforced {
                files: false,
                syscalls: false,
                detail: "stub".into(),
            })
        },
        make_page: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(os_args(&["anvil", "doctor", "--json"]), &deps, &mut out, &mut err);
    assert_eq!(code, 0);
    let j: serde_json::Value = serde_json::from_slice(&out).expect("doctor json");
    assert_eq!(j["sandbox"]["ok"], false);
    assert_eq!(j["sandbox"]["detail"], "stub");
    assert!(j["fonts"]["files_found"].is_u64());
    assert!(j["certificates"]["paths"].is_array());
    assert!(j["engines"].is_array());

    out.clear();
    let code = run::execute(os_args(&["anvil", "doctor"]), &deps, &mut out, &mut err);
    assert_eq!(code, 0);
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("fonts:"));
    assert!(text.contains("certificates:"));
    assert!(text.contains("sandbox: warn"));
    assert!(text.contains("engines:"));
}

#[test]
fn serve_and_mcp_enter_sandbox_and_forward_config() {
    let sandbox_hit = Cell::new(false);
    let got_port = Cell::new(0u16);
    let got_token: RefCell<Option<String>> = RefCell::new(None);
    let deps = Deps {
        enter_sandbox: &|_| {
            sandbox_hit.set(true);
            Ok(Enforced::default())
        },
        make_page: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        serve_cdp: &|cfg, _| {
            got_port.set(cfg.port);
            *got_token.borrow_mut() = cfg.token;
            Ok(())
        },
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(
        os_args(&["anvil", "serve", "--port", "9488", "--token", "abc"]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0);
    assert!(sandbox_hit.get());
    assert_eq!(got_port.get(), 9488);
    assert_eq!(got_token.borrow().as_deref(), Some("abc"));
    assert!(String::from_utf8_lossy(&err).contains("warning: sandbox is not fully in force"));

    sandbox_hit.set(false);
    err.clear();
    let code = run::execute(os_args(&["anvil", "mcp"]), &deps, &mut out, &mut err);
    assert_eq!(code, 0);
    assert!(sandbox_hit.get());
}

#[test]
fn output_write_base64_and_error_formatting() {
    assert_eq!(output::base64_encode(b""), "");
    assert_eq!(output::base64_encode(b"f"), "Zg==");
    assert_eq!(output::base64_encode(b"fo"), "Zm8=");
    assert_eq!(output::base64_encode(b"foo"), "Zm9v");
    let msg = output::format_error(&Error::new(ErrorKind::Timeout, "timed out"));
    assert!(msg.contains("Next step:"));
    assert!(msg.contains("--timeout"));
    assert_eq!(
        args::parse_timeout_ms("2500").unwrap(),
        2500
    );
    assert_eq!(
        args::parse_timeout_ms("250ms").unwrap(),
        250
    );
    assert_eq!(
        args::parse_timeout_ms("12s").unwrap(),
        12_000
    );
    assert_eq!(
        lanes_cfg::infer_want(None, Some(std::path::Path::new("x.png"))),
        Want::Screenshot
    );
    assert_eq!(output::value_to_plain(&Value::Undefined), "undefined");
    assert_eq!(output::value_to_plain(&Value::Null), "null");
    assert_eq!(
        output::value_to_plain(&Value::Bytes(std::sync::Arc::new(vec![1, 2, 3]))),
        "<bytes: 3>"
    );
}

#[test]
fn forwards_page_options_and_wait_and_timeout() {
    let page = Rc::new(RefCell::new(FakePage::default()));
    let seen_opts: RefCell<Option<PageOptions>> = RefCell::new(None);
    let deps = Deps {
        enter_sandbox: &|_| {
            Ok(Enforced {
                files: true,
                syscalls: true,
                detail: String::new(),
            })
        },
        make_page: &|opts, _| {
            *seen_opts.borrow_mut() = Some(opts.clone());
            Ok(Box::new(SharedFakePage(Rc::clone(&page))))
        },
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        serve_cdp: &|_, _| Ok(()),
        serve_mcp: &|| Ok(()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run::execute(
        os_args(&[
            "anvil",
            "html",
            "--viewport",
            "800x600",
            "--scale",
            "2",
            "--wait",
            "domcontentloaded",
            "--timeout",
            "9s",
            "--no-scripts",
            "--allow-private",
            "--user-agent",
            "UA/2",
            "http://127.0.0.1:8080/",
        ]),
        &deps,
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0);
    let opts = seen_opts.borrow().clone().unwrap();
    assert_eq!(opts.viewport.width, 800.0);
    assert_eq!(opts.viewport.height, 600.0);
    assert_eq!(opts.viewport.scale, 2.0);
    assert!(!opts.scripts);
    assert!(opts.allow_private);
    assert_eq!(opts.user_agent.as_deref(), Some("UA/2"));
    assert_eq!(page.borrow().seen_wait, Some(WaitUntil::DomContentLoaded));
    assert_eq!(page.borrow().seen_timeout, Some(9_000));
}

#[test]
fn help_exits_zero() {
    let deps = Deps {
        enter_sandbox: &|_| Err(Error::new(ErrorKind::Other, "should not run")),
        make_page: &|_, _| Err(Error::new(ErrorKind::Other, "should not run")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Other, "should not run")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Other, "should not run")),
        serve_cdp: &|_, _| Err(Error::new(ErrorKind::Other, "should not run")),
        serve_mcp: &|| Err(Error::new(ErrorKind::Other, "should not run")),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(run::execute(os_args(&["anvil", "--help"]), &deps, &mut out, &mut err), 0);
    assert!(String::from_utf8_lossy(&out).contains("anvil <command>"));
    assert!(err.is_empty());
}

/// The picker once called `anvil fetch`, which never existed, so our own engine could not win a job.
#[test]
fn shipped_lanes_call_commands_this_program_has() {
    let lanes = lanes_cfg::parse_lanes(lanes_cfg::BUILT_IN, "lanes.toml").expect("lanes.toml parses");
    let ours = lanes.iter().find(|l| l.name == "anvil").expect("an anvil lane");
    for want in &ours.wants {
        let argv: Vec<String> = ours.command.iter()
            .map(|a| a.replace("{want}", want.as_str()).replace("{out}", "/tmp/out").replace("{url}", "https://example.com"))
            .collect();
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        assert!(args::parse_args(os_args(&argv)).is_ok(), "anvil can't run {argv:?}");
    }
    assert!(lanes.iter().all(|l| !l.trusted_with_logins || l.name.starts_with("chrome")));
    assert!(lanes_cfg::default_lanes().iter().all(|l| l.command[0] != "anvil"));
}

#[test]
fn serve_lets_the_sandbox_write_only_the_download_root() {
    let writes: RefCell<Vec<std::path::PathBuf>> = RefCell::new(Vec::new());
    let root: RefCell<Option<std::path::PathBuf>> = RefCell::new(None);
    let deps = Deps {
        enter_sandbox: &|p| {
            *writes.borrow_mut() = p.write.clone();
            Ok(Enforced { files: true, syscalls: true, detail: String::new() })
        },
        make_page: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Unsupported, "unused")),
        serve_cdp: &|cfg, _| {
            *root.borrow_mut() = cfg.download_root;
            Ok(())
        },
        serve_mcp: &|| Ok(()),
    };
    let dir = std::env::temp_dir().join(format!("anvil-cli-dl-{}", std::process::id()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let arg = format!("--downloads={}", dir.display());
    assert_eq!(run::execute(os_args(&["anvil", "serve", "--port", "9488", &arg]), &deps, &mut out, &mut err), 0);
    assert_eq!(*writes.borrow(), vec![dir.clone()]);
    assert_eq!(root.borrow().as_deref(), Some(dir.as_path()));
    assert!(dir.is_dir());
    // Without the flag nothing is writable and downloads are refused.
    assert_eq!(run::execute(os_args(&["anvil", "serve", "--port", "9488"]), &deps, &mut out, &mut err), 0);
    assert!(writes.borrow().is_empty() && root.borrow().is_none(), "no downloads unless asked for");
    // A relative folder is refused before anything starts.
    let code = run::execute(os_args(&["anvil", "serve", "--downloads", "rel/dir"]), &deps, &mut out, &mut err);
    assert_ne!(code, 0);
    assert!(String::from_utf8_lossy(&err).contains("absolute"));
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn allow_host_names_one_private_host_at_a_time() {
    let cmd = args::parse_args(os_args(&["anvil", "run", "--web", "--allow-host", "ERP-staging.example.com:8443", "--allow-host=10.20.0.15", "--allow-host", "erp-staging.example.com:8443", "flow.json"])).expect("run parses");
    let Command::Run { input, web, frames, allow_hosts } = cmd else { panic!("not a run: {cmd:?}") };
    assert_eq!((input.as_str(), web, frames), ("flow.json", true, false));
    assert_eq!(allow_hosts.iter().map(ToString::to_string).collect::<Vec<_>>(), ["erp-staging.example.com:8443", "10.20.0.15"]);

    let cmd = args::parse_args(os_args(&["anvil", "text", "--allow-host", "[fd12::5]:8443", "https://[fd12::5]:8443/"])).expect("page command parses");
    let Command::Page { opts, .. } = cmd else { panic!("not a page command: {cmd:?}") };
    assert_eq!(opts.allow_hosts.len(), 1);
    assert!(!opts.allow_private, "one named host must not open the rest");

    let cmd = args::parse_args(os_args(&["anvil", "serve", "--allow-host=erp.corp"])).expect("serve parses");
    let Command::Serve(opts) = cmd else { panic!("not serve: {cmd:?}") };
    assert_eq!(opts.allow_hosts.len(), 1);
    assert!(!opts.allow_private);

    let many: Vec<String> = ["anvil", "run", "--web", "flow.json"].map(String::from).into_iter().chain((0..17).map(|n| format!("--allow-host=erp{n}.corp"))).collect();
    assert!(args::parse_args(many.iter().map(OsString::from)).is_err(), "at most 16 hosts");
}

#[test]
fn allow_host_refuses_metadata_ranges_and_offline_runs_before_anything_starts() {
    for case in [
        &["anvil", "run", "--allow-host", "erp.corp", "flow.json"][..],
        &["anvil", "run", "--web", "flow.json", "--allow-host"],
        &["anvil", "run", "--web", "--allow-host", "169.254.169.254", "flow.json"],
        &["anvil", "run", "--web", "--allow-host=metadata.google.internal", "flow.json"],
        &["anvil", "run", "--web", "--allow-host", "10.0.0.0/8", "flow.json"],
        &["anvil", "run", "--web", "--allow-host", "*.corp", "flow.json"],
        &["anvil", "run", "--web", "--allow-host", "https://erp.corp", "flow.json"],
        &["anvil", "run", "--web", "--allow-host", "127.0.0.1", "flow.json"],
        &["anvil", "run", "--web", "--allow-host", "127.0.0.1:9222", "flow.json"],
        &["anvil", "text", "--allow-host", "[fe80::1]", "https://example.com"],
        &["anvil", "serve", "--allow-host", "0.0.0.0"],
        &["anvil", "mcp", "--allow-host", "erp.corp"],
    ] {
        let p = Rc::new(RefCell::new(FakePage::default()));
        let (code, out, err) = run_with_fake(case, p, Enforced::default());
        assert_eq!(code, 2, "{case:?}: {err}");
        assert!(out.is_empty() && !err.is_empty(), "{case:?}");
    }
}

#[test]
fn serve_passes_named_hosts_and_not_the_whole_network() {
    let seen = RefCell::new(None);
    let deps = Deps {
        enter_sandbox: &|_| Ok(Enforced { files: true, syscalls: true, detail: String::new() }),
        make_page: &|_, _| Err(Error::new(ErrorKind::Other, "should not run")),
        extract: &|_, _, _, _, _| Err(Error::new(ErrorKind::Other, "should not run")),
        run_lanes: &|_, _| Err(Error::new(ErrorKind::Other, "should not run")),
        serve_cdp: &|_, reach| {
            *seen.borrow_mut() = Some(reach);
            Ok(())
        },
        serve_mcp: &|| Ok(()),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run::execute(os_args(&["anvil", "serve", "--allow-host", "erp.corp:8443"]), &deps, &mut out, &mut err), 0);
    let reach = seen.borrow_mut().take().expect("served");
    assert!(!reach.private);
    assert_eq!(reach.hosts.iter().map(ToString::to_string).collect::<Vec<_>>(), ["erp.corp:8443"]);
}
