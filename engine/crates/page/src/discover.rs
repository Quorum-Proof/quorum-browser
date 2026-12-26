//! Finding the resources a document needs, and taking them in when they arrive.
use crate::loader::Purpose;
use crate::render::{is_stylesheet_link, Want};
use crate::scripts::{classify, Script};
use crate::{urls, Page, Phase};
use anvil_dom::Document;
use anvil_types::*;
use std::sync::Arc;

/// Picks an image URL from `srcset` for the device scale and viewport, else `src`.
pub fn choose_image(doc: &Document, n: NodeId, base: &str, view: Viewport) -> Option<String> {
    let src = doc.attr(n, "src").filter(|s| !s.trim().is_empty());
    if let Some(set) = doc.attr(n, "srcset") {
        let want = view.scale.max(0.1);
        let mut cands: Vec<(f32, &str)> = vec![];
        let mut widths = false;
        for cand in set.split(',').map(str::trim).filter(|c| !c.is_empty()) {
            let mut parts = cand.split_ascii_whitespace();
            let Some(url) = parts.next() else { continue };
            let d = parts.next().unwrap_or("1x");
            let density = if let Some(x) = d.strip_suffix('x') { x.parse::<f32>().ok() } else if let Some(w) = d.strip_suffix('w') { widths = true; w.parse::<f32>().ok().map(|w| w / view.width.max(1.0)) } else { None };
            if let Some(d) = density.filter(|d| d.is_finite() && *d > 0.0) { cands.push((d, url)) }
        }
        // `src` counts as the 1x candidate when srcset has none and uses no widths.
        if let Some(s) = src { if !widths && !cands.iter().any(|c| c.0 == 1.0) { cands.push((1.0, s)) } }
        // The smallest candidate that is dense enough, else the densest.
        let best = cands.iter().filter(|c| c.0 >= want).min_by(|a, b| a.0.total_cmp(&b.0)).or_else(|| cands.iter().max_by(|a, b| a.0.total_cmp(&b.0)));
        if let Some((_, u)) = best { return urls::resolve(base, u) }
    }
    src.and_then(|s| urls::resolve(base, s))
}

impl Page {
    pub(crate) fn discover_node(&mut self, doc: &Document, n: NodeId, pos: Option<usize>, base: &str) {
        let parser = pos.is_some();
        let before_load = self.phase < Phase::Complete;
        match doc.tag(n) {
            "script" if self.seen.insert(n) => {
                if !self.config.scripts { return }
                if anvil_webapi::ops_dom::script_started(doc, n) { return }
                let Some((module, mode)) = classify(doc, n, parser) else { return };
                let src = doc.attr(n, "src").map(|s| urls::resolve(base, s).unwrap_or_default());
                let res = match src.as_deref() {
                    Some(u) if !u.is_empty() => match self.loader.request(u, ResourceKind::Script, Purpose::Script, before_load, Some(n)) {
                        Some((id, _)) => Some(id),
                        None => { self.failed(format!("{u}: too many requests on this page")); return }
                    },
                    _ => None,
                };
                let inline = if src.is_none() { doc.text_content(n) } else { String::new() };
                self.scripts.push(Script { node: n, module, mode, src, inline, res, done: false, pos });
            }
            "link" if is_stylesheet_link(doc, n) && self.seen.insert(n) => {
                let Some(u) = doc.attr(n, "href").and_then(|h| urls::resolve(base, h)) else { return };
                match self.loader.request(&u, ResourceKind::Stylesheet, Purpose::Sheet, before_load, Some(n)) {
                    Some((id, done)) => {
                        if let Some(p) = pos { self.sheet_pos.push((p, id)) }
                        if done { self.ready_now.push(id) }
                    }
                    None => self.failed(format!("{u}: too many requests on this page")),
                }
            }
            "img" => {
                if !self.config.images { return }
                let Some(u) = choose_image(doc, n, base, self.host.view.get()) else { return };
                if self.img_src.get(&n) == Some(&u) { return }
                self.img_src.insert(n, u.clone());
                match self.loader.request(&u, ResourceKind::Image, Purpose::Image, before_load, Some(n)) {
                    Some((id, true)) => self.ready_now.push(id),
                    Some(_) => {}
                    None => self.failed(format!("{u}: too many requests on this page")),
                }
            }
            "iframe" | "frame" if self.seen.insert(n) && self.warned.insert("frames") => {
                self.console("warning", "anvil: frames are not loaded; their content is missing");
            }
            _ => {}
        }
    }

    /// Looks for scripts, sheets and images that scripts added or changed. Only when the tree changed.
    pub(crate) fn discover_dynamic(&mut self) {
        let host = self.host.clone();
        let Ok(doc) = host.doc.try_borrow() else { return };
        if self.seen_version == Some(doc.version()) { return }
        self.seen_version = Some(doc.version());
        let base = urls::base_url(&doc, &self.url());
        for n in doc.walk(Document::ROOT) { self.discover_node(&doc, n, None, &base) }
    }

    /// Asks for what style work found: imports, web fonts, background images.
    pub(crate) fn request_wants(&mut self) {
        let wants: Vec<Want> = std::mem::take(&mut self.render.borrow_mut().wants);
        let before_load = self.phase < Phase::Complete;
        for w in wants {
            let r = match &w {
                Want::Import(u) => self.loader.request(u, ResourceKind::Stylesheet, Purpose::Import, before_load, None),
                Want::Font { url, family, weight, italic } =>
                    self.loader.request(url, ResourceKind::Font, Purpose::Font { family: family.clone(), weight: *weight, italic: *italic }, before_load, None),
                Want::Background(u) => if self.config.images { self.loader.request(u, ResourceKind::Image, Purpose::Background, false, None) } else { continue },
            };
            match r { Some((id, true)) => self.ready_now.push(id), Some(_) => {}, None => self.failed(format!("{w:?}: too many requests on this page")) }
        }
    }

    /// Takes in finished subresources. Scripts are run by the document state machine, not here.
    pub(crate) fn process_resources(&mut self, wait: std::time::Duration) -> bool {
        let mut done = self.loader.poll(wait);
        done.append(&mut self.ready_now);
        if done.is_empty() { return false }
        for id in done {
            let (purpose, nodes, requested) = { let r = &self.loader.items[id]; (r.purpose.clone(), r.nodes.clone(), r.requested.clone()) };
            let resp = self.loader.ok_response(id);
            if let Some(f) = self.loader.failure(id) { if purpose != Purpose::Script { self.failed(f) } }
            let mut ok = resp.is_some();
            match &purpose {
                Purpose::Script => continue,
                Purpose::Sheet | Purpose::Import => if let Some(r) = &resp {
                    let text = anvil_html::decode(&r.body, Some(r.header("content-type").unwrap_or("text/css")));
                    self.render.borrow_mut().add_sheet_body(&requested, text, r.url.clone());
                },
                Purpose::Font { family, weight, italic } => if let Some(r) = &resp {
                    let added = self.render.borrow().fonts.add_web_font(family, *weight, *italic, r.body.clone());
                    if added { self.web_fonts_used = true; self.render.borrow_mut().fonts_version += 1 } else { self.failed(format!("{requested}: font could not be used")) }
                },
                Purpose::Image | Purpose::Background => if let Some(r) = &resp {
                    match anvil_image::decode(&r.body, r.header("content-type"), None) {
                        Ok(bmp) => {
                            let size = Size { w: bmp.width as f32, h: bmp.height as f32 };
                            let mut rd = self.render.borrow_mut();
                            rd.images.insert(requested.clone(), Arc::new(bmp));
                            for &n in &nodes { rd.node_images.insert(n, requested.clone()); rd.image_sizes.insert(n, size); }
                            rd.images_version += 1;
                        }
                        Err(e) => { ok = false; self.failed(format!("{requested}: picture could not be decoded: {e}")) }
                    }
                },
            }
            let what = if ok { "load" } else { "error" };
            for n in nodes {
                // An <img> whose src moved on since this request started gets no event for it.
                if purpose == Purpose::Image && self.img_src.get(&n) != Some(&requested) { continue }
                self.js_dispatch("resource", &[Value::Num(n.0 as f64), Value::Str(what.into())]);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn srcset_picks_by_density() {
        let mut d = Document::new();
        let img = d.create_element("img");
        d.set_attr(img, "src", "a.png");
        d.set_attr(img, "srcset", "s.png 1x, m.png 2x, l.png 3x, junk, bad.png -2x");
        let v = |scale| Viewport { width: 1000.0, height: 500.0, scale };
        assert_eq!(choose_image(&d, img, "https://x.test/", v(1.0)).unwrap(), "https://x.test/s.png");
        assert_eq!(choose_image(&d, img, "https://x.test/", v(1.5)).unwrap(), "https://x.test/m.png");
        assert_eq!(choose_image(&d, img, "https://x.test/", v(4.0)).unwrap(), "https://x.test/l.png");
        d.set_attr(img, "srcset", "w.png 500w, ww.png 2000w");
        assert_eq!(choose_image(&d, img, "https://x.test/", v(1.0)).unwrap(), "https://x.test/ww.png");
        d.set_attr(img, "srcset", "two.png 2x");
        assert_eq!(choose_image(&d, img, "https://x.test/", v(1.0)).unwrap(), "https://x.test/a.png", "src is the 1x candidate");
        d.remove_attr(img, "srcset");
        assert_eq!(choose_image(&d, img, "https://x.test/", v(1.0)).unwrap(), "https://x.test/a.png");
    }
}
