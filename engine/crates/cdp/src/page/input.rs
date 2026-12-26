//! Input domain, mapped onto `PageApi::click`, `type_text`, `press` and `scroll_to`.
use super::*;
use anvil_types::Point;

#[derive(Default)]
pub(crate) struct Mouse { x: f64, y: f64, down: Option<(f64, f64)>, typed_on_keydown: bool }

const ALT: i64 = 1;
const CTRL: i64 = 2;
const META: i64 = 4;
const SHIFT: i64 = 8;

impl PageThread {
    pub(super) fn input_call(&mut self, method: &str, p: &J) -> Res {
        let r = match method {
            "Input.dispatchMouseEvent" => self.mouse_event(p),
            "Input.dispatchKeyEvent" => self.key_event(p),
            "Input.insertText" => {
                let t = p_str(p, "text").unwrap_or("");
                if !t.is_empty() { self.page.type_text(t)?; }
                Ok(json!({}))
            }
            "Input.setIgnoreInputEvents" => if p_bool(p, "ignore") { Err(CdpError::unsupported("ignoring input events")) } else { Ok(json!({})) },
            "Input.setInterceptDrags" => if p_bool(p, "enabled") { Err(CdpError::unsupported("drag interception")) } else { Ok(json!({})) },
            _ if matches!(method, "Input.dispatchTouchEvent" | "Input.dispatchDragEvent" | "Input.emulateTouchFromMouseEvent" | "Input.synthesizeTapGesture"
                | "Input.synthesizeScrollGesture" | "Input.imeSetComposition") => Err(CdpError::unsupported(method)),
            _ => Err(CdpError::not_found(method)),
        };
        let quiet = matches!(p_str(p, "type"), Some("mouseMoved") | Some("mousePressed") | Some("keyUp"));
        if r.is_ok() && method.starts_with("Input.dispatch") && !quiet || method == "Input.insertText" { self.check_document(); }
        r
    }

    fn mouse_event(&mut self, p: &J) -> Res {
        let ty = need_str(p, "type")?;
        let x = p_f64(p, "x").ok_or_else(|| CdpError::invalid("Invalid parameters: x"))?;
        let y = p_f64(p, "y").ok_or_else(|| CdpError::invalid("Invalid parameters: y"))?;
        let button = p_str(p, "button").unwrap_or("none");
        match ty {
            "mouseMoved" => {
                self.mouse.x = x; self.mouse.y = y;
                match self.page.hover(anvil_types::Point { x: x as f32, y: y as f32 }) {
                    Ok(()) => {}
                    Err(e) if e.kind == anvil_types::ErrorKind::Unsupported => note_no_effect("Input.dispatchMouseEvent(mouseMoved)", "this page has no hover, so no mousemove events fire"),
                    // Nothing under the pointer: a real mouse can rest there too.
                    Err(e) if e.kind == anvil_types::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
                Ok(json!({}))
            }
            "mousePressed" => {
                if button != "left" { return Err(CdpError::unsupported(format!("the {button} mouse button"))); }
                self.mouse.down = Some((x, y));
                Ok(json!({}))
            }
            "mouseReleased" => {
                if button != "left" { return Err(CdpError::unsupported(format!("the {button} mouse button"))); }
                let Some((dx, dy)) = self.mouse.down.take() else { return Ok(json!({})) };
                if (dx - x).abs() > 4.0 || (dy - y).abs() > 4.0 { return Err(CdpError::unsupported("mouse drags")); }
                // clickCount 2 is the second click of a double click; PageApi fires one click per call.
                self.page.click(Point { x: x as f32, y: y as f32 })?;
                self.mouse.x = x; self.mouse.y = y;
                Ok(json!({}))
            }
            "mouseWheel" => {
                let m = self.helper_json("metrics", &[])?;
                let sx = m["sx"].as_f64().unwrap_or(0.0) + p_f64(p, "deltaX").unwrap_or(0.0);
                let sy = m["sy"].as_f64().unwrap_or(0.0) + p_f64(p, "deltaY").unwrap_or(0.0);
                self.page.scroll_to(Point { x: sx.max(0.0) as f32, y: sy.max(0.0) as f32 })?;
                Ok(json!({}))
            }
            other => Err(CdpError::invalid(format!("Invalid parameters: unknown mouse event type {other}"))),
        }
    }

    fn key_event(&mut self, p: &J) -> Res {
        let ty = need_str(p, "type")?;
        let key = p_str(p, "key").unwrap_or("");
        let text = p_str(p, "text").unwrap_or("");
        let mods = p.get("modifiers").and_then(J::as_i64).unwrap_or(0);
        match ty {
            "keyDown" | "rawKeyDown" => {
                self.mouse.typed_on_keydown = false;
                if matches!(key, "Shift" | "Control" | "Alt" | "Meta" | "CapsLock") { return Ok(json!({})); }
                if mods & (ALT | CTRL | META) != 0 {
                    let mut combo = String::new();
                    if mods & CTRL != 0 { combo.push_str("Control+"); }
                    if mods & ALT != 0 { combo.push_str("Alt+"); }
                    if mods & META != 0 { combo.push_str("Meta+"); }
                    if mods & SHIFT != 0 { combo.push_str("Shift+"); }
                    combo.push_str(if key.is_empty() { text } else { key });
                    self.page.press(&combo)?;
                } else if ty == "keyDown" && is_printable(text) {
                    self.page.type_text(text)?;
                    self.mouse.typed_on_keydown = true;
                } else if !key.is_empty() {
                    self.page.press(key)?;
                } else {
                    return Err(CdpError::invalid("Invalid parameters: key or text expected"));
                }
                Ok(json!({}))
            }
            "char" => {
                if !self.mouse.typed_on_keydown && !text.is_empty() { self.page.type_text(text)?; }
                self.mouse.typed_on_keydown = false;
                Ok(json!({}))
            }
            // press and type_text already release the key.
            "keyUp" => Ok(json!({})),
            other => Err(CdpError::invalid(format!("Invalid parameters: unknown key event type {other}"))),
        }
    }
}

fn is_printable(t: &str) -> bool { !t.is_empty() && t.chars().all(|c| !c.is_control()) }
