//! Small structured operations. No downloads are written to disk.
use crate::text::frame_untrusted;
use crate::tools::{opt_bool, opt_str, opt_u64, req_str, text_result};
use anvil_types::{DialogAnswer, PageApi, Viewport};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub const EXTRA: &[&str] = &[
    "hover",
    "focus",
    "fill",
    "select",
    "check",
    "resize",
    "history",
    "dialog",
    "downloads",
];
pub fn definitions() -> Vec<Value> {
    EXTRA.iter().map(|&op|{
        let mut props=json!({"tab":{"type":"string"}});
        let mut required=vec!["tab"];
        let string=json!({"type":"string"});
        let boolean=json!({"type":"boolean"});
        if matches!(op,"hover"|"focus"|"fill"|"select"|"check"){
            props["target"]=string.clone();required.push("target");
        }
        let desc=match op {
            "hover"=>"Hover over one unobstructed target.",
            "focus"=>"Focus an enabled control.",
            "fill"|"select"=>{
                props["value"]=string;required.push("value");
                if op=="fill"{"Replace text in an editable field. Use an empty string to clear it."}else{"Choose an enabled option by value."}
            }
            "check"=>{props["checked"]=boolean;required.push("checked");"Set a checkbox or choose a radio button."}
            "resize"=>{for k in ["width","height"]{props[k]=json!({"type":"integer","minimum":160,"maximum":2400});required.push(k);}"Resize the tab viewport in CSS pixels."}
            "history"=>{props["action"]=json!({"enum":["list","back","forward"]});required.push("action");"List or move through this tab's history."}
            "dialog"=>{props["message"]=string.clone();props["accept"]=boolean;props["text"]=string;required.extend(["message","accept"]);"Answer the next dialog on this URL once, only if its message matches exactly. Other dialogs are dismissed."}
            _=>"Consume a list of download names, MIME types and sizes. No content is saved."
        };
        json!({"name":op,"description":desc,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
    }).collect()
}
pub fn perform(
    tab: &str,
    p: &mut dyn PageApi,
    op: &str,
    a: &Value,
    mismatch: &Arc<AtomicBool>,
) -> Result<Value, String> {
    let err = |e: anvil_types::Error| e.to_string();
    match op {
        "resize" => {
            let mut v = Viewport::default();
            for (k, d) in [("width", &mut v.width), ("height", &mut v.height)] {
                let n = opt_u64(a, k, 0)?;
                if !(160..=2400).contains(&n) {
                    return Err("Viewport must be 160 to 2400 CSS px".into());
                }
                *d = n as f32;
            }
            p.set_viewport(v).map_err(err)?;
        }
        "history" => {
            let (index, entries) = p.history().map_err(err)?;
            let dest = match req_str(a, "action")? {
                "list" => {
                    let body =
                        json!({"index":index,"entries":entries.iter().map(|h|&h.title).collect::<Vec<_>>()});
                    return Ok(text_result(frame_untrusted(
                        "history",
                        tab,
                        &p.url(),
                        &body.to_string(),
                        0,
                        32768,
                    )));
                }
                "back" => index.checked_sub(1),
                "forward" => index.checked_add(1),
                _ => return Err("Use list, back or forward".into()),
            }
            .filter(|&n| n < entries.len())
            .ok_or("No such history entry")?;
            if let Some(report) = p.go_history(dest, 10000).map_err(err)? {
                if report.status >= 400
                    || !report.script_errors.is_empty()
                    || !report.failed_requests.is_empty()
                {
                    return Err("History page did not load cleanly".into());
                }
            }
        }
        "dialog" => {
            let message = req_str(a, "message")?.to_owned();
            let accept = a
                .get("accept")
                .and_then(Value::as_bool)
                .ok_or("Expected accept boolean")?;
            let text = opt_str(a, "text")?.map(String::from);
            let url = p.url();
            let used = AtomicBool::new(false);
            let missed = Arc::clone(mismatch);
            p.set_dialog_handler(Some(Arc::new(move |d| {
                let armed = !used.swap(true, Ordering::Relaxed);
                let matched = armed && d.url == url && d.message == message;
                if armed && !matched {
                    missed.store(true, Ordering::Relaxed);
                }
                DialogAnswer {
                    accept: matched && accept,
                    text: if matched && accept { text.clone() } else { None },
                }
            })))
            .map_err(err)?;
        }
        "downloads" => {
            let events = p
                .take_downloads()
                .into_iter()
                .map(|d| json!({"name":d.suggested_name,"type":d.mime,"bytes":d.body.len()}))
                .collect::<Vec<_>>();
            return Ok(text_result(frame_untrusted(
                "downloads",
                tab,
                &p.url(),
                &json!(events).to_string(),
                0,
                32768,
            )));
        }
        _ => {
            let target = req_str(a, "target")?;
            let (node, _) = crate::tabs::resolve_target_rect(p, target)?;
            let action = if op == "check" {
                if a.get("checked").is_none() {
                    return Err("Provide checked".into());
                }
                if opt_bool(a, "checked", true)? {
                    "check"
                } else {
                    "uncheck"
                }
            } else {
                op
            };
            let input = if matches!(op, "fill" | "select") {
                req_str(a, "value")?
            } else {
                ""
            };
            p.drive_control(node, action, input).map_err(err)?;
        }
    }
    Ok(text_result(format!("Completed {op}.")))
}
