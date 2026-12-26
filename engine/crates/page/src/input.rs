//! Acting on a page: mouse, focus, default actions, typing and keys.
use crate::forms;
use crate::{urls, Page, Phase, DEFAULT_TIMEOUT_MS};
use anvil_dom::{Document, NodeData};
use anvil_types::*;
use std::time::{Duration, Instant};

/// Modifier bits passed to `key(...)`: the DevTools protocol's values.
pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const META: u32 = 4;
pub const SHIFT: u32 = 8;

const NAMED_KEYS: &[(&str, &str)] = &[
    ("Enter", "Enter"), ("Tab", "Tab"), ("Backspace", "Backspace"), ("Delete", "Delete"), ("Escape", "Escape"),
    ("ArrowUp", "ArrowUp"), ("ArrowDown", "ArrowDown"), ("ArrowLeft", "ArrowLeft"), ("ArrowRight", "ArrowRight"),
    ("Home", "Home"), ("End", "End"), ("PageUp", "PageUp"), ("PageDown", "PageDown"), ("Insert", "Insert"),
    ("Space", "Space"), ("Shift", "ShiftLeft"), ("Control", "ControlLeft"), ("Alt", "AltLeft"), ("Meta", "MetaLeft"),
    ("F1", "F1"), ("F2", "F2"), ("F3", "F3"), ("F4", "F4"), ("F5", "F5"), ("F6", "F6"), ("F7", "F7"), ("F8", "F8"), ("F9", "F9"), ("F10", "F10"), ("F11", "F11"), ("F12", "F12"),
];

/// "Control+Shift+a" -> ("a" or "A", modifiers). Err for names we don't know.
pub fn parse_combo(combo: &str) -> Result<(String, u32)> {
    if combo.is_empty() { return Err(Error::new(ErrorKind::Parse, "empty key")) }
    let (mods_part, key) = match combo.rsplit_once('+') {
        Some((m, "")) => (m.strip_suffix('+').unwrap_or(m), "+"),
        Some((m, k)) => (m, k),
        None => ("", combo),
    };
    let mut mods = 0;
    for m in mods_part.split('+').filter(|m| !m.is_empty()) {
        mods |= match m.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => CTRL, "shift" => SHIFT, "alt" | "option" => ALT, "meta" | "command" | "cmd" => META,
            _ => return Err(Error::new(ErrorKind::Parse, format!("unknown modifier {m:?} in {combo:?}"))),
        };
    }
    let key = if key.chars().count() == 1 {
        if mods & SHIFT != 0 { key.to_uppercase() } else { key.to_string() }
    } else if key.eq_ignore_ascii_case("space") {
        " ".to_string()
    } else {
        NAMED_KEYS.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(k, _)| k.to_string())
            .ok_or_else(|| Error::new(ErrorKind::Parse, format!("unknown key {key:?}")))?
    };
    Ok((key, mods))
}

pub fn code_for(key: &str) -> String {
    let mut cs = key.chars();
    match (cs.next(), cs.next()) {
        (Some(' '), None) => "Space".into(),
        (Some(c), None) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
        (Some(c), None) if c.is_ascii_digit() => format!("Digit{c}"),
        (Some(_), None) => String::new(),
        _ => NAMED_KEYS.iter().find(|(k, _)| *k == key).map(|(_, c)| c.to_string()).unwrap_or_default(),
    }
}

fn content_editable(doc: &Document, n: NodeId) -> bool {
    let mut cur = Some(n);
    while let Some(c) = cur {
        if let Some(v) = doc.attr(c, "contenteditable") { return !v.eq_ignore_ascii_case("false") }
        cur = doc.parent(c);
    }
    false
}

fn focusable(doc: &Document, styles: &StyleMap, n: NodeId) -> bool {
    if doc.element(n).is_none() || forms::is_disabled(doc, n) { return false }
    if styles.get(n).is_some_and(|s| s.display == Display::None || s.visibility != Visibility::Visible) { return false }
    if doc.attr(n, "tabindex").is_some_and(|t| t.trim().parse::<i32>().is_ok()) { return true }
    match doc.tag(n) {
        "a" | "area" => doc.attr(n, "href").is_some(),
        "input" => forms::input_type(doc, n) != "hidden",
        "button" | "select" | "textarea" | "iframe" => true,
        "summary" => doc.parent(n).is_some_and(|p| doc.tag(p) == "details"),
        _ => doc.attr(n, "contenteditable").is_some_and(|v| !v.eq_ignore_ascii_case("false")),
    }
}

impl Page {
    fn document_element(&self) -> Option<NodeId> {
        let doc = self.host.doc.borrow();
        let html = doc.children(Document::ROOT).iter().copied().find(|&n| doc.element(n).is_some());
        html.map(|h| doc.children(h).iter().copied().find(|&n| doc.tag(n) == "body").unwrap_or(h))
    }
    fn mouse(&mut self, ty: &str, n: NodeId, at: Point, detail: u32) -> bool {
        self.dispatch_ok("mouse", &[Value::Str(ty.into()), Value::Num(n.0 as f64), Value::Num(at.x as f64), Value::Num(at.y as f64), Value::Num(0.0), Value::Num(detail as f64)])
    }
    pub(crate) fn hit(&mut self, at: Point) -> Result<Option<NodeId>> {
        self.update_render()?;
        let s = self.host.scroll.get();
        let r = self.render.borrow();
        let hit = r.layout.hit_test(&r.styles, Point { x: at.x + s.x, y: at.y + s.y });
        drop(r);
        let doc = self.host.doc.borrow();
        Ok(hit.map(|n| if matches!(doc.get(n).map(|x| &x.data), Some(NodeData::Text(_))) { doc.parent(n).unwrap_or(n) } else { n }))
    }

    pub(crate) fn click_at(&mut self, at: Point) -> Result<()> {
        if !at.x.is_finite() || !at.y.is_finite() { return Err(Error::new(ErrorKind::Parse, "click point is not finite")) }
        let target = match self.hit(at)? { Some(n) => n, None => self.document_element().ok_or_else(|| Error::new(ErrorKind::NotFound, "nothing to click: the page is empty"))? };
        self.pointer_click(target, at);
        self.after_action()
    }

    /// Scrolls `node` into view and clicks its centre. Err if it has no box.
    pub fn click_node(&mut self, node: NodeId) -> Result<()> {
        self.scroll_into_view(node)?;
        let b = crate::PageApi::bounds(self, node)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "element has no box"))?;
        if b.w <= 0.0 || b.h <= 0.0 { return Err(Error::new(ErrorKind::NotFound, "element has zero size")) }
        self.click_at(b.center())
    }
    pub fn scroll_into_view(&mut self, node: NodeId) -> Result<()> {
        self.update_render()?;
        let r = self.render.borrow().layout.bounds(node).ok_or_else(|| Error::new(ErrorKind::NotFound, "element has no box"))?;
        let (v, s) = (self.host.view.get(), self.host.scroll.get());
        let inside = r.x >= s.x && r.y >= s.y && r.x + r.w <= s.x + v.width && r.y + r.h <= s.y + v.height;
        if !inside { self.scroll_page(Point { x: r.x + r.w / 2.0 - v.width / 2.0, y: r.y + r.h / 2.0 - v.height / 2.0 }) }
        Ok(())
    }

    /// Moves the mouse to `at` (viewport coordinates) without pressing: the events a real pointer
    /// makes when it moves, and `:hover` follows. For the DevTools server's mouseMoved.
    pub fn hover(&mut self, at: Point) -> Result<()> {
        if !at.x.is_finite() || !at.y.is_finite() { return Err(Error::new(ErrorKind::Parse, "mouse point is not finite")) }
        let target = match self.hit(at)? { Some(n) => n, None => self.document_element().ok_or_else(|| Error::new(ErrorKind::NotFound, "nothing under the mouse: the page is empty"))? };
        self.move_to(target, at);
        self.after_action()
    }

    /// out and leave on what the pointer left, over and enter on what it entered, then move.
    /// Leave goes innermost first, enter outermost first; neither reaches a shared ancestor.
    fn move_to(&mut self, target: NodeId, at: Point) {
        let old = self.render.borrow().hovered.filter(|&o| self.host.doc.borrow().get(o).is_some());
        if old != Some(target) {
            let (left, entered) = {
                let d = self.host.doc.borrow();
                let chain = |n: Option<NodeId>| { let mut v = vec![]; let mut c = n; while let Some(x) = c { if d.element(x).is_some() { v.push(x) } c = d.parent(x) } v };
                let (a, b) = (chain(old), chain(Some(target)));
                (a.iter().copied().filter(|n| !b.contains(n)).collect::<Vec<_>>(), b.iter().copied().filter(|n| !a.contains(n)).collect::<Vec<_>>())
            };
            if let Some(o) = old {
                self.mouse("pointerout", o, at, 0);
                self.mouse("mouseout", o, at, 0);
                for &n in &left { self.mouse("pointerleave", n, at, 0); self.mouse("mouseleave", n, at, 0); }
            }
            self.render.borrow_mut().hovered = Some(target);
            self.mouse("pointerover", target, at, 0);
            self.mouse("mouseover", target, at, 0);
            for &n in entered.iter().rev() { self.mouse("pointerenter", n, at, 0); self.mouse("mouseenter", n, at, 0); }
        }
        self.mouse("pointermove", target, at, 0);
        self.mouse("mousemove", target, at, 0);
    }

    /// The mouse sequence a real click makes, then the default action unless it was cancelled.
    fn pointer_click(&mut self, target: NodeId, at: Point) {
        self.move_to(target, at);
        let disabled = { let d = self.host.doc.borrow(); matches!(d.tag(target), "button" | "input" | "select" | "textarea") && forms::is_disabled(&d, target) };
        if disabled { return }
        self.render.borrow_mut().active = Some(target);
        self.mouse("pointerdown", target, at, 1);
        if self.mouse("mousedown", target, at, 1) { self.focus_for_click(target) }
        self.mouse("pointerup", target, at, 1);
        self.mouse("mouseup", target, at, 1);
        self.render.borrow_mut().active = None;
        self.click_and_activate(target, at, 1, 0);
    }

    /// `element.click()`: a click event and its default action, with no mouse movement or focus.
    pub fn activate(&mut self, node: NodeId) -> Result<()> {
        if self.host.doc.borrow().get(node).is_none() { return Err(Error::new(ErrorKind::NotFound, "no such node")) }
        self.click_and_activate(node, Point::default(), 0, 0);
        self.after_action()
    }

    fn activation_target(&self, target: NodeId) -> Option<NodeId> {
        let doc = self.host.doc.borrow();
        let mut cur = Some(target);
        while let Some(n) = cur {
            let hit = match doc.tag(n) {
                "a" | "area" => doc.attr(n, "href").is_some(),
                "button" | "label" | "option" => true,
                "input" => matches!(forms::input_type(&doc, n).as_str(), "submit" | "image" | "reset" | "checkbox" | "radio" | "button" | "file"),
                "summary" => doc.parent(n).is_some_and(|p| doc.tag(p) == "details"),
                _ => false,
            };
            if hit { return Some(n) }
            cur = doc.parent(n);
        }
        None
    }

    fn click_and_activate(&mut self, target: NodeId, at: Point, detail: u32, depth: u8) {
        let act = self.activation_target(target);
        if let Some(a) = act { if forms::is_disabled(&self.host.doc.borrow(), a) && self.host.doc.borrow().tag(a) != "a" { return } }
        // Checkboxes and radios change before the click event and change back if it is cancelled.
        let toggled = act.and_then(|a| self.pre_activate(a));
        let ok = self.mouse("click", target, at, detail);
        if let Some((n, undo)) = toggled {
            if !ok { self.restore_checked(undo); return }
            self.dispatch_ok("input", &[Value::Num(n.0 as f64), Value::Null, Value::Str(String::new())]);
            self.fire_event(Some(n), "change", true, false);
            return;
        }
        if ok { if let Some(a) = act { self.default_action(a, target, depth) } }
    }

    fn pre_activate(&mut self, n: NodeId) -> Option<(NodeId, Vec<(NodeId, bool)>)> {
        let host = self.host.clone();
        let mut doc = host.doc.borrow_mut();
        if doc.tag(n) != "input" { return None }
        match forms::input_type(&doc, n).as_str() {
            "checkbox" => {
                let was = forms::checked(&doc, n);
                doc.set_checked(n, Some(!was));
                Some((n, vec![(n, was)]))
            }
            "radio" => {
                if forms::checked(&doc, n) { return None }
                let name = doc.attr(n, "name").map(String::from);
                let form = forms::form_owner(&doc, n);
                let mut undo = vec![(n, false)];
                if let Some(name) = name.filter(|s| !s.is_empty()) {
                    let group: Vec<_> = doc.walk(Document::ROOT).into_iter()
                        .filter(|&m| m != n && doc.tag(m) == "input" && forms::input_type(&doc, m) == "radio" && doc.attr(m, "name") == Some(name.as_str()) && forms::form_owner(&doc, m) == form && forms::checked(&doc, m))
                        .collect();
                    for m in group { doc.set_checked(m, Some(false)); undo.push((m, true)) }
                }
                doc.set_checked(n, Some(true));
                Some((n, undo))
            }
            _ => None,
        }
    }
    fn restore_checked(&mut self, undo: Vec<(NodeId, bool)>) {
        let mut doc = self.host.doc.borrow_mut();
        for (n, on) in undo { doc.set_checked(n, Some(on)) }
    }

    fn default_action(&mut self, a: NodeId, target: NodeId, depth: u8) {
        let (tag, ty) = { let d = self.host.doc.borrow(); (d.tag(a).to_string(), forms::input_type(&d, a)) };
        match tag.as_str() {
            "a" | "area" => {
                let (href, download) = { let d = self.host.doc.borrow(); (d.attr(a, "href").map(String::from), d.attr(a, "download").is_some()) };
                let Some(href) = href else { return };
                if download { self.warn_once("download", "downloads are not supported; the link was not followed"); return }
                let base = urls::base_url(&self.host.doc.borrow(), &self.url());
                match urls::resolve(&base, &href) {
                    Some(u) => self.pending_nav = Some(Request::get(u, ResourceKind::Document)),
                    None => self.script_error(format!("link to a bad URL: {href:?}")),
                }
            }
            "button" | "input" => {
                let (owner, submit) = { let d = self.host.doc.borrow(); (forms::form_owner(&d, a), forms::is_submit_button(&d, a)) };
                if ty == "file" && tag == "input" { self.warn_once("file", "file inputs are not supported"); return }
                let reset = (tag == "input" && ty == "reset") || (tag == "button" && self.host.doc.borrow().attr(a, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("reset")));
                match owner {
                    Some(f) if submit => self.submit_form(f, Some(a)),
                    Some(f) if reset => self.reset_form(f),
                    _ => {}
                }
            }
            "label" => {
                if depth > 0 { return }
                let control = {
                    let d = self.host.doc.borrow();
                    match d.attr(a, "for") {
                        Some(id) => d.walk(Document::ROOT).into_iter().find(|&m| d.attr(m, "id") == Some(id)),
                        None => d.walk(a).into_iter().skip(1).find(|&m| matches!(d.tag(m), "input" | "select" | "textarea" | "button") && !(d.tag(m) == "input" && forms::input_type(&d, m) == "hidden")),
                    }
                };
                let Some(c) = control else { return };
                if self.host.doc.borrow().is_ancestor(c, target) { return }
                self.set_focus(Some(c));
                self.click_and_activate(c, Point::default(), 0, depth + 1);
            }
            "summary" => {
                let host = self.host.clone();
                let mut d = host.doc.borrow_mut();
                if let Some(det) = d.parent(a) {
                    if d.attr(det, "open").is_some() { d.remove_attr(det, "open") } else { d.set_attr(det, "open", "") }
                }
                let det = d.parent(a);
                drop(d);
                self.fire_event(det, "toggle", false, false);
            }
            "option" => {
                let sel = { let d = self.host.doc.borrow(); let mut c = d.parent(a); while let Some(p) = c { if d.tag(p) == "select" { break } c = d.parent(p) } c };
                if let Some(s) = sel {
                    let v = forms::option_value(&self.host.doc.borrow(), a);
                    let _ = self.select_value(s, &v);
                }
            }
            _ => {}
        }
    }

    /// Submits `form` as if `submitter` (a submit button, or None) was used: checks required
    /// fields, fires `submit`, then navigates.
    /// With a script engine the page's own validation (types, lengths, patterns, custom errors) runs
    /// and the submit event carries its submitter; without one only required fields are checked.
    pub(crate) fn submit_form(&mut self, form: NodeId, submitter: Option<NodeId>) {
        if self.rt.is_some() {
            let sub = submitter.map(|n| Value::Num(n.0 as f64)).unwrap_or(Value::Null);
            match self.js("submit", &[Value::Num(form.0 as f64), sub]) {
                Some(Value::Bool(true)) => {}
                Some(Value::Bool(false)) => return,
                _ => { self.script_error("form not sent: the submit step of the page's scripts failed"); return }
            }
        } else {
            let invalid = forms::first_invalid(&self.host.doc.borrow(), &self.host.form_values.borrow(), form);
            if let Some(bad) = invalid {
                let name = self.host.doc.borrow().attr(bad, "name").unwrap_or("").to_string();
                self.console("warning", format!("anvil: form not sent: required field {name:?} is empty"));
                self.fire_event(Some(bad), "invalid", false, true);
                return;
            }
            if !self.fire_event(Some(form), "submit", true, true) { return }
        }
        let url = self.url();
        let req = forms::build_request(&self.host.doc.borrow(), &self.host.form_values.borrow(), form, submitter, &url);
        match req { Ok(r) => self.pending_nav = Some(r), Err(e) => self.script_error(e.message) }
    }
    /// Submits a form the way pressing Enter in it would: through its first submit button if it has one.
    pub fn submit(&mut self, form: NodeId) -> Result<()> {
        if self.host.doc.borrow().tag(form) != "form" { return Err(Error::new(ErrorKind::NotFound, "not a form element")) }
        let button = { let d = self.host.doc.borrow(); forms::controls(&d, form).into_iter().find(|&c| forms::is_submit_button(&d, c) && !forms::is_disabled(&d, c)) };
        match button { Some(b) => self.click_and_activate(b, Point::default(), 0, 0), None => self.submit_form(form, None) }
        self.after_action()
    }
    fn reset_form(&mut self, form: NodeId) {
        // The page's scripts keep their own state for selects and typed text, so they reset it.
        if self.rt.is_some() {
            self.js("reset", &[Value::Num(form.0 as f64)]);
            return;
        }
        if !self.fire_event(Some(form), "reset", true, true) { return }
        let ctl = forms::controls(&self.host.doc.borrow(), form);
        let (mut v, mut doc) = (self.host.form_values.borrow_mut(), self.host.doc.borrow_mut());
        for c in ctl { v.remove(&c); doc.set_checked(c, None) }
    }

    /// Picks the option whose value (or text) is `value` in a `<select>`, firing input and change.
    pub fn select_option(&mut self, select: NodeId, value: &str) -> Result<()> {
        self.select_value(select, value)?;
        self.after_action()
    }
    fn select_value(&mut self, select: NodeId, value: &str) -> Result<()> {
        let host = self.host.clone();
        if self.rt.is_some() {
            if host.doc.borrow().tag(select) != "select" { return Err(Error::new(ErrorKind::NotFound, "not a select element")) }
            // The `selected` attribute is the default, so a user's pick must not touch it.
            match self.js("select", &[Value::Num(select.0 as f64), Value::Str(value.into())]) {
                Some(Value::Bool(true)) => {}
                _ => return Err(Error::new(ErrorKind::NotFound, format!("no option {value:?} that can be picked"))),
            }
        } else {
            let mut d = host.doc.borrow_mut();
            if d.tag(select) != "select" { return Err(Error::new(ErrorKind::NotFound, "not a select element")) }
            let opts = forms::options(&d, select);
            let pick = opts.iter().copied().find(|&o| forms::option_value(&d, o) == value)
                .or_else(|| opts.iter().copied().find(|&o| d.text_content(o).trim() == value))
                .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("no option {value:?}")))?;
            if forms::is_disabled(&d, pick) { return Err(Error::new(ErrorKind::Other, format!("option {value:?} is disabled"))) }
            if d.attr(select, "multiple").is_none() { for &o in &opts { if o != pick { d.remove_attr(o, "selected") } } }
            d.set_attr(pick, "selected", "");
            let v = forms::option_value(&d, pick);
            drop(d);
            host.form_values.borrow_mut().insert(select, v);
        }
        self.dispatch_ok("input", &[Value::Num(select.0 as f64), Value::Null, Value::Str(String::new())]);
        self.fire_event(Some(select), "change", true, false);
        Ok(())
    }

    /// Moves focus, firing `change` on a text control left with a new value.
    pub fn focus(&mut self, node: Option<NodeId>) -> Result<()> {
        if let Some(n) = node { if self.host.doc.borrow().element(n).is_none() { return Err(Error::new(ErrorKind::NotFound, "not an element")) } }
        self.set_focus(node);
        Ok(())
    }
    pub(crate) fn set_focus(&mut self, n: Option<NodeId>) {
        if self.host.focused.get() == n { return }
        if let Some((old, v0)) = self.focus_value.take() {
            let now = forms::value(&self.host.doc.borrow(), &self.host.form_values.borrow(), old);
            if now != v0 { self.fire_event(Some(old), "change", true, false); }
        }
        self.host.focused.set(n);
        self.js_dispatch("focus", &[n.map(|n| Value::Num(n.0 as f64)).unwrap_or(Value::Null)]);
        if let Some(n) = n {
            let d = self.host.doc.borrow();
            if forms::is_text_input(&d, n) { self.focus_value = Some((n, forms::value(&d, &self.host.form_values.borrow(), n))) }
        }
    }
    fn focus_for_click(&mut self, target: NodeId) {
        let f = {
            let d = self.host.doc.borrow();
            let r = self.render.borrow();
            let mut cur = Some(target);
            let mut found = None;
            while let Some(c) = cur { if focusable(&d, &r.styles, c) { found = Some(c); break } cur = d.parent(c) }
            found
        };
        self.set_focus(f);
    }
    fn tab_order(&self) -> Vec<NodeId> {
        let d = self.host.doc.borrow();
        let r = self.render.borrow();
        let mut v: Vec<(i32, usize, NodeId)> = d.walk(Document::ROOT).into_iter().enumerate()
            .filter(|&(_, n)| focusable(&d, &r.styles, n))
            .map(|(i, n)| (d.attr(n, "tabindex").and_then(|t| t.trim().parse().ok()).unwrap_or(0), i, n))
            .filter(|&(t, _, _)| t >= 0)
            .collect();
        v.sort_by_key(|&(t, i, _)| (if t == 0 { i32::MAX } else { t }, i));
        v.into_iter().map(|(_, _, n)| n).collect()
    }
    fn focus_next(&mut self, back: bool) {
        let _ = self.update_render();
        let order = self.tab_order();
        if order.is_empty() { return }
        let cur = self.host.focused.get().and_then(|f| order.iter().position(|&n| n == f));
        let next = match (cur, back) {
            (None, false) => 0, (None, true) => order.len() - 1,
            (Some(i), false) => (i + 1) % order.len(), (Some(i), true) => (i + order.len() - 1) % order.len(),
        };
        self.set_focus(Some(order[next]));
        // Tabbing into a one-line field selects its text, so typing replaces it.
        if self.host.doc.borrow().tag(order[next]) == "input" && self.editable(order[next]) { self.caret(order[next], "all", false) }
        let _ = self.scroll_into_view(order[next]);
    }

    fn editable(&self, n: NodeId) -> bool {
        let d = self.host.doc.borrow();
        (forms::is_text_input(&d, n) && d.attr(n, "readonly").is_none() && !forms::is_disabled(&d, n)) || content_editable(&d, n)
    }
    fn key_target(&self) -> NodeId {
        self.host.focused.get().or_else(|| self.document_element()).unwrap_or(Document::ROOT)
    }
    fn key(&mut self, ty: &str, key: &str, mods: u32) -> bool {
        let t = self.key_target();
        self.dispatch_ok("key", &[Value::Str(ty.into()), Value::Num(t.0 as f64), Value::Str(key.into()), Value::Str(code_for(key)), Value::Num(mods as f64)])
    }

    /// Changes a control's value and fires `input`; a cancelled input puts the old value back.
    fn edit_value(&mut self, n: NodeId, data: Option<&str>, input_type: &str, f: impl FnOnce(&str) -> String) {
        if content_editable(&self.host.doc.borrow(), n) && !forms::is_text_input(&self.host.doc.borrow(), n) {
            let host = self.host.clone();
            let mut d = host.doc.borrow_mut();
            let old = d.text_content(n);
            let new = f(&old);
            let last = d.walk(n).into_iter().rev().find(|&c| matches!(d.node(c).data, NodeData::Text(_)));
            if let Some(add) = new.strip_prefix(old.as_str()) {
                match last {
                    Some(t) => { let s = d.text_content(t) + add; d.set_text(t, &s) }
                    None => { let t = d.create_text(add); d.append(n, t); }
                }
            } else if let (Some(t), true) = (last, old.starts_with(new.as_str())) {
                let lt = d.text_content(t);
                let cut = floor_char(&lt, lt.len().saturating_sub(old.len() - new.len()));
                d.set_text(t, &lt[..cut]);
            }
            drop(d);
            self.dispatch_ok("input", &[Value::Num(n.0 as f64), data.map(|s| Value::Str(s.into())).unwrap_or(Value::Null), Value::Str(input_type.into())]);
            return;
        }
        // The script side knows the caret and the selection. Without scripts, typing goes at the end.
        let edit = [Value::Num(n.0 as f64), data.map(|s| Value::Str(s.into())).unwrap_or(Value::Null), Value::Str(input_type.into())];
        if self.rt.is_some() && matches!(self.js("edit", &edit), Some(Value::Bool(true))) { return }
        let old = forms::value(&self.host.doc.borrow(), &self.host.form_values.borrow(), n);
        let new = f(&old);
        if new == old { return }
        self.host.form_values.borrow_mut().insert(n, new);
        let ok = self.dispatch_ok("input", &[Value::Num(n.0 as f64), data.map(|s| Value::Str(s.into())).unwrap_or(Value::Null), Value::Str(input_type.into())]);
        if !ok { self.host.form_values.borrow_mut().insert(n, old); }
    }
    fn insert_text(&mut self, n: NodeId, s: &str) {
        let max = self.host.doc.borrow().attr(n, "maxlength").and_then(|m| m.trim().parse::<usize>().ok());
        let single_line = self.host.doc.borrow().tag(n) == "input";
        let s = if single_line { s.replace(['\r', '\n'], "") } else { s.to_string() };
        self.edit_value(n, Some(&s), "insertText", |old| {
            let room = max.map_or(usize::MAX, |m| m.saturating_sub(old.chars().count()));
            format!("{old}{}", s.chars().take(room).collect::<String>())
        });
    }

    pub(crate) fn type_chars(&mut self, text: &str) -> Result<()> {
        let target = self.host.focused.get().filter(|&n| self.editable(n))
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "no editable element has focus; click or focus one first"))?;
        for ch in text.chars() {
            if ch == '\n' { self.press_key("Enter", 0); continue }
            let k = ch.to_string();
            if self.key("keydown", &k, 0) && self.key("keypress", &k, 0) && self.host.focused.get() == Some(target) { self.insert_text(target, &k) }
            self.key("keyup", &k, 0);
        }
        self.after_action()
    }

    pub(crate) fn press_combo(&mut self, combo: &str) -> Result<()> {
        let (key, mods) = parse_combo(combo)?;
        self.press_key(&key, mods);
        self.after_action()
    }

    fn press_key(&mut self, key: &str, mods: u32) {
        let target = self.key_target();
        if self.key("keydown", key, mods) { self.key_default(target, key, mods) }
        self.key("keyup", key, mods);
    }

    fn key_default(&mut self, target: NodeId, key: &str, mods: u32) {
        let editable = self.editable(target);
        let (tag, ty) = { let d = self.host.doc.borrow(); (d.tag(target).to_string(), forms::input_type(&d, target)) };
        let activatable = matches!(tag.as_str(), "button" | "summary") || (tag == "input" && matches!(ty.as_str(), "checkbox" | "radio" | "submit" | "reset" | "button" | "image"));
        let printable = key.chars().count() == 1 && mods & (CTRL | META | ALT) == 0;
        match key {
            " " if activatable => { self.click_and_activate(target, Point::default(), 0, 0) }
            _ if printable => { if self.key("keypress", key, mods) && editable { self.insert_text(target, key) } }
            "Enter" => {
                self.key("keypress", key, mods);
                if editable && tag != "input" { self.edit_value(target, None, "insertLineBreak", |o| format!("{o}\n")) }
                else if tag == "input" && editable { self.implicit_submit(target) }
                else if tag == "a" || activatable { self.click_and_activate(target, Point::default(), 0, 0) }
            }
            "Tab" => self.focus_next(mods & SHIFT != 0),
            "Backspace" if editable => self.edit_value(target, None, "deleteContentBackward", |o| { let mut s = o.to_string(); s.pop(); s }),
            // Without scripts the caret is always at the end, so there is nothing after it to delete.
            "Delete" if editable => self.edit_value(target, None, "deleteContentForward", |o| o.to_string()),
            "a" | "A" if editable && mods & (CTRL | META) != 0 && mods & ALT == 0 => self.caret(target, "all", false),
            "ArrowLeft" | "ArrowRight" | "Home" | "End" if editable => {
                let op = match key { "ArrowLeft" => "left", "ArrowRight" => "right", "Home" => "home", _ => "end" };
                self.caret(target, op, mods & SHIFT != 0);
            }
            // In a one-line field, up and down go to the start and the end.
            "ArrowUp" | "ArrowDown" if editable && tag == "input" => self.caret(target, if key == "ArrowUp" { "home" } else { "end" }, mods & SHIFT != 0),
            "ArrowDown" | "ArrowUp" if tag == "select" => {
                let (opts, cur) = { let d = self.host.doc.borrow(); let o = forms::options(&d, target); let v = forms::value(&d, &self.host.form_values.borrow(), target); let i = o.iter().position(|&x| forms::option_value(&d, x) == v); (o.iter().map(|&x| forms::option_value(&d, x)).collect::<Vec<_>>(), i) };
                let next = match (cur, key) { (Some(i), "ArrowDown") => (i + 1).min(opts.len().saturating_sub(1)), (Some(i), _) => i.saturating_sub(1), (None, _) => 0 };
                if let Some(v) = opts.get(next).cloned() { if Some(next) != cur { let _ = self.select_value(target, &v); } }
            }
            "ArrowDown" | "ArrowUp" | "PageDown" | "PageUp" | "Home" | "End" if !editable => {
                let (v, s) = (self.host.view.get(), self.host.scroll.get());
                let y = match key { "ArrowDown" => s.y + 40.0, "ArrowUp" => s.y - 40.0, "PageDown" => s.y + v.height * 0.875, "PageUp" => s.y - v.height * 0.875, "Home" => 0.0, _ => f32::MAX / 4.0 };
                self.scroll_page(Point { x: s.x, y });
            }
            _ => {}
        }
    }

    /// Moves the caret or selection of a text control (see the `caret` dispatch kind). Only the
    /// page's scripts know the caret, so without an engine this does nothing.
    fn caret(&mut self, n: NodeId, op: &str, extend: bool) {
        if self.rt.is_none() { return }
        self.js("caret", &[Value::Num(n.0 as f64), Value::Str(op.into()), Value::Bool(extend)]);
    }

    fn implicit_submit(&mut self, input: NodeId) {
        let (form, button) = {
            let d = self.host.doc.borrow();
            let f = forms::form_owner(&d, input);
            (f, f.and_then(|f| forms::controls(&d, f).into_iter().find(|&c| forms::is_submit_button(&d, c))))
        };
        let Some(f) = form else { return };
        match button {
            Some(b) if !forms::is_disabled(&self.host.doc.borrow(), b) => self.click_and_activate(b, Point::default(), 0, 0),
            Some(_) => {}
            None => self.submit_form(f, None),
        }
    }

    /// After an action: one turn of the loop, and if it started a navigation, wait for the new page's load.
    pub(crate) fn after_action(&mut self) -> Result<()> {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(DEFAULT_TIMEOUT_MS);
        let serial = self.serial;
        self.navs = 0;
        self.step(Duration::ZERO, deadline);
        if self.serial != serial {
            if self.phase != Phase::Complete { self.run_until(crate::event_loop::Until::Load, deadline); }
            self.drain_console();
            self.report.url = self.url();
            self.report.status = self.status;
            self.report.settled = self.is_settled();
            self.report.elapsed_ms = start.elapsed().as_millis() as u64;
        }
        Ok(())
    }
}

fn floor_char(s: &str, mut i: usize) -> usize { i = i.min(s.len()); while !s.is_char_boundary(i) { i -= 1 } i }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn combos() {
        assert_eq!(parse_combo("Control+Shift+a").unwrap(), ("A".into(), CTRL | SHIFT));
        assert_eq!(parse_combo("Enter").unwrap(), ("Enter".into(), 0));
        assert_eq!(parse_combo("Shift++").unwrap(), ("+".into(), SHIFT));
        assert_eq!(parse_combo("space").unwrap(), (" ".into(), 0));
        assert!(parse_combo("Hyper+x").is_err() && parse_combo("Bogus").is_err() && parse_combo("").is_err());
        assert_eq!((code_for("a"), code_for("7"), code_for(" "), code_for("Enter")), ("KeyA".into(), "Digit7".into(), "Space".into(), "Enter".into()));
    }
}
