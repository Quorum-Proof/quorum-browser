//! Bounded, non-interactive workflows. Pages never choose the next action.
mod actions;
mod plan;
pub mod prove;
use anvil_net::AllowHost;
use anvil_page::{Page, PageConfig};
use anvil_types::{Error, ErrorKind, FetchCallback, Fetcher, PageApi, Request, Response, Viewport};
use serde_json::{json, Value as J};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    sync::Arc,
    time::Instant,
};
type Check<T> = std::result::Result<T, String>;
const ROOT: &str = "https://demo.anvil.test";
const MAX_INPUT: usize = 2 * 1024 * 1024;
const MAX_RESULTS: usize = 24 * 1024 * 1024;

struct Fixtures(BTreeMap<String, String>);
impl Fetcher for Fixtures {
    fn fetch(&self, req: Request, done: FetchCallback) {
        let base = req.url.split('#').next().unwrap_or("");
        let Some(body) = self.0.get(base) else {
            done(Err(Error::new(ErrorKind::Blocked, "No matching offline fixture")));
            return;
        };
        done(Ok(Response {
            url: req.url,
            status: 200,
            headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
            body: body.as_bytes().to_vec(),
        }));
    }
}
struct Driver {
    web: bool,
    tabs: BTreeMap<String, Page>,
    active: String,
    recent: Vec<String>,
    fetcher: Arc<dyn Fetcher>,
}
impl Driver {
    fn new(plan: &J, web: bool, allow_hosts: &[AllowHost]) -> Check<Self> {
        let fetcher: Arc<dyn Fetcher> = if web {
            let config = anvil_net::NetConfig { allow_hosts: allow_hosts.to_vec(), ..Default::default() };
            Arc::new(anvil_net::Client::new(config).map_err(|_| "Network unavailable")?)
        } else {
            let pages = plan["pages"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (format!("{ROOT}{k}"), v.as_str().unwrap().to_string()))
                .collect();
            Arc::new(Fixtures(pages))
        };
        Ok(Self {
            web,
            tabs: BTreeMap::new(),
            active: "main".into(),
            recent: Vec::new(),
            fetcher,
        })
    }
    fn step(&mut self, s: &J, row: &mut J) -> Check<()> {
        let op = s["op"].as_str().unwrap();
        if op == "switch" || op == "open" {
            if let Some(tab) = s["tab"].as_str() {
                if op == "switch" && !self.tabs.contains_key(tab) {
                    return Err("Tab is not open".into());
                }
                self.active = tab.into();
            }
            if !self.tabs.contains_key(&self.active) {
                if self.tabs.len() >= 6 {
                    return Err("Close a tab before opening a seventh".into());
                }
                let mut page = Page::new(PageConfig {
                    view: Viewport::default(),
                    fetcher: self.fetcher.clone(),
                    scripts: true,
                    images: true,
                })
                .map_err(|_| "Could not start a page")?;
                page.set_eval_timeout(1500);
                self.tabs.insert(self.active.clone(), page);
            }
            self.recent.retain(|n| n != &self.active);
            self.recent.push(self.active.clone());
            if op == "switch" {
                return Ok(());
            }
        }
        let p = self
            .tabs
            .get_mut(&self.active)
            .ok_or("Open a page or switch to an existing tab")?;
        if op == "close" {
            actions::settle(p, self.web)?;
            row["closed"] = json!(self.active);
            self.tabs.remove(&self.active);
            self.recent.pop();
            self.active = self.recent.last().cloned().unwrap_or_else(|| "main".into());
            return Ok(());
        }
        actions::act(p, s, row, self.web)
    }
    fn capture(&mut self, row: &mut J, frames: &mut Vec<String>, budget: &mut usize) -> Check<()> {
        let Some(p) = self.tabs.get_mut(&self.active) else {
            return Ok(());
        };
        let png = p
            .screenshot_png(false)
            .map_err(|_| "Could not capture viewport")?;
        let encoded = crate::output::base64_encode(&png);
        let ix = if let Some(existing) = frames.iter().position(|f| f == &encoded) {
            existing
        } else {
            *budget = budget
                .checked_sub(encoded.len())
                .ok_or("Screenshot limit reached. Use fewer frames")?;
            frames.push(encoded);
            frames.len() - 1
        };
        row["frame"] = json!(ix);
        Ok(())
    }
}
fn run(v: &J, web: bool, capture: bool, allow_hosts: &[AllowHost]) -> Check<J> {
    let start = Instant::now();
    let mut driver = Driver::new(v, web, allow_hosts)?;
    let mut rows = Vec::new();
    let mut frames = Vec::new();
    let mut checks = 0;
    let mut budget = MAX_RESULTS;
    let mut failure = None;
    let steps = v["steps"].as_array().unwrap();
    for (i, s) in steps.iter().enumerate() {
        let before = Instant::now();
        let op = s["op"].as_str().unwrap();
        let mut row = json!({"index":i+1,"op":op,"label":s["label"].as_str().unwrap_or(op)});
        if let Some(sel) = s["target"].as_str() {
            row["target"] = json!(sel);
        }
        let mut result = if start.elapsed().as_secs() >= 60 {
            Err("Workflow time limit reached".into())
        } else {
            driver.step(s, &mut row)
        };
        if result.is_ok() && i + 1 == steps.len() {
            for (tab, page) in &mut driver.tabs {
                if let Err(e) = actions::settle(page, web) {
                    row["error_tab"] = json!(tab);
                    result = Err(format!("While finishing tab {tab}. {e}"));
                    break;
                }
            }
        }
        row["tab"] = json!(&driver.active);
        if let Some(page) = driver.tabs.get(&driver.active) {
            let vp = page.viewport();
            row["viewport"] = json!([vp.width as u32, vp.height as u32]);
            if !web {
                row["path"] = json!(page.url().trim_start_matches(ROOT));
            }
        }
        if capture || op == "screenshot" || (result.is_err() && !web) {
            let shot = driver.capture(&mut row, &mut frames, &mut budget);
            if result.is_ok() {
                result = shot;
            }
        }
        if let Some(size) = budget.checked_sub(row.to_string().len()) {
            budget = size;
        } else {
            row = json!({"index":i+1,"op":op,"label":"Output limit"});
            result = Err("Workflow output exceeds 24 MiB".into());
        }
        row["ms"] = json!(before.elapsed().as_millis());
        row["ok"] = json!(result.is_ok());
        if let Err(e) = result {
            row["error"] = json!(e);
            failure = Some(e);
        }
        if op == "expect" && failure.is_none() {
            checks += 1
        }
        rows.push(row);
        if failure.is_some() {
            break;
        }
    }
    let mut receipt = json!({"schema":"anvil.run/1","engine":concat!("Anvil ",env!("CARGO_PKG_VERSION")),
        "name":v["name"].as_str().unwrap_or("Workflow"),"ok":failure.is_none(),"error":failure,
        "sandbox":if web{"web"}else{"offline"},"checks":checks,"planned":steps.len(),"steps":rows,
        "frames":frames,"ms":start.elapsed().as_millis()});
    if !allow_hosts.is_empty() {
        receipt["allowed_hosts"] = json!(allow_hosts.iter().map(ToString::to_string).collect::<Vec<_>>());
    }
    Ok(receipt)
}
fn parse(input: &str, web: bool) -> Check<J> {
    let mut r: Box<dyn Read> = if input == "-" {
        Box::new(std::io::stdin())
    } else {
        let f = std::fs::File::open(input).map_err(|_| "Unable to read workflow file")?;
        if !f.metadata().is_ok_and(|m| m.is_file()) {
            return Err("Use a regular file or stdin".into());
        }
        Box::new(f)
    };
    let mut buf = Vec::new();
    r.by_ref()
        .take(MAX_INPUT as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "Read failed")?;
    if buf.len() > MAX_INPUT {
        return Err("Workflow exceeds 2 MiB".into());
    }
    let v: J = serde_json::from_slice(&buf)
        .map_err(|e| format!("Invalid JSON at line {}, column {}", e.line(), e.column()))?;
    plan::validate(&v, web)?;
    Ok(v)
}
pub fn command(input: &str, web: bool, capture: bool, allow_hosts: &[AllowHost], out: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let fail = |e: String| json!({"ok":false,"error":e,"schema":"anvil.run/1","steps":[],"frames":[]});
    let (result, status) = match parse(input, web) {
        Err(e) => (fail(e), 2),
        Ok(v) => {
            let policy = anvil_sandbox::Policy {
                network: web,
                ..Default::default()
            };
            if !anvil_sandbox::enter(&policy).is_ok_and(|s| s.files && s.syscalls) {
                (fail("Workflow requires the file and syscall sandbox".into()), 1)
            } else {
                let r = run(&v, web, capture, allow_hosts).unwrap_or_else(fail);
                let status = if r["ok"] == true { 0 } else { 1 };
                (r, status)
            }
        }
    };
    if serde_json::to_writer(&mut *out, &result).is_err() || writeln!(out).is_err() {
        let _ = writeln!(stderr, "Could not write workflow receipt");
        return 1;
    }
    status
}
