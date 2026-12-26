//! Inline formatting: white-space processing, break opportunities, line breaking.
//! Line box assembly (vertical-align, text-align, ellipsis, fragments) lives in `lines.rs`.
use crate::boxtree::{collapsible, is_abs, is_float, Kind};
use crate::engine::{fin, Engine};
use crate::floats::FloatCtx;
use crate::flow::ItemId;
use crate::lines::LineBox;
use anvil_text::ShapedText;
use anvil_types::*;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub(crate) enum FragKind { /** baseline is measured from the rect top */ Text { text: String, shaped: ShapedText, baseline: f32 }, Box, Atomic }
/// An item's fragments, shared until changed: a paragraph laid out again at the same size reuses them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Frags(std::rc::Rc<Vec<Frag>>);
impl Frags {
    pub(crate) fn into_vec(self) -> Vec<Frag> { std::rc::Rc::try_unwrap(self.0).unwrap_or_else(|rc| (*rc).clone()) }
}
impl From<Vec<Frag>> for Frags { fn from(v: Vec<Frag>) -> Self { Frags(std::rc::Rc::new(v)) } }
impl std::ops::Deref for Frags { type Target = Vec<Frag>; fn deref(&self) -> &Vec<Frag> { &self.0 } }
impl std::ops::DerefMut for Frags { fn deref_mut(&mut self) -> &mut Vec<Frag> { std::rc::Rc::make_mut(&mut self.0) } }
impl<'a> IntoIterator for &'a Frags { type Item = &'a Frag; type IntoIter = std::slice::Iter<'a, Frag>; fn into_iter(self) -> Self::IntoIter { self.0.iter() } }
impl<'a> IntoIterator for &'a mut Frags { type Item = &'a mut Frag; type IntoIter = std::slice::IterMut<'a, Frag>; fn into_iter(self) -> Self::IntoIter { std::rc::Rc::make_mut(&mut self.0).iter_mut() } }
/// A piece of an inline formatting context. `rect` is relative to the container's content box.
#[derive(Debug, Clone)]
pub(crate) struct Frag { pub item: ItemId, pub rect: Rect, pub kind: FragKind, pub parent: Option<usize> }

#[derive(Debug, Clone)]
pub(crate) enum Unit {
    Text { item: ItemId, start: usize, end: usize, w: f32, trail: f32, trail_bytes: usize, shaped: Arc<ShapedText>, g_start: usize, g_end: usize, base_x: f32, base_cluster: u32, brk: bool, forced: bool, level: u8 },
    /// `w` is margin + border + padding on the inline-start side, `edge` border + padding only.
    Open { item: ItemId, w: f32, edge: f32, level: u8 },
    Close { #[allow(dead_code)] item: ItemId, w: f32, edge: f32, level: u8 },
    Atomic { item: ItemId, level: u8 },
    Br { item: ItemId },
    Float { item: ItemId },
    Abs { item: ItemId },
}

impl Unit {
    pub(crate) fn level(&self) -> u8 {
        match *self {
            Unit::Text { level, .. } | Unit::Open { level, .. } | Unit::Close { level, .. } | Unit::Atomic { level, .. } => level,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct InlineOut { pub height: f32, pub first_baseline: Option<f32>, pub last_baseline: Option<f32>, pub empty: bool }

enum Piece { Text(ItemId, usize, usize), Open(ItemId), Close(ItemId), Atomic(ItemId), Br(ItemId), Float(ItemId), Abs(ItemId) }

fn push_text(buf: &mut String, t: &str, st: &ComputedStyle, last_space: &mut bool) {
    let ws = st.white_space;
    let coll = collapsible(ws);
    let keep_nl = !matches!(ws, WhiteSpace::Normal | WhiteSpace::NoWrap);
    let start = buf.len();
    let mut cap = *last_space;
    for c in t.chars() {
        match c {
            '\r' => {}
            '\n' if keep_nl => {
                if coll { while buf.len() > start && buf.ends_with(' ') { buf.pop(); } }
                buf.push('\n'); *last_space = true; cap = true;
            }
            ' ' | '\t' | '\n' | '\x0c' if coll => { if !*last_space { buf.push(' '); *last_space = true } cap = true }
            '\t' => { buf.push_str("        "); *last_space = false; cap = true }
            ' ' | '\x0c' | '\n' => { buf.push(' '); *last_space = false; cap = true }
            c => {
                match st.text_transform {
                    TextTransform::Uppercase => buf.extend(c.to_uppercase()),
                    TextTransform::Lowercase => buf.extend(c.to_lowercase()),
                    TextTransform::Capitalize if cap && c.is_alphanumeric() => buf.extend(c.to_uppercase()),
                    _ => buf.push(c),
                }
                if c.is_alphanumeric() { cap = false }
                *last_space = false;
            }
        }
    }
}

impl Engine<'_> {
    fn inline_isolate_char(&self, it: ItemId, parent_rtl: bool) -> (Option<char>, bool) {
        let st_rtl = self.items[it].style.rtl;
        let (is_bdi, dir_attr) = match self.items[it].node {
            Some(n) if self.items[it].pseudo.is_none() => (
                self.doc.tag(n) == "bdi",
                self.doc.attr(n, "dir").map(|d| d.trim().to_ascii_lowercase()),
            ),
            _ => (false, None),
        };
        match dir_attr.as_deref() {
            Some("ltr") => (Some('\u{2066}'), false),
            Some("rtl") => (Some('\u{2067}'), true),
            Some("auto") => (Some('\u{2068}'), st_rtl),
            _ if is_bdi => (Some('\u{2068}'), st_rtl),
            _ => (None, parent_rtl),
        }
    }

    /// Flattens an inline formatting context into measured units. `basis` resolves percentages.
    /// Same answer for the same container and basis within one pass (flex and intrinsic sizing
    /// lay a paragraph out many times), so it is kept, with the edges it set on inline boxes.
    pub(crate) fn collect(&mut self, id: ItemId, basis: f32) -> (String, Vec<Unit>) {
        let key = (id, fin(basis).to_bits());
        if let Some(hit) = self.collected.get(&key).filter(|_| !self.no_inline_cache).cloned() {
            for &(it, bp, margin) in &hit.2 {
                let item = &mut self.items[it];
                item.bp = bp;
                item.margin = margin;
            }
            return (hit.0.clone(), hit.1.clone());
        }
        self.pin(5);
        let (buf, units) = self.collect_inner(id, basis);
        self.pout();
        let edges = units.iter().filter_map(|u| match *u {
            Unit::Open { item, .. } | Unit::Close { item, .. } => Some((item, self.items[item].bp, self.items[item].margin)),
            _ => None,
        }).collect();
        self.collected.insert(key, std::rc::Rc::new((buf.clone(), units.clone(), edges)));
        (buf, units)
    }

    fn collect_inner(&mut self, id: ItemId, basis: f32) -> (String, Vec<Unit>) {
        let rtl = self.items[id].style.rtl;
        let (mut buf, mut pieces) = (String::new(), vec![]);
        let mut last_space = true;
        let mut has_dir_change = false;
        let mut stack: Vec<(ItemId, bool)> = self.items[id].children.iter().rev().map(|c| (*c, false)).collect();
        while let Some((it, exit)) = stack.pop() {
            if exit { pieces.push(Piece::Close(it)); continue }
            let style = self.items[it].style.clone();
            let is_text_or_br = matches!(self.items[it].kind, Kind::Text(_) | Kind::Br);
            if is_abs(&style) && !is_text_or_br { pieces.push(Piece::Abs(it)); continue }
            if is_float(&style) && !is_text_or_br { pieces.push(Piece::Float(it)); continue }
            match &self.items[it].kind {
                Kind::Text(t) => {
                    let s = buf.len();
                    let t = t.clone();
                    push_text(&mut buf, &t, &style, &mut last_space);
                    if buf.len() > s { pieces.push(Piece::Text(it, s, buf.len())) }
                }
                Kind::Inline => {
                    if style.rtl != rtl || self.items[it].node.is_some_and(|n| self.doc.tag(n) == "bdi" || self.doc.attr(n, "dir").is_some()) {
                        has_dir_change = true;
                    }
                    pieces.push(Piece::Open(it));
                    stack.push((it, true));
                    stack.extend(self.items[it].children.iter().rev().map(|c| (*c, false)));
                }
                Kind::Br => { pieces.push(Piece::Br(it)); last_space = true }
                Kind::Marker(_) => {}
                _ => { buf.push('\u{FFFC}'); pieces.push(Piece::Atomic(it)); last_space = false }
            }
        }
        // Break opportunities over the whole paragraph, so they work across element boundaries.
        let n = buf.len();
        let mut flag = vec![0u8; n + 1];
        for (p, f) in self.m.break_points(&buf) {
            if p == 0 || p > n || !buf.is_char_boundary(p) { continue }
            let nl = matches!(buf[..p].chars().next_back(), Some('\n' | '\u{2028}' | '\u{2029}' | '\x0b' | '\u{85}'));
            flag[p] = flag[p].max(if f && nl { 2 } else { 1 });
        }
        for (i, c) in buf.char_indices() { if c == '\n' { flag[i + 1] = 2 } }
        for p in &pieces {
            if let Piece::Text(it, s, e) = *p {
                let st = &self.items[it].style;
                let nowrap = matches!(st.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre);
                if nowrap { for f in &mut flag[s + 1..=e] { if *f == 1 { *f = 0 } } }
                else if st.word_break_all { for (i, _) in buf[s..e].char_indices().skip(1) { flag[s + i] = flag[s + i].max(1) } }
            }
        }

        // Resolve paragraph-wide UAX #9 bidi levels when RTL, non-ASCII, or explicit dir/<bdi> is present.
        let need_bidi = rtl || has_dir_change || !buf.is_ascii();
        let mut buf_levels: Vec<u8> = Vec::new();
        let mut piece_level: Vec<u8> = Vec::new();
        if need_bidi {
            let mut bidi_str = String::with_capacity(buf.len() + 16);
            let mut piece_pos: Vec<(usize, usize)> = vec![(0, 0); pieces.len()];
            let mut dir_stack: Vec<(bool, bool)> = vec![(rtl, false)];
            let mut open_stack: Vec<usize> = Vec::new();
            let mut open_close_pair: Vec<(usize, usize)> = Vec::new();
            for (pi, p) in pieces.iter().enumerate() {
                match *p {
                    Piece::Open(it) => {
                        let parent_rtl = dir_stack.last().map_or(rtl, |x| x.0);
                        let (iso, next_rtl) = self.inline_isolate_char(it, parent_rtl);
                        if let Some(ch) = iso { bidi_str.push(ch); }
                        piece_pos[pi] = (bidi_str.len(), bidi_str.len());
                        dir_stack.push((next_rtl, iso.is_some()));
                        open_stack.push(pi);
                    }
                    Piece::Close(_) => {
                        piece_pos[pi] = (bidi_str.len(), bidi_str.len());
                        if let Some((_, pushed)) = dir_stack.pop() {
                            if pushed { bidi_str.push('\u{2069}'); }
                        }
                        if let Some(open_pi) = open_stack.pop() {
                            open_close_pair.push((open_pi, pi));
                        }
                    }
                    Piece::Text(_, s, e) => {
                        let bs = bidi_str.len();
                        bidi_str.push_str(&buf[s..e]);
                        piece_pos[pi] = (bs, bidi_str.len());
                    }
                    Piece::Atomic(_) => {
                        let bs = bidi_str.len();
                        bidi_str.push('\u{FFFC}');
                        piece_pos[pi] = (bs, bidi_str.len());
                    }
                    Piece::Br(_) => {
                        let bs = bidi_str.len();
                        bidi_str.push('\n');
                        piece_pos[pi] = (bs, bidi_str.len());
                    }
                    _ => {}
                }
            }
            let b_levels = anvil_text::bidi_levels(&bidi_str, rtl);
            let base_lvl = if rtl { 1u8 } else { 0u8 };
            buf_levels.resize(buf.len(), base_lvl);
            piece_level.resize(pieces.len(), base_lvl);
            for (pi, p) in pieces.iter().enumerate() {
                let (bs, be) = piece_pos[pi];
                match *p {
                    Piece::Text(_, s, e) => {
                        let len = (e - s).min(be.saturating_sub(bs));
                        for k in 0..len {
                            buf_levels[s + k] = b_levels.get(bs + k).copied().unwrap_or(base_lvl);
                        }
                        piece_level[pi] = buf_levels.get(s).copied().unwrap_or(base_lvl);
                    }
                    Piece::Atomic(_) => {
                        piece_level[pi] = b_levels.get(bs).copied().unwrap_or(base_lvl);
                    }
                    Piece::Open(it) | Piece::Close(it) => {
                        let st_rtl = self.items[it].style.rtl;
                        piece_level[pi] = if st_rtl { base_lvl | 1 } else { (base_lvl + 1) & !1 };
                        if !st_rtl && !rtl { piece_level[pi] = 0; }
                    }
                    _ => {}
                }
            }
            // Match Open/Close levels to their enclosed span's first/last interior level when non-empty.
            for (open_pi, close_pi) in open_close_pair {
                let (bs, _) = piece_pos[open_pi];
                let (_, be) = piece_pos[close_pi];
                if bs < be {
                    if let Some(&l) = b_levels.get(bs) { piece_level[open_pi] = l; }
                    if let Some(&l) = b_levels.get(be - 1) { piece_level[close_pi] = l; }
                }
            }
        }

        let mut units = Vec::with_capacity(pieces.len() * 2);
        for (pi, p) in pieces.into_iter().enumerate() {
            let plvl = if need_bidi { piece_level[pi] } else { 0 };
            match p {
                Piece::Text(it, s, e) => {
                    if !need_bidi && buf[s..e].is_ascii() {
                        self.push_ascii_text_units(it, &buf, s, e, &flag, &mut units);
                    } else {
                        let mut a = s;
                        for q in s + 1..=e {
                            if !buf.is_char_boundary(q) { continue }
                            let lvl_change = need_bidi && q < e && buf_levels[q] != buf_levels[q - 1];
                            if flag[q] == 0 && q != e && !lvl_change { continue }
                            let lvl = if need_bidi { buf_levels[a] } else { 0 };
                            let u_flag = if flag[q] != 0 { flag[q] } else { 0 };
                            let u = self.text_unit(it, &buf, a, q, u_flag, lvl);
                            units.push(u);
                            a = q;
                        }
                    }
                }
                Piece::Open(it) | Piece::Close(it) => {
                    let d = self.dims(it, basis, None);
                    let item_rtl = self.items[it].style.rtl;
                    let item = &mut self.items[it];
                    item.bp = d.bp;
                    item.margin = Sides { top: 0.0, bottom: 0.0, left: d.ml(), right: d.mr() };
                    let (ls, rs) = ((d.ml() + d.bp.left, d.bp.left), (d.mr() + d.bp.right, d.bp.right));
                    let ((sw, se), (ew, ee)) = if item_rtl { (rs, ls) } else { (ls, rs) };
                    units.push(if matches!(p, Piece::Open(_)) {
                        Unit::Open { item: it, w: sw, edge: se, level: plvl }
                    } else {
                        Unit::Close { item: it, w: ew, edge: ee, level: plvl }
                    });
                }
                Piece::Atomic(it) => units.push(Unit::Atomic { item: it, level: plvl }),
                Piece::Br(it) => units.push(Unit::Br { item: it }),
                Piece::Float(it) => units.push(Unit::Float { item: it }),
                Piece::Abs(it) => units.push(Unit::Abs { item: it }),
            }
        }
        (buf, units)
    }

    /// Shapes pure-ASCII LTR text in chunked runs (splitting only at ASCII spaces) so one shaping
    /// pass serves an entire paragraph with zero per-word glyph allocations.
    fn push_ascii_text_units(&mut self, it: ItemId, buf: &str, s: usize, e: usize, flag: &[u8], out: &mut Vec<Unit>) {
        let bytes = buf.as_bytes();
        let mut cuts: Vec<(usize, usize, u8)> = Vec::new();
        let mut a = s;
        for q in s + 1..=e {
            if flag[q] == 0 && q != e { continue }
            cuts.push((a, q, flag[q]));
            a = q;
        }
        if cuts.len() <= 1 {
            for (ca, cq, cf) in cuts {
                out.push(self.text_unit(it, buf, ca, cq, cf, 0));
            }
            return;
        }
        let st = self.items[it].style.clone();
        let hang_spaces = st.white_space != WhiteSpace::Pre;
        let mut idx = 0;
        while idx < cuts.len() {
            // Group consecutive space-delimited segments up to ~512 bytes (stopping before any non-space cut).
            let chunk_start = cuts[idx].0;
            let mut end_idx = idx;
            while end_idx < cuts.len() {
                let (_, cq, cf) = cuts[end_idx];
                if end_idx > idx && cq - chunk_start > 512 { break }
                let ends_clean = cq == e || (cf != 2 && bytes[cq - 1] == b' ');
                end_idx += 1;
                if !ends_clean { break }
            }
            if end_idx - idx == 1 {
                let (ca, cq, cf) = cuts[idx];
                out.push(self.text_unit(it, buf, ca, cq, cf, 0));
                idx = end_idx;
                continue;
            }
            let chunk_end = cuts[end_idx - 1].1;
            let shaped = self.shape_text_arc(&buf[chunk_start..chunk_end], &st, false);
            let glyphs = &shaped.glyphs;
            // Verify monotonic clusters before slicing; fall back to per-word shaping if unusual GSUB reordered.
            let monotonic = glyphs.windows(2).all(|w| w[0].cluster <= w[1].cluster);
            if !monotonic {
                for &(ca, cq, cf) in &cuts[idx..end_idx] {
                    out.push(self.text_unit(it, buf, ca, cq, cf, 0));
                }
                idx = end_idx;
                continue;
            }
            let mut gi = 0usize;
            let mut pen = 0.0f32;
            for &(ca, cq, cf) in &cuts[idx..end_idx] {
                let base_cluster = (ca - chunk_start) as u32;
                let end_cluster = (cq - chunk_start) as u32;
                let g_start = gi;
                let mut w = 0.0f32;
                while gi < glyphs.len() && glyphs[gi].cluster < end_cluster {
                    w += glyphs[gi].advance;
                    gi += 1;
                }
                let text = &buf[ca..cq];
                let trail_bytes = text.len() - text.trim_end_matches(|c| c == '\n' || (hang_spaces && c == ' ')).len();
                let trail = if trail_bytes == 0 {
                    0.0
                } else {
                    let cut = base_cluster + (text.len() - trail_bytes) as u32;
                    glyphs[g_start..gi].iter().filter(|g| g.cluster >= cut).map(|g| g.advance).sum::<f32>()
                };
                out.push(Unit::Text {
                    item: it, start: ca, end: cq, w, trail, trail_bytes,
                    shaped: shaped.clone(), g_start, g_end: gi, base_x: pen, base_cluster,
                    brk: cf > 0, forced: cf == 2, level: 0,
                });
                pen += w;
            }
            idx = end_idx;
        }
    }

    pub(crate) fn text_unit(&mut self, it: ItemId, buf: &str, a: usize, b: usize, flag: u8, level: u8) -> Unit {
        let st = self.items[it].style.clone();
        let text = &buf[a..b];
        let run_rtl = (level % 2) == 1;
        let shaped = self.shape_text_arc(text, &st, run_rtl);
        let hang_spaces = st.white_space != WhiteSpace::Pre;
        let trail_bytes = text.len() - text.trim_end_matches(|c| c == '\n' || (hang_spaces && c == ' ')).len();
        let cut = (text.len() - trail_bytes) as u32;
        let trail = if trail_bytes == 0 {
            0.0
        } else {
            shaped.glyphs.iter().filter(|g| g.cluster >= cut).map(|g| g.advance).sum::<f32>()
        };
        let g_end = shaped.glyphs.len();
        Unit::Text { item: it, start: a, end: b, w: shaped.width, trail, trail_bytes, shaped, g_start: 0, g_end, base_x: 0.0, base_cluster: 0, brk: flag > 0, forced: flag == 2, level }
    }

    pub(crate) fn unit_w(&self, u: &Unit) -> f32 {
        match u {
            Unit::Text { w, .. } | Unit::Open { w, .. } | Unit::Close { w, .. } => *w,
            Unit::Atomic { item, .. } => { let it = &self.items[*item]; it.size.w + it.margin.left + it.margin.right }
            _ => 0.0,
        }
    }

    pub(crate) fn layout_inline(&mut self, id: ItemId, cw: f32, ch: Option<f32>, fl: &mut FloatCtx, origin: Point) -> InlineOut {
        // Flex and intrinsic sizing lay one paragraph out many times at the same size. With no
        // floats around and none inside, the result depends on nothing else: keep and replay it.
        let key = (id, fin(cw).to_bits(), ch.map_or(u32::MAX, |h| fin(h).to_bits()));
        let cacheable = fl.is_empty() && !self.no_inline_cache;
        if cacheable {
            if let Some(hit) = self.inline_done.get(&key).cloned() {
                let (_, units) = self.collect(id, cw);
                self.layout_atomics(&units, cw, ch);
                for &(it, cb, offset, size) in &hit.1 {
                    let item = &mut self.items[it];
                    item.cb = cb;
                    item.offset = offset;
                    item.size = size;
                }
                self.items[id].frags = hit.0.clone();
                return hit.2;
            }
        }
        self.pin(1);
        let out = self.layout_inline_inner(id, cw, ch, fl, origin);
        self.pout();
        if cacheable && fl.is_empty() {
            if let Some(c) = self.collected.get(&(id, fin(cw).to_bits())).cloned() {
                if !c.1.iter().any(|u| matches!(u, Unit::Float { .. } | Unit::Abs { .. })) {
                    let atomics = c.1.iter().filter_map(|u| match *u {
                        Unit::Atomic { item, .. } => { let it = &self.items[item]; Some((item, it.cb, it.offset, it.size)) }
                        _ => None,
                    }).collect();
                    self.inline_done.insert(key, std::rc::Rc::new((self.items[id].frags.clone(), atomics, out)));
                }
            }
        }
        out
    }

    fn layout_atomics(&mut self, units: &[Unit], cw: f32, ch: Option<f32>) {
        for u in units {
            if let Unit::Atomic { item, .. } = *u {
                let d = self.dims(item, cw, ch);
                let w = self.fit_width(item, &d, cw - d.ml() - d.mr());
                self.layout_box(item, w, None, cw, ch, None);
            }
        }
    }

    fn layout_inline_inner(&mut self, id: ItemId, cw: f32, ch: Option<f32>, fl: &mut FloatCtx, origin: Point) -> InlineOut {
        let (buf, mut units) = self.collect(id, cw);
        let cst = self.items[id].style.clone();
        let strut = self.metrics(&cst);
        self.layout_atomics(&units, cw, ch);
        self.items[id].frags = Frags::default();
        let mut lb = LineBox::new(fin(cst.text_indent.resolve(cw).unwrap_or(0.0)));
        let band = |fl: &FloatCtx, y: f32| { let (l, r) = fl.band(origin.y + y, strut.line_height, origin.x, origin.x + cw); (l - origin.x, (r - l).max(0.0)) };
        (lb.left, lb.width) = band(fl, 0.0);
        let (mut deferred, mut oof) = (vec![], vec![]);
        let mut split_done: Option<std::collections::HashSet<usize>> = None;
        let mut i = 0;
        while i < units.len() {
            match units[i] {
                Unit::Float { item } => {
                    oof.push(item);
                    let d = self.dims(item, cw, ch);
                    let mw = self.fit_width(item, &d, cw - d.ml() - d.mr()) + d.ml() + d.mr();
                    if lb.placed.is_empty() || lb.x + mw <= lb.width {
                        self.place_float(item, id, cw, ch, fl, origin, lb.y);
                        (lb.left, lb.width) = band(fl, lb.y);
                    } else { deferred.push(item) }
                    i += 1; continue;
                }
                Unit::Abs { item } => {
                    oof.push(item);
                    let it = &mut self.items[item];
                    it.cb = Some(id);
                    it.offset = Point { x: lb.left + lb.x, y: lb.y };
                    i += 1; continue;
                }
                _ => {}
            }
            let gs = i;
            let (mut gw, mut forced) = (0.0, false);
            while i < units.len() {
                if i > gs && matches!(units[i], Unit::Atomic { .. } | Unit::Float { .. } | Unit::Abs { .. }) { break }
                gw += self.unit_w(&units[i]);
                let end = match units[i] { Unit::Text { brk, forced: f, .. } => { forced = f; brk }, Unit::Atomic { .. } => true, Unit::Br { .. } => { forced = true; true }, _ => false };
                i += 1;
                if end { while i < units.len() && matches!(units[i], Unit::Close { .. }) { gw += self.unit_w(&units[i]); i += 1 } break }
            }
            let ge = i;
            let trail = units[gs..ge].iter().rev().find(|u| !matches!(u, Unit::Close { .. })).map_or(0.0, |u| if let Unit::Text { trail, .. } = u { *trail } else { 0.0 });
            let fit = gw - trail;
            if !lb.placed.is_empty() && lb.x + fit > lb.width + 0.01 {
                self.finish_line(id, &mut lb, &units, &buf, false, strut);
                (lb.left, lb.width) = band(fl, lb.y);
                for f in deferred.drain(..) { self.place_float(f, id, cw, ch, fl, origin, lb.y); (lb.left, lb.width) = band(fl, lb.y); }
            }
            if lb.placed.is_empty() && fit > lb.width + 0.01 && !split_done.as_ref().is_some_and(|s| s.contains(&gs)) {
                let splittable: Vec<usize> = (gs..ge).filter(|k| matches!(&units[*k], Unit::Text { item, start, end, .. }
                    if (self.items[*item].style.overflow_wrap_anywhere) && buf[*start..*end].chars().count() > 1)).collect();
                if !splittable.is_empty() {
                    let mut out = vec![];
                    for k in gs..ge {
                        match &units[k] {
                            Unit::Text { item, start, end, brk, forced, level, .. } if splittable.contains(&k) => {
                                let (item, start, end, brk, forced, level) = (*item, *start, *end, *brk, *forced, *level);
                                let cuts: Vec<usize> = buf[start..end].char_indices().map(|(o, _)| start + o).skip(1).chain([end]).collect();
                                let mut a = start;
                                for q in cuts { let f = if q == end { if forced { 2 } else { brk as u8 } } else { 1 }; out.push(self.text_unit(item, &buf, a, q, f, level)); a = q }
                            }
                            u => out.push(u.clone()),
                        }
                    }
                    units.splice(gs..ge, out);
                    split_done.get_or_insert_with(std::collections::HashSet::new).insert(gs);
                    i = gs;
                    continue;
                }
            }
            for k in gs..ge { let w = self.unit_w(&units[k]); lb.push(k, w) }
            if forced {
                self.finish_line(id, &mut lb, &units, &buf, true, strut);
                (lb.left, lb.width) = band(fl, lb.y);
                for f in deferred.drain(..) { self.place_float(f, id, cw, ch, fl, origin, lb.y); (lb.left, lb.width) = band(fl, lb.y); }
            }
        }
        if !lb.placed.is_empty() { self.finish_line(id, &mut lb, &units, &buf, true, strut) }
        for f in deferred { self.place_float(f, id, cw, ch, fl, origin, lb.y); }
        for it in oof {
            let item = &self.items[it];
            let rect = Rect::new(item.offset.x, item.offset.y, item.size.w, item.size.h);
            self.items[id].frags.push(Frag { item: it, rect, kind: FragKind::Atomic, parent: None });
        }
        InlineOut { height: lb.y, first_baseline: lb.first_baseline, last_baseline: lb.last_baseline, empty: !lb.had_content }
    }
}
