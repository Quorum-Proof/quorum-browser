//! Same-origin iframe trees. A child owns a PageApi and independent JS handles,
//! but shares the target's transport. CDP pointer coordinates are in the root viewport.
use super::*;
use anvil_types::{FrameSource, NodeId, WaitUntil};
use std::cell::Cell;
use std::rc::Rc;
use url::Url;

const BRIDGE: &str = include_str!("../../js/frames.js");
// Keep all 25 ranges inside positive signed CDP integers. A document
// cannot approach 67 million live nodes within the process memory limit.
pub(super) const NODE_RANGE: u64 = 1 << 26;
const MAX_FRAMES: usize = 24;
const _: () = assert!((MAX_FRAMES as u64 + 1) * NODE_RANGE <= i32::MAX as u64);
const MAX_DEPTH: usize = 4;
const FRAME_MS: u64 = 5000;

#[derive(Default)]
pub(super) struct Frames {
    pub parent: Option<String>,
    pub name: String,
    pub node_base: u64,
    children: Vec<Child>,
    ancestors: Vec<String>,
    focused: Option<String>,
    budget: Rc<Cell<usize>>,
    deadline: Option<Instant>,
    version: Option<u64>,
    sources: Vec<FrameSource>,
    linked: bool,
}

struct Child {
    owner: NodeId,
    src: String,
    scripts_disabled: bool,
    inset: (f64, f64),
    page: PageThread,
}

fn frame_url(base: &Url, src: &str, ancestors: &[String]) -> Option<Url> {
    if src.trim().is_empty() {
        return None;
    }
    let u = base.join(src).ok()?;
    if !matches!(u.scheme(), "http" | "https")
        || u.origin() != base.origin()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return None;
    }
    let path = u.as_str().split('#').next()?;
    if base.as_str().split('#').next() == Some(path) || ancestors.iter().any(|a| a == path) {
        return None;
    }
    Some(u)
}

impl PageThread {
    pub(super) fn frame_screenshot(&mut self, full: bool, budget: &mut u64) -> Result<Vec<u8>, CdpError> {
        self.sync_children(false);
        let mut images = Vec::new();
        for child in &mut self.frames.children {
            if self.page.bounds(child.owner)?.is_none() {
                continue;
            }
            let v = child.page.viewport;
            let pixels =
                ((v.width * v.scale).ceil() as u64).saturating_mul((v.height * v.scale).ceil() as u64);
            *budget = budget
                .checked_sub(pixels)
                .ok_or_else(|| CdpError::server("Subframe snapshot exceeds the total pixel limit"))?;
            images.push((child.owner, child.page.frame_screenshot(false, budget)?));
        }
        Ok(self.page.screenshot_with_frames(full, &images)?)
    }

    pub(super) fn frame_tree(&self) -> J {
        let mut tree = json!({"frame": self.frame_json()});
        if !self.frames.children.is_empty() {
            tree["childFrames"] =
                J::Array(self.frames.children.iter().map(|c| c.page.frame_tree()).collect());
        }
        tree
    }

    pub(super) fn announce_child_contexts(&mut self, sid: &str) {
        let mut events = Vec::new();
        self.collect_contexts(&mut events);
        for context in events {
            self.emit_to(sid, "Runtime.executionContextCreated", json!({"context":context}));
        }
    }

    fn collect_contexts(&self, out: &mut Vec<J>) {
        for child in &self.frames.children {
            out.extend(child.page.contexts.iter().map(|c| child.page.ctx_json(c)));
            child.page.collect_contexts(out);
        }
    }

    pub(super) fn destroy_contexts(&mut self) {
        for c in std::mem::take(&mut self.contexts) {
            self.emit(
                Flag::Runtime,
                "Runtime.executionContextDestroyed",
                json!({"executionContextId": c.id, "executionContextUniqueId": c.unique}),
            );
        }
    }

    pub(super) fn detach_children(&mut self) {
        self.frames.linked = false;
        self.frames.sources.clear();
        self.frames.focused = None;
        for child in std::mem::take(&mut self.frames.children) {
            self.detach(child);
        }
    }

    fn detach(&mut self, mut child: Child) {
        if self.frames.focused.as_ref() == Some(&child.page.id) {
            self.frames.focused = None;
        }
        child.page.buffering = self.buffering;
        child.page.detach_children();
        child.page.destroy_contexts();
        for (_, p) in std::mem::take(&mut child.page.pending) {
            self.respond(
                &p.session,
                &p.id,
                &Err(CdpError::server("Execution context was destroyed.")),
            );
        }
        self.buf.append(&mut child.page.buf);
        self.emit(
            Flag::Page,
            "Page.frameDetached",
            json!({"frameId": child.page.id, "reason": "remove"}),
        );
    }

    pub(super) fn attach_children(&mut self) {
        if self.frames.parent.is_none() {
            self.frames.budget.set(MAX_FRAMES);
            self.frames.deadline = Some(Instant::now() + Duration::from_millis(FRAME_MS));
        } else {
            let _ = self.page.eval(BRIDGE);
            let _ = self.page.eval("__anvilFrames.parent()");
            self.frames.linked = true;
        }
        self.sync_children(true);
    }

    // Reconcile by native node identity and resolved URL, never DOM position.
    // An unrelated mutation must not reload a sibling or lose typed values.
    pub(super) fn sync_children(&mut self, initial: bool) {
        if self.frames.ancestors.len() >= MAX_DEPTH {
            return;
        }
        let version = self.page.document_version();
        if !initial && self.frames.version == version {
            return;
        }
        self.frames.version = version;
        let Ok(base) = Url::parse(&self.url) else { return };
        let sources = self.page.frame_sources(MAX_FRAMES);
        if sources == self.frames.sources {
            return;
        }
        self.frames.sources = sources.clone();
        if !initial {
            self.frames.deadline = Some(Instant::now() + Duration::from_millis(FRAME_MS));
        }
        if !self.frames.linked && !sources.is_empty() {
            if self.page.eval(BRIDGE).is_err() {
                return;
            }
            self.frames.linked = true;
        }
        let mut old = std::mem::take(&mut self.frames.children);
        let mut links = Vec::new();
        let mut bytes_left = 2 * 1024 * 1024usize;
        for source in sources {
            let Some(url) = frame_url(&base, &source.src, &self.frames.ancestors) else {
                continue;
            };
            let owner = source.owner;
            if let Some(i) = old.iter().position(|c| c.owner == owner && c.src == source.src && c.scripts_disabled == source.scripts_disabled) {
                let mut child = old.remove(i);
                child.page.frames.name = source.name;
                links.push(json!([owner.0, child.page.id]));
                self.frames.children.push(child);
                continue;
            }
            let left = self.frames.budget.get();
            let ms = self.frames.deadline.map_or(0, |d| {
                d.saturating_duration_since(Instant::now()).as_millis() as u64
            });
            if left == 0 || ms == 0 {
                continue;
            }
            self.frames.budget.set(left - 1);
            match self.attach_child(source, url, ms) {
                Ok(child) => {
                    // Origin and frame policy were checked by attach_child.
                    // Limit the data retained by the parent's synchronous view.
                    let html = child.page.page.html();
                    let markup = if html.len() <= bytes_left.min(512 * 1024) {
                        bytes_left -= html.len();
                        Some(html)
                    } else {
                        self.warn_once("frame-view", "frame document too large for synchronous access");
                        None
                    };
                    let info = child.page.page.frame_document_info();
                    links.push(json!([owner.0, child.page.id, child.page.url, markup, info]));
                    self.frames.children.push(child);
                }
                Err(e) => self.warn_once("frame", format!("could not load a frame: {}", e.message)),
            }
        }
        for child in old {
            self.detach(child);
        }
        let _ = self.page.eval(&format!(
            "__anvilFrames.link({})",
            script::json_arg(&J::Array(links))
        ));
    }

    fn attach_child(&mut self, source: FrameSource, url: Url, ms: u64) -> Result<Child, CdpError> {
        let owner = source.owner;
        let spec = self.eval_json(&format!("__anvilFrames.measure({})", owner.0))?;
        let id = new_id();
        let mut child = PageThread::new(
            self.context.new_page()?,
            self.hub.clone(),
            id.clone(),
            Default::default(),
            self.dialog.clone(),
            self.context.clone(),
        );
        let n = |key| p_f64(&spec, key).unwrap_or(0.);
        let viewport = Viewport {
            width: n("w").clamp(1., 8192.) as f32,
            height: n("h").clamp(1., 8192.) as f32,
            scale: self.viewport.scale,
        };
        child.page.restrict_to_parent(&origin_of(&self.url))?;
        if source.scripts_disabled { child.page.disable_frame_scripts()?; }
        child.page.set_viewport(viewport)?;
        child.viewport = viewport;
        child.frames.parent = Some(self.id.clone());
        child.frames.name = source.name;
        child.frames.budget = self.frames.budget.clone();
        child.frames.node_base = (MAX_FRAMES - self.frames.budget.get()) as u64 * NODE_RANGE;
        child.frames.deadline = self.frames.deadline;
        child.frames.ancestors = self.frames.ancestors.clone();
        child
            .frames
            .ancestors
            .push(self.url.split('#').next().unwrap_or("").into());
        child.sessions = self.sessions.clone();
        if !source.scripts_disabled { child.init_scripts = self.init_scripts.clone(); }
        child.bindings = self
            .bindings
            .iter()
            .filter(|b| b.ctx_id.is_none())
            .cloned()
            .collect();
        let report = child.page.goto(url.as_str(), WaitUntil::Load, ms)?;
        if origin_of(&child.page.url()) != origin_of(&self.url) {
            return Err(CdpError::unsupported("cross-origin iframe redirects"));
        }
        self.emit(
            Flag::Page,
            "Page.frameAttached",
            json!({"frameId": id, "parentFrameId": self.id}),
        );
        child.buffering = self.buffering;
        child.new_document_events(Some(&report), true);
        child.buffering = false;
        self.buf.append(&mut child.buf);
        Ok(Child {
            owner,
            src: source.src,
            scripts_disabled: source.scripts_disabled,
            inset: (n("l"), n("t")),
            page: child,
        })
    }

    pub(super) fn annotate_frames(&self, node: &mut J) {
        if let Some(c) =
            self.frames.children.iter().find(|c| {
                Some(self.frames.node_base + c.owner.0 as u64 + 1) == node["backendNodeId"].as_u64()
            })
        {
            node["frameId"] = json!(c.page.id);
        }
        if let Some(children) = node.get_mut("children").and_then(J::as_array_mut) {
            for child in children {
                self.annotate_frames(child);
            }
        }
    }

    pub(super) fn frame_owner(&self, id: &str) -> Res {
        for child in &self.frames.children {
            if child.page.id == id {
                let node = self.frames.node_base + child.owner.0 as u64 + 1;
                return Ok(json!({"backendNodeId":node, "nodeId":node}));
            }
            if let Ok(owner) = child.page.frame_owner(id) {
                return Ok(owner);
            }
        }
        Err(CdpError::server(
            "Frame with the given id does not belong to the target.",
        ))
    }

    fn owns(&self, p: &J) -> bool {
        if let Some(n) = p
            .get("backendNodeId")
            .or_else(|| p.get("nodeId"))
            .and_then(J::as_u64)
        {
            if n > self.frames.node_base && n < self.frames.node_base + NODE_RANGE {
                return true;
            }
        }
        let object = p_str(p, "objectId").or_else(|| p_str(p, "promiseObjectId"));
        let ctx = p["contextId"]
            .as_i64()
            .or_else(|| p["executionContextId"].as_i64());
        let unique = p_str(p, "uniqueContextId");
        if let Some(obj) = object {
            if obj
                .rsplit_once('.')
                .is_some_and(|(t, _)| t == self.token && !t.is_empty())
            {
                return true;
            }
        }
        if p_str(p, "frameId") == Some(&self.id)
            || self
                .contexts
                .iter()
                .any(|c| ctx == Some(c.id) || unique == Some(&c.unique))
        {
            return true;
        }
        self.frames.children.iter().any(|c| c.page.owns(p))
    }

    fn child_rect(&mut self, i: usize) -> Option<(f64, f64, f64, f64)> {
        let c = &self.frames.children[i];
        let r = self.page.bounds(c.owner).ok()??;
        Some((
            r.x as f64 + c.inset.0,
            r.y as f64 + c.inset.1,
            c.page.viewport.width as f64,
            c.page.viewport.height as f64,
        ))
    }

    pub(super) fn route_frame(&mut self, sid: &str, method: &str, p: &J) -> Option<Reply> {
        if self.frames.children.is_empty() || method == "DOM.getFrameOwner" {
            return None;
        }
        let mouse = method == "Input.dispatchMouseEvent";
        let keyboard = matches!(method, "Input.dispatchKeyEvent" | "Input.insertText");
        let mut params = p.clone();
        let pos = if mouse {
            let (x, y) = (p_f64(p, "x")?, p_f64(p, "y")?);
            let at = anvil_types::Point { x: x as f32, y: y as f32 };
            let owner = match self.page.hit_test(at) {
                Ok(n) => n,
                Err(e) => return Some(Reply::Now(Err(e.into()))),
            };
            let hit = (0..self.frames.children.len()).rev().find(|&i| {
                Some(self.frames.children[i].owner) == owner && self.child_rect(i)
                    .is_some_and(|(l, t, w, h)| x >= l && x < l + w && y >= t && y < t + h)
            });
            if p_str(p, "type") == Some("mousePressed") {
                self.focus_branch(hit.map(|i| self.frames.children[i].page.id.clone()));
            }
            hit?
        } else if keyboard {
            self.frames
                .children
                .iter()
                .position(|c| Some(&c.page.id) == self.frames.focused.as_ref())?
        } else {
            self.frames.children.iter().position(|c| c.page.owns(p))?
        };
        let (x, y, _, _) = if mouse || matches!(method, "DOM.getContentQuads" | "DOM.getBoxModel") {
            self.child_rect(pos).unwrap_or_default()
        } else { (0.,0.,0.,0.) };
        if mouse {
            params["x"] = json!(p_f64(p, "x")? - x);
            params["y"] = json!(p_f64(p, "y")? - y);
        }
        let child = &mut self.frames.children[pos].page;
        child.cur_id = self.cur_id.clone();
        child.sessions = self.sessions.clone();
        child.buffering = self.buffering;
        let mut reply = child.dispatch(sid, method, &params);
        child.buffering = false;
        self.buf.append(&mut child.buf);
        if let Reply::Now(Ok(ref mut r)) = reply {
            match method {
                "DOM.getContentQuads" => {
                    if let Some(quads) = r["quads"].as_array_mut() {
                        for quad in quads {
                            translate(quad, x, y);
                        }
                    }
                }
                "DOM.getBoxModel" => {
                    for k in ["content", "padding", "border", "margin"] {
                        translate(&mut r["model"][k], x, y);
                    }
                }
                "DOM.focus" => self.frames.focused = Some(child.id.clone()),
                _ => {}
            }
        }
        Some(reply)
    }

    pub(super) fn pump_children(&mut self) {
        self.sync_children(false);
        for c in &mut self.frames.children {
            c.page.sessions = self.sessions.clone();
            let _ = c.page.page.pump(1);
            if c.page.last_tick.elapsed() >= Duration::from_millis(15) {
                c.page.tick();
            }
            c.page.pump_children();
        }
        if self.frames.parent.is_none() {
            self.relay_messages();
        }
    }

    fn focus_branch(&mut self, next: Option<String>) {
        if self.frames.focused == next {
            return;
        }
        if let Some(old) = self.frames.focused.take() {
            if let Some(c) = self.frames.children.iter_mut().find(|c| c.page.id == old) {
                c.page.focus_branch(None);
                let _ = c.page.page.eval("__anvilFrames.blur()");
            }
        } else {
            let _ = self.page.eval("__anvilFrames.blur()");
        }
        self.frames.focused = next;
    }

    fn receive(&mut self, msg: &J, from: &str, source_origin: &str) {
        let Some(text) = p_str(msg, "text") else { return };
        let dest = origin_of(&self.page.url());
        if source_origin == "://" || source_origin != dest || text.len() > 262144 {
            return;
        }
        if !matches!(p_str(msg, "origin"), Some("*")) && p_str(msg, "origin") != Some(&dest) {
            return;
        }
        let _ = self.page.eval(&format!(
            "__anvilFrames.receive({},{},{})",
            script::lit(from),
            script::lit(source_origin),
            script::lit(text)
        ));
    }

    pub(super) fn relay_messages(&mut self) {
        if self.frames.children.is_empty() {
            return;
        }
        let mut upward = Vec::new();
        self.exchange(&mut upward);
    }

    fn exchange(&mut self, upward: &mut Vec<J>) -> bool {
        let origin = origin_of(&self.page.url());
        let state = self.eval_json("__anvilFrames.take()").unwrap_or(J::Null);
        let mut focused = p_bool(&state, "focused");
        if focused {
            self.focus_branch(None);
        }
        for msg in state["messages"].as_array().into_iter().flatten().take(64) {
            if p_str(&msg, "key") == Some("parent") {
                upward.push(msg.clone());
            } else if let Some(c) = self
                .frames
                .children
                .iter_mut()
                .find(|c| p_str(&msg, "key") == Some(&c.page.id))
            {
                c.page.receive(msg, "parent", &origin);
            }
        }
        for i in 0..self.frames.children.len() {
            let c = &mut self.frames.children[i].page;
            let mut replies = Vec::new();
            let took_focus = c.exchange(&mut replies);
            let key = c.id.clone();
            let src = origin_of(&c.page.url());
            for msg in replies {
                self.receive(&msg, &key, &src);
            }
            if took_focus {
                self.focus_branch(Some(key));
                focused = true;
            }
        }
        focused
    }
}

fn translate(quad: &mut J, x: f64, y: f64) {
    if let Some(a) = quad.as_array_mut() {
        for pair in a.chunks_exact_mut(2) {
            pair[0] = json!(pair[0].as_f64().unwrap_or_default() + x);
            pair[1] = json!(pair[1].as_f64().unwrap_or_default() + y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_same_origin_http_children_without_cycles() {
        let base = Url::parse("https://host.test/a/page").unwrap();
        let ancestors = vec!["https://host.test/top".to_string()];
        let child = frame_url(&base, "../child?x=1#here", &ancestors).unwrap();
        assert_eq!(child.as_str(), "https://host.test/child?x=1#here");
        for src in [
            "",
            "   ",
            "#loop",
            "/top#cycle",
            "https://host.test:444/path",
            "//other.test/child",
            "http://host.test/child",
            "https://name@host.test/path",
            "data:text/html,hello",
            "javascript:0",
            "file:///tmp/document",
        ] {
            assert!(frame_url(&base, src, &ancestors).is_none(), "accepted {src}");
        }
    }

    #[test]
    fn nested_quads_use_both_content_offsets() {
        let mut quad = json!([0, 5, 10, 5, 10, 10, 0, 10]);
        translate(&mut quad, 8.5, 25.);
        translate(&mut quad, 10., -3.);
        assert_eq!(quad, json!([18.5, 27.0, 28.5, 27.0, 28.5, 32.0, 18.5, 32.0]));
    }
}
