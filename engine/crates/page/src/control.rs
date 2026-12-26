//! Shared controls for the native runner and stdio tools. Never click through an overlay.
use crate::{forms, Page};
use anvil_types::{NodeId, PageApi, Point};
type Check<T> = std::result::Result<T, String>;
fn err(e: anvil_types::Error) -> String {
    format!("{:?} while driving the page", e.kind)
}
pub fn value(p: &Page, n: NodeId) -> String {
    forms::value(&p.host().doc.borrow(), &p.host().form_values.borrow(), n)
}
pub fn sensitive(p: &Page, n: NodeId) -> bool {
    let d = p.host().doc.borrow();
    d.tag(n) == "input" && matches!(forms::input_type(&d, n).as_str(), "password" | "file" | "hidden")
}
pub fn disabled(p: &Page, n: NodeId) -> bool {
    let d = p.host().doc.borrow();
    let mut cursor = Some(n);
    while let Some(el) = cursor {
        if d.attr(el, "inert").is_some()
            || d.attr(el, "aria-disabled") == Some("true")
            || ((el == n || d.tag(el) == "fieldset") && forms::is_disabled(&d, el))
        {
            return true;
        }
        cursor = d.parent(el);
    }
    false
}
pub fn visible(p: &mut Page, n: NodeId) -> Check<bool> {
    if !p.bounds(n).map_err(err)?.is_some_and(|b| b.w > 0. && b.h > 0.) {
        return Ok(false);
    }
    let render = p.render.borrow();
    let d = p.host().doc.borrow();
    let mut cursor = Some(n);
    while let Some(el) = cursor {
        if let Some(style) = render.styles.get(el) {
            if style.opacity <= 0. || (el == n && style.visibility != anvil_types::Visibility::Visible) {
                return Ok(false);
            }
        }
        cursor = d.parent(el);
    }
    Ok(true)
}
pub fn visible_text(p: &mut Page, n: NodeId) -> Check<String> {
    if !visible(p, n)? {
        return Err("Text target is not visible".into());
    }
    let doc = p.host().doc.borrow();
    let rendered = p.render.borrow();
    let s = anvil_extract::visible_text_at(&doc, &rendered.styles, n);
    Ok(s.split_whitespace().collect::<Vec<_>>().join(" "))
}
fn point(p: &mut Page, n: NodeId) -> Check<Point> {
    if !visible(p, n)? {
        return Err("Target is not visible".into());
    }
    p.scroll_into_view(n).map_err(err)?;
    let b = p.bounds(n).map_err(err)?.ok_or("Target has no layout box")?;
    let pt = b.center();
    let view = p.viewport();
    if !(b.w > 0. && b.h > 0. && pt.x >= 0. && pt.y >= 0. && pt.x < view.width && pt.y < view.height) {
        return Err("Target is outside the viewport".into());
    }
    let hit = p
        .hit_test(pt)
        .map_err(err)?
        .ok_or("Target does not receive pointer events")?;
    if !p.host().doc.borrow().is_ancestor(n, hit) {
        return Err("Another element covers the target".into());
    }
    Ok(pt)
}

pub(crate) fn drive(p: &mut Page, node: NodeId, op: &str, text: &str) -> Check<Point> {
    let serial = p.serial;
    if !p.host().doc.borrow().is_connected(node) {
        return Err("Target no longer exists".into());
    }
    if sensitive(p, node) {
        return Err("Private and file inputs are outside workflow scope".into());
    }

    if op == "scroll_into_view" {
        p.scroll_into_view(node).map_err(err)?;
        return Ok(p.scroll());
    }
    if disabled(p, node) {
        return Err("Target is disabled".into());
    }
    let at = point(p, node)?;

    match op {
        "click" => p.click(at).map_err(err)?,
        "hover" => p.hover(at).map_err(err)?,
        "focus" => {
            p.focus(Some(node)).map_err(err)?;
            if p.host().focused.get() != Some(node) {
                return Err("Could not focus target".into());
            }
        }
        "check" | "uncheck" => {
            let want = op == "check";
            {
                let d = p.host().doc.borrow();
                if d.tag(node) != "input"
                    || !matches!(forms::input_type(&d, node).as_str(), "checkbox" | "radio")
                {
                    return Err("Expected a checkbox or radio".into());
                }
                if !want && forms::input_type(&d, node) == "radio" {
                    return Err("Choose a different radio option instead".into());
                }
            }
            let current = p.host().doc.borrow().is_checked(node);
            if current != want {
                p.click(at).map_err(err)?;
            }
            if p.serial != serial
                || !p.host().doc.borrow().is_connected(node)
                || p.host().doc.borrow().is_checked(node) != want
            {
                return Err("Control did not change as requested".into());
            }
        }
        "select" => {
            {
                let d = p.host().doc.borrow();
                if d.tag(node) != "select"
                    || !forms::options(&d, node)
                        .iter()
                        .any(|&o| forms::option_value(&d, o) == text && !forms::is_disabled(&d, o))
                {
                    return Err("Expected an enabled option with that value".into());
                }
            }
            p.select_option(node, text).map_err(err)?;
            if p.serial != serial || !p.host().doc.borrow().is_connected(node) || value(p, node) != text {
                return Err("Option did not remain selected".into());
            }
        }
        "clear" | "fill" | "type" => {
            {
                let d = p.host().doc.borrow();
                if !forms::is_text_input(&d, node) || d.attr(node, "readonly").is_some() {
                    return Err("Expected an editable text field".into());
                }
            }
            let before = value(p, node);
            p.focus(Some(node)).map_err(err)?;
            let focused = |p: &Page| p.host().focused.get() == Some(node);
            if !focused(p) {
                return Err("Field did not take focus".into());
            }
            if op != "type" && !before.is_empty() {
                p.press("Control+a").map_err(err)?;
                if !focused(p) {
                    return Err("Field lost focus".into());
                }
                p.press("Backspace").map_err(err)?;
            }
            if !text.is_empty() {
                if !focused(p) {
                    return Err("Field lost focus".into());
                }
                p.type_text(text).map_err(err)?;
            }
            let result = value(p, node);
            if p.serial != serial
                || !p.host().doc.borrow().is_connected(node)
                || (op != "type" && result != text)
                || (op == "type" && !text.is_empty() && result == before)
            {
                return Err("Text field did not accept the requested edit".into());
            }
        }
        _ => return Err("Unknown targeted action".into()),
    }
    Ok(at)
}
