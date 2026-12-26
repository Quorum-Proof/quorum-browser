// Validate the whole plan before navigation. A misspelled expectation must never become a no-op.
use super::{Check, ROOT};
use serde_json::Value as Json;
pub const CONDITIONS: &[&str] = &[
    "text",
    "contains",
    "value",
    "count",
    "checked",
    "focused",
    "disabled",
    "visible",
    "attribute",
    "title",
    "url",
];
pub const READS: &[&str] = &["text", "snapshot", "markdown", "tables", "links", "html"];
pub fn link(raw: &str, web: bool) -> Check<String> {
    let u = if web {
        url::Url::parse(raw)
    } else {
        if !raw.starts_with('/') {
            return Err("Offline pages use paths beginning with /".into());
        }
        url::Url::parse(ROOT).unwrap().join(raw)
    }
    .map_err(|_| "Invalid page address")?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || (!web && u.origin().ascii_serialization() != ROOT)
    {
        return Err("Use an offline fixture path or opt into public HTTPS with --web".into());
    }
    Ok(u.to_string())
}

fn string<'a>(v: &'a Json, key: &str, max: usize) -> Check<&'a str> {
    v[key]
        .as_str()
        .filter(|s| s.len() <= max && (key == "value" || key == "text" || !s.trim().is_empty()))
        .ok_or_else(|| format!("Invalid or missing {key}"))
}
fn number(v: &Json, key: &str, lo: u64, hi: u64) -> Check<()> {
    if v[key].as_u64().is_some_and(|n| (lo..=hi).contains(&n)) {
        Ok(())
    } else {
        Err(format!("{key} must be an integer between {lo} and {hi}"))
    }
}
fn tab(v: &Json) -> Check<()> {
    let t = string(v, "tab", 32)?;
    if !t.bytes().all(|x| x.is_ascii_alphanumeric() || b"_-".contains(&x)) {
        return Err("Use short alphanumeric tab names".into());
    }
    Ok(())
}
fn keys(v: &Json, accepted: &[&str]) -> Check<()> {
    for key in v.as_object().ok_or("Expected an object")?.keys() {
        if !accepted.contains(&key.as_str()) {
            return Err(format!("Unknown field {key:.60}"));
        }
    }
    Ok(())
}

pub fn validate(v: &Json, web: bool) -> Check<()> {
    keys(v, &["name", "pages", "steps"])?;
    if v.get("name").is_some() {
        string(v, "name", 100)?;
    }
    if let Some(pages) = v.get("pages") {
        if web {
            return Err("Fixture pages cannot be mixed with --web".into());
        }
        let pages = pages
            .as_object()
            .filter(|p| p.len() <= 32)
            .ok_or("Provide at most 32 fixture paths")?;
        for (path, body) in pages {
            let u = link(path, false)?;
            if !body.is_string() || path.contains('#') || u != format!("{ROOT}{path}") {
                return Err("Expected canonical fixture paths and HTML strings".into());
            }
        }
    }
    let steps = v["steps"]
        .as_array()
        .filter(|s| (1..=128).contains(&s.len()))
        .ok_or("Use 1 to 128 steps")?;
    if steps[0]["op"] != "open" {
        return Err("First step must open a page".into());
    }
    for (i, s) in steps.iter().enumerate() {
        step(s, web).map_err(|e| format!("Step {}. {e}", i + 1))?;
        if !web && s["op"] == "open" {
            let u = link(s["url"].as_str().unwrap(), false)?;
            let path = u[ROOT.len()..].split('#').next().unwrap_or("");
            if v["pages"].get(path).is_none() {
                return Err(format!("Step {}. Missing offline fixture for this path", i + 1));
            }
        }
    }
    Ok(())
}

fn step(s: &Json, web: bool) -> Check<()> {
    let op = string(s, "op", 24)?;
    let mut fields = vec!["op", "label"];
    if s.get("label").is_some() {
        string(s, "label", 120)?;
    }
    match op {
        "open" => {
            fields.extend(["url", "tab"]);
            link(string(s, "url", 4096)?, web)?;
            if s.get("tab").is_some() {
                tab(s)?;
            }
        }
        "switch" => {
            fields.push("tab");
            tab(s)?;
        }
        "close" | "back" | "forward" | "reload" | "screenshot" | "settle" => {}
        "click" | "hover" | "focus" | "check" | "uncheck" | "clear" | "scroll_into_view" => {
            fields.push("target")
        }
        "fill" | "select" | "type" => {
            fields.extend(["target", "value"]);
            string(s, "value", 4096)?;
        }
        "press" => {
            fields.push("key");
            string(s, "key", 48)?;
        }
        "resize" => {
            fields.extend(["width", "height"]);
            for k in ["width", "height"] {
                number(s, k, 160, 2400)?;
            }
        }
        "scroll" => {
            fields.extend(["x", "y"]);
            for k in ["x", "y"] {
                number(s, k, 0, 1000000)?;
            }
        }
        "read" => {
            fields.push("format");
            if !READS.contains(&string(s, "format", 16)?) {
                return Err("Unknown reading format".into());
            }
        }
        "extract" => {
            fields.push("target");
            if s.get("attribute").is_some() {
                string(s, "attribute", 128)?;
                fields.push("attribute");
            }
        }
        "expect" | "wait" => {
            let conditions: Vec<_> = CONDITIONS
                .iter()
                .copied()
                .filter(|k| s.get(*k).is_some())
                .collect();
            if op == "wait" {
                fields.extend(["timeout_ms", "stable_ms"]);
                if s.get("stable_ms").is_some() {
                    number(s, "stable_ms", 0, 10000)?;
                    if s["stable_ms"].as_u64().unwrap() >= s["timeout_ms"].as_u64().unwrap_or(2000) {
                        return Err("Stability period must fit the wait timeout".into());
                    }
                }
                if s.get("timeout_ms").is_some() {
                    number(s, "timeout_ms", 1, 15000)?;
                }
            }
            if conditions.len() == 1 {
                let k = conditions[0];
                fields.push(k);
                match k {
                    "count" => number(s, k, 0, 1000000)?,
                    "checked" | "focused" | "disabled" | "visible" => {
                        if !s[k].is_boolean() {
                            return Err(format!("{k} must be true or false"));
                        }
                    }
                    "attribute" => {
                        string(s, k, 128)?;
                        fields.push("equals");
                        if !s["equals"].is_string() && s.get("equals") != Some(&Json::Null) {
                            return Err("Attribute checks need equals".into());
                        }
                    }
                    _ => {
                        string(s, k, 16384)?;
                    }
                }
                if !matches!(k, "title" | "url") {
                    fields.push("target");
                }
            } else if conditions.is_empty() && op == "wait" {
                fields.push("target");
            } else {
                return Err("Supply one condition".into());
            }
        }
        _ => return Err("Unknown action".into()),
    }
    if fields.contains(&"target") {
        string(s, "target", 512)?;
    }
    keys(s, &fields)
}
