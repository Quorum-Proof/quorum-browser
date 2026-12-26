//! Page domain: navigation, lifecycle events, frames, worlds and init scripts.
use super::*;
use anvil_types::{ErrorKind, LoadReport, WaitUntil};

impl PageThread {
    pub(super) fn page_call(&mut self, sid: &str, method: &str, p: &J) -> Reply {
        let r = match method {
            "Page.enable" => { if let Some(s) = self.sessions.get_mut(sid) { s.page = true; } Ok(json!({})) }
            "Page.disable" => { if let Some(s) = self.sessions.get_mut(sid) { s.page = false; } Ok(json!({})) }
            "Page.setLifecycleEventsEnabled" => {
                let on = p_bool(p, "enabled");
                if let Some(s) = self.sessions.get_mut(sid) { s.lifecycle = on; }
                Ok(json!({}))
            }
            "Page.getFrameTree" => Ok(json!({"frameTree": self.frame_tree()})),
            "Page.navigate" => {
                let url = match need_str(p, "url") { Ok(u) => u.to_string(), Err(e) => return Reply::Now(Err(e)) };
                if let Some(f) = p_str(p, "frameId") { if f != self.id { return Reply::Now(Err(CdpError::server("No frame with given id found"))); } }
                self.navigate(&url)
            }
            "Page.reload" => { let u = self.url.clone(); self.navigate(&u).map(|_| json!({})) }
            "Page.setDocumentContent" => self.set_document_content(p),
            "Page.stopLoading" => Ok(json!({})),
            "Page.getNavigationHistory" => match self.page.history() {
                Ok((cur, entries)) => {
                    let v: Vec<J> = entries.iter().enumerate().map(|(i, e)| json!({"id": i, "url": e.url, "userTypedURL": e.url, "title": e.title, "transitionType": "link"})).collect();
                    Ok(json!({"currentIndex": cur, "entries": v}))
                }
                Err(_) => {
                    let title = self.page.title();
                    Ok(json!({"currentIndex": 0, "entries": [{"id": 0, "url": self.url, "userTypedURL": self.url, "title": title, "transitionType": "typed"}]}))
                }
            },
            "Page.navigateToHistoryEntry" => {
                let Some(i) = p.get("entryId").and_then(J::as_u64) else { return Reply::Now(Err(CdpError::invalid("Invalid parameters: entryId: integer value expected"))) };
                self.history_go(i as usize)
            }
            "Page.resetNavigationHistory" => Err(CdpError::unsupported("clearing session history")),
            "Page.addScriptToEvaluateOnNewDocument" => {
                let source = p_str(p, "source").unwrap_or("").to_string();
                let world = p_str(p, "worldName").unwrap_or("").to_string();
                let id = next_int().to_string();
                if p_bool(p, "runImmediately") {
                    if !world.is_empty() && !self.contexts.iter().any(|c| c.name == world) { self.create_world(&world); }
                    self.run_init(&source);
                }
                self.init_scripts.push(InitScript { id: id.clone(), source, world });
                if !self.init_scripts.last().map_or(true, |s| s.source.trim().is_empty() || s.source.trim_start().starts_with("//#")) {
                    self.warn_once("initlate", "scripts to evaluate on new document run right after the document loads, not before its own scripts (PageApi has no init-script hook)");
                }
                Ok(json!({"identifier": id}))
            }
            "Page.removeScriptToEvaluateOnNewDocument" => {
                let id = p_str(p, "identifier").unwrap_or("");
                let n = self.init_scripts.len();
                self.init_scripts.retain(|s| s.id != id);
                if self.init_scripts.len() == n { Err(CdpError::server("Script not found")) } else { Ok(json!({})) }
            }
            "Page.createIsolatedWorld" => {
                if let Some(f) = p_str(p, "frameId") { if f != self.id { return Reply::Now(Err(CdpError::server("No frame for given id found"))); } }
                let name = p_str(p, "worldName").unwrap_or("").to_string();
                let id = self.create_world(&name);
                Ok(json!({"executionContextId": id}))
            }
            "Page.getLayoutMetrics" => self.layout_metrics(),
            "Page.captureScreenshot" => self.capture_screenshot(p),
            "Page.bringToFront" => Ok(json!({})),
            "Page.close" => {
                let hub = self.hub.clone();
                let id = self.id.clone();
                // Closing from a thread other than this one, after the reply has gone out.
                std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(5)); hub.close_target(&id); });
                Ok(json!({}))
            }
            "Page.setBypassCSP" => if p_bool(p, "enabled") { Err(CdpError::unsupported("bypassing Content-Security-Policy")) } else { Ok(json!({})) },
            "Page.setInterceptFileChooserDialog" => if p_bool(p, "enabled") { Err(CdpError::unsupported("file chooser interception")) } else { Ok(json!({})) },
            "Page.setFontFamilies" | "Page.setFontSizes" => {
                note_no_effect(method, "Anvil renders with its own bundled fonts");
                Ok(json!({}))
            }
            "Page.handleJavaScriptDialog" => Err(CdpError::server("No dialog is showing")),
            "Page.setDeviceMetricsOverride" => self.misc_call(sid, "Emulation.setDeviceMetricsOverride", p),
            _ if matches!(method, "Page.printToPDF" | "Page.startScreencast" | "Page.stopScreencast" | "Page.screencastFrameAck") =>
                Err(CdpError::unsupported(method)),
            _ => Err(CdpError::not_found(method)),
        };
        Reply::Now(r)
    }

    pub(super) fn frame_json(&self) -> J {
        let (base, frag) = match self.url.find('#') { Some(i) => (&self.url[..i], Some(&self.url[i..])), None => (self.url.as_str(), None) };
        let secure = if self.url.starts_with("https:") || self.url.starts_with("http://127.0.0.1") || self.url.starts_with("http://localhost") { "Secure" } else { "InsecureScheme" };
        let mut f = json!({"id": self.id, "loaderId": self.loader, "url": base, "domainAndRegistry": "", "securityOrigin": origin_of(&self.url),
            "mimeType": "text/html", "secureContextType": secure, "crossOriginIsolatedContextType": "NotIsolated", "gatedAPIFeatures": [],
            "adFrameStatus": {"adFrameType": "none"}});
        if let Some(parent) = &self.frames.parent {
            f["parentId"] = json!(parent);
            f["name"] = json!(self.frames.name);
        }
        if let Some(fr) = frag { f["urlFragment"] = J::String(fr.into()); }
        f
    }

    pub(super) fn lifecycle(&mut self, name: &str) {
        let p = json!({"frameId": self.id, "loaderId": self.loader, "name": name, "timestamp": mono_secs()});
        self.emit(Flag::Lifecycle, "Page.lifecycleEvent", p);
    }

    /// The page as made by the factory, before anyone navigates it.
    pub(super) fn initial_document(&mut self) {
        let u = self.page.url();
        self.url = if u.is_empty() { "about:blank".into() } else { u };
        self.install();
        self.contexts = vec![ExecCtx { id: next_int() as i64, name: String::new(), default: true, unique: new_id() }];
        self.set_info();
    }

    pub(super) fn install(&mut self) {
        match self.eval_str(&format!("{}.token", script::prelude())) {
            Ok(t) => self.token = t,
            Err(e) => self.warn_once("install", format!("could not install the DevTools helper: {}", e.message)),
        }
    }

    pub(super) fn navigate(&mut self, url: &str) -> Res {
        let started = new_id();
        match self.page.goto(url, WaitUntil::Load, NAV_TIMEOUT_MS) {
            Ok(report) => {
                self.loader = started;
                self.new_document_events(Some(&report), true);
                Ok(json!({"frameId": self.id, "loaderId": self.loader}))
            }
            Err(e) => {
                // The old document may or may not have survived; resync before answering.
                self.check_document();
                Ok(json!({"frameId": self.id, "loaderId": started, "errorText": net_error(&e)}))
            }
        }
    }

    /// Back, Forward and `navigateToHistoryEntry`.
    fn history_go(&mut self, index: usize) -> Res {
        let n = self.page.history().map(|(_, e)| e.len()).unwrap_or(1);
        if index >= n { return Err(CdpError::invalid("No entry with passed id")); }
        let started = new_id();
        match self.page.go_history(index, NAV_TIMEOUT_MS) {
            Ok(Some(report)) => {
                self.loader = started;
                self.new_document_events(Some(&report), true);
                Ok(json!({}))
            }
            Ok(None) => { self.check_document(); Ok(json!({})) }
            Err(e) => { self.check_document(); Err(CdpError::server(format!("Could not go to history entry {index}: {}", e.message))) }
        }
    }

    fn set_document_content(&mut self, p: &J) -> Res {
        if let Some(f) = p_str(p, "frameId") { if f != self.id { return Err(CdpError::server("No frame with given id found")); } }
        let html = need_str(p, "html")?.to_string();
        let base = self.url.clone();
        let report = self.page.set_content(&html, &base)?;
        let t = self.eval_str(script::TOKEN).unwrap_or_default();
        if t.is_empty() || t != self.token {
            self.loader = new_id();
            self.new_document_events(Some(&report), false);
        } else {
            self.lifecycle("init");
            self.lifecycle("DOMContentLoaded");
            self.lifecycle("load");
            self.after_report(&report);
        }
        Ok(json!({}))
    }

    /// The event sequence Chrome sends for a new document, in Chrome's order.
    pub(super) fn new_document_events(&mut self, report: Option<&LoadReport>, network: bool) {
        let ts = mono_secs();
        self.emit(Flag::Page, "Page.frameStartedLoading", json!({"frameId": self.id}));
        let url = report.map(|r| r.url.clone()).filter(|u| !u.is_empty()).unwrap_or_else(|| self.page.url());
        let status = report.map_or(0, |r| r.status);
        let net = network && status != 0 && (url.starts_with("http:") || url.starts_with("https:"));
        if net { self.document_request(&url, status, ts); }
        self.lifecycle("init");
        self.commit_document(if url.is_empty() { "about:blank" } else { &url });
        if net {
            self.emit(Flag::Network, "Network.loadingFinished", json!({"requestId": self.loader, "timestamp": mono_secs(), "encodedDataLength": 0}));
        }
        self.lifecycle("DOMContentLoaded");
        if self.frames.parent.is_none() { self.emit(Flag::Page, "Page.domContentEventFired", json!({"timestamp": mono_secs()})); }
        self.lifecycle("load");
        if self.frames.parent.is_none() { self.emit(Flag::Page, "Page.loadEventFired", json!({"timestamp": mono_secs()})); }
        self.emit(Flag::Page, "Page.frameStoppedLoading", json!({"frameId": self.id}));
        match report {
            Some(r) => self.after_report(r),
            None => { self.idle_watch = Some((Instant::now(), Instant::now())); }
        }
    }

    fn after_report(&mut self, r: &LoadReport) {
        if r.settled {
            self.idle_watch = None;
            self.lifecycle("networkAlmostIdle");
            self.lifecycle("networkIdle");
        } else {
            self.idle_watch = Some((Instant::now(), Instant::now()));
        }
        let ctx = self.main_ctx();
        let ts = now_secs() * 1000.0;
        for c in &r.console {
            let ty = match c.level.as_str() { "warn" | "warning" => "warning", "error" => "error", "info" => "info", "debug" => "debug", _ => "log" };
            self.emit(Flag::Runtime, "Runtime.consoleAPICalled", json!({"type": ty, "args": [{"type": "string", "value": c.text}], "executionContextId": ctx, "timestamp": ts}));
        }
        for e in &r.script_errors {
            self.emit(Flag::Runtime, "Runtime.exceptionThrown", json!({"timestamp": ts, "exceptionDetails": {
                "exceptionId": next_int(), "text": e, "lineNumber": 0, "columnNumber": 0, "executionContextId": ctx,
                "exception": {"type": "object", "subtype": "error", "className": "Error", "description": e}}}));
        }
        for f in &r.failed_requests {
            self.emit(Flag::Log, "Log.entryAdded", json!({"entry": {"source": "network", "level": "error", "text": format!("Failed to load resource: {f}"), "timestamp": ts, "url": f}}));
        }
        self.set_info();
    }

    fn document_request(&mut self, url: &str, status: u16, ts: f64) {
        let headers = json!({"User-Agent": crate::hub::USER_AGENT, "Accept": "text/html"});
        self.emit(Flag::Network, "Network.requestWillBeSent", json!({
            "requestId": self.loader, "loaderId": self.loader, "documentURL": url,
            "request": {"url": url, "method": "GET", "headers": headers, "mixedContentType": "none", "initialPriority": "VeryHigh", "referrerPolicy": "strict-origin-when-cross-origin"},
            "timestamp": ts, "wallTime": now_secs(), "initiator": {"type": "other"}, "redirectHasExtraInfo": false, "type": "Document", "frameId": self.id, "hasUserGesture": false}));
        self.emit(Flag::Network, "Network.responseReceived", json!({
            "requestId": self.loader, "loaderId": self.loader, "timestamp": mono_secs(), "type": "Document", "frameId": self.id, "hasExtraInfo": false,
            "response": {"url": url, "status": status, "statusText": status_text(status), "headers": {}, "mimeType": "text/html", "connectionReused": false,
                "connectionId": 0, "fromDiskCache": false, "fromServiceWorker": false, "fromPrefetchCache": false, "encodedDataLength": 0,
                "securityState": if url.starts_with("https:") { "secure" } else { "insecure" }, "protocol": "http/1.1"}}));
    }

    /// The document changed: old contexts and handles die, new ones are announced.
    pub(super) fn commit_document(&mut self, url: &str) {
        for (_, p) in std::mem::take(&mut self.pending) {
            self.respond(&p.session, &p.id, &Err(CdpError::server("Execution context was destroyed.")));
        }
        self.detach_children();
        if self.frames.parent.is_none() {
            self.emit(Flag::Runtime, "Runtime.executionContextsCleared", json!({}));
        } else {
            self.destroy_contexts();
        }
        self.url = url.to_string();
        let frame = self.frame_json();
        self.emit(Flag::Page, "Page.frameNavigated", json!({"frame": frame, "type": "Navigation"}));
        self.token.clear();
        self.install();
        let mut worlds: Vec<String> = Vec::new();
        for s in &self.init_scripts {
            if !s.world.is_empty() && !worlds.contains(&s.world) { worlds.push(s.world.clone()); }
        }
        self.contexts = vec![ExecCtx { id: next_int() as i64, name: String::new(), default: true, unique: new_id() }];
        for w in worlds { self.contexts.push(ExecCtx { id: next_int() as i64, name: w, default: false, unique: new_id() }); }
        for c in self.contexts.clone() {
            let j = self.ctx_json(&c);
            self.emit(Flag::Runtime, "Runtime.executionContextCreated", json!({"context": j}));
        }
        let names: Vec<String> = self.bindings.iter().map(|b| b.name.clone()).collect();
        for n in names {
            if let Err(e) = self.helper("bind", &[script::lit(&n)]) { self.warn_once("bind", format!("could not install binding: {}", e.message)); }
        }
        let sources: Vec<String> = self.init_scripts.iter().map(|s| s.source.clone()).collect();
        for s in sources { self.run_init(&s); }
        self.attach_children();
    }

    fn run_init(&mut self, source: &str) {
        if source.trim().is_empty() { return; }
        if let Err(e) = self.page.eval(source) { self.warn_once("initerr", format!("an init script failed: {e}")); }
    }

    pub(super) fn create_world(&mut self, name: &str) -> i64 {
        let c = ExecCtx { id: next_int() as i64, name: name.to_string(), default: false, unique: new_id() };
        let j = self.ctx_json(&c);
        let id = c.id;
        self.contexts.push(c);
        self.emit(Flag::Runtime, "Runtime.executionContextCreated", json!({"context": j}));
        id
    }

    /// After anything that may have navigated (input, failed goto): compare the document token.
    pub(super) fn check_document(&mut self) {
        match self.eval_str(script::TOKEN) {
            Ok(t) if !t.is_empty() && t == self.token => self.same_document_check(),
            Ok(t) if self.token.is_empty() => { if t.is_empty() { self.install(); } else { self.token = t; } }
            Ok(_) => self.page_navigated(),
            Err(e) => self.warn_once("check", format!("document check failed: {}", e.message)),
        }
    }

    /// The page loaded a new document by itself (a link, a form, a script).
    pub(super) fn page_navigated(&mut self) {
        self.loader = new_id();
        self.new_document_events(None, false);
        self.set_info();
    }

    pub(super) fn same_document_check(&mut self) {
        let u = self.page.url();
        if !u.is_empty() && u != self.url {
            let fragment = u.split('#').next() == self.url.split('#').next();
            self.url = u.clone();
            self.emit(Flag::Page, "Page.navigatedWithinDocument", json!({"frameId": self.id, "url": u, "navigationType": if fragment { "fragment" } else { "historyApi" }}));
            self.set_info();
        }
    }
}

fn net_error(e: &anvil_types::Error) -> String {
    let code = match e.kind {
        ErrorKind::Dns => "net::ERR_NAME_NOT_RESOLVED",
        ErrorKind::Connect => "net::ERR_CONNECTION_REFUSED",
        ErrorKind::Tls => "net::ERR_SSL_PROTOCOL_ERROR",
        ErrorKind::Timeout => "net::ERR_TIMED_OUT",
        ErrorKind::Blocked => "net::ERR_BLOCKED_BY_CLIENT",
        ErrorKind::NotFound => "net::ERR_FILE_NOT_FOUND",
        ErrorKind::Unsupported => "net::ERR_NOT_IMPLEMENTED",
        _ => "net::ERR_FAILED",
    };
    format!("{code} ({})", e.message)
}

fn status_text(s: u16) -> &'static str {
    match s { 200 => "OK", 201 => "Created", 204 => "No Content", 301 => "Moved Permanently", 302 => "Found", 304 => "Not Modified",
        400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 500 => "Internal Server Error", 503 => "Service Unavailable", _ => "" }
}
