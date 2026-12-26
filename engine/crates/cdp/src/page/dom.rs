//! DOM domain. Each frame owns a separate node id range. A
//! node's `nodeId` equals its `backendNodeId`.
use super::*;
use anvil_types::{NodeId, Point};

const TEMP: &str = "anvil-dom-temp";

impl PageThread {
    pub(super) fn dom_call(&mut self, method: &str, p: &J) -> Res {
        match method {
            "DOM.enable" | "DOM.disable" => Ok(json!({})),
            "DOM.describeNode" => {
                let depth = p.get("depth").and_then(J::as_i64).unwrap_or(0).clamp(-1, 64);
                let (id, temp) = self.object_for(p)?;
                let r = self.describe(&id, depth);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                Ok(json!({"node": r?}))
            }
            "DOM.getDocument" => {
                let depth = p.get("depth").and_then(J::as_i64).unwrap_or(1).clamp(-1, 64);
                let id = self.document_object()?;
                let r = self.describe(&id, depth);
                let _ = self.helper("release", &[script::lit(&id)]);
                Ok(json!({"root": r?}))
            }
            "DOM.resolveNode" => {
                if p.get("executionContextId").is_some() {
                    let c = p["executionContextId"].as_i64().unwrap_or(-1);
                    if !self.contexts.iter().any(|x| x.id == c) { return Err(CdpError::server("Cannot find context with specified id")); }
                }
                let backend = p.get("backendNodeId").or_else(|| p.get("nodeId")).and_then(J::as_u64)
                    .ok_or_else(|| CdpError::invalid("Either nodeId or backendNodeId must be specified."))?;
                let group = p_str(p, "objectGroup").map(String::from);
                let obj = self.adopt_backend(backend, group.as_deref())?;
                Ok(json!({"object": obj}))
            }
            "DOM.pushNodesByBackendIdsToFrontend" => Ok(json!({"nodeIds": p.get("backendNodeIds").cloned().unwrap_or(json!([]))})),
            "DOM.requestNode" => {
                let id = need_str(p, "objectId")?.to_string();
                Ok(json!({"nodeId": self.backend_id(&id)?}))
            }
            "DOM.querySelector" | "DOM.querySelectorAll" => {
                let node = p.get("nodeId").and_then(J::as_u64).unwrap_or(0);
                if node != self.frames.node_base + 1 { return Err(CdpError::unsupported("DOM.querySelector below the document node; use Runtime")); }
                let sel = need_str(p, "selector")?;
                let ids: Vec<u64> = self.page.query(sel)?.into_iter().map(|n| self.frames.node_base + n.0 as u64 + 1).collect();
                if method == "DOM.querySelector" { Ok(json!({"nodeId": ids.first().copied().unwrap_or(0)})) } else { Ok(json!({"nodeIds": ids})) }
            }
            "DOM.getContentQuads" => {
                let (id, temp) = self.object_for(p)?;
                let r = self.helper_json("rects", &[script::lit(&id)]);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                let r = r?;
                let quads: Vec<J> = r["rects"].as_array().into_iter().flatten().filter_map(|q| {
                    let v: Vec<f64> = q.as_array()?.iter().filter_map(J::as_f64).collect();
                    let [x, y, w, h] = v[..] else { return None };
                    Some(json!([x, y, x + w, y, x + w, y + h, x, y + h]))
                }).collect();
                if quads.is_empty() { return Err(CdpError::server("Could not compute content quads.")); }
                Ok(json!({"quads": quads}))
            }
            "DOM.getBoxModel" => {
                let (id, temp) = self.object_for(p)?;
                let r = self.helper_json("rects", &[script::lit(&id)]);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                box_model(&r?).ok_or_else(|| CdpError::server("Could not compute box model."))
            }
            "DOM.scrollIntoViewIfNeeded" => {
                let (id, temp) = self.object_for(p)?;
                let rect = p.get("rect").cloned().unwrap_or(J::Null);
                let r = self.helper("scrollIntoView", &[script::lit(&id), script::json_arg(&rect)]);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                match r? {
                    J::String(s) if s == "visible" => Ok(json!({})),
                    J::String(s) if s == "detached" => Err(CdpError::server("Node is detached from document")),
                    J::String(s) if s == "nolayout" => Err(CdpError::server("Node does not have a layout object")),
                    J::String(s) => {
                        let j: J = serde_json::from_str(&s).map_err(|_| CdpError::server("bad helper reply"))?;
                        let x = j["scroll"][0].as_f64().unwrap_or(0.0) as f32;
                        let y = j["scroll"][1].as_f64().unwrap_or(0.0) as f32;
                        self.page.scroll_to(Point { x, y })?;
                        Ok(json!({}))
                    }
                    _ => Err(CdpError::server("bad helper reply")),
                }
            }
            "DOM.focus" => {
                let (id, temp) = self.object_for(p)?;
                let r = self.helper("focus", &[script::lit(&id)]);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                r.map(|_| json!({}))
            }
            "DOM.getOuterHTML" => {
                let (id, temp) = self.object_for(p)?;
                let r = self.helper("outerHTML", &[script::lit(&id)]);
                if temp { let _ = self.helper("release", &[script::lit(&id)]); }
                Ok(json!({"outerHTML": r?}))
            }
            "DOM.getFrameOwner" => self.frame_owner(need_str(p, "frameId")?),
            "DOM.setFileInputFiles" => Err(CdpError::unsupported("setting file input files (PageApi has no file chooser)")),
            _ if matches!(method, "DOM.setAttributeValue" | "DOM.setOuterHTML" | "DOM.removeNode" | "DOM.setNodeValue" | "DOM.highlightNode" | "DOM.getNodeForLocation") =>
                Err(CdpError::unsupported(method)),
            _ => Err(CdpError::not_found(method)),
        }
    }

    /// The remote object a DOM call refers to; `true` when it was made just for this call.
    fn object_for(&mut self, p: &J) -> Result<(String, bool), CdpError> {
        if let Some(id) = p_str(p, "objectId") {
            match id.rsplit_once('.') {
                Some((t, _)) if t == self.token && !t.is_empty() => return Ok((id.to_string(), false)),
                _ => return Err(CdpError::server("Could not find object with given id")),
            }
        }
        let backend = p.get("backendNodeId").or_else(|| p.get("nodeId")).and_then(J::as_u64)
            .ok_or_else(|| CdpError::invalid("Either nodeId, backendNodeId or objectId must be specified"))?;
        let obj = self.adopt_backend(backend, Some(TEMP))?;
        let id = obj["objectId"].as_str().ok_or_else(|| CdpError::server("No node with given id found"))?.to_string();
        Ok((id, true))
    }

    fn document_object(&mut self) -> Result<String, CdpError> {
        let j = self.eval_json(&format!("{}.ev('document',{})", script::prelude(), script::json_arg(&json!({"group": TEMP}))))?;
        j["result"]["objectId"].as_str().map(String::from).ok_or_else(|| CdpError::server("Document is not available"))
    }

    /// The page's own node id for an object, via the contract that nodes cross as numbers.
    fn native_id(&mut self, id: &str) -> Result<NodeId, CdpError> {
        match self.page.eval(&script::helper_raw("node", &[script::lit(id)]))? {
            Value::Str(s) if s.starts_with("perr:") => Err(CdpError::server(s[5..].to_string())),
            Value::Null | Value::Undefined => Err(CdpError::server("Object id doesn't reference a Node")),
            v => v.as_node().ok_or_else(|| CdpError::server(format!("Anvil page returned {} for a node; nodes must cross as numbers", kind_of(&v)))),
        }
    }
    fn backend_id(&mut self, id: &str) -> Result<u64, CdpError> { Ok(self.frames.node_base + self.native_id(id)?.0 as u64 + 1) }

    /// Every node in a fixed document order, as the page's node ids.
    fn all_native(&mut self) -> Result<Vec<u32>, CdpError> {
        match self.page.eval(&script::helper_raw("allIds", &[]))? {
            Value::List(v) => v.iter().map(|x| x.as_node().map(|n| n.0).ok_or_else(|| CdpError::server("Anvil page returned a non-node in a node list"))).collect(),
            Value::Str(s) if s.starts_with("perr:") => Err(CdpError::server(s[5..].to_string())),
            other => Err(CdpError::server(format!("Anvil page returned {} for a node list", kind_of(&other)))),
        }
    }

    /// Finds the object for a backend node id by matching positions in the document order.
    fn adopt_backend(&mut self, backend: u64, group: Option<&str>) -> Result<J, CdpError> {
        let backend = backend.checked_sub(self.frames.node_base).filter(|n| *n < frames::NODE_RANGE).unwrap_or(0);
        if backend == 0 { return Err(CdpError::server("No node with given id found")); }
        let want = u32::try_from(backend - 1).map_err(|_| CdpError::server("Invalid backend node id"))?;
        let ids = self.all_native()?;
        let i = ids.iter().position(|n| *n == want).ok_or_else(|| CdpError::server("No node with given id found"))?;
        let g = group.map(script::lit).unwrap_or_else(|| "undefined".into());
        let r = self.helper("adoptAt", &[i.to_string(), g])?;
        match r {
            J::String(s) if !s.is_empty() => serde_json::from_str(&s).map_err(|_| CdpError::server("bad helper reply")),
            _ => Err(CdpError::server("No node with given id found")),
        }
    }

    fn describe(&mut self, id: &str, depth: i64) -> Result<J, CdpError> {
        let mut node = self.helper_json("describeNode", &[script::lit(id), depth.to_string()])?;
        if depth != 0 {
            let ids = self.all_native()?;
            fill_ids(&mut node, &ids, self.frames.node_base);
        } else {
            let b = self.backend_id(id)?;
            node["backendNodeId"] = json!(b);
            node["nodeId"] = json!(b);
            if let Some(o) = node.as_object_mut() { o.remove("_i"); }
        }
        if node["nodeType"] == 9 { node["frameId"] = J::String(self.id.clone()); }
        self.annotate_frames(&mut node);
        Ok(node)
    }
}

fn fill_ids(n: &mut J, ids: &[u32], base: u64) {
    let b = n.get("_i").and_then(J::as_u64).and_then(|i| ids.get(i as usize)).map(|x| base + *x as u64 + 1).unwrap_or(0);
    if let Some(o) = n.as_object_mut() { o.remove("_i"); o.insert("backendNodeId".into(), json!(b)); o.insert("nodeId".into(), json!(b)); }
    if let Some(kids) = n.get_mut("children").and_then(J::as_array_mut) { for k in kids { fill_ids(k, ids, base); } }
}

fn box_model(r: &J) -> Option<J> {
    let b = r.get("box")?;
    let f = |k: &str| b[k].as_f64().unwrap_or(0.0);
    let side = |k: &str, i: usize| b[k][i].as_f64().unwrap_or(0.0);
    let (x, y, w, h) = (f("x"), f("y"), f("w"), f("h"));
    if w <= 0.0 && h <= 0.0 { return None; }
    let quad = |l: f64, t: f64, r: f64, btm: f64| json!([l, t, r, t, r, btm, l, btm]);
    let border = quad(x, y, x + w, y + h);
    let (bt, br, bb, bl) = (side("border", 0), side("border", 1), side("border", 2), side("border", 3));
    let (pt, pr, pb, pl) = (side("padding", 0), side("padding", 1), side("padding", 2), side("padding", 3));
    let (mt, mr, mb, ml) = (side("margin", 0), side("margin", 1), side("margin", 2), side("margin", 3));
    let padding = quad(x + bl, y + bt, x + w - br, y + h - bb);
    let content = quad(x + bl + pl, y + bt + pt, x + w - br - pr, y + h - bb - pb);
    let margin = quad(x - ml, y - mt, x + w + mr, y + h + mb);
    Some(json!({"model": {"content": content, "padding": padding, "border": border, "margin": margin, "width": w.round(), "height": h.round()}}))
}
