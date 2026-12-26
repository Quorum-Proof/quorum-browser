use crate::util::{node_val, opt_node_val};
use crate::Host;
use anvil_dom::{Document, Element, NodeData};
use anvil_types::*;
use std::collections::{BTreeMap, HashMap};

pub const MAX_MUTATIONS: usize = 10_000;

pub fn push_mutation(host: &Host, record: Value) {
    if !host.observing_mutations.get() {
        return;
    }
    let mut q = host.mutations.borrow_mut();
    if q.len() >= MAX_MUTATIONS {
        q.pop_front();
    }
    q.push_back(record);
}

#[allow(clippy::too_many_arguments)]
fn make_record(
    kind: &str,
    target: NodeId,
    added: &[NodeId],
    removed: &[NodeId],
    prev: Option<NodeId>,
    next: Option<NodeId>,
    name: Option<&str>,
    old: Option<&str>,
) -> Value {
    let mut m = BTreeMap::new();
    m.insert("type".into(), Value::Str(kind.into()));
    m.insert("target".into(), node_val(target));
    m.insert(
        "added".into(),
        Value::List(added.iter().copied().map(node_val).collect()),
    );
    m.insert(
        "removed".into(),
        Value::List(removed.iter().copied().map(node_val).collect()),
    );
    m.insert("prev".into(), opt_node_val(prev));
    m.insert("next".into(), opt_node_val(next));
    m.insert(
        "name".into(),
        name.map(|s| Value::Str(s.into())).unwrap_or(Value::Null),
    );
    m.insert(
        "old".into(),
        old.map(|s| Value::Str(s.into())).unwrap_or(Value::Null),
    );
    Value::Map(m)
}

pub fn record_child_list(
    host: &Host,
    target: NodeId,
    added: &[NodeId],
    removed: &[NodeId],
    prev: Option<NodeId>,
    next: Option<NodeId>,
) {
    if !host.observing_mutations.get() {
        return;
    }
    push_mutation(
        host,
        make_record("childList", target, added, removed, prev, next, None, None),
    );
}

pub fn record_attribute(host: &Host, target: NodeId, name: &str, old: Option<&str>) {
    if !host.observing_mutations.get() {
        return;
    }
    push_mutation(
        host,
        make_record("attributes", target, &[], &[], None, None, Some(name), old),
    );
}

pub fn record_character_data(host: &Host, target: NodeId, old: &str) {
    if !host.observing_mutations.get() {
        return;
    }
    push_mutation(
        host,
        make_record(
            "characterData",
            target,
            &[],
            &[],
            None,
            None,
            None,
            Some(old),
        ),
    );
}

pub fn normalize_ns(ns: Option<&str>) -> Result<&'static str> {
    match ns {
        None | Some("") | Some("html") | Some("http://www.w3.org/1999/xhtml") => Ok("html"),
        Some("svg") | Some("http://www.w3.org/2000/svg") => Ok("svg"),
        Some("mathml") | Some("http://www.w3.org/1998/Math/MathML") => Ok("mathml"),
        Some(other) => Err(Error::new(
            ErrorKind::Unsupported,
            format!("create_element: unsupported namespace '{other}'"),
        )),
    }
}

pub fn is_valid_tag_name(tag: &str) -> bool {
    let mut chars = tag.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let valid_start = first.is_ascii_alphabetic()
        || first == '_'
        || first == ':'
        || (first as u32 >= 0x80 && !first.is_control());
    if !valid_start {
        return false;
    }
    chars.all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | ':')
            || (c as u32 >= 0x80 && !c.is_control())
    })
}

pub fn is_valid_attr_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    ' ' | '\t' | '\n' | '\r' | '\x0C' | '/' | '>' | '=' | '"' | '\''
                )
        })
}

pub fn can_attach_shadow(el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    if el.tag.contains('-') {
        return true;
    }
    matches!(
        el.tag.as_str(),
        "article"
            | "aside"
            | "blockquote"
            | "body"
            | "div"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "main"
            | "nav"
            | "p"
            | "section"
            | "span"
    )
}

pub fn siblings_of(doc: &Document, parent: NodeId, child: NodeId) -> (Option<NodeId>, Option<NodeId>) {
    let kids = doc.children(parent);
    let Some(pos) = kids.iter().position(|&c| c == child) else {
        return (None, None);
    };
    let prev = pos.checked_sub(1).map(|i| kids[i]);
    let next = kids.get(pos + 1).copied();
    (prev, next)
}

pub fn slice_siblings(
    doc: &Document,
    parent: NodeId,
    first: NodeId,
    last: NodeId,
) -> (Option<NodeId>, Option<NodeId>) {
    let kids = doc.children(parent);
    let prev = kids
        .iter()
        .position(|&c| c == first)
        .and_then(|i| i.checked_sub(1))
        .map(|i| kids[i]);
    let next = kids
        .iter()
        .position(|&c| c == last)
        .and_then(|i| kids.get(i + 1).copied());
    (prev, next)
}

pub fn clear_focus_if_inside(host: &Host, doc: &Document, removed: NodeId) {
    if let Some(focused) = host.focused.get() {
        if doc.get(focused).is_some() && doc.is_ancestor(removed, focused) {
            host.focused.set(None);
        }
    }
}

pub fn ancestor_path(doc: &Document, start: NodeId) -> Vec<NodeId> {
    let mut path = Vec::new();
    let mut cur = Some(start);
    let limit = doc.len();
    while let Some(id) = cur {
        if path.len() >= limit {
            break;
        }
        path.push(id);
        cur = doc.parent(id);
    }
    path.reverse();
    path
}

fn clone_single_node(
    doc: &mut Document,
    form_values: &mut HashMap<NodeId, String>,
    src: NodeId,
    deep: bool,
) -> Result<(NodeId, Option<(NodeId, NodeId)>)> {
    let data = doc.node(src).data.clone();
    let (new_data, template_pair) = match data {
        NodeData::Document => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "clone: cannot clone Document node",
            ));
        }
        NodeData::Element(e) => {
            let src_tpl = e.template;
            let is_html_template = e.ns == "html" && e.tag == "template";
            let mut cloned_el = Element {
                checked: e.checked,
                script_started: e.script_started,
                tag: e.tag,
                ns: e.ns,
                attrs: e.attrs,
                template: None,
                shadow_root: None,
            };
            let tpl_pair = if let Some(tpl_id) = src_tpl {
                let new_tpl = doc.create(NodeData::Fragment);
                cloned_el.template = Some(new_tpl);
                if deep {
                    Some((tpl_id, new_tpl))
                } else {
                    None
                }
            } else if is_html_template {
                cloned_el.template = Some(doc.create(NodeData::Fragment));
                None
            } else {
                None
            };
            (NodeData::Element(cloned_el), tpl_pair)
        }
        other => (other, None),
    };
    let new_id = doc.create(new_data);
    doc.clone_node_metadata(src, new_id);
    if let Some(v) = form_values.get(&src).cloned() {
        form_values.insert(new_id, v);
    }
    Ok((new_id, template_pair))
}

/// Iteratively clones `root` (and all descendants if `deep`) to avoid stack overflow on deep trees.
pub fn clone_subtree(
    doc: &mut Document,
    form_values: &mut HashMap<NodeId, String>,
    root: NodeId,
    deep: bool,
) -> Result<NodeId> {
    let (cloned_root, root_tpl) = clone_single_node(doc, form_values, root, deep)?;
    if !deep {
        return Ok(cloned_root);
    }

    let mut stack: Vec<(NodeId, NodeId)> = Vec::new();
    if let Some(pair) = root_tpl {
        stack.push(pair);
    }
    stack.push((root, cloned_root));

    while let Some((src_parent, dst_parent)) = stack.pop() {
        let kids = doc.children(src_parent).to_vec();
        let mut child_pairs = Vec::with_capacity(kids.len());
        for child in kids {
            let (cloned_child, tpl_pair) = clone_single_node(doc, form_values, child, true)?;
            doc.append(dst_parent, cloned_child);
            if let Some(pair) = tpl_pair {
                stack.push(pair);
            }
            child_pairs.push((child, cloned_child));
        }
        // Push in reverse so traversal stays in document order.
        for pair in child_pairs.into_iter().rev() {
            stack.push(pair);
        }
    }

    Ok(cloned_root)
}

pub fn default_form_value(doc: &Document, id: NodeId) -> Option<String> {
    let el = doc.element(id)?;
    if el.ns != "html" {
        return Some(doc.attr(id, "value").unwrap_or("").to_string());
    }
    let val = match el.tag.as_str() {
        "textarea" => doc.text_content(id),
        "select" => {
            let mut first_opt: Option<NodeId> = None;
            let mut selected_opt: Option<NodeId> = None;
            for n in doc.walk(id).into_iter().skip(1) {
                if let Some(child_el) = doc.element(n) {
                    if child_el.ns == "html" && child_el.tag == "option" {
                        if first_opt.is_none() {
                            first_opt = Some(n);
                        }
                        if doc.attr(n, "selected").is_some() {
                            selected_opt = Some(n);
                        }
                    }
                }
            }
            match selected_opt.or(first_opt) {
                Some(opt) => doc
                    .attr(opt, "value")
                    .map(str::to_string)
                    .unwrap_or_else(|| doc.text_content(opt)),
                None => String::new(),
            }
        }
        "option" => doc
            .attr(id, "value")
            .map(str::to_string)
            .unwrap_or_else(|| doc.text_content(id)),
        "input" => {
            if let Some(v) = doc.attr(id, "value") {
                v.to_string()
            } else if matches!(
                doc.attr(id, "type").map(|t| t.to_ascii_lowercase()).as_deref(),
                Some("checkbox" | "radio")
            ) {
                "on".to_string()
            } else {
                String::new()
            }
        }
        _ => doc.attr(id, "value").unwrap_or("").to_string(),
    };
    Some(val)
}
