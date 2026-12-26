use super::{plan, Check};
use anvil_page::{
    control::{disabled, sensitive, value},
    Page,
};
use anvil_types::{NodeId, PageApi, Point, Reading, Viewport, WaitUntil};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};
fn err(e: anvil_types::Error) -> String {
    format!("{:?} while driving the page", e.kind)
}
fn one(p: &Page, s: &J) -> Check<NodeId> {
    let nodes = p.query(s["target"].as_str().unwrap()).map_err(err)?;
    if let [node] = nodes.as_slice() {
        Ok(*node)
    } else {
        Err(format!("Expected one match, found {}", nodes.len()))
    }
}
fn observe(p: &mut Page, s: &J, k: &str) -> Check<J> {
    match k {
        "title" => return Ok(json!(p.title())),
        "url" => return Ok(json!(p.url())),
        _ => (),
    }
    let nodes = p.query(s["target"].as_str().unwrap()).map_err(err)?;
    if k == "count" {
        return Ok(json!(nodes.len()));
    }
    if k == "present" {
        return Ok(json!(!nodes.is_empty()));
    }
    if nodes.is_empty() && k == "visible" {
        return Ok(json!(false));
    }
    let [n] = nodes.as_slice() else {
        return Err(format!("Expected one match, found {}", nodes.len()));
    };
    let n = *n;
    if sensitive(p, n) && !matches!(k, "visible" | "disabled") {
        return Err("Private and file inputs are outside workflow scope".into());
    }
    match k {
        "visible" => Ok(json!(anvil_page::control::visible(p, n)?)),
        "text" | "contains" => Ok(json!(anvil_page::control::visible_text(p, n)?)),
        "value" => Ok(json!(value(p, n))),
        "focused" => Ok(json!(p.host().focused.get() == Some(n))),
        "disabled" => Ok(json!(disabled(p, n))),
        "checked" => {
            let d = p.host().doc.borrow();
            if d.tag(n) != "input"
                || !matches!(
                    anvil_page::forms::input_type(&d, n).as_str(),
                    "checkbox" | "radio"
                )
            {
                return Err("Checked state requires a native checkbox or radio".into());
            }
            Ok(json!(d.is_checked(n)))
        }
        "attribute" => Ok(json!(p
            .host()
            .doc
            .borrow()
            .attr(n, s["attribute"].as_str().unwrap()))),
        _ => Err("Unknown condition".into()),
    }
}

fn expect(p: &mut Page, s: &J, row: &mut J, wait: bool, web: bool) -> Check<()> {
    let k = plan::CONDITIONS
        .iter()
        .copied()
        .find(|&k| s.get(k).is_some())
        .unwrap_or("present");
    let want = match k {
        "present" => json!(true),
        "url" if !web && s[k].as_str().is_some_and(|v| v.starts_with('/')) => {
            json!(plan::link(s[k].as_str().unwrap(), false)?)
        }
        "text" | "contains" => json!(s[k]
            .as_str()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")),
        "attribute" => s["equals"].clone(),
        _ => s[k].clone(),
    };
    let t = Instant::now();
    let limit = Duration::from_millis(s["timeout_ms"].as_u64().unwrap_or(2000));
    let stable_for = Duration::from_millis(s["stable_ms"].as_u64().unwrap_or(0));
    let mut first_match = None;
    row["condition"] = json!(k);
    row["expected"] = want.clone();
    loop {
        let observation = observe(p, s, k);
        if let Ok(actual) = &observation {
            let matches = if k == "contains" {
                actual
                    .as_str()
                    .is_some_and(|a| a.contains(want.as_str().unwrap()))
            } else {
                actual == &want
            };
            row["actual"] = actual.clone();
            if matches {
                let hit = first_match.get_or_insert_with(Instant::now);
                if hit.elapsed() >= stable_for && (!wait || t.elapsed() <= limit) {
                    return Ok(());
                }
            } else {
                first_match = None
            }
        } else {
            first_match = None;
            row["actual"] = J::Null;
        }
        if !wait || t.elapsed() >= limit {
            observation?;
            return Err(if wait {
                "Timed out waiting for the expected state"
            } else {
                "Observed value differs"
            }
            .into());
        }
        p.pump(12).map_err(err)?;
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn target_action(p: &mut Page, s: &J, row: &mut J, op: &str) -> Check<()> {
    let node = one(p, s)?;
    if op == "scroll_into_view" {
        return p.scroll_into_view(node).map_err(err);
    }
    let at = p
        .drive_control(node, op, s["value"].as_str().unwrap_or(""))
        .map_err(|e| e.message)?;
    row["point"] = json!([at.x.round(), at.y.round()]);
    Ok(())
}
pub fn act(p: &mut Page, s: &J, row: &mut J, web: bool) -> Check<()> {
    let op = s["op"].as_str().unwrap();
    let n = |k: &str| s[k].as_u64().unwrap() as f32;
    match op {
        "open" | "reload" => {
            let url = if op == "open" {
                plan::link(s["url"].as_str().unwrap(), web)?
            } else {
                p.url()
            };
            let report = if op == "reload" {
                p.reload(WaitUntil::Settled, 10000)
            } else {
                p.goto(&url, WaitUntil::Settled, 10000)
            }
            .map_err(err)?;
            row["status"] = json!(report.status);
            if !report.settled {
                return Err("Navigation did not settle".into());
            }
        }
        "back" | "forward" => {
            let (idx, history) = p.history().map_err(err)?;
            let dest = if op == "back" {
                idx.checked_sub(1)
            } else {
                idx.checked_add(1)
            }
            .filter(|i| *i < history.len())
            .ok_or("No history entry in that direction")?;
            p.go_history(dest, 10000).map_err(err)?;
        }
        "resize" => p
            .set_viewport(Viewport {
                width: n("width"),
                height: n("height"),
                scale: 1.,
            })
            .map_err(err)?,
        "scroll" => p.scroll_to(Point { x: n("x"), y: n("y") }).map_err(err)?,
        "press" => {
            if p.host().focused.get().is_some_and(|x| sensitive(p, x)) {
                return Err("Cannot send keys to a private input".into());
            }
            p.press(s["key"].as_str().unwrap()).map_err(err)?;
        }
        "settle" => {
            if !p.pump(5000).map_err(err)? {
                return Err("Page did not settle".into());
            }
        }
        "screenshot" => (),
        "wait" | "expect" => {
            if op == "expect" {
                settle(p, web)?;
            }
            expect(p, s, row, op == "wait", web)?;
        }
        "extract" => {
            let nodes = p.query(s["target"].as_str().unwrap()).map_err(err)?;
            if nodes.len() > 500 {
                return Err("Narrow the selector to 500 matches".into());
            }
            let d = p.host().doc.borrow();
            let mut values = Vec::new();
            let mut bytes = 0;
            for node in nodes {
                if sensitive(p, node) {
                    return Err("Input is private".into());
                }
                let v = if let Some(a) = s["attribute"].as_str() {
                    json!(d.attr(node, a))
                } else {
                    json!(d.text_content(node))
                };
                bytes += v.as_str().map_or(0, str::len);
                if bytes > 262144 {
                    return Err("Extraction exceeds 256 KiB".into());
                }
                values.push(v);
            }
            row["data"] = json!(values);
        }
        "read" => {
            let fmt = s["format"].as_str().unwrap();
            let body = if fmt == "html" {
                p.html()
            } else {
                p.read(
                    match fmt {
                        "snapshot" => Reading::Snapshot,
                        "text" => Reading::Text,
                        "markdown" => Reading::Markdown,
                        "links" => Reading::Links,
                        "tables" => Reading::Tables,
                        _ => unreachable!(),
                    },
                    false,
                )
                .map_err(err)?
            };
            if body.len() > 262144 {
                return Err("Reading exceeds 256 KiB. Use extract on a smaller region".into());
            }
            row["data"] = if matches!(fmt, "links" | "tables") {
                serde_json::from_str(&body).map_err(|_| "Malformed structured reading")?
            } else {
                json!(body)
            };
        }
        _ => target_action(p, s, row, op)?,
    }
    errors(p, web)
}

pub fn settle(p: &mut Page, web: bool) -> Check<()> {
    if !p.pump(2000).map_err(err)? {
        return Err("Page did not settle within two seconds".into());
    }
    errors(p, web)
}
fn errors(p: &Page, web: bool) -> Check<()> {
    let report = p.last_report();
    if report.status >= 400 {
        return Err(format!("HTTP {}", report.status));
    }
    // A short synthetic diagnostic is useful locally. Avoid storing arbitrary remote messages or URLs.
    let describe = |kind: &str, detail: &str| {
        if web {
            return kind.to_string();
        }
        let first = detail.split(['?', '#']).next().unwrap_or("");
        let safe: String = first
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(140)
            .collect();
        format!("{kind}. {safe}")
    };
    if let Some(m) = report
        .console
        .iter()
        .chain(p.host().console.borrow().iter())
        .find(|m| m.level == "error")
    {
        return Err(describe("Console error", &m.text));
    }
    if let Some(m) = report.script_errors.first() {
        return Err(describe("Script error", m));
    }
    if let Some(m) = report.failed_requests.first() {
        return Err(describe("Request failed", m));
    }
    Ok(())
}
