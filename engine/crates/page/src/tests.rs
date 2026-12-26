//! Page tests against an in-memory Fetcher. Ones that need the real parser, engine, styles and
//! layout are at the bottom, marked `needs integration`.
use crate::testkit::*;
use crate::*;
use std::time::Instant;

const U: &str = "https://site.test/";

fn report(r: &mut Rig, url: &str, wait: WaitUntil, ms: u64) -> LoadReport { r.page.goto(url, wait, ms).expect("goto") }

#[test] fn loads_and_reports_status_title_and_settles() {
    let mut r = rig(vec![(U, html("<html><head><title> Hello \n world </title></head><body><p>hi</p></body></html>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 5_000);
    assert_eq!((rep.url.as_str(), rep.status, rep.settled), (U, 200, true));
    assert_eq!(r.page.title(), "Hello world");
    assert_eq!(r.log_of(&["interactive", "DOMContentLoaded", "load"]), ["interactive", "DOMContentLoaded", "load"]);
}

#[test] fn error_status_pages_still_load() {
    let mut r = rig(vec![(U, status(503, "<html><body><script>has:body</script><h1>down</h1></body></html>"))]);
    let rep = report(&mut r, U, WaitUntil::Load, 5_000);
    assert_eq!((rep.status, rep.settled), (503, true));
    assert!(r.log_of(&["classic"]).contains(&"classic has:body".to_string()), "scripts on error pages run");
}

#[test] fn network_failure_of_the_document_is_an_error() {
    let mut r = rig(vec![(U, Reply::Fail)]);
    assert_eq!(r.page.goto(U, WaitUntil::Load, 2_000).unwrap_err().kind, ErrorKind::Connect);
}

#[test] fn hanging_document_respects_the_deadline() {
    let mut r = rig(vec![(U, Reply::Hang)]);
    let t = Instant::now();
    assert_eq!(r.page.goto(U, WaitUntil::Load, 300).unwrap_err().kind, ErrorKind::Timeout);
    assert!(t.elapsed().as_millis() < 1_500);
}

#[test] fn redirects_are_followed_and_post_becomes_get_on_303() {
    let mut r = rig(vec![(U, redirect(302, "/b")), ("https://site.test/b", redirect(301, "c?x=1")), ("https://site.test/c?x=1", html("<p>c</p>"))]);
    let rep = report(&mut r, U, WaitUntil::Load, 5_000);
    assert_eq!(rep.url, "https://site.test/c?x=1");
    let mut post = Request::get(U, ResourceKind::Document);
    post.method = "POST".into();
    post.body = Some(b"a=1".to_vec());
    r.fetcher.routes.lock().unwrap().insert(U.into(), redirect(303, "/done"));
    r.fetcher.routes.lock().unwrap().insert("https://site.test/done".into(), html("ok"));
    r.page.navigate(post, Instant::now() + std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(r.fetcher.urls().last().unwrap(), "GET https://site.test/done");
}

// The rule changed on Dec 25, 2026. It used to be that any interval due within the settle
// window kept a page unsettled, so react.dev (four endless 60 ms intervals) never settled.
// Now a repeating timer that fires IDLE_ROUNDS (3) times in a row without changing the
// document, starting a request, navigating or scrolling stops holding the page. An interval
// that still changes something keeps it waiting, up to the deadline.
#[test] fn idle_endless_interval_lets_the_page_settle_but_a_busy_one_holds_it() {
    let mut r = rig(vec![(U, html("<body><script>interval:10</script></body>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 2_000);
    assert!(rep.settled && rep.elapsed_ms < 1_000, "an idle interval must not hold the page: {rep:?}");
    assert!(r.log_of(&["timer"]).len() >= 3, "it fired the quiet rounds first: {:?}", r.log_of(&["timer"]).len());

    for change in ["append", "fetch"] {
        let mut r = rig(vec![(U, html("<body><script>interval:10</script></body>"))]);
        let mut inner = r.page.fake_js.take().unwrap();
        r.page.fake_js = Some(Box::new(move |host, kind, args| {
            if kind == "timer" {
                if change == "append" {
                    let mut d = host.doc.borrow_mut();
                    let body = d.find_tag("body").unwrap();
                    let el = d.create_element("p");
                    d.append(body, el);
                } else {
                    host.in_flight.set(host.in_flight.get() + 1);
                }
            }
            // The request finishes soon after, as a real one would.
            if kind == "frame" && change == "fetch" {
                host.in_flight.set(host.in_flight.get().saturating_sub(1));
            }
            inner(host, kind, args)
        }));
        let t = Instant::now();
        let rep = report(&mut r, U, WaitUntil::Settled, 400);
        let ms = t.elapsed().as_millis();
        assert!(!rep.settled, "an interval that keeps changing the page ({change}) is never settled");
        assert!((380..1_500).contains(&ms), "took {ms} ms");
        assert!(r.log_of(&["timer"]).len() > 5, "the interval kept firing");
    }
}

// GitHub, Dec 26, 2026: the page went quiet, its picture took 100 ms to prepare, and by then a timer
// had come within the settle window, so 1 load in 4 was reported as not settled.
#[test] fn a_timer_that_comes_near_while_the_picture_is_prepared_does_not_unsettle_the_report() {
    let mut r = rig(vec![(U, html("<body>hi</body>"))]);
    r.page.slow_picture = std::time::Duration::from_millis(250);
    let mut inner = r.page.fake_js.take().unwrap();
    r.page.fake_js = Some(Box::new(move |host, kind, args| {
        if kind == "lifecycle" && matches!(args.first(), Some(Value::Str(s)) if s == "load") {
            let due_ms = host.now_ms() + SETTLE_WINDOW_MS + 200.0;
            host.timers.borrow_mut().push(anvil_webapi::Timer { id: 9_001, due_ms, repeat_ms: None });
        }
        inner(host, kind, args)
    }));
    let rep = report(&mut r, U, WaitUntil::Settled, 10_000);
    assert!(rep.settled, "{rep:?}");
}

#[test] fn far_timers_do_not_block_settling_but_near_ones_run_first() {
    let mut r = rig(vec![(U, html("<body><script>timeout:10000</script><script>timeout:50</script></body>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 5_000);
    assert!(rep.settled && rep.elapsed_ms < 2_000);
    assert_eq!(r.log_of(&["timer"]), ["timer 1001"], "the 50 ms timer ran, the 10 s one did not");
}

#[test] fn hanging_subresource_and_hanging_script_fetch_report_unsettled() {
    let mut r = rig(vec![
        (U, html("<head><link rel=stylesheet href=/slow.css></head><body>x</body>")),
        ("https://site.test/slow.css", Reply::Hang),
    ]);
    let t = Instant::now();
    let rep = report(&mut r, U, WaitUntil::Settled, 300);
    assert!(!rep.settled && t.elapsed().as_millis() < 1_500);
    assert!(r.log_of(&["load"]).is_empty(), "load waits for the stylesheet");
    assert_eq!(r.log_of(&["DOMContentLoaded"]).len(), 1, "DOMContentLoaded does not");

    let mut r = rig(vec![(U, html("<body><script>fetch</script></body>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 300);
    assert!(!rep.settled, "a script fetch still in flight keeps it unsettled");
    assert_eq!(r.log_of(&["load"]), ["load"]);
}

#[test] fn wait_until_dom_content_loaded_returns_before_load() {
    let mut r = rig(vec![(U, html("<body><img src=/big.png></body>")), ("https://site.test/big.png", delay(400, ok("image/png", "x")))]);
    let rep = report(&mut r, U, WaitUntil::DomContentLoaded, 5_000);
    assert!(rep.elapsed_ms < 300 && !rep.settled);
    assert!(r.log_of(&["load"]).is_empty());
    assert!(r.page.pump(3_000).unwrap(), "settles once the picture arrives");
    assert_eq!(r.log_of(&["load"]), ["load"]);
}

#[test] fn scripts_run_in_standard_order() {
    let mut r = rig(vec![
        (U, html(concat!(
            "<html><head>",
            "<script src=/slow.js></script>",
            "<script>inline-b</script>",
            "<script src=/d1.js defer></script>",
            "<script type=module>module-e</script>",
            "<script src=/async.js async></script>",
            "<script type=application/ld+json>{\"not\":\"run\"}</script>",
            "</head><body><script src=/d2.js defer></script><script>inline-c</script></body></html>"))),
        ("https://site.test/slow.js", delay(150, ok("text/javascript", "slow-a"))),
        ("https://site.test/d1.js", ok("text/javascript", "defer-1")),
        ("https://site.test/d2.js", delay(80, ok("text/javascript", "defer-2"))),
        ("https://site.test/async.js", ok("text/javascript", "async-x")),
    ]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let order: Vec<_> = r.log_of(&["classic", "module", "interactive", "DOMContentLoaded", "load"]).into_iter().filter(|l| !l.contains("async-x")).collect();
    assert_eq!(order, ["classic slow-a", "classic inline-b", "classic inline-c", "interactive", "classic defer-1", "module module-e", "classic defer-2", "DOMContentLoaded", "load"]);
    let all = r.take_log();
    let a = all.iter().position(|l| l == "classic async-x").expect("async ran");
    assert!(a < all.iter().position(|l| l == "load").unwrap(), "load waits for async scripts");
}

#[test] fn blocking_scripts_see_only_the_document_above_them() {
    let mut r = rig(vec![(U, html("<html><head><script>has:footer</script></head><body><main></main><script>has:main</script><footer></footer><script src=/d.js defer></script></body></html>")),
        ("https://site.test/d.js", ok("text/javascript", "has:footer"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    assert_eq!(r.log_of(&["has"]), ["has footer=false", "has main=true", "has footer=true"]);
    let d = r.page.host.doc.borrow();
    assert!(d.find_tag("footer").is_some(), "the whole tree is back after parsing");
}

#[test] fn blocking_script_waits_for_earlier_stylesheets() {
    let mut r = rig(vec![(U, html("<head><link rel=stylesheet href=/a.css><script>after-css</script></head>")),
        ("https://site.test/a.css", delay(150, ok("text/css", "p{}")))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let log = r.take_log();
    let fetched_at = log.iter().position(|l| l.starts_with("resource")).expect("sheet load event");
    assert!(log.iter().position(|l| l == "classic after-css").unwrap() > fetched_at, "{log:?}");
}

#[test] fn failed_scripts_fire_error_and_are_reported() {
    let mut r = rig(vec![(U, html("<body><script src=/gone.js></script><script>throw</script><script>ok</script></body>"))]);
    let rep = report(&mut r, U, WaitUntil::Load, 5_000);
    assert!(rep.failed_requests.iter().any(|f| f.contains("gone.js") && f.contains("404")), "{:?}", rep.failed_requests);
    assert!(rep.script_errors.iter().any(|e| e.contains("thrown")));
    assert!(r.log_of(&["resource"]).iter().any(|l| l.ends_with("error")));
    assert!(r.log_of(&["classic"]).contains(&"classic ok".to_string()), "later scripts still run");
}

#[test] fn dynamic_scripts_and_images_are_found_and_loaded() {
    let mut r = rig(vec![(U, html("<body><script>append:script src=/late.js</script></body>")), ("https://site.test/late.js", ok("text/javascript", "late"))]);
    report(&mut r, U, WaitUntil::Settled, 5_000);
    assert!(r.log_of(&["classic"]).contains(&"classic late".to_string()));
    r.fetcher.routes.lock().unwrap().insert("https://site.test/p.png".into(), ok("image/png", "notreally"));
    r.page.js("@classic", &[Value::Str(String::new()), Value::Str("append:img src=/p.png".into())]);
    r.page.pump(2_000).unwrap();
    assert!(r.fetcher.urls().iter().any(|u| u.ends_with("/p.png")), "{:?}", r.fetcher.urls());
}

#[test] fn script_navigation_and_meta_refresh_are_followed() {
    let mut r = rig(vec![(U, html("<body><script>nav:/two</script></body>")),
        ("https://site.test/two", html("<head><meta http-equiv=Refresh content=\"0; url=/three\"></head>")),
        ("https://site.test/three", html("<title>three</title>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 5_000);
    assert_eq!((rep.url.as_str(), r.page.title().as_str(), rep.settled), ("https://site.test/three", "three", true));
    assert!(r.log_of(&["beforeunload"]).len() >= 2);
}

#[test] fn navigation_loops_stop() {
    let mut r = rig(vec![(U, html("<head><meta http-equiv=refresh content=0></head>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 5_000);
    assert!(rep.script_errors.iter().any(|e| e.contains("navigations")), "{:?}", rep.script_errors);
    assert!(r.fetcher.urls().len() <= MAX_NAVIGATIONS as usize + 2);
}

#[test] fn fragment_navigation_does_not_reload() {
    let mut r = rig(vec![(U, html("<body><h2 id=s>x</h2></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let n = r.fetcher.urls().len();
    let rep = report(&mut r, "#s", WaitUntil::Load, 5_000);
    assert_eq!((rep.url.as_str(), r.fetcher.urls().len()), ("https://site.test/#s", n));
    assert!(r.log_of(&["event hashchange"]).len() == 1);
}

#[test] fn data_and_blank_urls_load_without_the_network() {
    let mut r = rig(vec![]);
    let rep = report(&mut r, "data:text/html,%3Ctitle%3Ed%3C/title%3E", WaitUntil::Load, 2_000);
    assert_eq!((rep.status, r.page.title().as_str()), (200, "d"));
    report(&mut r, "about:blank", WaitUntil::Load, 2_000);
    assert!(r.fetcher.urls().is_empty());
}

#[test] fn set_content_uses_the_base_url() {
    let mut r = rig(vec![("https://base.test/x.js", ok("text/javascript", "from-base"))]);
    let rep = r.page.set_content("<script src=x.js></script>", "https://base.test/dir").unwrap();
    assert_eq!(rep.url, "https://base.test/dir");
    assert!(r.log_of(&["classic"]).contains(&"classic from-base".to_string()));
}

#[test] fn pending_mutations_keep_it_unsettled_until_delivered() {
    let mut r = rig(vec![(U, html("<body><script>mutate</script></body>"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 2_000);
    assert!(rep.settled);
    assert!(r.log_of(&["mutations"]).len() == 1);
}

#[test] fn form_get_and_post_submissions() {
    let page = "<body><form action=/s id=f><input name=q value=a><input type=checkbox name=c checked><button name=go value=1>Go</button></form>\
                <form method=post action=/p id=g><input name=t></form></body>";
    let mut r = rig(vec![(U, html(page)), ("https://site.test/s", html("s")), ("https://site.test/p", html("p"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    r.page.activate(r.node("button", 0)).unwrap();
    assert_eq!(r.page.url(), "https://site.test/s?q=a&c=on&go=1");
    assert!(r.log_of(&["event submit"]).len() == 1);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let t = r.node("input", 2);
    r.page.focus(Some(t)).unwrap();
    r.page.type_text("hi there").unwrap();
    r.page.press("Enter").unwrap();
    let last = r.fetcher.log.lock().unwrap().last().cloned().unwrap();
    assert_eq!((last.method.as_str(), last.url.as_str(), last.body.as_deref()), ("POST", "https://site.test/p", Some(&b"t=hi+there"[..])));
    assert!(last.headers.iter().any(|(k, v)| k == "Content-Type" && v == "application/x-www-form-urlencoded"));
}

#[test] fn cancelled_submit_and_required_fields_stop_navigation() {
    let mut r = rig(vec![(U, html("<body><form action=/s><input name=q required><button>Go</button></form></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    r.page.activate(r.node("button", 0)).unwrap();
    assert_eq!(r.page.url(), U, "required field is empty");
    assert!(r.page.last_report().console.iter().any(|m| m.text.contains("required")));
    let q = r.node("input", 0);
    r.page.host.form_values.borrow_mut().insert(q, "x".into());
    let form = r.node("form", 0);
    r.cancel.borrow_mut().insert(format!("event submit {}", form.0));
    r.page.submit(form).unwrap();
    assert_eq!(r.page.url(), U, "submit was cancelled");
}

#[test] fn checkbox_radio_label_and_select_default_actions() {
    let page = "<body><input type=checkbox id=c><label id=l for=c>check</label>\
                <input type=radio name=r id=r1 checked><input type=radio name=r id=r2>\
                <select id=s><option>One</option><option value=2>Two</option></select>\
                <details id=d><summary id=su>more</summary></details><a id=a href=/next>n</a></body>";
    let mut r = rig(vec![(U, html(page)), ("https://site.test/next", html("next"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let c = r.by_id("c");
    r.page.activate(r.by_id("l")).unwrap();
    assert!(r.page.host.doc.borrow().is_checked(c), "label click toggles its checkbox");
    assert!(r.log_of(&["event change"]).iter().any(|l| l.ends_with(&c.0.to_string())));
    r.cancel.borrow_mut().insert(format!("mouse click {}", c.0));
    r.page.activate(c).unwrap();
    assert!(r.page.host.doc.borrow().is_checked(c), "a cancelled click puts the checkbox back");
    let (r1, r2) = (r.by_id("r1"), r.by_id("r2"));
    r.page.activate(r2).unwrap();
    { let d = r.page.host.doc.borrow(); assert!(d.is_checked(r2) && !d.is_checked(r1)); }
    let s = r.by_id("s");
    r.page.select_option(s, "Two").unwrap();
    assert_eq!(r.page.host.form_values.borrow().get(&s).map(String::as_str), Some("2"));
    assert!(r.page.select_option(s, "Nope").is_err());
    r.page.activate(r.by_id("su")).unwrap();
    assert!(r.page.host.doc.borrow().attr(r.by_id("d"), "open").is_some());
    r.page.activate(r.by_id("a")).unwrap();
    assert_eq!(r.page.url(), "https://site.test/next");
    assert_eq!(r.page.last_report().url, "https://site.test/next");
}

#[test] fn typing_keys_maxlength_and_cancelled_input() {
    let mut r = rig(vec![(U, html("<body><input id=i maxlength=4><textarea id=t></textarea><div id=e contenteditable>ab</div></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    assert_eq!(r.page.type_text("x").unwrap_err().kind, ErrorKind::NotFound, "nothing focused");
    let i = r.by_id("i");
    r.page.focus(Some(i)).unwrap();
    r.take_log();
    r.page.type_text("abcdef").unwrap();
    assert_eq!(r.page.host.form_values.borrow()[&i], "abcd");
    assert_eq!(r.log_of(&["key keydown"]).len(), 6);
    assert!(r.log_of(&["input"])[0].contains("a insertText"));
    r.page.press("Backspace").unwrap();
    assert_eq!(r.page.host.form_values.borrow()[&i], "abc");
    r.cancel.borrow_mut().insert(format!("input {} z insertText", i.0));
    r.page.type_text("z").unwrap();
    assert_eq!(r.page.host.form_values.borrow()[&i], "abc", "cancelled input is undone");
    r.cancel.borrow_mut().insert("key keydown q 0".into());
    r.page.type_text("q").unwrap();
    assert_eq!(r.page.host.form_values.borrow()[&i], "abc", "cancelled keydown inserts nothing");
    let t = r.by_id("t");
    r.page.focus(Some(t)).unwrap();
    assert!(r.log_of(&["event change"]).iter().any(|l| l.ends_with(&i.0.to_string())), "change fires on blur");
    r.page.type_text("a\nb").unwrap();
    assert_eq!(r.page.host.form_values.borrow()[&t], "a\nb");
    let e = r.by_id("e");
    r.page.focus(Some(e)).unwrap();
    r.page.type_text("c").unwrap();
    r.page.press("Backspace").unwrap();
    r.page.press("Backspace").unwrap();
    assert_eq!(r.page.host.doc.borrow().text_content(e), "a");
    assert!(r.page.press("Control+Shift+NoSuchKey").is_err());
    r.page.press("Control+a").unwrap();
    assert_eq!(r.page.host.doc.borrow().text_content(e), "a", "shortcuts insert nothing");
}

#[test] fn tab_follows_tabindex_order() {
    let mut r = rig(vec![(U, html("<body><a id=a href=#>a</a><input id=h type=hidden><button id=b>b</button><div id=t2 tabindex=2>t</div><input id=x disabled><span id=t1 tabindex=1>s</span><div id=n tabindex=-1></div></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let mut seen = vec![];
    for _ in 0..5 { r.page.press("Tab").unwrap(); seen.push(r.page.host.focused.get().unwrap()) }
    assert_eq!(seen, [r.by_id("t1"), r.by_id("t2"), r.by_id("a"), r.by_id("b"), r.by_id("t1")]);
    r.page.press("Shift+Tab").unwrap();
    assert_eq!(r.page.host.focused.get(), Some(r.by_id("b")));
}

#[test] fn storage_survives_navigation_within_an_origin() {
    let mut r = rig(vec![(U, html("a")), ("https://site.test/b", html("b")), ("https://other.test/", html("o"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    r.page.host.local_storage.borrow_mut().insert("k".into(), "v".into());
    report(&mut r, "https://other.test/", WaitUntil::Load, 5_000);
    assert!(r.page.host.local_storage.borrow().is_empty());
    report(&mut r, "https://site.test/b", WaitUntil::Load, 5_000);
    assert_eq!(r.page.host.local_storage.borrow().get("k").map(String::as_str), Some("v"));
}

#[test] fn style_and_layout_recompute_only_when_inputs_change() {
    let mut r = rig(vec![(U, html("<body><p id=p>x</p></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let p = r.by_id("p");
    r.page.update_render().unwrap();
    let base = r.page.layout_count();
    assert!(!r.page.update_render().unwrap());
    r.page.bounds(p).unwrap();
    r.page.title();
    assert_eq!(r.page.layout_count(), base, "nothing changed");
    r.page.host.doc.borrow_mut().set_attr(p, "class", "y");
    r.page.bounds(p).unwrap();
    assert_eq!(r.page.layout_count(), base, "no rule names the class, so no box can move");
    r.page.host.doc.borrow_mut().set_attr(p, "style", "width: 50px");
    assert_eq!(r.page.bounds(p).unwrap().map(|b| b.w), Some(50.0));
    assert_eq!(r.page.layout_count(), base + 1, "document changed");
    r.page.set_viewport(Viewport { width: 500.0, height: 400.0, scale: 2.0 }).unwrap();
    r.page.update_render().unwrap();
    assert_eq!(r.page.layout_count(), base + 2, "viewport changed");
    r.page.focus(Some(p)).unwrap();
    r.page.update_render().unwrap();
    assert_eq!(r.page.layout_count(), base + 3, "focus changed");
    r.page.render.borrow_mut().images_version += 1;
    r.page.update_render().unwrap();
    assert_eq!(r.page.layout_count(), base + 4, "images changed");
    assert!(r.page.set_viewport(Viewport { width: f32::NAN, height: 1.0, scale: 1.0 }).is_err());
    assert!(r.log_of(&["resize"]).len() == 1);
}

#[test] fn geometry_is_installed_and_answers_without_panicking() {
    let mut r = rig(vec![(U, html("<body><p id=p>x</p></body>"))]);
    report(&mut r, U, WaitUntil::Load, 5_000);
    let g = r.page.host.geometry.borrow().clone().expect("geometry installed");
    let before = r.page.layout_count();
    let size = g.page_size();
    assert!(size.w >= 1280.0 && size.h >= 720.0, "page is at least the viewport: {size:?}");
    let _held = r.page.host.doc.borrow_mut();
    assert_eq!(g.bounds(NodeId(1)), None, "a busy document gives None, not a panic");
    drop(_held);
    assert!(r.page.layout_count() >= before);
}

#[test] fn stylesheets_feed_the_engine_and_images_get_requested() {
    let mut r = rig(vec![(U, html("<head><link rel=stylesheet href=a.css><link rel=\"alternate stylesheet\" href=alt.css><style>p{}</style></head><body><img src=i.png srcset=\"i2.png 2x\"></body>")),
        ("https://site.test/a.css", ok("text/css", "body{}")), ("https://site.test/i.png", ok("image/png", "x"))]);
    let rep = report(&mut r, U, WaitUntil::Settled, 5_000);
    let urls = r.fetcher.urls();
    assert!(urls.contains(&"GET https://site.test/a.css".into()) && !urls.iter().any(|u| u.contains("alt.css")));
    assert!(urls.contains(&"GET https://site.test/i.png".into()));
    r.page.update_render().unwrap();
    assert!(r.page.render.borrow().sheet_bodies.contains_key("https://site.test/a.css"));
    assert!(r.page.render.borrow().sheet_builds >= 1);
    assert!(rep.failed_requests.iter().any(|f| f.contains("i.png")), "the image decoder is a stub or rejects junk: {:?}", rep.failed_requests);
    let mut off = rig(vec![(U, html("<body><img src=i.png></body>"))]);
    off.page.config.images = false;
    report(&mut off, U, WaitUntil::Load, 2_000);
    assert_eq!(off.fetcher.urls().len(), 1, "images off fetches no pictures");
}

#[test] fn hostile_documents_do_not_hang() {
    let deep = format!("<body><script>x</script>{}{}</body>", "<div>".repeat(5_000), "</div>".repeat(5_000));
    let many = format!("<body>{}</body>", (0..6000).map(|i| format!("<img src=/i{i}.png>")).collect::<String>());
    let mut r = rig(vec![(U, html(&deep)), ("https://site.test/many", html(&many))]);
    let t = Instant::now();
    report(&mut r, U, WaitUntil::Load, 10_000);
    assert!(t.elapsed().as_secs() < 8, "deep tree took {:?}", t.elapsed());
    let rep = report(&mut r, "https://site.test/many", WaitUntil::Load, 10_000);
    assert!(rep.failed_requests.iter().any(|f| f.contains("too many requests")));
}

#[test] fn eval_goes_through_the_engine() {
    let mut r = rig(vec![(U, html("x"))]);
    report(&mut r, U, WaitUntil::Load, 2_000);
    r.page.eval("1 + 1").unwrap();
    assert_eq!(r.log_of(&["eval"]), ["eval 1 + 1"]);
}

#[test] fn read_goes_through_extract() {
    let mut r = rig(vec![(U, html("<body><table><tr><td>a</td></tr></table><a href=/x>x</a></body>"))]);
    report(&mut r, U, WaitUntil::Load, 2_000);
    let links = r.page.read(Reading::Links, false).unwrap();
    assert!(links.contains("https://site.test/x"), "{links}");
    assert!(r.page.read(Reading::Tables, false).unwrap().contains('a'));
}

// ---- needs the real parser, engine, styles, layout, paint ----

#[test]
fn short_polls_do_not_abort_or_repeat_a_form_redirect() {
    let mut r = rig(vec![
        (U, html("first")),
        ("https://site.test/send", delay(55, redirect(303, "/result"))),
        ("https://site.test/result", delay(25, html("<title>saved</title>"))),
    ]);
    report(&mut r, U, WaitUntil::Load, 2_000);
    let mut req = Request::get("https://site.test/send", ResourceKind::Document);
    req.method = "POST".into();
    req.body = Some(b"item=1".to_vec());
    r.page.pending_nav = Some(req);
    assert!(!r.page.pump(1).unwrap());
    assert_eq!(r.page.url(), U);
    assert!(r.page.pump(2000).unwrap());
    assert_eq!(r.page.title(), "saved");
    assert_eq!(r.fetcher.urls(), ["GET https://site.test/", "POST https://site.test/send", "GET https://site.test/result"]);
}

#[test]
fn explicit_navigation_supersedes_an_in_flight_redirect() {
    let mut r = rig(vec![(U, html("first")), ("https://site.test/slow", Reply::Hang),
        ("https://site.test/new", html("<title>new</title>"))]);
    report(&mut r, U, WaitUntil::Load, 2_000);
    *r.page.host.navigate_to.borrow_mut() = Some("/slow".into());
    assert!(!r.page.pump(1).unwrap());
    assert!(r.page.loading_document.is_some());
    report(&mut r, "https://site.test/new", WaitUntil::Settled, 2_000);
    assert!(r.page.loading_document.is_none());
    assert_eq!(r.page.title(), "new");
}

#[test]
fn html_without_observers_defers_layout_until_geometry_is_read() {
    let (mut page, _) = real(vec![(U, html("<div id='p' style='width:123px'>proof</div>"))]);
    page.config.images = false;
    page.goto(U, WaitUntil::Settled, 5000).unwrap();
    page.last_frame = -100.;
    page.last_layout = None;
    page.step(Duration::ZERO, Instant::now() + Duration::from_secs(1));
    assert!(page.html().contains("proof"));
    assert_eq!(page.layout_count(), 0);
    let width = page.eval("document.getElementById('p').getBoundingClientRect().width").unwrap();
    assert_eq!(width.as_num(), Some(123.));
    assert_eq!(page.layout_count(), 1);
}

#[test]
fn html_with_an_observer_still_delivers_layout() {
    let (mut page, _) = real(vec![(U, html("<div id='p' style='width:120px'>observed</div>"))]);
    page.config.images = false;
    page.goto(U, WaitUntil::Settled, 5000).unwrap();
    page.eval("globalThis.seenWidth=0; new ResizeObserver(es=>{seenWidth=es[0].contentRect.width}).observe(document.getElementById('p')); void 0").unwrap();
    page.last_frame = -100.;
    page.last_layout = None;
    page.step(Duration::ZERO, Instant::now() + Duration::from_secs(1));
    assert_eq!(page.eval("seenWidth").unwrap().as_num(), Some(120.));
}

#[test]
fn live_read_keeps_external_css_and_base_url_without_forcing_layout() {
    let routes = vec![
        (U, html("<base href='/assets/'><link rel='stylesheet' href='site.css'><p class='hidden'>secret</p><a href='cat'>visible</a><script>document.querySelector('a').textContent='edited'</script>")),
        ("https://site.test/assets/site.css", ok("text/css", ".hidden{display:none}")),
    ];
    let (_, fetcher) = real(routes);
    let mut page = Page::for_navigation(PageConfig { view: Viewport::default(), fetcher, images: false, scripts: true }).unwrap();
    assert!(page.rt.is_none());
    page.goto(U, WaitUntil::Settled, 5000).unwrap();
    let text = page.read(Reading::Text, false).unwrap();
    assert!(text.contains("edited") && !text.contains("secret"), "{text}");
    assert!(page.read(Reading::Links, false).unwrap().contains("https://site.test/assets/cat"));
    assert_eq!(page.layout_count(), 0);
    let node = page.query("a").unwrap()[0];
    assert!(page.bounds(node).unwrap().is_some());
}

fn real(routes: Vec<(&str, Reply)>) -> (Page, std::sync::Arc<FakeFetcher>) {
    let f = std::sync::Arc::new(FakeFetcher::default());
    for (u, r) in routes { f.routes.lock().unwrap().insert(u.into(), r); }
    (Page::new(PageConfig { view: Viewport::default(), fetcher: f.clone(), scripts: true, images: true }).unwrap(), f)
}

#[test]
fn real_scripts_change_the_title_and_eval_awaits() {
    let (mut p, _) = real(vec![(U, html("<title>a</title><script>document.title = 'b'; setTimeout(() => document.title += 'c', 20)</script>"))]);
    let rep = p.goto(U, WaitUntil::Settled, 5_000).unwrap();
    assert!(rep.settled && rep.script_errors.is_empty(), "{rep:?}");
    assert_eq!(p.title(), "bc");
    assert_eq!(p.eval("new Promise(r => setTimeout(() => r(41 + 1), 30))").unwrap(), Value::Num(42.0));
    assert_eq!(p.eval("const z = 2; z * 3").unwrap(), Value::Num(6.0));
    assert_eq!(p.eval("document.readyState").unwrap(), Value::Str("complete".into()));
}

#[test]
fn real_click_hits_a_button_and_screenshots_are_png() {
    let (mut p, _) = real(vec![(U, html("<style>button{position:absolute;left:10px;top:10px;width:100px;height:40px}</style><button onclick=\"this.textContent='done'\">go</button>"))]);
    p.goto(U, WaitUntil::Load, 5_000).unwrap();
    p.click(Point { x: 50.0, y: 30.0 }).unwrap();
    assert_eq!(p.eval("document.querySelector('button').textContent").unwrap(), Value::Str("done".into()));
    let png = p.screenshot_png(false).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    let b = p.query("button").unwrap()[0];
    let r = p.bounds(b).unwrap().unwrap();
    assert_eq!((r.x, r.y, r.w, r.h), (10.0, 10.0, 100.0, 40.0));
}

#[test]
fn real_readystate_events_fire_in_order() {
    let (mut p, _) = real(vec![(U, html("<script>window.log=[];document.addEventListener('readystatechange',()=>log.push(document.readyState));document.addEventListener('DOMContentLoaded',()=>log.push('dcl'));addEventListener('load',()=>log.push('load'))</script>"))]);
    p.goto(U, WaitUntil::Load, 5_000).unwrap();
    assert_eq!(p.eval("log.join()").unwrap(), Value::Str("interactive,dcl,complete,load".into()));
}

#[test] fn real_engine_evaluates_statements_promises_and_errors() {
    let (mut p, _) = real(vec![]);
    p.set_content("", "https://x.test/").unwrap();
    assert_eq!(p.eval("const z = 2; z * 3").unwrap(), Value::Num(6.0));
    assert_eq!(p.eval("new Promise(r => r(5))").unwrap(), Value::Num(5.0));
    assert_eq!(p.eval("await Promise.resolve(7)").unwrap(), Value::Num(7.0));
    let e = p.eval("throw new Error('boom')").unwrap_err();
    assert!(e.kind == ErrorKind::Script && e.message.contains("boom"), "{e:?}");
    p.set_eval_timeout(300);
    let t = Instant::now();
    assert_eq!(p.eval("new Promise(() => {})").unwrap_err().kind, ErrorKind::Timeout);
    assert!(t.elapsed().as_millis() < 2_000);
}

// ---- forms, scripts and scrolling on the real engine ----

fn real_page(body: &str) -> Page {
    let (mut p, _) = real(vec![(U, html(body))]);
    let rep = p.goto(U, WaitUntil::Load, 5_000).unwrap();
    assert!(rep.script_errors.is_empty(), "{:?}", rep.script_errors);
    p
}
fn js_str(p: &mut Page, src: &str) -> String {
    match p.eval(src).unwrap() { Value::Str(s) => s, v => panic!("{src}: {v:?}") }
}
fn by_id(p: &Page, id: &str) -> NodeId { p.query(&format!("#{id}")).unwrap()[0] }

#[test] fn real_inner_html_scripts_do_not_run_but_created_ones_do() {
    let mut p = real_page("<div id=d></div><script>window.log = [String(document.currentScript && document.currentScript.id === '' )];\
        document.getElementById('d').innerHTML = '<script>log.push(\"inner\")<\\/script>';\
        document.getElementById('d').insertAdjacentHTML('beforeend', '<script>log.push(\"adjacent\")<\\/script>');\
        const s = document.createElement('script'); s.textContent = 'log.push(\"created\", String(document.currentScript === s2))'; window.s2 = s; document.body.appendChild(s);</script>");
    p.pump(500).unwrap();
    assert_eq!(js_str(&mut p, "log.join()"), "true,created,true");
    assert_eq!(js_str(&mut p, "String(document.currentScript)"), "null", "no script runs now");
}

#[test] fn real_document_write_while_loading_goes_after_the_script() {
    let mut p = real_page("<p id=a>a</p><div><script>document.write('<p id=w>w</p>'); document.write('<p id=v>v</p>')</script><p id=b>b</p></div><p id=c>c</p>");
    assert_eq!(js_str(&mut p, "Array.from(document.querySelectorAll('p'), e => e.id + ':' + e.parentNode.localName).join()"), "a:body,w:div,v:div,b:div,c:body");
}

#[test] fn real_user_submit_checks_types_and_lengths_and_names_the_submitter() {
    let page = "<form id=f><input id=n name=n required minlength=2><input id=e name=e type=email><button id=go name=go>Go</button></form>\
                <script>window.log = []; const f = document.getElementById('f');\
                f.addEventListener('invalid', e => log.push('invalid:' + e.target.name), true);\
                f.addEventListener('submit', e => { e.preventDefault(); log.push('submit:' + (e.submitter && e.submitter.id) + ':' + e.isTrusted) });</script>";
    let mut p = real_page(page);
    let (n, e, go) = (by_id(&p, "n"), by_id(&p, "e"), by_id(&p, "go"));
    p.focus(Some(n)).unwrap();
    p.type_text("A").unwrap();
    p.focus(Some(e)).unwrap();
    p.type_text("not-an-email").unwrap();
    p.activate(go).unwrap();
    assert_eq!(js_str(&mut p, "log.join()"), "invalid:n,invalid:e");
    assert_eq!(js_str(&mut p, "String(document.getElementById('f').checkValidity())"), "false");
    assert_eq!(p.host().focused.get(), Some(n), "the first bad field gets focus");
    p.eval("log.length = 0; document.getElementById('n').value = 'Ada'; document.getElementById('e').value = 'a@b.test'").unwrap();
    p.activate(go).unwrap();
    assert_eq!(js_str(&mut p, "log.join()"), "submit:go:true");
    assert_eq!(p.url(), U, "the cancelled submit does not navigate");
}

#[test] fn real_reset_puts_back_selects_radios_and_text() {
    let page = "<form id=f><input id=t value=d><select id=s><option>a</option><option value=b>B</option></select>\
                <input type=radio name=r id=r1 checked><input type=radio name=r id=r2><input type=checkbox id=c><button id=x type=reset>x</button></form>";
    let mut p = real_page(page);
    let (t, s) = (by_id(&p, "t"), by_id(&p, "s"));
    p.focus(Some(t)).unwrap();
    p.type_text("zz").unwrap();
    p.select_option(s, "B").unwrap();
    assert_eq!(js_str(&mut p, "document.getElementById('s').value"), "b");
    assert!(p.host().doc.borrow().attr(p.query("option[value=b]").unwrap()[0], "selected").is_none(), "picking is not a default");
    p.eval("document.getElementById('s').options[1].selected = true; document.getElementById('r2').click(); document.getElementById('c').click()").unwrap();
    p.activate(by_id(&p, "x")).unwrap();
    assert_eq!(js_str(&mut p, "['t','s'].map(i => document.getElementById(i).value).concat(['r1','r2','c'].map(i => document.getElementById(i).checked)).join()"), "d,a,true,false,false");
    assert_eq!(p.host().form_values.borrow().get(&s), Some(&"a".to_string()), "the page's copy follows the scripts");
}

#[test] fn real_caret_keys_edit_in_the_middle() {
    let mut p = real_page("<input id=a value=x><input id=i><script>window.sel = () => { const i = document.getElementById('i'); return i.value + '|' + i.selectionStart + '-' + i.selectionEnd }</script>");
    let i = by_id(&p, "i");
    p.focus(Some(i)).unwrap();
    p.type_text("hello").unwrap();
    p.press("ArrowLeft").unwrap();
    p.press("ArrowLeft").unwrap();
    p.type_text("X").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "helXlo|4-4");
    p.press("Home").unwrap();
    p.press("Delete").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "elXlo|0-0");
    p.press("Shift+End").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "elXlo|0-5");
    p.press("ArrowRight").unwrap();
    p.press("Shift+ArrowLeft").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "elXlo|4-5");
    p.press("Control+a").unwrap();
    p.type_text("new").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "new|3-3");
    p.focus(Some(by_id(&p, "a"))).unwrap();
    p.press("Tab").unwrap();
    assert_eq!(p.host().focused.get(), Some(i));
    assert_eq!(js_str(&mut p, "sel()"), "new|0-3", "tabbing in selects the text");
    p.type_text("Z").unwrap();
    assert_eq!(js_str(&mut p, "sel()"), "Z|1-1");
}

#[test] fn real_script_scrolling_fires_scroll_and_intersection_once() {
    let page = "<div style='height:3000px'></div><div id=t style='height:10px'></div>\
                <script>window.log = []; addEventListener('scroll', () => log.push('scroll:' + (scrollY > 2000 ? 'far' : scrollY)));\
                new IntersectionObserver(es => es.forEach(e => log.push('io:' + e.isIntersecting))).observe(document.getElementById('t'));</script>";
    let mut p = real_page(page);
    assert_eq!(js_str(&mut p, "new Promise(r => setTimeout(r, 50)).then(() => log.join())"), "io:false");
    assert_eq!(js_str(&mut p, "scrollTo(0, 5000); new Promise(r => setTimeout(r, 60)).then(() => log.slice().sort().join())"), "io:false,io:true,scroll:far");
    p.scroll_to(Point { x: 0.0, y: 0.0 }).unwrap();
    assert_eq!(js_str(&mut p, "new Promise(r => setTimeout(r, 60)).then(() => log.slice(3).sort().join())"), "io:false,scroll:0", "a page scroll is reported once, not again at the next frame");
}

#[test] fn real_hover_enters_and_leaves_each_element_once() {
    let mut p = real_page("<style>div{position:absolute;width:100px;height:100px}</style>\
        <div id=a style='left:0;top:0'><div id=a1 style='left:10px;top:10px;width:20px;height:20px'></div></div><div id=b style='left:200px;top:0'></div>\
        <script>window.log = []; for (const id of ['a', 'a1', 'b']) for (const t of ['mouseenter', 'mouseleave', 'mouseover'])\
        document.getElementById(id).addEventListener(t, e => log.push(t.slice(5) + ':' + id + (e.target.id === id ? '' : '<' + e.target.id)))</script>");
    p.hover(Point { x: 50.0, y: 50.0 }).unwrap();
    assert_eq!(js_str(&mut p, "log.splice(0).join()"), "over:a,enter:a");
    p.hover(Point { x: 15.0, y: 15.0 }).unwrap();
    assert_eq!(js_str(&mut p, "log.splice(0).join()"), "over:a1,over:a<a1,enter:a1", "entering a child does not enter the parent again");
    p.hover(Point { x: 16.0, y: 16.0 }).unwrap();
    assert_eq!(js_str(&mut p, "log.splice(0).join()"), "", "moving inside fires no over or enter");
    p.hover(Point { x: 250.0, y: 50.0 }).unwrap();
    assert_eq!(js_str(&mut p, "log.splice(0).join()"), "leave:a1,leave:a,over:b,enter:b");
    assert!(p.hover(Point { x: f32::NAN, y: 0.0 }).is_err());
}

#[test]
fn blank_frames_have_fresh_intrinsics_and_distinct_documents() {
    let mut p = real_page("<body><iframe></iframe><iframe></iframe><iframe sandbox></iframe></body>");
    let r = p.eval(r#"(() => {
        const [a,b,c] = document.querySelectorAll('iframe');
        const w = a.contentWindow;
        w.eval("Array.prototype.marker = 23; document.body.textContent = 'child'");
        return w === a.contentWindow && w !== b.contentWindow && w.Array !== Array &&
            w.Array.prototype.marker === 23 && [].marker === undefined &&
            b.contentWindow.Array.prototype.marker === undefined && w.parent === window &&
            a.contentDocument.defaultView === w && a.contentDocument.body.textContent === 'child' &&
            !document.body.textContent.includes('child') && c.contentWindow === null;
    })()"#).unwrap();
    assert!(matches!(r, Value::Bool(true)), "{r:?}");
}

#[test]
fn stylesheet_edits_are_live_without_rewriting_source() {
    let mut p = real_page("<style>div{width:42px}</style><div>Test</div>");
    let r = p.eval(r#"(() => {
        const el = document.querySelector('style'), sheet = el.sheet;
        const width = () => document.querySelector('div').getBoundingClientRect().width;
        if (sheet !== document.styleSheets[0] || sheet.cssRules.length !== 1 || width() !== 42) return false;
        sheet.insertRule("div { width: 91px; }", 1);
        if (width() !== 91 || el.textContent.includes('91px')) return false;
        sheet.deleteRule(1);
        if (width() !== 42) return false;
        el.textContent = "div{width:51px}";
        return width() === 51 && el.sheet.cssRules.length === 1;
    })()"#).unwrap();
    assert!(matches!(r, Value::Bool(true)), "{r:?}");
}

#[test]
fn sticky_header_tracks_scroll_without_incremental_drift() {
    let mut p = real_page("<style>body{margin:0}header{position:sticky;top:0;height:40px}main{height:2200px}</style><header id='top'>A</header><main>B</main>");
    let header = by_id(&p, "top");
    for y in [0., 120., 265., 0., 80.] {
        p.scroll_to(Point{x:0.,y}).unwrap();
        let box_ = p.bounds(header).unwrap().unwrap();
        assert!(box_.y.abs() < 0.1, "{y} {box_:?}");
    }
}

#[test]
fn screenshot_reflects_typed_values_and_masks_passwords() {
    let mut p = real_page("<input id='t'><input type=password id='p'>");
    let initial = p.screenshot_png(false).unwrap();
    p.eval("document.getElementById('t').value='edited'").unwrap();
    let edited = p.screenshot_png(false).unwrap();
    assert!(initial != edited);
    p.eval("document.getElementById('p').value='abcd'").unwrap();
    let a = p.screenshot_png(false).unwrap();
    assert!(a != edited);
    p.eval("document.getElementById('p').value='wwww'").unwrap();
    assert!(p.screenshot_png(false).unwrap() == a);
}

#[test]
fn body_load_runs_once_and_font_ready_tracks_initial_requests() {
    let body = r#"<style>@font-face{font-family:Example;src:url(/sample.woff)}</style>
    <body onload="document.fonts.ready.then(() => { document.title += 'ok' })">text</body>"#;
    let (mut p, fetcher) = real(vec![(U, html(body)), ("https://site.test/sample.woff", delay(60, Reply::Fail))]);
    let report = p.goto(U, WaitUntil::Load, 5000).unwrap();
    assert!(fetcher.urls().iter().any(|u| u.ends_with("sample.woff")));
    assert!(!report.failed_requests.is_empty());
    assert_eq!(p.title(), "ok");
    assert_eq!(js_str(&mut p, "document.fonts.status"), "loaded");
    p.config.scripts = false;
    p.goto(U, WaitUntil::Load, 5000).unwrap();
    assert_eq!(p.title(), "");
}
