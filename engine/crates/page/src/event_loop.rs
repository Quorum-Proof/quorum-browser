//! The event loop: resources, the document state machine, fetch answers, timers, mutation
//! records, frames and navigations, all under a hard deadline.
use crate::scripts::Mode;
use crate::{urls, Page, Phase, MAX_NAVIGATIONS, SETTLE_WINDOW_MS};
use anvil_types::*;
use anvil_webapi::HostEvent;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until { DomContentLoaded, Load, Settled }

const FRAME_MS: f64 = 16.0;
/// Timers run per step before other work gets a turn.
const TIMERS_PER_STEP: usize = 200;
/// Style and layout refresh at most this often, and only while an observer waits for them.
const LAYOUT_EVERY: Duration = Duration::from_millis(100);
/// A repeating timer that fired this many times in a row without changing the document,
/// starting a request, navigating or scrolling no longer keeps the page from settling.
const IDLE_ROUNDS: u8 = 3;
const MAX_SCREEN_PIXELS: f32 = 32.0e6;

impl Page {
    pub(crate) fn wait_for(&mut self, wait: WaitUntil, deadline: Instant) -> bool {
        let until = match wait { WaitUntil::DomContentLoaded => Until::DomContentLoaded, WaitUntil::Load => Until::Load, WaitUntil::Settled => Until::Settled };
        self.run_until(until, deadline)
    }
    fn reached(&self, until: Until) -> bool {
        match until { Until::DomContentLoaded => self.phase >= Phase::Loading, Until::Load => self.phase == Phase::Complete, Until::Settled => self.is_settled() }
    }
    /// Runs the loop until `until` holds (true) or the deadline passes (false).
    pub(crate) fn run_until(&mut self, until: Until, deadline: Instant) -> bool {
        self.module_deadline.set(deadline);
        let mut wait = Duration::ZERO;
        loop {
            let progressed = self.step(wait, deadline);
            if self.reached(until) && (until != Until::Settled || !self.fetch_what_the_picture_needs()) { return true }
            if Instant::now() >= deadline {
                if until == Until::Settled && std::env::var_os("ANVIL_PROFILE").is_some() {
                    eprintln!("[anvil-profile] not settled at the deadline: {}", self.unsettled_reasons());
                }
                return false
            }
            wait = if progressed { Duration::ZERO } else { self.idle_time(deadline) };
        }
    }
    fn idle_time(&self, deadline: Instant) -> Duration {
        let now = self.host.now_ms();
        let mut ms = 5.0f64;
        if let Some(t) = self.next_timer() { ms = ms.min((t - now).max(0.0)) }
        if self.rt.is_some() { ms = ms.min((self.last_frame + FRAME_MS - now).max(0.0)) }
        Duration::from_secs_f64(ms / 1000.0).min(deadline.saturating_duration_since(Instant::now()))
    }
    /// A page is pictured as it is when it settles, so before that its sheets, and when
    /// pictures are wanted its styles, are brought up to date: web fonts and backgrounds
    /// they ask for must arrive first. True if that started a request.
    fn fetch_what_the_picture_needs(&mut self) -> bool {
        #[cfg(test)] std::thread::sleep(self.slow_picture);
        {
            let host = self.host.clone();
            let Ok(doc) = host.doc.try_borrow() else { return false };
            self.render.borrow_mut().ensure_sheets(&doc, &host);
        }
        if self.config.images { let _ = self.update_render(); }
        let before = self.loader.pending();
        self.request_wants();
        self.loader.pending() > before || !self.ready_now.is_empty()
    }
    fn next_timer(&self) -> Option<f64> { self.host.timers.borrow().iter().map(|t| t.due_ms).reduce(f64::min) }

    /// One turn of the loop. True if something happened.
    pub(crate) fn step(&mut self, wait: Duration, deadline: Instant) -> bool {
        let mut p = self.process_resources(wait);
        p |= self.advance_document();
        p |= self.process_fetch_events();
        p |= self.run_timers(deadline);
        p |= self.deliver_mutations();
        self.frame();
        self.discover_dynamic();
        self.request_wants();
        p |= self.follow_navigation(deadline);
        self.drain_console();
        p
    }

    pub(crate) fn is_settled(&self) -> bool {
        let now = self.host.now_ms();
        self.phase == Phase::Complete
            && self.loader.pending() == 0
            && self.host.in_flight.get() == 0
            && self.host.mutations.borrow().is_empty()
            && self.loading_document.is_none()
            && self.pending_nav.is_none()
            && self.host.navigate_to.borrow().is_none()
            && self.scripts.iter().all(|s| s.done)
            && !self.host.timers.borrow().iter().any(|t| t.due_ms <= now + SETTLE_WINDOW_MS && !self.timer_is_idle(t))
            && !self.refresh_due.as_ref().is_some_and(|(due, _)| *due <= now + SETTLE_WINDOW_MS)
    }

    /// What keeps the page from settling, for ANVIL_PROFILE.
    fn unsettled_reasons(&self) -> String {
        let now = self.host.now_ms();
        let mut r = vec![];
        if self.phase != Phase::Complete { r.push(format!("phase {:?}", self.phase)) }
        let pending: Vec<String> = self.loader.items.iter().filter(|i| matches!(i.state, crate::loader::State::Pending)).map(|i| format!("{:?} {}", i.purpose, i.requested)).take(5).collect();
        if !pending.is_empty() { r.push(format!("{} loads: {}", self.loader.pending(), pending.join(", "))) }
        if self.host.in_flight.get() > 0 { r.push(format!("{} script fetches", self.host.in_flight.get())) }
        let busy: Vec<String> = self.host.timers.borrow().iter().filter(|t| t.due_ms <= now + SETTLE_WINDOW_MS && !self.timer_is_idle(t))
            .map(|t| format!("{}({:?}ms, quiet {})", t.id, t.repeat_ms, self.render.borrow().idle_timers.get(&t.id).copied().unwrap_or(0))).take(8).collect();
        if !busy.is_empty() { r.push(format!("timers {}", busy.join(" "))) }
        if !self.scripts.iter().all(|s| s.done) { r.push("scripts waiting".into()) }
        if self.loading_document.is_some() || self.pending_nav.is_some() { r.push("navigation".into()) }
        r.join("; ")
    }
    /// Only repeating timers become idle, after `IDLE_ROUNDS` quiet firings in a row.
    fn timer_is_idle(&self, t: &anvil_webapi::Timer) -> bool {
        t.repeat_ms.is_some() && self.render.borrow().idle_timers.get(&t.id).is_some_and(|&n| n >= IDLE_ROUNDS)
    }
    /// What a timer could change that matters for settling.
    fn change_marks(&self) -> (u64, u64, u32, usize, String, Point, bool) {
        let doc = self.host.doc.try_borrow().map(|d| d.version()).unwrap_or(u64::MAX);
        let edits = self.render.try_borrow().map(|r| r.style_edits).unwrap_or(u64::MAX);
        (doc, edits, self.host.in_flight.get(), self.loader.items.len(), self.url(), self.host.scroll.get(), self.host.navigate_to.borrow().is_some())
    }

    fn script_ready(&self, i: usize) -> bool {
        let s = &self.scripts[i];
        s.res.is_none_or(|r| self.loader.is_done(r))
    }
    /// Blocking scripts wait for the stylesheets before them, as browsers do.
    fn sheets_before_loaded(&self, pos: Option<usize>) -> bool {
        let Some(pos) = pos else { return true };
        self.sheet_pos.iter().all(|&(p, r)| p > pos || self.loader.is_done(r))
    }
    fn run_script(&mut self, i: usize) {
        self.scripts[i].done = true;
        let s = self.scripts[i].clone();
        let node = Value::Num(s.node.0 as f64);
        let (src, url) = match (s.res, &s.src) {
            (Some(r), _) => match self.loader.ok_response(r) {
                Some(resp) => (anvil_html::decode(&resp.body, resp.header("content-type")), resp.url.clone()),
                None => {
                    let f = self.loader.failure(r).unwrap_or_else(|| "script failed".into());
                    self.failed(f);
                    self.js_dispatch("resource", &[node, Value::Str("error".into())]);
                    return;
                }
            },
            (None, Some(_)) => {
                self.failed("script with a src that is not a URL");
                self.js_dispatch("resource", &[node, Value::Str("error".into())]);
                return;
            }
            (None, None) => (s.inline.clone(), self.url()),
        };
        let kind = if s.module { "@module" } else { "@classic" };
        // document.currentScript is the running classic script; modules see null.
        let tell = self.rt.is_some() && !s.module;
        if tell { self.js_dispatch("script", &[node.clone(), Value::Bool(s.mode == Mode::Blocking && s.pos.is_some())]); }
        self.js(kind, &[Value::Str(url), Value::Str(src)]);
        if tell { self.js_dispatch("script", &[Value::Null, Value::Bool(false)]); }
        if s.res.is_some() { self.js_dispatch("resource", &[node, Value::Str("load".into())]); }
    }

    /// Parsing (with blocking scripts), deferred scripts, DOMContentLoaded, load; async scripts whenever ready.
    fn advance_document(&mut self) -> bool {
        let mut p = false;
        for i in 0..self.scripts.len() {
            if !self.scripts[i].done && self.scripts[i].mode == Mode::Async && self.script_ready(i) { self.run_script(i); p = true }
        }
        while self.phase == Phase::Parsing {
            if let Some(b) = self.blocked_on {
                if !self.script_ready(b) || !self.sheets_before_loaded(self.scripts[b].pos) { break }
                self.blocked_on = None;
                self.run_script(b);
                p = true;
                continue;
            }
            let next = self.scripts.iter().position(|s| s.pos.is_some() && s.mode == Mode::Blocking && !s.done);
            let stop = next.and_then(|i| self.scripts[i].pos);
            if let Some(r) = self.replay.as_mut() {
                let host = self.host.clone();
                r.attach_through(&mut host.doc.borrow_mut(), stop);
            }
            match next {
                Some(i) => self.blocked_on = Some(i),
                None => {
                    self.replay = None;
                    self.phase = Phase::Deferred;
                    self.lifecycle("interactive");
                    p = true;
                }
            }
        }
        while self.phase == Phase::Deferred {
            match self.scripts.iter().position(|s| s.pos.is_some() && s.mode == Mode::Defer && !s.done) {
                Some(i) if self.script_ready(i) => { self.run_script(i); p = true }
                Some(_) => break,
                None => { self.phase = Phase::Loading; self.lifecycle("DOMContentLoaded"); p = true }
            }
        }
        if self.phase == Phase::Loading && self.loader.pending_for_load() == 0 && self.scripts.iter().all(|s| s.done) {
            // Even a fast load can finish before the first animation frame.
            // Discover font faces and imported sheets before resolving ready.
            self.render.borrow_mut().ensure_sheets(&self.host.doc.borrow(), &self.host);
            // A picture will be taken: style the loaded page now, so its backgrounds load alongside the rest.
            if self.config.images && self.rt.is_some() { let _ = self.update_render(); }
            self.request_wants();
            if self.loader.pending_for_load() != 0 { return true; }
            self.phase = Phase::Complete;
            self.lifecycle("load");
            if let Some((delay, url)) = self.refresh.take() { self.refresh_due = Some((self.host.now_ms() + delay, url)) }
            p = true;
        }
        p
    }

    fn process_fetch_events(&mut self) -> bool {
        let mut p = false;
        while let Ok(ev) = self.host.events_rx.try_recv() {
            let HostEvent::FetchDone { id, result } = ev;
            self.host.in_flight.set(self.host.in_flight.get().saturating_sub(1));
            let args = match result {
                Ok(r) => {
                    let mut m = BTreeMap::new();
                    m.insert("url".into(), Value::Str(r.url.clone()));
                    m.insert("status".into(), Value::Num(r.status as f64));
                    m.insert("headers".into(), Value::List(r.headers.iter().map(|(k, v)| Value::List(vec![Value::Str(k.clone()), Value::Str(v.clone())])).collect()));
                    m.insert("body".into(), Value::Bytes(std::sync::Arc::new(r.body)));
                    vec![Value::Num(id as f64), Value::Bool(true), Value::Map(m)]
                }
                Err(e) => vec![Value::Num(id as f64), Value::Bool(false), Value::Str(e.to_string())],
            };
            self.js_dispatch("fetch", &args);
            p = true;
        }
        p
    }

    fn run_timers(&mut self, deadline: Instant) -> bool {
        let mut ran = 0;
        while ran < TIMERS_PER_STEP && Instant::now() < deadline {
            let now = self.host.now_ms();
            let due = {
                let t = self.host.timers.borrow();
                t.iter().enumerate().filter(|(_, t)| t.due_ms <= now).min_by(|a, b| a.1.due_ms.total_cmp(&b.1.due_ms)).map(|(i, t)| (i, t.id, t.repeat_ms))
            };
            let Some((i, id, repeat)) = due else { break };
            {
                let mut t = self.host.timers.borrow_mut();
                match repeat { Some(r) => t[i].due_ms = now + r.max(1.0), None => { t.remove(i); } }
            }
            let before = repeat.map(|_| self.change_marks());
            self.js_dispatch("timer", &[Value::Num(id as f64)]);
            if let Some(before) = before {
                let quiet = before == self.change_marks() && self.host.mutations.borrow().is_empty();
                let mut r = self.render.borrow_mut();
                let n = r.idle_timers.entry(id).or_insert(0);
                *n = if quiet { n.saturating_add(1) } else { 0 };
            }
            ran += 1;
        }
        if ran > 0 {
            let mut r = self.render.borrow_mut();
            if r.idle_timers.len() > 64 {
                let live: std::collections::HashSet<u32> = self.host.timers.borrow().iter().map(|t| t.id).collect();
                r.idle_timers.retain(|id, _| live.contains(id));
            }
        }
        ran > 0
    }

    fn deliver_mutations(&mut self) -> bool {
        let before = { let m = self.host.mutations.borrow(); if m.is_empty() { return false } (m.len(), m.front().cloned()) };
        let delivered = self.js_dispatch("mutations", &[]).is_some();
        let mut m = self.host.mutations.borrow_mut();
        // Nobody took the records (no engine, or no handler): drop them rather than spin forever.
        if !delivered || (m.len(), m.front().cloned()) == before { m.clear() }
        true
    }

    fn frame(&mut self) {
        let now = self.host.now_ms();
        if self.rt.is_none() && !cfg!(test) { return }
        if now - self.last_frame < FRAME_MS { return }
        self.last_frame = now;
        let observed = self.js_dispatch("frame", &[Value::Num(now)]);
        // Nobody needs a layout every frame: scripts reading geometry get one on the spot,
        // the load and the settle check make their own. Only waiting observers are served here.
        // Sheets stay current either way, so imports and web fonts are asked for early.
        let observers = !matches!(observed, Some(Value::Bool(false)));
        if observers && self.last_layout.is_none_or(|t| t.elapsed() >= LAYOUT_EVERY) {
            let _ = self.update_render();
        } else if let Ok(doc) = self.host.doc.try_borrow() {
            self.render.borrow_mut().ensure_sheets(&doc, &self.host);
        }
        let laid_out = std::mem::take(&mut self.render.borrow_mut().laid_out);
        if laid_out { self.js_dispatch("layout", &[]); }
    }

    fn follow_navigation(&mut self, deadline: Instant) -> bool {
        let now = self.host.now_ms();
        let script_nav = self.host.navigate_to.borrow_mut().take();
        let req = if let Some(r) = self.pending_nav.take() {
            if let Some(u) = script_nav { *self.host.navigate_to.borrow_mut() = Some(u) }
            r
        } else if let Some(u) = script_nav {
            match urls::resolve(&self.url(), &u) { Some(abs) => Request::get(abs, ResourceKind::Document), None => { self.script_error(format!("navigation to a bad URL: {u:?}")); return true } }
        } else if self.refresh_due.as_ref().is_some_and(|(due, _)| *due <= now) {
            let (_, u) = self.refresh_due.take().expect("checked");
            let target = if u.is_empty() { Some(self.url()) } else { urls::resolve(&self.url(), &u) };
            match target { Some(t) => Request::get(t, ResourceKind::Document), None => return true }
        } else if let Some((mut load, traversal)) = self.loading_document.take() {
            let response = match load.poll(&*self.config.fetcher, Duration::ZERO) {
                None => { self.loading_document = Some((load, traversal)); return false; }
                Some(result) => result,
            };
            if let Err(e) = response.and_then(|resp| self.commit_response(resp, load.deadline, traversal)) {
                self.failed(e.to_string());
            }
            return true;
        } else {
            return false;
        };
        if self.navs >= MAX_NAVIGATIONS {
            self.script_error(format!("stopped after {MAX_NAVIGATIONS} navigations; not following {}", req.url));
            return true;
        }
        self.navs += 1;
        if let Err(e) = self.navigate(req, deadline) { self.failed(e.to_string()) }
        true
    }

    pub(crate) fn scroll_page(&mut self, to: Point) {
        let _ = self.update_render();
        let v = self.host.view.get();
        let page = self.render.borrow().page_size(v);
        let p = Point { x: to.x.clamp(0.0, (page.w - v.width).max(0.0)), y: to.y.clamp(0.0, (page.h - v.height).max(0.0)) };
        if p != self.host.scroll.get() {
            self.host.scroll.set(p);
            self.js_dispatch("scroll", &[]);
        }
    }

    pub(crate) fn screenshot(&mut self, full_page: bool, frames: &[(NodeId, Vec<u8>)]) -> Result<Vec<u8>> {
        self.update_render()?;
        let host = self.host.clone();
        let (view, scroll) = (host.view.get(), host.scroll.get());
        let r = self.render.borrow();
        let page = r.page_size(view);
        let mut clip = if full_page { Rect::new(0.0, 0.0, page.w, page.h) } else { Rect::new(scroll.x, scroll.y, view.width, view.height) };
        let px = clip.w * clip.h * view.scale * view.scale;
        let cut = px > MAX_SCREEN_PIXELS;
        if cut { clip.h = (MAX_SCREEN_PIXELS / (clip.w * view.scale * view.scale)).floor().max(1.0) }
        let doc = host.doc.borrow();
        // A private, per-paint view keeps frame pixels out of the network
        // image cache, even when the same URL appears multiple times.
        let mut images = std::borrow::Cow::Borrowed(&r.images);
        let mut owners = std::borrow::Cow::Borrowed(&r.node_images);
        for (owner, png) in frames {
            if doc.tag(*owner) != "iframe" { continue; }
            let bitmap = anvil_image::decode(png, Some("image/png"), None)?;
            let key = format!("\0frame:{}", owner.0);
            owners.to_mut().insert(*owner, key.clone());
            images.to_mut().insert(key, std::sync::Arc::new(bitmap));
        }
        let bmp = anvil_paint::paint_form_state(anvil_paint::PaintInput {
            doc: &doc, styles: &r.styles, layout: &r.layout, fonts: &r.fonts, images: &images, node_images: &owners,
            view, scroll, clip, transparent: false,
        }, &host.form_values.borrow())?;
        drop((doc, r));
        if cut { self.console("warning", format!("anvil: screenshot cut to {} CSS px tall to stay under the pixel limit", clip.h)) }
        anvil_image::encode_png(&bmp)
    }
}

#[cfg(test)]
mod settle_tests {
    use crate::testkit::{delay, html, ok, FakeFetcher, Reply};
    use crate::{Page, PageConfig};
    use anvil_types::*;
    use std::sync::Arc;

    const U: &str = "https://site.test/";

    fn real(routes: Vec<(&str, Reply)>) -> (Page, Arc<FakeFetcher>) {
        let f = Arc::new(FakeFetcher::default());
        for (u, r) in routes { f.routes.lock().unwrap().insert(u.into(), r); }
        (Page::new(PageConfig { view: Viewport::default(), fetcher: f.clone(), scripts: true, images: true }).unwrap(), f)
    }

    /// A script adds the resource's user right after load, inside the 100 ms between layouts.
    fn late(markup: &str) -> String {
        format!("<body><script>setTimeout(() => document.body.insertAdjacentHTML('beforeend', `{markup}`), 30)</script></body>")
    }

    #[test]
    fn a_css_background_found_late_is_loaded_before_the_page_settles() {
        let (mut page, f) = real(vec![
            (U, html(&late("<div style='width:20px;height:20px;background:url(/bg.png)'></div>"))),
            ("https://site.test/bg.png", delay(300, ok("image/png", "not really a png"))),
        ]);
        let rep = page.goto(U, WaitUntil::Settled, 5_000).unwrap();
        assert!(rep.settled, "{rep:?}");
        assert!(f.urls().iter().any(|u| u.ends_with("/bg.png")), "the background was requested: {:?}", f.urls());
        assert!(rep.elapsed_ms >= 300, "settling waited for it: {} ms", rep.elapsed_ms);
    }

    #[test]
    fn a_web_font_added_late_is_loaded_before_the_page_settles() {
        let (mut page, f) = real(vec![
            (U, html(&late("<style>@font-face{font-family:Late;src:url(/late.woff2)} p{font-family:Late}</style><p>hi</p>"))),
            ("https://site.test/late.woff2", delay(300, ok("font/woff2", "not really a font"))),
        ]);
        let rep = page.goto(U, WaitUntil::Settled, 5_000).unwrap();
        assert!(rep.settled, "{rep:?}");
        assert!(f.urls().iter().any(|u| u.ends_with("/late.woff2")), "the font was requested: {:?}", f.urls());
        assert!(rep.elapsed_ms >= 300, "settling waited for it: {} ms", rep.elapsed_ms);
    }

    #[test]
    fn without_observers_frames_do_not_lay_out() {
        let (mut page, _) = real(vec![(U, html("<body><p>x</p><script>let n = 0; const t = setInterval(() => { document.body.append('y'); if (++n == 20) clearInterval(t) }, 20)</script></body>"))]);
        page.config.images = false;
        let rep = page.goto(U, WaitUntil::Settled, 5_000).unwrap();
        assert!(rep.settled, "{rep:?}");
        assert_eq!(page.layout_count(), 0, "the document changed 20 times, yet nobody asked for geometry");
    }
}
