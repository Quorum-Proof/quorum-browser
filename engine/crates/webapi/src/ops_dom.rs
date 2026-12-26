use crate::dom_helpers::*;
use crate::util::*;
use crate::Host;
use anvil_dom::{Document, Element, NodeData};
use anvil_js::Runtime;
use anvil_types::*;
use std::collections::BTreeMap;
use std::rc::Rc;

const DOCUMENT_POSITION_DISCONNECTED: u32 = 1;
const DOCUMENT_POSITION_PRECEDING: u32 = 2;
const DOCUMENT_POSITION_FOLLOWING: u32 = 4;
const DOCUMENT_POSITION_CONTAINS: u32 = 8;
const DOCUMENT_POSITION_CONTAINED_BY: u32 = 16;
const DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: u32 = 32;

pub const OPS: &[(&str, OpFn)] = &[
    ("create_element", create_element),
    ("create_text", create_text),
    ("create_comment", create_comment),
    ("create_instruction", create_instruction),
    ("create_fragment", create_fragment),
    ("node_type", node_type),
    ("tag", tag),
    ("ns", ns),
    ("parent", parent),
    ("children", children),
    ("next", next),
    ("prev", prev),
    ("insert", insert),
    ("remove", remove),
    ("clone", clone),
    ("text", text),
    ("set_style_rules", set_style_rules),
    ("set_text", set_text),
    ("set_text_content", set_text_content),
    ("attr", attr),
    ("attr_namespace", attr_namespace),
    ("set_attr", set_attr),
    ("remove_attr", remove_attr),
    ("attrs", attrs),
    ("inner_html", inner_html),
    ("outer_html", outer_html),
    ("set_inner_html", set_inner_html),
    ("parse_document", parse_document),
    ("parser_form_owner", parser_form_owner),
    ("document_info", document_info),
    ("query", query),
    ("query_one", query_one),
    ("matches", matches),
    ("closest", closest),
    ("contains", contains),
    ("position", position),
    ("template", template),
    ("attach_shadow", attach_shadow),
    ("shadow", shadow),
    ("doctype", doctype),
    ("take_mutations", take_mutations),
    ("observe_mutations", observe_mutations),
    ("form_value", form_value),
    ("set_form_value", set_form_value),
    ("checked", checked),
    ("set_checked", set_checked),
    ("focused", focused),
    ("set_focused", set_focused),
];

pub fn register(rt: &mut Runtime, host: &Rc<Host>) {
    register_ops(rt, host, OPS);
}

pub fn create_element(host: &Host, args: &[Value]) -> Result<Value> {
    let raw_tag = arg_str(args, 0, "create_element")?;
    let ns_str = arg_opt_str(args, 1, "create_element")?;
    if !is_valid_tag_name(raw_tag) {
        return Err(Error::new(
            ErrorKind::Script,
            format!("InvalidCharacterError: invalid element tag '{raw_tag}'"),
        ));
    }
    let ns = normalize_ns(ns_str)?;
    let tag = if ns == "html" {
        raw_tag.to_ascii_lowercase()
    } else {
        raw_tag.to_string()
    };
    let mut doc = host.doc.borrow_mut();
    let template = if ns == "html" && tag == "template" {
        Some(doc.create(NodeData::Fragment))
    } else {
        None
    };
    let id = doc.create(NodeData::Element(Element {
        checked: None,
        script_started: false,
        tag,
        ns,
        attrs: Vec::new(),
        template,
        shadow_root: None,
    }));
    Ok(node_val(id))
}

pub fn create_text(host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "create_text")?;
    let id = host.doc.borrow_mut().create_text(s);
    Ok(node_val(id))
}

pub fn create_comment(host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "create_comment")?;
    let id = host.doc.borrow_mut().create(NodeData::Comment(s.into()));
    Ok(node_val(id))
}

pub fn create_instruction(host: &Host, args: &[Value]) -> Result<Value> {
    let target = arg_str(args, 0, "create_instruction")?;
    let data = arg_str(args, 1, "create_instruction")?;
    if !is_valid_tag_name(target) || data.contains("?>") {
        return Err(Error::new(ErrorKind::Script, "InvalidCharacterError: invalid processing instruction"));
    }
    Ok(node_val(host.doc.borrow_mut().create_instruction(target, data)))
}

pub fn create_fragment(host: &Host, _args: &[Value]) -> Result<Value> {
    let id = host.doc.borrow_mut().create(NodeData::Fragment);
    Ok(node_val(id))
}

pub fn node_type(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "node_type")?;
    let code = match &doc.node(id).data {
        NodeData::Element(_) => 1,
        NodeData::Text(_) => 3,
        NodeData::Comment(_) => if doc.instruction_target(id).is_some() { 7 } else { 8 },
        NodeData::Document => 9,
        NodeData::Doctype { .. } => 10,
        NodeData::Fragment => 11,
    };
    Ok(Value::Num(code as f64))
}

pub fn tag(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "tag")?;
    Ok(match doc.element(id) {
        Some(e) => Value::Str(e.tag.clone()),
        None => doc.instruction_target(id).map_or(Value::Null, |n| Value::Str(n.into())),
    })
}

pub fn ns(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "ns")?;
    Ok(match doc.element(id) {
        Some(e) => Value::Str(e.ns.to_string()),
        None => Value::Null,
    })
}

pub fn parent(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "parent")?;
    Ok(opt_node_val(doc.parent(id)))
}

pub fn children(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "children")?;
    Ok(Value::List(
        doc.children(id).iter().copied().map(node_val).collect(),
    ))
}

pub fn next(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "next")?;
    let Some(p) = doc.parent(id) else {
        return Ok(Value::Null);
    };
    Ok(opt_node_val(siblings_of(&doc, p, id).1))
}

pub fn prev(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "prev")?;
    let Some(p) = doc.parent(id) else {
        return Ok(Value::Null);
    };
    Ok(opt_node_val(siblings_of(&doc, p, id).0))
}

pub fn insert(host: &Host, args: &[Value]) -> Result<Value> {
    let mut doc = host.doc.borrow_mut();
    let parent_id = arg_node(&doc, args, 0, "insert")?;
    let child_id = arg_node(&doc, args, 1, "insert")?;
    let before = arg_opt_node(&doc, args, 2, "insert")?;

    if !matches!(
        doc.node(parent_id).data,
        NodeData::Document | NodeData::Element(_) | NodeData::Fragment
    ) {
        return Err(Error::new(
            ErrorKind::Script,
            "HierarchyRequestError: parent node cannot have children",
        ));
    }
    if let Some(b) = before {
        if doc.parent(b) != Some(parent_id) {
            return Err(Error::new(
                ErrorKind::NotFound,
                "NotFoundError: reference node is not a child of parent",
            ));
        }
    }
    if matches!(doc.node(child_id).data, NodeData::Document) || doc.is_ancestor(child_id, parent_id)
    {
        return Ok(Value::Bool(false));
    }

    if matches!(doc.node(child_id).data, NodeData::Fragment) {
        let added = doc.children(child_id).to_vec();
        if added.is_empty() {
            return Ok(Value::Bool(true));
        }
        for &c in &added {
            if matches!(doc.node(c).data, NodeData::Document) || doc.is_ancestor(c, parent_id) {
                return Ok(Value::Bool(false));
            }
        }
        let ok = doc.insert(parent_id, child_id, before);
        if ok {
            let (new_prev, new_next) =
                slice_siblings(&doc, parent_id, added[0], *added.last().unwrap());
            drop(doc);
            record_child_list(host, child_id, &[], &added, None, None);
            record_child_list(host, parent_id, &added, &[], new_prev, new_next);
        }
        return Ok(Value::Bool(ok));
    }

    if before == Some(child_id) {
        return Ok(Value::Bool(true));
    }

    let old_parent_info = doc
        .parent(child_id)
        .map(|op| (op, siblings_of(&doc, op, child_id)));
    let ok = doc.insert(parent_id, child_id, before);
    if ok {
        let (new_prev, new_next) = siblings_of(&doc, parent_id, child_id);
        drop(doc);
        if let Some((old_parent, (old_prev, old_next))) = old_parent_info {
            record_child_list(host, old_parent, &[], &[child_id], old_prev, old_next);
        }
        record_child_list(host, parent_id, &[child_id], &[], new_prev, new_next);
    }
    Ok(Value::Bool(ok))
}

pub fn remove(host: &Host, args: &[Value]) -> Result<Value> {
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "remove")?;
    let Some(parent_id) = doc.parent(id) else {
        return Ok(Value::Undefined);
    };
    let (prev_sib, next_sib) = siblings_of(&doc, parent_id, id);
    clear_focus_if_inside(host, &doc, id);
    doc.detach(id);
    drop(doc);
    record_child_list(host, parent_id, &[], &[id], prev_sib, next_sib);
    Ok(Value::Undefined)
}

pub fn clone(host: &Host, args: &[Value]) -> Result<Value> {
    let deep = arg_opt_bool(args, 1, false, "clone")?;
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "clone")?;
    let mut form_values = host.form_values.borrow_mut();
    let cloned = clone_subtree(&mut doc, &mut form_values, id, deep)?;
    Ok(node_val(cloned))
}

/// CSSOM edits are distinct from replacing the style element's text nodes.
pub fn set_style_rules(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let node = arg_node(&doc, args, 0, "set_style_rules")?;
    let css = arg_str(args, 1, "set_style_rules")?;
    if doc.tag(node) != "style" || css.len() > 4 * 1024 * 1024 {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(host.geometry.borrow().as_ref().is_some_and(|g| g.set_style_rules(node, css.to_owned()))))
}

pub fn text(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "text")?;
    Ok(match &doc.node(id).data {
        NodeData::Text(s) | NodeData::Comment(s) => Value::Str(s.clone()),
        NodeData::Element(_) | NodeData::Fragment => Value::Str(doc.text_content(id)),
        NodeData::Document | NodeData::Doctype { .. } => Value::Null,
    })
}

pub fn set_text(host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 1, "set_text")?;
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "set_text")?;
    let old = match &doc.node(id).data {
        NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "set_text: target must be a Text or Comment node",
            ));
        }
    };
    doc.set_text(id, s);
    drop(doc);
    record_character_data(host, id, &old);
    Ok(Value::Undefined)
}

pub fn set_text_content(host: &Host, args: &[Value]) -> Result<Value> {
    let s = match arg(args, 1, "set_text_content")? {
        Value::Str(s) => s.as_str(),
        Value::Null => "",
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "set_text_content: argument 1 must be a string or null",
            ));
        }
    };
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "set_text_content")?;
    match &doc.node(id).data {
        NodeData::Text(t) | NodeData::Comment(t) => {
            let old = t.clone();
            doc.set_text(id, s);
            drop(doc);
            record_character_data(host, id, &old);
        }
        NodeData::Document | NodeData::Doctype { .. } => {}
        NodeData::Element(_) | NodeData::Fragment => {
            let removed = doc.children(id).to_vec();
            for &c in &removed {
                clear_focus_if_inside(host, &doc, c);
                doc.detach(c);
            }
            let added = if s.is_empty() {
                Vec::new()
            } else {
                let text_id = doc.create_text(s);
                doc.append(id, text_id);
                vec![text_id]
            };
            drop(doc);
            if !removed.is_empty() || !added.is_empty() {
                record_child_list(host, id, &added, &removed, None, None);
            }
        }
    }
    Ok(Value::Undefined)
}

pub fn attr(host: &Host, args: &[Value]) -> Result<Value> {
    let name = arg_str(args, 1, "attr")?;
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "attr")?;
    let Some(el) = doc.element(id) else {
        return Ok(Value::Null);
    };
    let lookup = if el.ns == "html" {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    };
    Ok(doc
        .attr(id, &lookup)
        .map(|v| Value::Str(v.to_string()))
        .unwrap_or(Value::Null))
}

pub fn attr_namespace(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "attr_namespace")?;
    let name = arg_str(args, 1, "attr_namespace")?;
    Ok(doc.attr_namespace(id, name).map_or(Value::Null, |s| Value::Str(s.into())))
}

pub fn set_attr(host: &Host, args: &[Value]) -> Result<Value> {
    let raw_name = arg_str(args, 1, "set_attr")?;
    let value = arg_str(args, 2, "set_attr")?;
    if !is_valid_attr_name(raw_name) {
        return Err(Error::new(
            ErrorKind::Script,
            format!("InvalidCharacterError: invalid attribute name '{raw_name}'"),
        ));
    }
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "set_attr")?;
    let ns = doc
        .element(id)
        .ok_or_else(|| Error::new(ErrorKind::Script, "set_attr: target must be an Element"))?
        .ns;
    let name = if ns == "html" {
        raw_name.to_ascii_lowercase()
    } else {
        raw_name.to_string()
    };
    let old = doc.attr(id, &name).map(str::to_string);
    doc.set_attr(id, &name, value);
    if let Some(Value::Str(namespace)) = args.get(3) {
        doc.set_attr_namespace(id, &name, namespace);
    }
    drop(doc);
    record_attribute(host, id, &name, old.as_deref());
    Ok(Value::Undefined)
}

pub fn remove_attr(host: &Host, args: &[Value]) -> Result<Value> {
    let raw_name = arg_str(args, 1, "remove_attr")?;
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "remove_attr")?;
    let ns = doc
        .element(id)
        .ok_or_else(|| Error::new(ErrorKind::Script, "remove_attr: target must be an Element"))?
        .ns;
    let name = if ns == "html" {
        raw_name.to_ascii_lowercase()
    } else {
        raw_name.to_string()
    };
    let old = doc.attr(id, &name).map(str::to_string);
    if let Some(old_val) = old {
        doc.remove_attr(id, &name);
        drop(doc);
        record_attribute(host, id, &name, Some(&old_val));
    }
    Ok(Value::Undefined)
}

pub fn attrs(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "attrs")?;
    let Some(el) = doc.element(id) else {
        return Ok(Value::List(Vec::new()));
    };
    let list = el
        .attrs
        .iter()
        .map(|(k, v)| Value::List(vec![Value::Str(k.clone()), Value::Str(v.clone())]))
        .collect();
    Ok(Value::List(list))
}

pub fn inner_html(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "inner_html")?;
    let target = match doc.element(id) {
        Some(el) if el.ns == "html" && el.tag == "template" => el.template.unwrap_or(id),
        _ => id,
    };
    let scripting = !matches!(args.get(1), Some(Value::Bool(false)));
    Ok(Value::Str(anvil_html::serialize_with_scripting(&doc, target, false, scripting)))
}

pub fn outer_html(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "outer_html")?;
    let scripting = !matches!(args.get(1), Some(Value::Bool(false)));
    Ok(Value::Str(anvil_html::serialize_with_scripting(&doc, id, true, scripting)))
}

pub fn set_inner_html(host: &Host, args: &[Value]) -> Result<Value> {
    let html = arg_str(args, 1, "set_inner_html")?;
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "set_inner_html")?;
    let target = match &doc.node(id).data {
        NodeData::Element(el) if el.ns == "html" && el.tag == "template" => {
            if let Some(tpl) = el.template {
                tpl
            } else {
                let tpl = doc.create(NodeData::Fragment);
                doc.element_mut(id).unwrap().template = Some(tpl);
                tpl
            }
        }
        NodeData::Element(_) | NodeData::Fragment => id,
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "set_inner_html: target must be an Element or Fragment",
            ));
        }
    };

    let scripting = !matches!(args.get(3), Some(Value::Bool(false)));
    let frag = anvil_html::parse_fragment_with_scripting(&mut doc, html, id, scripting);
    // A third argument of true is for `document.write`, whose scripts do run.
    if !matches!(args.get(2), Some(Value::Bool(true))) {
        mark_scripts_started(&mut doc, frag);
    }
    let removed = doc.children(target).to_vec();
    for &c in &removed {
        clear_focus_if_inside(host, &doc, c);
        doc.detach(c);
    }
    let added = doc.children(frag).to_vec();
    if !added.is_empty() {
        doc.insert(target, frag, None);
    }
    drop(doc);
    if !removed.is_empty() || !added.is_empty() {
        record_child_list(host, target, &added, &removed, None, None);
    }
    Ok(Value::Undefined)
}

/// Scripts made by innerHTML and DOMParser are already started. Clones keep this flag.
pub fn mark_scripts_started(doc: &mut Document, root: NodeId) {
    for n in doc.walk(root) {
        doc.mark_script_started(n);
    }
}

/// True for a `<script>` that must not run because the fragment parser made it.
pub fn script_started(doc: &Document, n: NodeId) -> bool {
    doc.element(n).is_some_and(|e| e.tag == "script" && e.script_started)
}

pub fn parse_document(host: &Host, args: &[Value]) -> Result<Value> {
    let html = arg_str(args, 0, "parse_document")?;
    let scripting = !matches!(args.get(1), Some(Value::Bool(false)));
    let mut doc = host.doc.borrow_mut();
    let (frag, quirks) = anvil_html::parse_detached_document(&mut doc, html, scripting);
    mark_scripts_started(&mut doc, frag);
    if matches!(args.get(2), Some(Value::Bool(true))) {
        return Ok(Value::List(vec![node_val(frag), Value::Bool(quirks)]));
    }
    Ok(node_val(frag))
}

pub fn document_info(host: &Host, _: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    Ok(Value::List(vec![Value::Bool(doc.quirks), Value::Str(doc.charset.into()), Value::Bool(doc.scripting)]))
}

pub fn parser_form_owner(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "parser_form_owner")?;
    Ok(opt_node_val(doc.parser_form_owner(id)))
}

pub fn query(host: &Host, args: &[Value]) -> Result<Value> {
    let sel = arg_str(args, 1, "query")?;
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "query")?;
    let nodes = anvil_css::query_all(&doc, id, sel)?;
    Ok(Value::List(nodes.into_iter().map(node_val).collect()))
}

pub fn query_one(host: &Host, args: &[Value]) -> Result<Value> {
    let sel = arg_str(args, 1, "query_one")?;
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "query_one")?;
    let nodes = anvil_css::query_all(&doc, id, sel)?;
    Ok(opt_node_val(nodes.into_iter().next()))
}

pub fn matches(host: &Host, args: &[Value]) -> Result<Value> {
    let sel = arg_str(args, 1, "matches")?;
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "matches")?;
    Ok(Value::Bool(anvil_css::matches(&doc, id, sel)?))
}

pub fn closest(host: &Host, args: &[Value]) -> Result<Value> {
    let sel = arg_str(args, 1, "closest")?;
    let doc = host.doc.borrow();
    let mut cur = Some(arg_node(&doc, args, 0, "closest")?);
    while let Some(id) = cur {
        if doc.element(id).is_some() && anvil_css::matches(&doc, id, sel)? {
            return Ok(node_val(id));
        }
        cur = doc.parent(id);
    }
    Ok(Value::Null)
}

pub fn contains(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let a = arg_node(&doc, args, 0, "contains")?;
    let Some(b) = arg_opt_node(&doc, args, 1, "contains")? else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(doc.is_ancestor(a, b)))
}

pub fn position(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let a = arg_node(&doc, args, 0, "position")?;
    let b = arg_node(&doc, args, 1, "position")?;
    if a == b {
        return Ok(Value::Num(0.0));
    }

    let path_a = ancestor_path(&doc, a);
    let path_b = ancestor_path(&doc, b);
    if path_a[0] != path_b[0] {
        let dir = if a.0 < b.0 {
            DOCUMENT_POSITION_FOLLOWING
        } else {
            DOCUMENT_POSITION_PRECEDING
        };
        let mask =
            DOCUMENT_POSITION_DISCONNECTED | DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC | dir;
        return Ok(Value::Num(mask as f64));
    }

    let mut i = 0;
    while i < path_a.len() && i < path_b.len() && path_a[i] == path_b[i] {
        i += 1;
    }
    let mask = if i == path_a.len() {
        DOCUMENT_POSITION_CONTAINED_BY | DOCUMENT_POSITION_FOLLOWING
    } else if i == path_b.len() {
        DOCUMENT_POSITION_CONTAINS | DOCUMENT_POSITION_PRECEDING
    } else {
        let common = path_a[i - 1];
        let kids = doc.children(common);
        let pos_a = kids.iter().position(|&c| c == path_a[i]).unwrap_or(0);
        let pos_b = kids.iter().position(|&c| c == path_b[i]).unwrap_or(0);
        if pos_a < pos_b {
            DOCUMENT_POSITION_FOLLOWING
        } else {
            DOCUMENT_POSITION_PRECEDING
        }
    };
    Ok(Value::Num(mask as f64))
}

pub fn template(host: &Host, args: &[Value]) -> Result<Value> {
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "template")?;
    let Some(el) = doc.element(id) else {
        return Ok(Value::Null);
    };
    if let Some(tpl) = el.template {
        return Ok(node_val(tpl));
    }
    if el.ns == "html" && el.tag == "template" {
        let tpl = doc.create(NodeData::Fragment);
        doc.element_mut(id).unwrap().template = Some(tpl);
        return Ok(node_val(tpl));
    }
    Ok(Value::Null)
}

pub fn attach_shadow(host: &Host, args: &[Value]) -> Result<Value> {
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "attach_shadow")?;
    let el = doc
        .element(id)
        .ok_or_else(|| Error::new(ErrorKind::Script, "attach_shadow: target must be an Element"))?;
    if !can_attach_shadow(el) {
        return Err(Error::new(
            ErrorKind::Script,
            format!("NotSupportedError: cannot attach shadow root to <{}>", el.tag),
        ));
    }
    if el.shadow_root.is_some() {
        return Err(Error::new(
            ErrorKind::Script,
            "NotSupportedError: element already has a shadow root",
        ));
    }
    let sr = doc.create(NodeData::Fragment);
    doc.element_mut(id).unwrap().shadow_root = Some(sr);
    Ok(node_val(sr))
}

pub fn shadow(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "shadow")?;
    Ok(opt_node_val(doc.element(id).and_then(|e| e.shadow_root)))
}

pub fn doctype(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let target = if let Some(id) = arg_opt_node(&doc, args, 0, "doctype")? {
        Some(id)
    } else {
        doc.children(Document::ROOT)
            .iter()
            .copied()
            .find(|&c| matches!(doc.node(c).data, NodeData::Doctype { .. }))
    };
    let Some(id) = target else {
        return Ok(Value::Null);
    };
    let NodeData::Doctype {
        name,
        public_id,
        system_id,
    } = &doc.node(id).data
    else {
        return Ok(Value::Null);
    };
    let mut m = BTreeMap::new();
    m.insert("id".into(), node_val(id));
    m.insert("name".into(), Value::Str(name.clone()));
    m.insert("publicId".into(), Value::Str(public_id.clone()));
    m.insert("systemId".into(), Value::Str(system_id.clone()));
    Ok(Value::Map(m))
}

pub fn take_mutations(host: &Host, _args: &[Value]) -> Result<Value> {
    let items: Vec<Value> = host.mutations.borrow_mut().drain(..).collect();
    Ok(Value::List(items))
}

pub fn observe_mutations(host: &Host, args: &[Value]) -> Result<Value> {
    let on = arg_bool(args, 0, "observe_mutations")?;
    host.observing_mutations.set(on);
    if !on {
        host.mutations.borrow_mut().clear();
    }
    Ok(Value::Undefined)
}

pub fn form_value(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "form_value")?;
    if doc.element(id).is_none() {
        return Ok(Value::Null);
    }
    if let Some(v) = host.form_values.borrow().get(&id) {
        return Ok(Value::Str(v.clone()));
    }
    Ok(default_form_value(&doc, id)
        .map(Value::Str)
        .unwrap_or(Value::Null))
}

/// `null` forgets the value, so the control goes back to its markup default.
pub fn set_form_value(host: &Host, args: &[Value]) -> Result<Value> {
    if matches!(args.get(1), Some(Value::Null)) {
        let doc = host.doc.borrow();
        let id = arg_node(&doc, args, 0, "set_form_value")?;
        host.form_values.borrow_mut().remove(&id);
        return Ok(Value::Undefined);
    }
    let val = arg_str(args, 1, "set_form_value")?;
    {
        let doc = host.doc.borrow();
        let id = arg_node(&doc, args, 0, "set_form_value")?;
        if doc.element(id).is_none() {
            return Err(Error::new(
                ErrorKind::Script,
                "set_form_value: target must be an Element",
            ));
        }
        host.form_values.borrow_mut().insert(id, val.to_string());
    }
    Ok(Value::Undefined)
}

pub fn checked(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "checked")?;
    Ok(Value::Bool(doc.is_checked(id)))
}

/// `null` goes back to what the attribute says.
pub fn set_checked(host: &Host, args: &[Value]) -> Result<Value> {
    let mut doc = host.doc.borrow_mut();
    let id = arg_node(&doc, args, 0, "set_checked")?;
    let on = match args.get(1) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Null) => None,
        _ => return Err(Error::new(ErrorKind::Script, "set_checked: expected true, false or null")),
    };
    doc.set_checked(id, on);
    Ok(Value::Undefined)
}

pub fn focused(host: &Host, _args: &[Value]) -> Result<Value> {
    let Some(id) = host.focused.get() else {
        return Ok(Value::Null);
    };
    let doc = host.doc.borrow();
    if doc.get(id).is_some() {
        Ok(node_val(id))
    } else {
        host.focused.set(None);
        Ok(Value::Null)
    }
}

pub fn set_focused(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let target = arg_opt_node(&doc, args, 0, "set_focused")?;
    if let Some(id) = target {
        if doc.element(id).is_none() {
            return Err(Error::new(
                ErrorKind::Script,
                "set_focused: target must be an Element or null",
            ));
        }
    }
    drop(doc);
    host.focused.set(target);
    Ok(Value::Undefined)
}
