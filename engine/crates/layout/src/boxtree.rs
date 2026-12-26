//! DOM + styles to the box tree: display none/contents, anonymous boxes, pseudo elements,
//! list markers, replaced elements and form controls. Iterative, so depth costs no stack.
use crate::engine::Engine;
use crate::flow::ItemId;
use anvil_dom::{Document, NodeData};
use anvil_types::*;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Intrinsic { pub w: Option<f32>, pub h: Option<f32>, pub ratio: Option<f32> }

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind { Flow, Inline, Text(String), Replaced(Intrinsic), Marker(String), Br, Flex, Grid, Table, TablePart }

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub node: Option<NodeId>, pub pseudo: Option<Pseudo>, pub style: Arc<ComputedStyle>, pub kind: Kind,
    pub children: Vec<ItemId>, pub parent: Option<ItemId>,
    pub inline_level: bool, pub ifc: bool, pub has_block: bool, pub collapsed: bool,
    // results: border box `offset` is relative to the content box of `cb` (None: the page)
    pub cb: Option<ItemId>, pub offset: Point, pub size: Size, pub bp: Sides<f32>, pub margin: Sides<f32>, pub rel: Point,
    pub first_baseline: Option<f32>, pub last_baseline: Option<f32>, pub frags: crate::inline::Frags,
    pub key: Option<[u32; 4]>, pub placed: bool,
}

pub(crate) fn is_abs(s: &ComputedStyle) -> bool { matches!(s.position, Position::Absolute | Position::Fixed) }
pub(crate) fn is_float(s: &ComputedStyle) -> bool { s.float != Float::None && !is_abs(s) }
pub(crate) fn out_of_flow(s: &ComputedStyle) -> bool { is_abs(s) || is_float(s) }
pub(crate) fn collapsible(ws: WhiteSpace) -> bool { matches!(ws, WhiteSpace::Normal | WhiteSpace::NoWrap | WhiteSpace::PreLine) }

/// Inherited properties only, for anonymous boxes.
pub(crate) fn anon_style(p: &ComputedStyle, display: Display) -> Arc<ComputedStyle> {
    Arc::new(ComputedStyle {
        display, color: p.color, font: p.font.clone(), line_height: p.line_height, text_align: p.text_align, text_indent: p.text_indent,
        text_transform: p.text_transform, white_space: p.white_space, visibility: p.visibility, rtl: p.rtl, list_style: p.list_style.clone(),
        cursor: p.cursor.clone(), pointer_events_none: p.pointer_events_none, border_collapse: p.border_collapse, border_spacing: p.border_spacing, caption_bottom: p.caption_bottom,
        word_break_all: p.word_break_all, overflow_wrap_anywhere: p.overflow_wrap_anywhere, custom: p.custom.clone(),
        ..ComputedStyle::default()
    })
}

enum Task { Enter { node: NodeId, parent: Option<ItemId>, pstyle: Option<Arc<ComputedStyle>>, host: Option<NodeId> }, After(ItemId, NodeId), Exit(ItemId) }

fn num_attr(doc: &Document, n: NodeId, a: &str) -> Option<f32> {
    doc.attr(n, a).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).map(|v| v.min(1e6))
}

impl Engine<'_> {
    pub(crate) fn new_item(&mut self, node: Option<NodeId>, pseudo: Option<Pseudo>, style: Arc<ComputedStyle>, kind: Kind, parent: Option<ItemId>) -> ItemId {
        let d = style.display;
        let inline_level = matches!(kind, Kind::Text(_) | Kind::Br) || (matches!(d, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable) && !out_of_flow(&style));
        let kind = if !inline_level && kind == Kind::Inline { Kind::Flow } else { kind };
        let id = self.items.len();
        self.items.push(Item {
            node, pseudo, style, kind, children: vec![], parent, inline_level, ifc: false, has_block: false, collapsed: false, cb: parent, offset: Point::default(), size: Size::default(),
            bp: Sides::default(), margin: Sides::default(), rel: Point::default(), first_baseline: None, last_baseline: None, frags: Default::default(), key: None, placed: false,
        });
        if let Some(p) = parent { self.items[p].children.push(id) }
        id
    }

    fn kind_for(&mut self, n: NodeId, st: &ComputedStyle) -> Option<Kind> {
        let doc = self.doc;
        let el = doc.element(n)?;
        if el.ns == "svg" && el.tag == "svg" {
            let (w, h) = (num_attr(doc, n, "width"), num_attr(doc, n, "height"));
            let ratio = doc.attr(n, "viewBox").and_then(|v| {
                let p: Vec<f32> = v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect();
                (p.len() == 4 && p[2] > 0.0 && p[3] > 0.0).then(|| p[2] / p[3])
            });
            return Some(Kind::Replaced(Intrinsic { w, h, ratio }));
        }
        if el.ns != "html" { return Some(Kind::Inline) }
        let sized = |dw: f32, dh: f32| Kind::Replaced(Intrinsic { w: Some(num_attr(doc, n, "width").unwrap_or(dw)), h: Some(num_attr(doc, n, "height").unwrap_or(dh)), ratio: None });
        Some(match el.tag.as_str() {
            "img" => {
                let (w, h) = match self.image_sizes.get(&n) { Some(s) => (Some(s.w), Some(s.h)), None => (num_attr(doc, n, "width"), num_attr(doc, n, "height")) };
                let ratio = match (w, h) { (Some(w), Some(h)) if h > 0.0 => Some(w / h), _ => None };
                Kind::Replaced(Intrinsic { w: w.or(h.map(|_| 0.0)), h: h.or(w.map(|_| 0.0)), ratio })
            }
            "video" | "canvas" | "iframe" | "embed" | "object" => sized(300.0, 150.0),
            "meter" => sized(80.0, 16.0),
            "progress" => sized(160.0, 16.0),
            "br" => Kind::Br,
            "textarea" => {
                let (cw, lh) = (self.char_width(st), self.metrics(st).line_height);
                let cols = num_attr(doc, n, "cols").filter(|c| *c >= 1.0).unwrap_or(20.0);
                let rows = num_attr(doc, n, "rows").filter(|c| *c >= 1.0).unwrap_or(2.0);
                Kind::Replaced(Intrinsic { w: Some(cols * cw), h: Some(rows * lh), ratio: None })
            }
            "select" => {
                let widest = doc.walk(n).into_iter().filter(|o| doc.tag(*o) == "option")
                    .map(|o| { let t = doc.text_content(o); self.shape_text(t.trim(), st).width }).fold(0.0f32, f32::max);
                let lh = self.metrics(st).line_height;
                let size = num_attr(doc, n, "size").filter(|s| *s > 1.0);
                Kind::Replaced(Intrinsic { w: Some(widest + 20.0), h: Some(lh * size.unwrap_or(1.0)), ratio: None })
            }
            "input" => match doc.attr(n, "type").unwrap_or("text").to_ascii_lowercase().as_str() {
                "hidden" => return None,
                "checkbox" | "radio" => sized(13.0, 13.0),
                "range" => sized(129.0, 16.0),
                "color" => sized(50.0, 27.0),
                "image" => sized(0.0, 0.0),
                "button" | "submit" | "reset" | "file" => Kind::Flow,
                _ => {
                    let size = num_attr(doc, n, "size").filter(|s| *s >= 1.0).unwrap_or(20.0);
                    Kind::Replaced(Intrinsic { w: Some(size * self.char_width(st)), h: Some(self.metrics(st).line_height), ratio: None })
                }
            },
            "button" => Kind::Flow,
            _ => match st.display {
                Display::Inline => Kind::Inline,
                Display::Flex | Display::InlineFlex => Kind::Flex,
                Display::Grid | Display::InlineGrid => Kind::Grid,
                Display::Table | Display::InlineTable => Kind::Table,
                Display::TableRow
                | Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
                | Display::TableColumn
                | Display::TableColumnGroup => Kind::TablePart,
                Display::None | Display::Contents => return None,
                _ => Kind::Flow,
            },
        })
    }

    fn input_label(&self, n: NodeId) -> Option<String> {
        if self.doc.tag(n) != "input" { return None }
        let t = self.doc.attr(n, "type").unwrap_or("").to_ascii_lowercase();
        let default = match t.as_str() { "submit" => "Submit", "reset" => "Reset", "file" => "Choose File", "button" => "", _ => return None };
        Some(self.form_values.get(&n).cloned().or_else(|| self.doc.attr(n, "value").map(str::to_string)).unwrap_or_else(|| default.to_string()))
    }

    fn pseudo_item(&mut self, node: NodeId, which: Pseudo, parent: Option<ItemId>) {
        let Some(ps) = self.styles.pseudo.get(&(node, which)).cloned() else { return };
        let Some(text) = ps.content.clone() else { return };
        if matches!(ps.display, Display::None | Display::Contents) { return }
        let kind = match ps.display {
            Display::Inline => Kind::Inline,
            Display::Flex | Display::InlineFlex => Kind::Flex,
            Display::Grid | Display::InlineGrid => Kind::Grid,
            Display::Table | Display::InlineTable => Kind::Table,
            _ => Kind::Flow,
        };
        let it = self.new_item(Some(node), Some(which), ps.clone(), kind, parent);
        if !text.is_empty() {
            let tstyle = anon_style(&ps, Display::Inline);
            self.new_item(Some(node), Some(which), tstyle, Kind::Text(text), Some(it));
        }
        self.fixup(it);
    }

    fn marker(&mut self, li: NodeId, st: &Arc<ComputedStyle>, parent: ItemId) {
        let ms = self.styles.pseudo.get(&(li, Pseudo::Marker)).cloned();
        let text = match ms.as_ref().and_then(|m| m.content.clone()) {
            Some(t) => t,
            None => {
                let raw = st.list_style.trim();
                let owned;
                let kind = if raw.bytes().all(|b| !b.is_ascii_uppercase()) {
                    raw.split_whitespace().find(|w| !matches!(*w, "inside" | "outside")).unwrap_or("disc")
                } else {
                    owned = raw.to_ascii_lowercase();
                    owned.split_whitespace().find(|w| !matches!(*w, "inside" | "outside")).unwrap_or("disc")
                };
                match kind {
                    "none" => return,
                    "disc" => "\u{2022} ".into(), "circle" => "\u{25E6} ".into(), "square" => "\u{25AA} ".into(),
                    "lower-alpha" | "lower-latin" => format!("{}. ", alpha(self.ordinal(li))),
                    "upper-alpha" | "upper-latin" => format!("{}. ", alpha(self.ordinal(li)).to_ascii_uppercase()),
                    "lower-roman" => format!("{}. ", roman(self.ordinal(li))),
                    "upper-roman" => format!("{}. ", roman(self.ordinal(li)).to_ascii_uppercase()),
                    "decimal" => format!("{}. ", self.ordinal(li)),
                    "decimal-leading-zero" => format!("{:02}. ", self.ordinal(li)),
                    other => { self.warn(format!("list-style-type {other} not supported, using decimal")); format!("{}. ", self.ordinal(li)) }
                }
            }
        };
        let mstyle = ms.unwrap_or_else(|| anon_style(st, Display::Inline));
        if st.list_style.contains("inside") {
            let it = self.new_item(Some(li), Some(Pseudo::Marker), mstyle.clone(), Kind::Inline, Some(parent));
            self.new_item(Some(li), Some(Pseudo::Marker), mstyle, Kind::Text(text), Some(it));
        } else {
            let it = self.new_item(Some(li), Some(Pseudo::Marker), mstyle, Kind::Marker(text), Some(parent));
            self.items[it].inline_level = false;
        }
    }

    /// 1-based list number, honouring `<ol start reversed>` and `<li value>`, cached per list parent.
    fn ordinal(&mut self, li: NodeId) -> i64 {
        let doc = self.doc;
        let Some(p) = doc.parent(li) else { return 1 };
        if let Some(map) = self.ol_ordinals.get(&p) {
            return map.get(&li).copied().unwrap_or(1);
        }
        let reversed = doc.attr(p, "reversed").is_some();
        let items: Vec<NodeId> = doc.children(p).iter().copied().filter(|c| self.styles.get(*c).is_some_and(|s| s.display == Display::ListItem)).collect();
        let start = doc.attr(p, "start").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(if reversed { items.len() as i64 } else { 1 });
        let mut map = std::collections::HashMap::with_capacity(items.len());
        let mut n = start;
        for (i, c) in items.iter().enumerate() {
            if let Some(v) = doc.attr(*c, "value").and_then(|v| v.trim().parse::<i64>().ok()) { n = v } else if i > 0 { n += if reversed { -1 } else { 1 } }
            map.insert(*c, n);
        }
        let ans = map.get(&li).copied().unwrap_or(start);
        self.ol_ordinals.insert(p, map);
        ans
    }

    /// Builds the item tree for the document element; sets `self.root`.
    pub(crate) fn build(&mut self) {
        let doc = self.doc;
        let Some(root_el) = doc.children(Document::ROOT).iter().copied().find(|c| doc.element(*c).is_some()) else { return };
        let mut stack = vec![Task::Enter { node: root_el, parent: None, pstyle: None, host: None }];
        while let Some(t) = stack.pop() {
            match t {
                Task::Exit(it) => self.fixup(it),
                Task::After(it, n) => self.pseudo_item(n, Pseudo::After, Some(it)),
                Task::Enter { node, parent, pstyle, host } => match &doc.node(node).data {
                    NodeData::Text(s) => {
                        if let (Some(p), Some(ps)) = (parent, pstyle) {
                            if !s.is_empty() {
                                let ts = if is_abs(&ps) || is_float(&ps) { anon_style(&ps, Display::Inline) } else { ps };
                                self.new_item(Some(node), None, ts, Kind::Text(s.clone()), Some(p));
                            }
                        }
                    }
                    NodeData::Element(el) => {
                        let Some(st) = self.styles.nodes.get(&node).cloned() else { continue };
                        if st.display == Display::None { continue }
                        let raw_kids: &[NodeId] = if el.tag == "slot" && host.is_some() { doc.children(host.unwrap()) }
                            else if let Some(sr) = el.shadow_root { doc.children(sr) } else { doc.children(node) };
                        let khost = if el.shadow_root.is_some() { Some(node) } else if el.tag == "slot" { None } else { host };
                        let closed_details = el.tag == "details" && el.ns == "html" && doc.attr(node, "open").is_none();
                        if st.display == Display::Contents || el.tag == "slot" {
                            self.pseudo_item(node, Pseudo::Before, parent);
                            if let Some(p) = parent { stack.push(Task::After(p, node)) }
                            if closed_details {
                                if let Some(&k) = raw_kids.iter().find(|k| doc.tag(**k) == "summary") {
                                    stack.push(Task::Enter { node: k, parent, pstyle: Some(st.clone()), host: khost });
                                }
                            } else {
                                for k in raw_kids.iter().rev() { stack.push(Task::Enter { node: *k, parent, pstyle: Some(st.clone()), host: khost }) }
                            }
                            continue;
                        }
                        if parent.is_none() && self.root.is_some() { continue }
                        let Some(kind) = self.kind_for(node, &st) else { continue };
                        let replaced = matches!(kind, Kind::Replaced(_) | Kind::Br);
                        let it = self.new_item(Some(node), None, st.clone(), kind, parent);
                        if parent.is_none() { self.root = Some(it); self.items[it].inline_level = false; if self.items[it].kind == Kind::Inline { self.items[it].kind = Kind::Flow } }
                        if is_abs(&st) { self.abs.push(it) }
                        if let Some(label) = self.input_label(node) {
                            if !label.is_empty() { self.new_item(Some(node), None, st.clone(), Kind::Text(label), Some(it)); }
                            stack.push(Task::Exit(it));
                            continue;
                        }
                        stack.push(Task::Exit(it));
                        if replaced { continue }
                        if st.display == Display::ListItem { self.marker(node, &st, it) }
                        self.pseudo_item(node, Pseudo::Before, Some(it));
                        stack.push(Task::After(it, node));
                        if closed_details {
                            if let Some(&k) = raw_kids.iter().find(|k| doc.tag(**k) == "summary") {
                                stack.push(Task::Enter { node: k, parent: Some(it), pstyle: Some(st.clone()), host: khost });
                            }
                        } else {
                            for k in raw_kids.iter().rev() { stack.push(Task::Enter { node: *k, parent: Some(it), pstyle: Some(st.clone()), host: khost }) }
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    fn ws_only(&self, c: ItemId) -> bool {
        let it = &self.items[c];
        match &it.kind {
            Kind::Text(t) => collapsible(it.style.white_space) && t.chars().all(|ch| ch == ' ' || ch == '\t' || ch == '\r' || ch == '\x0c' || (ch == '\n' && it.style.white_space != WhiteSpace::PreLine)),
            _ => false,
        }
    }
    fn drop_ws(&mut self, it: ItemId) {
        if !self.items[it].children.iter().any(|c| self.ws_only(*c)) { return }
        let kids = std::mem::take(&mut self.items[it].children);
        self.items[it].children = kids.into_iter().filter(|c| !self.ws_only(*c)).collect();
    }
    fn block_in_flow(&self, c: ItemId) -> bool { let it = &self.items[c]; !it.inline_level && !out_of_flow(&it.style) && !matches!(it.kind, Kind::Marker(_)) }
    fn is_table_part(&self, c: ItemId) -> bool {
        matches!(self.items[c].style.display, Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup | Display::TableCell | Display::TableCaption)
            && !self.items[c].inline_level && self.items[c].pseudo.is_none()
    }

    /// Replaces runs of children matching `pick` with one anonymous child made by `make`.
    fn wrap_runs(&mut self, it: ItemId, pick: impl Fn(&Self, ItemId) -> bool, make: impl Fn(&mut Self, ItemId) -> Option<ItemId>) {
        let kids = std::mem::take(&mut self.items[it].children);
        let (mut out, mut run) = (vec![], vec![]);
        let flush = |s: &mut Self, run: &mut Vec<ItemId>, out: &mut Vec<ItemId>| {
            if run.is_empty() { return }
            match make(s, it) {
                Some(a) => { s.items[it].children.pop(); for c in run.drain(..) { s.items[c].parent = Some(a); s.items[c].cb = Some(a); s.items[a].children.push(c) } s.fixup(a); out.push(a) }
                None => out.append(run),
            }
        };
        for c in kids { if pick(self, c) { run.push(c) } else { flush(self, &mut run, &mut out); out.push(c) } }
        flush(self, &mut run, &mut out);
        self.items[it].children = out;
    }

    fn anon(&mut self, parent: ItemId, display: Display, kind: Kind) -> ItemId {
        let st = anon_style(&self.items[parent].style, display);
        self.new_item(None, None, st, kind, Some(parent))
    }

    pub(crate) fn fixup(&mut self, it: ItemId) {
        if self.items[it].kind == Kind::Inline
            && self.items[it].children.iter().any(|c| self.block_in_flow(*c) || self.items[*c].has_block)
        {
            self.items[it].has_block = true;
            return;
        }
        match self.items[it].kind.clone() {
            Kind::Flow => self.flow_fixup(it),
            Kind::Flex | Kind::Grid => {
                self.drop_ws(it);
                self.wrap_runs(it, |s, c| matches!(s.items[c].kind, Kind::Text(_) | Kind::Br), |s, p| Some(s.anon(p, Display::Block, Kind::Flow)));
                for c in self.items[it].children.clone() {
                    if matches!(self.items[c].kind, Kind::Marker(_)) { continue }
                    self.items[c].inline_level = false;
                    if self.items[c].kind == Kind::Inline {
                        self.items[c].kind = Kind::Flow;
                        self.items[c].has_block = false;
                        self.flow_fixup(c);
                    }
                }
            }
            Kind::Table | Kind::TablePart => {
                self.drop_ws(it);
                let d = self.items[it].style.display;
                if matches!(d, Display::TableColumn | Display::TableColumnGroup) {
                    for c in self.items[it].children.clone() { self.items[c].inline_level = false }
                    return;
                }
                if d == Display::TableRow || (self.items[it].kind == Kind::TablePart && self.items[it].node.is_none() && d == Display::TableRow) {
                    self.wrap_runs(it, |s, c| s.items[c].style.display != Display::TableCell || s.items[c].inline_level, |s, p| Some(s.anon(p, Display::TableCell, Kind::Flow)));
                } else if d == Display::TableRowGroup || d == Display::TableHeaderGroup || d == Display::TableFooterGroup {
                    self.wrap_runs(it, |s, c| s.items[c].style.display != Display::TableRow, |s, p| Some(s.anon(p, Display::TableRow, Kind::TablePart)));
                } else {
                    self.wrap_runs(
                        it,
                        |s, c| !matches!(
                            s.items[c].style.display,
                            Display::TableRow
                                | Display::TableRowGroup
                                | Display::TableHeaderGroup
                                | Display::TableFooterGroup
                                | Display::TableCaption
                                | Display::TableColumn
                                | Display::TableColumnGroup
                        ) || s.items[c].inline_level,
                        |s, p| Some(s.anon(p, Display::TableRow, Kind::TablePart)),
                    );
                }
                for c in self.items[it].children.clone() { self.items[c].inline_level = false }
            }
            _ => {}
        }
    }

    fn has_inline_edge(st: &ComputedStyle, start: bool) -> bool {
        let is_left = start ^ st.rtl;
        let (m, p, b) = if is_left {
            (st.margin.left, st.padding.left, st.border.left)
        } else {
            (st.margin.right, st.padding.right, st.border.right)
        };
        let non_zero_len = |l: Length| match l {
            Length::Px(v) => v != 0.0,
            Length::Percent(v) => v != 0.0,
            Length::Calc(a, b) => a != 0.0 || b != 0.0,
            _ => false,
        };
        let has_bdr = !matches!(b.style, BorderStyle::None | BorderStyle::Hidden) && b.width > 0.0;
        non_zero_len(m) || non_zero_len(p) || has_bdr
    }

    fn clone_inline_piece(&mut self, orig: ItemId, parent: ItemId, keep_start: bool, keep_end: bool, kids: Vec<ItemId>) -> ItemId {
        let node = self.items[orig].node;
        let pseudo = self.items[orig].pseudo;
        let mut st = (*self.items[orig].style).clone();
        let rtl = st.rtl;
        let zero_left = (!keep_start && !rtl) || (!keep_end && rtl);
        let zero_right = (!keep_end && !rtl) || (!keep_start && rtl);
        if zero_left {
            st.margin.left = Length::Px(0.0);
            st.padding.left = Length::Px(0.0);
            st.border.left = Border::default();
        }
        if zero_right {
            st.margin.right = Length::Px(0.0);
            st.padding.right = Length::Px(0.0);
            st.border.right = Border::default();
        }
        let id = self.items.len();
        self.items.push(Item {
            node, pseudo, style: Arc::new(st), kind: Kind::Inline, children: vec![], parent: Some(parent),
            inline_level: true, ifc: false, has_block: false, collapsed: false, cb: Some(parent),
            offset: Point::default(), size: Size::default(), bp: Sides::default(), margin: Sides::default(),
            rel: Point::default(), first_baseline: None, last_baseline: None, frags: Default::default(), key: None, placed: false,
        });
        for c in kids {
            self.items[c].parent = Some(id);
            self.items[c].cb = Some(id);
            self.items[id].children.push(c);
        }
        id
    }

    /// Splits an inline box containing in-flow blocks into alternating inline fragments and blocks (CSS 2.2 §9.2.1.1).
    fn split_inline_item(&mut self, inline_id: ItemId, parent: ItemId, depth: usize) -> Vec<ItemId> {
        if depth > 256 {
            self.items[inline_id].kind = Kind::Flow;
            self.items[inline_id].inline_level = false;
            self.items[inline_id].has_block = false;
            self.flow_fixup(inline_id);
            return vec![inline_id];
        }
        let raw_kids = std::mem::take(&mut self.items[inline_id].children);
        let mut flat: Vec<ItemId> = Vec::with_capacity(raw_kids.len());
        for c in raw_kids {
            if self.items[c].kind == Kind::Inline && self.items[c].has_block {
                flat.extend(self.split_inline_item(c, inline_id, depth + 1));
            } else {
                flat.push(c);
            }
        }
        // Partition `flat` into runs of inline items separated by in-flow block items.
        let mut segments: Vec<(Vec<ItemId>, Option<ItemId>)> = Vec::new();
        let mut cur_inl: Vec<ItemId> = Vec::new();
        for c in flat {
            if self.block_in_flow(c) {
                segments.push((std::mem::take(&mut cur_inl), Some(c)));
            } else {
                cur_inl.push(c);
            }
        }
        segments.push((cur_inl, None));

        let st = self.items[inline_id].style.clone();
        let has_start_edge = Self::has_inline_edge(&st, true);
        let has_end_edge = Self::has_inline_edge(&st, false);
        let seg_count = segments.len();
        let mut out: Vec<ItemId> = Vec::new();

        for (idx, (inl_run, blk_opt)) in segments.into_iter().enumerate() {
            let is_first = idx == 0;
            let is_last = idx + 1 == seg_count;
            let has_non_ws = inl_run.iter().any(|c| !self.ws_only(*c));
            let need_piece = has_non_ws || (is_first && has_start_edge) || (is_last && has_end_edge);
            if need_piece {
                let piece = self.clone_inline_piece(inline_id, parent, is_first, is_last, inl_run);
                out.push(piece);
            }
            if let Some(b) = blk_opt {
                if st.position == Position::Relative {
                    let mut wrap_st = (*anon_style(&st, Display::Block)).clone();
                    wrap_st.position = Position::Relative;
                    wrap_st.inset = st.inset;
                    let wrap = self.items.len();
                    self.items.push(Item {
                        node: None, pseudo: None, style: Arc::new(wrap_st), kind: Kind::Flow,
                        children: vec![b], parent: Some(parent), inline_level: false, ifc: false,
                        has_block: false, collapsed: false, cb: Some(parent), offset: Point::default(),
                        size: Size::default(), bp: Sides::default(), margin: Sides::default(),
                        rel: Point::default(), first_baseline: None, last_baseline: None, frags: Default::default(),
                        key: None, placed: false,
                    });
                    self.items[b].parent = Some(wrap);
                    self.items[b].cb = Some(wrap);
                    out.push(wrap);
                } else {
                    self.items[b].parent = Some(parent);
                    self.items[b].cb = Some(parent);
                    out.push(b);
                }
            }
        }
        out
    }

    fn flow_fixup(&mut self, it: ItemId) {
        if self.items[it].children.iter().any(|c| self.items[*c].kind == Kind::Inline && self.items[*c].has_block) {
            let kids = std::mem::take(&mut self.items[it].children);
            let mut out = Vec::with_capacity(kids.len());
            for c in kids {
                if self.items[c].kind == Kind::Inline && self.items[c].has_block {
                    out.extend(self.split_inline_item(c, it, 0));
                } else {
                    out.push(c);
                }
            }
            self.items[it].children = out;
        }
        if self.items[it].children.iter().any(|c| self.is_table_part(*c)) {
            self.wrap_runs(it, |s, c| s.is_table_part(c), |s, p| { let a = s.anon(p, Display::Table, Kind::Table); s.items[a].inline_level = false; Some(a) });
        }
        let kids = &self.items[it].children;
        let has_block = kids.iter().any(|c| self.block_in_flow(*c));
        let has_inline = kids.iter().any(|c| self.items[*c].inline_level && !self.ws_only(*c));
        if has_block && has_inline {
            let kids = std::mem::take(&mut self.items[it].children);
            let (mut out, mut run): (Vec<ItemId>, Vec<ItemId>) = (vec![], vec![]);
            let flush = |s: &mut Self, run: &mut Vec<ItemId>, out: &mut Vec<ItemId>| {
                if run.iter().any(|c| s.items[*c].inline_level && !s.ws_only(*c)) {
                    let a = s.anon(it, Display::Block, Kind::Flow);
                    s.items[it].children.pop();
                    for c in run.drain(..) { s.items[c].parent = Some(a); s.items[c].cb = Some(a); s.items[a].children.push(c) }
                    s.items[a].ifc = true;
                    out.push(a);
                } else {
                    out.extend(run.drain(..).filter(|c| !s.items[*c].inline_level));
                }
            };
            for c in kids {
                let inl = self.items[c].inline_level;
                if inl || (out_of_flow(&self.items[c].style) && !run.is_empty()) { run.push(c) } else { flush(self, &mut run, &mut out); out.push(c) }
            }
            flush(self, &mut run, &mut out);
            self.items[it].children = out;
            self.items[it].ifc = false;
        } else if has_inline {
            self.items[it].ifc = true;
        } else {
            self.drop_ws(it);
            self.items[it].ifc = false;
        }
    }
}

fn alpha(mut n: i64) -> String {
    if n <= 0 { return n.to_string() }
    let mut s = vec![];
    while n > 0 { n -= 1; s.push((b'a' + (n % 26) as u8) as char); n /= 26 }
    s.iter().rev().collect()
}
fn roman(n: i64) -> String {
    if !(1..4000).contains(&n) { return n.to_string() }
    let t = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let (mut n, mut s) = (n, String::new());
    for (v, r) in t { while n >= v { s.push_str(r); n -= v } }
    s
}
