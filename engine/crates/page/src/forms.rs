//! Form controls and submission: which values a form sends and the request it makes.
use crate::urls;
use anvil_dom::Document;
use anvil_types::*;
use std::collections::HashMap;

pub fn is_disabled(doc: &Document, n: NodeId) -> bool { doc.attr(n, "disabled").is_some() }

pub fn input_type(doc: &Document, n: NodeId) -> String {
    doc.attr(n, "type").map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).unwrap_or_else(|| "text".into())
}

/// Explicit form references take priority over parser association and ancestry.
pub fn form_owner(doc: &Document, n: NodeId) -> Option<NodeId> {
    if let Some(id) = doc.attr(n, "form") {
        if id.is_empty() { return None; }
        return doc.find_by_id(Document::ROOT, id).filter(|&m| doc.tag(m) == "form");
    }
    if let Some(form) = doc.parser_form_owner(n) { return Some(form); }
    let mut cur = doc.parent(n);
    while let Some(p) = cur { if doc.tag(p) == "form" { return Some(p) } cur = doc.parent(p) }
    None
}

pub fn is_submit_button(doc: &Document, n: NodeId) -> bool {
    match doc.tag(n) {
        "button" => matches!(doc.attr(n, "type").map(|t| t.trim().to_ascii_lowercase()).as_deref(), None | Some("") | Some("submit")),
        "input" => matches!(input_type(doc, n).as_str(), "submit" | "image"),
        _ => false,
    }
}

/// Text-like controls a person types into.
pub fn is_text_input(doc: &Document, n: NodeId) -> bool {
    match doc.tag(n) {
        "textarea" => true,
        "input" => matches!(input_type(doc, n).as_str(), "text" | "search" | "url" | "tel" | "email" | "password" | "number" | "date" | "time" | "datetime-local" | "month" | "week"),
        _ => false,
    }
}

pub fn option_value(doc: &Document, o: NodeId) -> String {
    doc.attr(o, "value").map(String::from).unwrap_or_else(|| doc.text_content(o).split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn options(doc: &Document, select: NodeId) -> Vec<NodeId> {
    doc.walk(select).into_iter().filter(|&o| doc.tag(o) == "option").collect()
}

/// A control's current value: what was typed or set, else its markup default.
pub fn value(doc: &Document, values: &HashMap<NodeId, String>, n: NodeId) -> String {
    if let Some(v) = values.get(&n) { return v.clone() }
    match doc.tag(n) {
        "textarea" => doc.text_content(n),
        "select" => {
            let opts = options(doc, n);
            let chosen = opts.iter().find(|&&o| doc.attr(o, "selected").is_some()).or(if doc.attr(n, "multiple").is_some() { None } else { opts.first() });
            chosen.map(|&o| option_value(doc, o)).unwrap_or_default()
        }
        "input" if matches!(input_type(doc, n).as_str(), "checkbox" | "radio") => doc.attr(n, "value").unwrap_or("on").to_string(),
        _ => doc.attr(n, "value").unwrap_or("").to_string(),
    }
}

pub fn checked(doc: &Document, n: NodeId) -> bool { doc.is_checked(n) }

/// The controls that belong to `form`, in document order.
pub fn controls(doc: &Document, form: NodeId) -> Vec<NodeId> {
    doc.walk(Document::ROOT).into_iter()
        .filter(|&n| matches!(doc.tag(n), "input" | "select" | "textarea" | "button") && form_owner(doc, n) == Some(form))
        .collect()
}

/// Name/value pairs the form sends, per the standard's "constructing the entry list".
pub fn entries(doc: &Document, values: &HashMap<NodeId, String>, form: NodeId, submitter: Option<NodeId>) -> Vec<(String, String)> {
    let mut out = vec![];
    for n in controls(doc, form) {
        if is_disabled(doc, n) { continue }
        let tag = doc.tag(n);
        let ty = input_type(doc, n);
        if tag == "input" && ty == "image" {
            if Some(n) == submitter {
                let name = doc.attr(n, "name").unwrap_or("");
                let p = if name.is_empty() { String::new() } else { format!("{name}.") };
                out.push((format!("{p}x"), "0".into()));
                out.push((format!("{p}y"), "0".into()));
            }
            continue;
        }
        let Some(name) = doc.attr(n, "name").filter(|s| !s.is_empty()) else { continue };
        let name = name.to_string();
        match tag {
            "button" => { if Some(n) == submitter { out.push((name, doc.attr(n, "value").unwrap_or("").into())) } }
            "input" => match ty.as_str() {
                "submit" => { if Some(n) == submitter { out.push((name, doc.attr(n, "value").unwrap_or("Submit").into())) } }
                "reset" | "button" => {}
                "checkbox" | "radio" => { if checked(doc, n) { out.push((name, value(doc, values, n))) } }
                "file" => out.push((name, String::new())),
                _ => {
                    let v = value(doc, values, n);
                    out.push((name, if ty == "hidden" { v } else { v.replace(['\r', '\n'], "") }));
                }
            },
            "select" => {
                if let Some(v) = values.get(&n) { out.push((name, v.clone())); continue }
                let opts = options(doc, n);
                let sel: Vec<_> = opts.iter().filter(|&&o| doc.attr(o, "selected").is_some() && !is_disabled(doc, o)).collect();
                if sel.is_empty() {
                    if doc.attr(n, "multiple").is_none() { if let Some(&o) = opts.first() { out.push((name, option_value(doc, o))) } }
                } else {
                    let take = if doc.attr(n, "multiple").is_some() { sel.len() } else { 1 };
                    for &&o in sel.iter().take(take) { out.push((name.clone(), option_value(doc, o))) }
                }
            }
            "textarea" => out.push((name, value(doc, values, n).replace("\r\n", "\n").replace('\n', "\r\n"))),
            _ => {}
        }
    }
    out
}

/// The first required control left empty, for the "please fill in this field" check.
pub fn first_invalid(doc: &Document, values: &HashMap<NodeId, String>, form: NodeId) -> Option<NodeId> {
    if doc.attr(form, "novalidate").is_some() { return None }
    let ctl = controls(doc, form);
    ctl.iter().copied().find(|&n| {
        if is_disabled(doc, n) || doc.attr(n, "required").is_none() { return false }
        match (doc.tag(n), input_type(doc, n).as_str()) {
            ("input", "checkbox") => !checked(doc, n),
            ("input", "radio") => {
                let name = doc.attr(n, "name");
                !ctl.iter().any(|&m| doc.tag(m) == "input" && input_type(doc, m) == "radio" && doc.attr(m, "name") == name && checked(doc, m))
            }
            ("input", "submit" | "button" | "reset" | "image" | "hidden") | ("button", _) => false,
            _ => value(doc, values, n).is_empty(),
        }
    })
}

fn sub_attr(doc: &Document, form: NodeId, submitter: Option<NodeId>, sub: &str, attr: &str) -> Option<String> {
    submitter.and_then(|s| doc.attr(s, sub)).or_else(|| doc.attr(form, attr)).map(|s| s.trim().to_string())
}

/// The navigation a submission makes. Err for methods we don't do (`dialog`).
pub fn build_request(doc: &Document, values: &HashMap<NodeId, String>, form: NodeId, submitter: Option<NodeId>, doc_url: &str) -> Result<Request> {
    let base = urls::base_url(doc, doc_url);
    let action = sub_attr(doc, form, submitter, "formaction", "action").filter(|a| !a.is_empty());
    let url = match action { Some(a) => urls::resolve(&base, &a).ok_or_else(|| Error::new(ErrorKind::Parse, format!("bad form action {a:?}")))?, None => doc_url.to_string() };
    let method = sub_attr(doc, form, submitter, "formmethod", "method").unwrap_or_default().to_ascii_lowercase();
    let enctype = sub_attr(doc, form, submitter, "formenctype", "enctype").unwrap_or_default().to_ascii_lowercase();
    let data = entries(doc, values, form, submitter);
    match method.as_str() {
        "dialog" => Err(Error::new(ErrorKind::Unsupported, "form method=dialog is not supported")),
        "post" => {
            let mut req = Request::get(url, ResourceKind::Document);
            req.method = "POST".into();
            let (ct, body) = match enctype.as_str() {
                "multipart/form-data" => multipart(&data),
                "text/plain" => ("text/plain".into(), data.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect::<String>().into_bytes()),
                _ => ("application/x-www-form-urlencoded".into(), urlencode(&data).into_bytes()),
            };
            req.headers.push(("Content-Type".into(), ct));
            req.body = Some(body);
            Ok(req)
        }
        _ => {
            let mut u = url::Url::parse(&url).map_err(|e| Error::new(ErrorKind::Parse, e.to_string()))?;
            if matches!(u.scheme(), "http" | "https" | "file" | "data") || u.scheme() == "about" {
                u.set_query(Some(&urlencode(&data)));
            }
            Ok(Request::get(String::from(u), ResourceKind::Document))
        }
    }
}

pub fn urlencode(data: &[(String, String)]) -> String {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in data { s.append_pair(k, v); }
    s.finish()
}

fn multipart(data: &[(String, String)]) -> (String, Vec<u8>) {
    let boundary = format!("----AnvilFormBoundary{:016x}", data.len() as u64 ^ 0x5eed_f00d_cafe_b0ba);
    let esc = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
    let mut body = Vec::new();
    for (k, v) in data {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n", esc(k)).as_bytes());
        body.extend_from_slice(v.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(d: &mut Document, p: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
        let n = d.create_element(tag);
        for (k, v) in attrs { d.set_attr(n, k, v) }
        d.append(p, n);
        n
    }
    #[test] fn builds_entries_and_requests() {
        let mut d = Document::new();
        let f = el(&mut d, Document::ROOT, "form", &[("action", "/search"), ("id", "f")]);
        let q = el(&mut d, f, "input", &[("name", "q"), ("value", "old")]);
        el(&mut d, f, "input", &[("name", "off"), ("disabled", "")]);
        el(&mut d, f, "input", &[("type", "checkbox"), ("name", "c1"), ("checked", "")]);
        el(&mut d, f, "input", &[("type", "checkbox"), ("name", "c2")]);
        let s = el(&mut d, f, "select", &[("name", "s")]);
        let o1 = el(&mut d, s, "option", &[]);
        let t = d.create_text(" One  ");
        d.append(o1, t);
        el(&mut d, s, "option", &[("value", "2")]);
        let ta = el(&mut d, f, "textarea", &[("name", "t")]);
        let tt = d.create_text("a\nb");
        d.append(ta, tt);
        let go = el(&mut d, f, "button", &[("name", "go"), ("value", "1")]);
        el(&mut d, Document::ROOT, "input", &[("name", "outside"), ("form", "f"), ("value", "x")]);
        let mut vals = HashMap::new();
        vals.insert(q, "a b&c".to_string());
        let e = entries(&d, &vals, f, Some(go));
        let names: Vec<_> = e.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(names, ["q=a b&c", "c1=on", "s=One", "t=a\r\nb", "go=1", "outside=x"]);
        let r = build_request(&d, &vals, f, Some(go), "https://a.test/p?old=1#frag").unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.url, "https://a.test/search?q=a+b%26c&c1=on&s=One&t=a%0D%0Ab&go=1&outside=x");
        d.set_attr(f, "method", "POST");
        let r = build_request(&d, &vals, f, None, "https://a.test/").unwrap();
        assert_eq!((r.method.as_str(), r.body.as_deref()), ("POST", Some(&b"q=a+b%26c&c1=on&s=One&t=a%0D%0Ab&outside=x"[..])));
        d.set_attr(f, "enctype", "multipart/form-data");
        let r = build_request(&d, &vals, f, None, "https://a.test/").unwrap();
        let body = String::from_utf8(r.body.unwrap()).unwrap();
        assert!(body.contains("name=\"q\"\r\n\r\na b&c\r\n") && r.headers[0].1.starts_with("multipart/form-data; boundary="));
        d.set_attr(q, "required", "");
        assert_eq!(first_invalid(&d, &HashMap::new(), f), None, "q has a default value");
        assert_eq!(first_invalid(&d, &[(q, String::new())].into_iter().collect(), f), Some(q));
    }
}
