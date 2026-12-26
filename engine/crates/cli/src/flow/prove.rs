//! Built-in twin run. Only the fixture changes. Both versions execute identical assertions.
use super::{plan, run, Check, J};
use serde_json::json;
use std::io::Write;
const FORM: &str = include_str!("../../../../tools/flows/dispatch.html");
const START: &str = include_str!("../../../../tools/flows/dispatch.json");
fn make(quantity: u32, defect: bool) -> Check<J> {
    let mut plan: J = serde_json::from_str(START).map_err(|_| "Bundled workflow could not be read")?;
    let html = if defect {
        FORM.replacen("loss=0;", "loss=1;", 1)
    } else {
        FORM.into()
    };
    plan["pages"] = json!({"/dispatch":html});
    for step in plan["steps"].as_array_mut().unwrap() {
        match (step["op"].as_str(), step["target"].as_str()) {
            (Some("fill"), Some("#unit")) => step["value"] = json!(quantity.to_string()),
            (Some("expect"), Some("#reserved")) => step["text"] = json!(quantity.to_string()),
            (Some("expect"), Some("#balance")) if step["text"] != "24" => {
                step["text"] = json!((24 - quantity).to_string())
            }
            _ => (),
        }
    }
    plan::validate(&plan, false)?;
    Ok(plan)
}
fn test(quantity: u32, frames: bool) -> Check<J> {
    let clean = make(quantity, false)?;
    let changed = make(quantity, true)?;
    let a = run(&clean, false, frames, &[])?;
    let b = run(&changed, false, frames, &[])?;
    let last = b["steps"]
        .as_array()
        .and_then(|s| s.last())
        .ok_or("Missing comparison step")?;
    let ok = clean["steps"] == changed["steps"]
        && clean["pages"] != changed["pages"]
        && a["ok"] == true
        && a["checks"] == 4
        && b["ok"] == false
        && b["checks"] == 3
        && last["target"] == "#balance"
        && last["index"] == b["planned"]
        && last["error"] == "Observed value differs"
        && last["actual"] == (23 - quantity).to_string()
        && last["expected"] == (24 - quantity).to_string();
    Ok(json!({"schema":"anvil.compare/1","ok":ok,"quantity":quantity,"reference":a,"changed":b}))
}
pub fn command(q: u32, frames: bool, summary: bool, out: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if !anvil_sandbox::enter(&Default::default()).is_ok_and(|s| s.files && s.syscalls) {
        let _ = writeln!(stderr, "The offline sandbox is unavailable.");
        return 1;
    }
    let data = test(q, frames).unwrap_or_else(|e| json!({"ok":false,"error":e}));
    if summary && data["ok"] == true {
        let expected = 24 - q;
        let observed = 23 - q;
        return if writeln!(out,"Anvil {}   /   Offline reservation test\n\nReserved {q} of 24 kits. Both pages confirmed pickup.\nReference passed. {expected} kits remain.\nAnvil caught the planted error at step 10. The changed page shows {observed} kits.\n\nSave both replays with ./anvil prove {q} --frames > replay.json\nOpen replay.json with Open Anvil.html.",env!("CARGO_PKG_VERSION")).is_ok(){0}else{1};
    }
    if serde_json::to_writer(&mut *out, &data).is_err() || writeln!(out).is_err() {
        return 1;
    }
    if data["ok"] == true {
        0
    } else {
        1
    }
}
