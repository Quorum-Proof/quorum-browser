//! Short accessibility-style snapshot with role, accessible name, state, and `[ref=n12]`.
use crate::util::{
    attr_ci, collapse_ws, find_body, find_descendant_by_id, has_attr_ci, is_non_content_tag,
    node_text_simple, sanitize_unicode, MAX_DEPTH,
};
use crate::visibility::VisState;
use anvil_dom::{Document, NodeData};
use anvil_types::{NodeId, StyleMap};

const MAX_NAME_CHARS: usize = 200;

pub(crate) fn build_snapshot(doc: &Document, styles: &StyleMap) -> String {
    let body = find_body(doc);
    let mut out = Vec::new();
    let ctx = SnapCtx { doc, styles };
    let vis = VisState::default();
    ctx.walk(body, vis, 0, 0, false, false, &mut out);
    out.join("\n")
}

struct SnapCtx<'a> {
    doc: &'a Document,
    styles: &'a StyleMap,
}

impl<'a> SnapCtx<'a> {
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        id: NodeId,
        vis: VisState,
        dom_depth: usize,
        indent: usize,
        in_sectioning: bool,
        name_consumed: bool,
        out: &mut Vec<String>,
    ) {
        if dom_depth > MAX_DEPTH {
            return;
        }
        let Some(node) = self.doc.get(id) else {
            return;
        };
        match &node.data {
            NodeData::Comment(_) | NodeData::Doctype { .. } => {}
            NodeData::Document | NodeData::Fragment => {
                for &c in &node.children {
                    self.walk(c, vis, dom_depth + 1, indent, in_sectioning, name_consumed, out);
                }
            }
            NodeData::Text(t) => {
                if name_consumed || vis.is_text_hidden() {
                    return;
                }
                let cleaned = sanitize_unicode(t);
                let text = collapse_ws(&cleaned).trim().to_string();
                if !text.is_empty() {
                    out.push(format!(
                        "{}text \"{}\" [ref=n{}]",
                        "  ".repeat(indent),
                        escape_name(&text),
                        id.0
                    ));
                }
            }
            NodeData::Element(e) => {
                let tag = e.tag.as_str();
                if is_non_content_tag(tag) {
                    return;
                }
                let cvis = vis.child_for(self.doc, id, self.styles);
                if cvis.hard_hidden {
                    return;
                }

                let explicit_role = explicit_aria_role(self.doc, id);
                if matches!(explicit_role.as_deref(), Some("presentation" | "none")) {
                    for &c in &node.children {
                        self.walk(c, cvis, dom_depth + 1, indent, in_sectioning, name_consumed, out);
                    }
                    return;
                }

                let next_sectioning = in_sectioning
                    || matches!(tag, "article" | "main" | "section" | "aside" | "nav");
                let role_info = self.compute_role(id, tag, explicit_role.as_deref(), in_sectioning);

                let Some(role) = role_info else {
                    // Transparent container (div, span, body, label, etc.)
                    for &c in &node.children {
                        self.walk(c, cvis, dom_depth + 1, indent, next_sectioning, name_consumed, out);
                    }
                    return;
                };

                if role == "img" && cvis.is_element_hidden() {
                    return;
                }

                let name = self.accessible_name(id, tag, role, cvis);
                if role == "img" && name.is_empty() {
                    // Decorative image with empty alt and no label.
                    return;
                }
                if role == "region" && name.is_empty() && explicit_role.is_none() {
                    for &c in &node.children {
                        self.walk(c, cvis, dom_depth + 1, indent, next_sectioning, name_consumed, out);
                    }
                    return;
                }

                let states = self.collect_states(id, tag, role, cvis);
                let mut line = format!("{}{}", "  ".repeat(indent), role);
                if !name.is_empty() {
                    line.push_str(&format!(" \"{}\"", escape_name(&name)));
                }
                for st in states {
                    line.push(' ');
                    line.push_str(&st);
                }
                line.push_str(&format!(" [ref=n{}]", id.0));
                out.push(line);

                let consume_children_text = matches!(
                    role,
                    "link"
                        | "button"
                        | "heading"
                        | "option"
                        | "tab"
                        | "menuitem"
                        | "cell"
                        | "columnheader"
                        | "rowheader"
                        | "caption"
                ) && !self.has_interactive_child(id);
                let is_leaf_control = matches!(
                    role,
                    "textbox" | "searchbox" | "checkbox" | "radio" | "slider" | "spinbutton" | "img"
                ) || tag == "textarea"
                    || tag == "input";
                if is_leaf_control {
                    return;
                }
                if consume_children_text {
                    // Still descend for nested images with alt text.
                    for &c in &node.children {
                        if self.has_meaningful_img(c) {
                            self.walk(c, cvis, dom_depth + 1, indent + 1, next_sectioning, true, out);
                        }
                    }
                    return;
                }
                for &c in &node.children {
                    self.walk(c, cvis, dom_depth + 1, indent + 1, next_sectioning, name_consumed, out);
                }
            }
        }
    }

    fn compute_role(
        &self,
        id: NodeId,
        tag: &str,
        explicit: Option<&str>,
        in_sectioning: bool,
    ) -> Option<&'static str> {
        if let Some(r) = explicit {
            return Some(intern_role(r));
        }
        let role = match tag {
            "a" if has_attr_ci(self.doc, id, "href") => "link",
            "area" if has_attr_ci(self.doc, id, "href") => "link",
            "button" | "summary" => "button",
            "input" => match attr_ci(self.doc, id, "type")
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("hidden") => return None,
                Some("button" | "submit" | "reset" | "image") => "button",
                Some("checkbox") => "checkbox",
                Some("radio") => "radio",
                Some("range") => "slider",
                Some("number") => "spinbutton",
                Some("search") => "searchbox",
                _ => "textbox",
            },
            "textarea" => "textbox",
            "select" => {
                let multiple = has_attr_ci(self.doc, id, "multiple");
                let size_gt_1 = attr_ci(self.doc, id, "size")
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .is_some_and(|n| n > 1);
                if multiple || size_gt_1 { "listbox" } else { "combobox" }
            }
            "option" => "option",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
            "img" => "img",
            "nav" => "navigation",
            "main" => "main",
            "header" if !in_sectioning => "banner",
            "footer" if !in_sectioning => "contentinfo",
            "aside" => "complementary",
            "article" => "article",
            "section" => "region",
            "form" => "form",
            "search" => "search",
            "dialog" => "dialog",
            "table" => "table",
            "tr" => "row",
            "th" => {
                if attr_ci(self.doc, id, "scope").is_some_and(|s| s.eq_ignore_ascii_case("row")) {
                    "rowheader"
                } else {
                    "columnheader"
                }
            }
            "td" => "cell",
            "ul" | "ol" => "list",
            "li" => "listitem",
            "hr" => "separator",
            "progress" => "progressbar",
            "meter" => "meter",
            "details" => "group",
            "figure" => "figure",
            "figcaption" => "caption",
            "iframe" => "iframe",
            "video" => "video",
            "audio" => "audio",
            "canvas" => "canvas",
            _ => {
                if has_attr_ci(self.doc, id, "onclick")
                    || attr_ci(self.doc, id, "contenteditable")
                        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
                {
                    "generic"
                } else {
                    return None;
                }
            }
        };
        Some(role)
    }

    fn accessible_name(&self, id: NodeId, tag: &str, role: &str, vis: VisState) -> String {
        if let Some(ids) = attr_ci(self.doc, id, "aria-labelledby") {
            let parts: Vec<String> = ids
                .split_whitespace()
                .filter_map(|ref_id| find_descendant_by_id(self.doc, ref_id))
                .map(|nid| self.visible_text_from_root(nid))
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return collapse_ws(&parts.join(" ")).trim().to_string();
            }
        }
        if let Some(label) = attr_ci(self.doc, id, "aria-label") {
            let cleaned = collapse_ws(&sanitize_unicode(label)).trim().to_string();
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
        if matches!(tag, "input" | "textarea" | "select") {
            if let Some(el_id) = attr_ci(self.doc, id, "id") {
                if let Some(lbl) = self.find_label_for(el_id) {
                    if !lbl.is_empty() {
                        return lbl;
                    }
                }
            }
            if let Some(lbl) = self.find_wrapping_label(id) {
                if !lbl.is_empty() {
                    return lbl;
                }
            }
        }
        if tag == "input" {
            let typ = attr_ci(self.doc, id, "type")
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if typ == "image" {
                if let Some(alt) = attr_ci(self.doc, id, "alt") {
                    let a = collapse_ws(&sanitize_unicode(alt)).trim().to_string();
                    if !a.is_empty() {
                        return a;
                    }
                }
            }
            if matches!(typ.as_str(), "submit" | "reset" | "button") {
                if let Some(val) = attr_ci(self.doc, id, "value") {
                    let v = collapse_ws(&sanitize_unicode(val)).trim().to_string();
                    if !v.is_empty() {
                        return v;
                    }
                }
                if typ == "submit" {
                    return "Submit".to_string();
                }
                if typ == "reset" {
                    return "Reset".to_string();
                }
            }
        }
        if tag == "img" {
            if let Some(alt) = attr_ci(self.doc, id, "alt") {
                return collapse_ws(&sanitize_unicode(alt)).trim().to_string();
            }
        }
        if tag == "table" {
            for &c in self.doc.children(id) {
                if self.doc.tag(c) == "caption" {
                    let t = self.visible_text(c, vis);
                    if !t.is_empty() {
                        return t;
                    }
                }
            }
        }
        if tag == "figure" {
            for &c in self.doc.children(id) {
                if self.doc.tag(c) == "figcaption" {
                    let t = self.visible_text(c, vis);
                    if !t.is_empty() {
                        return t;
                    }
                }
            }
        }
        if matches!(
            role,
            "link"
                | "button"
                | "heading"
                | "option"
                | "tab"
                | "menuitem"
                | "cell"
                | "columnheader"
                | "rowheader"
                | "caption"
        ) {
            let t = self.visible_text(id, vis);
            if !t.is_empty() {
                return t;
            }
        }
        if let Some(title) = attr_ci(self.doc, id, "title") {
            let t = collapse_ws(&sanitize_unicode(title)).trim().to_string();
            if !t.is_empty() {
                return t;
            }
        }
        if matches!(tag, "input" | "textarea") {
            if let Some(ph) = attr_ci(self.doc, id, "placeholder") {
                let p = collapse_ws(&sanitize_unicode(ph)).trim().to_string();
                if !p.is_empty() {
                    return p;
                }
            }
        }
        String::new()
    }

    fn collect_states(&self, id: NodeId, tag: &str, role: &str, _vis: VisState) -> Vec<String> {
        let mut s = Vec::new();
        if matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
            s.push(format!("level={}", tag.as_bytes()[1].saturating_sub(b'0')));
        } else if let Some(lvl) = attr_ci(self.doc, id, "aria-level") {
            if let Ok(n) = lvl.trim().parse::<u8>() {
                s.push(format!("level={}", n));
            }
        }
        if has_attr_ci(self.doc, id, "disabled")
            || attr_ci(self.doc, id, "aria-disabled").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        {
            s.push("disabled".to_string());
        }
        if has_attr_ci(self.doc, id, "required")
            || attr_ci(self.doc, id, "aria-required").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        {
            s.push("required".to_string());
        }
        if has_attr_ci(self.doc, id, "readonly")
            || attr_ci(self.doc, id, "aria-readonly").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        {
            s.push("readonly".to_string());
        }
        if attr_ci(self.doc, id, "aria-invalid").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
            s.push("invalid".to_string());
        }
        if role == "checkbox" || role == "radio" {
            if let Some(ac) = attr_ci(self.doc, id, "aria-checked") {
                match ac.trim().to_ascii_lowercase().as_str() {
                    "true" => s.push("checked".to_string()),
                    "mixed" => s.push("mixed".to_string()),
                    _ => s.push("unchecked".to_string()),
                }
            } else if self.doc.is_checked(id) {
                s.push("checked".to_string());
            } else {
                s.push("unchecked".to_string());
            }
        }
        if has_attr_ci(self.doc, id, "selected")
            || attr_ci(self.doc, id, "aria-selected").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        {
            s.push("selected".to_string());
        }
        if let Some(exp) = attr_ci(self.doc, id, "aria-expanded") {
            if exp.eq_ignore_ascii_case("true") {
                s.push("expanded".to_string());
            } else if exp.eq_ignore_ascii_case("false") {
                s.push("collapsed".to_string());
            }
        } else if tag == "details" {
            if has_attr_ci(self.doc, id, "open") {
                s.push("expanded".to_string());
            } else {
                s.push("collapsed".to_string());
            }
        }
        if let Some(pr) = attr_ci(self.doc, id, "aria-pressed") {
            if pr.eq_ignore_ascii_case("true") {
                s.push("pressed".to_string());
            } else if pr.eq_ignore_ascii_case("mixed") {
                s.push("mixed".to_string());
            }
        }
        if let Some(cur) = attr_ci(self.doc, id, "aria-current") {
            let v = cur.trim();
            if !v.is_empty() && !v.eq_ignore_ascii_case("false") {
                s.push(format!("current={}", v));
            }
        }
        if tag == "input" {
            let typ = attr_ci(self.doc, id, "type")
                .map(|t| t.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if typ == "password" {
                s.push("password".to_string());
            } else if !matches!(typ.as_str(), "checkbox" | "radio" | "submit" | "reset" | "button" | "image") {
                if let Some(val) = attr_ci(self.doc, id, "value") {
                    if !val.is_empty() {
                        s.push(format!("value=\"{}\"", escape_name(&sanitize_unicode(val))));
                    }
                }
            }
        } else if tag == "textarea" {
            let val = node_text_simple(self.doc, id, true);
            if !val.is_empty() {
                s.push(format!("value=\"{}\"", escape_name(&val)));
            }
        } else if tag == "progress" || tag == "meter" {
            if let Some(val) = attr_ci(self.doc, id, "value") {
                s.push(format!("value=\"{}\"", escape_name(val)));
            }
        }
        s
    }

    fn visible_text(&self, root: NodeId, vis: VisState) -> String {
        let mut out = String::new();
        let mut stack = vec![(root, vis, 0usize, false)];
        while let Some((id, v, depth, is_child)) = stack.pop() {
            if depth > MAX_DEPTH {
                continue;
            }
            let Some(node) = self.doc.get(id) else {
                continue;
            };
            match &node.data {
                NodeData::Text(t) => {
                    if v.is_text_hidden() {
                        continue;
                    }
                    out.push_str(&sanitize_unicode(t));
                }
                NodeData::Element(e) => {
                    if is_non_content_tag(&e.tag) {
                        continue;
                    }
                    let next_v = if is_child { v.child_for(self.doc, id, self.styles) } else { v };
                    if next_v.hard_hidden {
                        continue;
                    }
                    if e.tag == "br" {
                        out.push(' ');
                        continue;
                    }
                    for &c in node.children.iter().rev() {
                        stack.push((c, next_v, depth + 1, true));
                    }
                }
                _ => {}
            }
        }
        collapse_ws(&out).trim().to_string()
    }

    fn visible_text_from_root(&self, target: NodeId) -> String {
        let mut chain = Vec::new();
        let mut cur = Some(target);
        let mut guard = 0usize;
        while let Some(id) = cur {
            guard += 1;
            if guard > MAX_DEPTH {
                break;
            }
            chain.push(id);
            cur = self.doc.parent(id);
        }
        let mut vis = VisState::default();
        for id in chain.into_iter().rev() {
            vis = vis.child_for(self.doc, id, self.styles);
            if vis.hard_hidden {
                return String::new();
            }
        }
        self.visible_text(target, vis)
    }

    fn find_label_for(&self, for_id: &str) -> Option<String> {
        let mut stack = vec![(Document::ROOT, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                continue;
            }
            let Some(node) = self.doc.get(id) else {
                continue;
            };
            if self.doc.tag(id) == "label" && attr_ci(self.doc, id, "for") == Some(for_id) {
                return Some(self.visible_text_from_root(id));
            }
            for &c in node.children.iter().rev() {
                stack.push((c, depth + 1));
            }
        }
        None
    }

    fn find_wrapping_label(&self, input_id: NodeId) -> Option<String> {
        let mut cur = self.doc.parent(input_id);
        let mut guard = 0usize;
        while let Some(id) = cur {
            guard += 1;
            if guard > 8 {
                break;
            }
            if self.doc.tag(id) == "label" {
                return Some(self.visible_text_from_root(id));
            }
            cur = self.doc.parent(id);
        }
        None
    }

    fn has_interactive_child(&self, id: NodeId) -> bool {
        let mut stack = self.doc.children(id).iter().rev().copied().collect::<Vec<_>>();
        let mut guard = 0usize;
        while let Some(cid) = stack.pop() {
            guard += 1;
            if guard > MAX_DEPTH * 2 {
                return false;
            }
            let tag = self.doc.tag(cid);
            if matches!(tag, "a" | "button" | "input" | "select" | "textarea") {
                return true;
            }
            if let Some(n) = self.doc.get(cid) {
                stack.extend(n.children.iter().rev().copied());
            }
        }
        false
    }

    fn has_meaningful_img(&self, id: NodeId) -> bool {
        let mut stack = vec![(id, 0usize)];
        while let Some((cid, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                continue;
            }
            if self.doc.tag(cid) == "img"
                && attr_ci(self.doc, cid, "alt").is_some_and(|a| !a.trim().is_empty())
            {
                return true;
            }
            if let Some(n) = self.doc.get(cid) {
                for &c in n.children.iter().rev() {
                    stack.push((c, depth + 1));
                }
            }
        }
        false
    }
}

fn explicit_aria_role(doc: &Document, id: NodeId) -> Option<String> {
    let raw = attr_ci(doc, id, "role")?;
    raw.split_whitespace()
        .next()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

fn intern_role(role: &str) -> &'static str {
    match role {
        "alert" => "alert",
        "alertdialog" => "alertdialog",
        "application" => "application",
        "article" => "article",
        "banner" => "banner",
        "blockquote" => "blockquote",
        "button" => "button",
        "caption" => "caption",
        "cell" => "cell",
        "checkbox" => "checkbox",
        "code" => "code",
        "columnheader" => "columnheader",
        "combobox" => "combobox",
        "complementary" => "complementary",
        "contentinfo" => "contentinfo",
        "definition" => "definition",
        "dialog" => "dialog",
        "document" => "document",
        "emphasis" => "emphasis",
        "feed" => "feed",
        "figure" => "figure",
        "form" => "form",
        "generic" => "generic",
        "grid" => "grid",
        "gridcell" => "gridcell",
        "group" => "group",
        "heading" => "heading",
        "img" => "img",
        "link" => "link",
        "list" => "list",
        "listbox" => "listbox",
        "listitem" => "listitem",
        "log" => "log",
        "main" => "main",
        "marquee" => "marquee",
        "math" => "math",
        "menu" => "menu",
        "menubar" => "menubar",
        "menuitem" => "menuitem",
        "menuitemcheckbox" => "menuitemcheckbox",
        "menuitemradio" => "menuitemradio",
        "meter" => "meter",
        "navigation" => "navigation",
        "note" => "note",
        "option" => "option",
        "paragraph" => "paragraph",
        "progressbar" => "progressbar",
        "radio" => "radio",
        "radiogroup" => "radiogroup",
        "region" => "region",
        "row" => "row",
        "rowgroup" => "rowgroup",
        "rowheader" => "rowheader",
        "scrollbar" => "scrollbar",
        "search" => "search",
        "searchbox" => "searchbox",
        "separator" => "separator",
        "slider" => "slider",
        "spinbutton" => "spinbutton",
        "status" => "status",
        "strong" => "strong",
        "switch" => "switch",
        "tab" => "tab",
        "table" => "table",
        "tablist" => "tablist",
        "tabpanel" => "tabpanel",
        "term" => "term",
        "textbox" => "textbox",
        "timer" => "timer",
        "toolbar" => "toolbar",
        "tooltip" => "tooltip",
        "tree" => "tree",
        "treegrid" => "treegrid",
        "treeitem" => "treeitem",
        _ => "generic",
    }
}

fn escape_name(s: &str) -> String {
    let mut out = String::new();
    let mut truncated = false;
    for (count, ch) in s.chars().enumerate() {
        if count >= MAX_NAME_CHARS {
            truncated = true;
            break;
        }
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    if truncated {
        out.push_str("...");
    }
    out
}
