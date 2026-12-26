//! Link extraction with URL resolution against `base_url`.
use crate::util::{
    attr_ci, collapse_ws, is_non_content_tag, node_text_simple, resolve_url, MAX_DEPTH,
};
use anvil_dom::{Document, NodeData};
use anvil_types::NodeId;
use serde_json::{json, Value};
use url::Url;

pub(crate) fn extract_links(doc: &Document, base_url: &str) -> Value {
    let base_parsed = if base_url.trim().is_empty() {
        None
    } else {
        Url::parse(base_url.trim()).ok()
    };
    let mut out = Vec::new();
    let mut stack = vec![(Document::ROOT, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        if let NodeData::Element(e) = &node.data {
            if is_non_content_tag(&e.tag) {
                continue;
            }
            if matches!(e.tag.as_str(), "a" | "area") {
                if let Some(raw) = attr_ci(doc, id, "href") {
                    let raw_trimmed = raw.trim();
                    if let Some(href) = resolve_url(base_url, raw_trimmed) {
                        let text = link_label(doc, id);
                        let external = match (&base_parsed, Url::parse(&href).ok()) {
                            (Some(b), Some(u))
                                if matches!(u.scheme(), "http" | "https")
                                    && matches!(b.scheme(), "http" | "https") =>
                            {
                                u.origin() != b.origin()
                            }
                            _ => false,
                        };
                        let mut obj = json!({
                            "ref": format!("n{}", id.0),
                            "href": href,
                            "text": text,
                            "external": external,
                        });
                        if let Some(map) = obj.as_object_mut() {
                            if let Some(title) = attr_ci(doc, id, "title") {
                                let t = collapse_ws(title).trim().to_string();
                                if !t.is_empty() {
                                    map.insert("title".into(), Value::String(t));
                                }
                            }
                            if let Some(rel) = attr_ci(doc, id, "rel") {
                                let r = collapse_ws(rel).trim().to_string();
                                if !r.is_empty() {
                                    map.insert("rel".into(), Value::String(r));
                                }
                            }
                        }
                        out.push(obj);
                    }
                }
            }
        }
        for &child in node.children.iter().rev() {
            stack.push((child, depth + 1));
        }
    }
    Value::Array(out)
}

fn link_label(doc: &Document, id: NodeId) -> String {
    let text = node_text_simple(doc, id, true);
    if !text.is_empty() {
        return text;
    }
    if let Some(label) = attr_ci(doc, id, "aria-label") {
        let l = collapse_ws(label).trim().to_string();
        if !l.is_empty() {
            return l;
        }
    }
    // Fall back to descendant image alt text (e.g. linked logo).
    let mut stack = doc.children(id).iter().rev().copied().collect::<Vec<_>>();
    let mut depth_guard = 0usize;
    while let Some(nid) = stack.pop() {
        depth_guard += 1;
        if depth_guard > MAX_DEPTH * 4 {
            break;
        }
        if doc.tag(nid) == "img" {
            if let Some(alt) = attr_ci(doc, nid, "alt") {
                let a = collapse_ws(alt).trim().to_string();
                if !a.is_empty() {
                    return a;
                }
            }
        }
        if let Some(n) = doc.get(nid) {
            stack.extend(n.children.iter().rev().copied());
        }
    }
    if let Some(alt) = attr_ci(doc, id, "alt") {
        let a = collapse_ws(alt).trim().to_string();
        if !a.is_empty() {
            return a;
        }
    }
    String::new()
}
