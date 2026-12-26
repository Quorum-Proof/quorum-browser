//! Line box assembly: trimming, vertical-align, text-align and justify, RTL mirroring, ellipsis, fragments.
use crate::boxtree::collapsible;
use crate::engine::{Engine, Metrics};
use crate::flow::ItemId;
use crate::inline::{Frag, FragKind, Unit};
use anvil_types::*;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Placed { pub u: usize, pub x: f32, pub w: f32, pub extra: f32, pub cut: Option<usize>, pub drop_trail: bool, pub hidden: bool, pub shift: f32, pub top: f32 }

pub(crate) struct LineBox {
    pub y: f32, pub left: f32, pub width: f32, pub x: f32, pub indent: f32, pub placed: Vec<Placed>,
    /// Inline elements still open at the end of the last finished line.
    pub open: Vec<ItemId>,
    pub first_baseline: Option<f32>, pub last_baseline: Option<f32>, pub had_content: bool,
}
impl LineBox {
    pub fn new(indent: f32) -> Self { Self { y: 0.0, left: 0.0, width: 0.0, x: indent, indent, placed: vec![], open: vec![], first_baseline: None, last_baseline: None, had_content: false } }
    pub fn push(&mut self, u: usize, w: f32) {
        self.placed.push(Placed { u, x: self.x, w, extra: 0.0, cut: None, drop_trail: false, hidden: false, shift: 0.0, top: 0.0 });
        self.x += w;
    }
}

struct Entry { item: ItemId, frag: usize, x0: f32, x1: f32, opened: bool, closed: bool, start_edge: f32, end_edge: f32, anchor: f32 }

impl Engine<'_> {
    fn va_shift(&mut self, item: ItemId, ps: f32, pm: Metrics) -> (f32, Metrics) {
        let st = self.items[item].style.clone();
        let m = self.metrics(&st);
        let s = match st.vertical_align {
            VerticalAlign::Baseline | VerticalAlign::Top | VerticalAlign::Bottom => ps,
            VerticalAlign::Sub => ps + pm.size * 0.2,
            VerticalAlign::Super => ps - pm.size * 0.35,
            VerticalAlign::Px(v) => ps - crate::engine::fin(v),
            VerticalAlign::Middle => ps - pm.size * 0.25 + (m.ascent - m.descent) / 2.0,
            VerticalAlign::TextTop => ps - pm.ascent + m.ascent,
            VerticalAlign::TextBottom => ps + pm.descent - m.descent,
        };
        (s, m)
    }

    pub(crate) fn finish_line(&mut self, id: ItemId, lb: &mut LineBox, units: &[Unit], buf: &str, end_of_para: bool, strut: Metrics) {
        let mut placed = std::mem::take(&mut lb.placed);
        let cst = self.items[id].style.clone();
        let rtl = cst.rtl;
        // Leading collapsible space goes away.
        if let Some(k) = placed.iter().position(|p| !matches!(units[p.u], Unit::Open { .. })) {
            if let Unit::Text { item, start, end, trail_bytes, .. } = &units[placed[k].u] {
                if collapsible(self.items[*item].style.white_space) && end - start == *trail_bytes && !buf[*start..*end].contains('\n') {
                    let w = placed[k].w;
                    placed[k].hidden = true; placed[k].w = 0.0;
                    for p in &mut placed[k + 1..] { p.x -= w }
                }
            }
        }
        // Trailing space: collapsible is removed, pre-wrap hangs.
        let mut hang = 0.0;
        if let Some(k) = placed.iter().rposition(|p| !matches!(units[p.u], Unit::Close { .. })) {
            if let Unit::Text { item, trail, .. } = &units[placed[k].u] {
                if !placed[k].hidden && *trail > 0.0 {
                    if collapsible(self.items[*item].style.white_space) {
                        placed[k].w -= trail; placed[k].drop_trail = true;
                        for p in &mut placed[k + 1..] { p.x -= trail }
                    } else { hang = *trail }
                }
            }
        }
        let mut content_w = placed.iter().map(|p| p.x + p.w).fold(0.0f32, f32::max) - hang;
        let has_content = placed.iter().any(|p| !p.hidden && match &units[p.u] {
            Unit::Text { item, start, end, .. } => !collapsible(self.items[*item].style.white_space) || buf[*start..*end].chars().any(|c| c != ' '),
            Unit::Atomic { .. } | Unit::Br { .. } => true,
            Unit::Open { w, .. } | Unit::Close { w, .. } => *w > 0.0,
            _ => false,
        });

        // ---- vertical metrics ----
        let mut stack: Vec<(ItemId, f32, Metrics)> = vec![];
        let mut elem: Vec<(ItemId, f32, Metrics)> = vec![];
        let (mut top, mut bottom) = if has_content { (-strut.ascent - strut.half_leading(), strut.descent + strut.half_leading()) } else { (f32::INFINITY, f32::NEG_INFINITY) };
        let add = |t: f32, b: f32, top: &mut f32, bottom: &mut f32| { if has_content { *top = top.min(t); *bottom = bottom.max(b) } };
        for &it in &lb.open.clone() {
            let (ps, pm) = stack.last().map(|e| (e.1, e.2)).unwrap_or((0.0, strut));
            let (s, m) = self.va_shift(it, ps, pm);
            add(s - m.ascent - m.half_leading(), s + m.descent + m.half_leading(), &mut top, &mut bottom);
            stack.push((it, s, m)); elem.push((it, s, m));
        }
        let mut deferred = vec![];
        for p in placed.iter_mut() {
            let (ps, pm) = stack.last().map(|e| (e.1, e.2)).unwrap_or((0.0, strut));
            match &units[p.u] {
                Unit::Open { item, .. } => {
                    let (s, m) = self.va_shift(*item, ps, pm);
                    add(s - m.ascent - m.half_leading(), s + m.descent + m.half_leading(), &mut top, &mut bottom);
                    stack.push((*item, s, m)); elem.push((*item, s, m));
                }
                Unit::Close { .. } => { stack.pop(); }
                Unit::Text { item, .. } | Unit::Br { item } => {
                    p.shift = ps;
                    if !p.hidden { let st = self.items[*item].style.clone(); let m = self.metrics(&st); add(ps - m.ascent - m.half_leading(), ps + m.descent + m.half_leading(), &mut top, &mut bottom) }
                }
                Unit::Atomic { item, .. } => {
                    let it = &self.items[*item];
                    let hh = it.size.h + it.margin.top + it.margin.bottom;
                    let st = it.style.clone();
                    let b = if self.is_replaced(*item) || st.overflow_x.scrolls() { hh } else { it.margin.top + it.last_baseline.unwrap_or(it.size.h + it.margin.bottom) };
                    let t = match st.vertical_align {
                        VerticalAlign::Top | VerticalAlign::Bottom => { deferred.push((p.u, hh, st.vertical_align == VerticalAlign::Top)); p.top = 0.0; continue }
                        VerticalAlign::Middle => ps - pm.size * 0.25 - hh / 2.0,
                        VerticalAlign::TextTop => ps - pm.ascent,
                        VerticalAlign::TextBottom => ps + pm.descent - hh,
                        VerticalAlign::Sub => ps + pm.size * 0.2 - b,
                        VerticalAlign::Super => ps - pm.size * 0.35 - b,
                        VerticalAlign::Px(v) => ps - crate::engine::fin(v) - b,
                        VerticalAlign::Baseline => ps - b,
                    };
                    p.top = t;
                    add(t, t + hh, &mut top, &mut bottom);
                }
                _ => {}
            }
        }
        if !top.is_finite() { top = 0.0; bottom = 0.0 }
        for &(u, hh, is_top) in &deferred {
            if is_top { bottom = bottom.max(top + hh) } else { top = top.min(bottom - hh) }
            if let Some(p) = placed.iter_mut().find(|p| p.u == u) { p.top = if is_top { top } else { bottom - hh } }
        }
        let line_h = bottom - top;
        let baseline = lb.y - top;

        // ---- horizontal ----
        let avail = lb.width;
        let mut ellipsis: Option<(f32, ItemId, anvil_text::ShapedText)> = None;
        if cst.text_overflow_ellipsis && cst.overflow_x != Overflow::Visible && content_w > avail + 0.01 {
            if rtl { self.warn("text-overflow: ellipsis is not applied to right-to-left lines".into()) } else {
                let ell = self.shape_text("\u{2026}", &cst);
                let limit = (avail - ell.width).max(0.0);
                let mut cut_at: Option<f32> = None;
                let mut last_text = None;
                for p in placed.iter_mut() {
                    if let Some(c) = cut_at { if !matches!(units[p.u], Unit::Open { .. } | Unit::Close { .. }) { p.hidden = true; p.w = 0.0 } p.x = c; continue }
                    if let Unit::Text { item, .. } = &units[p.u] { last_text = Some(*item) }
                    if p.x + p.w <= limit { continue }
                    match &units[p.u] {
                        Unit::Text { shaped, g_start, g_end, base_x, item, .. } => {
                            let slice = &shaped.glyphs[*g_start..*g_end];
                            let k = slice.iter().take_while(|g| (g.x - *base_x) + g.advance <= limit - p.x + 0.01).count();
                            p.cut = Some(k);
                            p.w = slice.iter().take(k).map(|g| g.advance).sum();
                            cut_at = Some(p.x + p.w);
                            last_text = Some(*item);
                        }
                        Unit::Open { .. } | Unit::Close { .. } => { cut_at = Some(p.x) }
                        _ => { cut_at = Some(p.x); p.hidden = true; p.w = 0.0 }
                    }
                }
                if let (Some(x), Some(item)) = (cut_at, last_text) { content_w = x + ell.width; ellipsis = Some((x, item, ell)) }
            }
        }
        let align = match (cst.text_align, rtl) {
            (TextAlign::Justify, _) if end_of_para => if rtl { TextAlign::Right } else { TextAlign::Left },
            (TextAlign::Start, false) | (TextAlign::End, true) => TextAlign::Left,
            (TextAlign::Start, true) | (TextAlign::End, false) => TextAlign::Right,
            (a, _) => a,
        };
        let mut free = avail - content_w;
        if align == TextAlign::Justify && free > 0.0 {
            let spaces = |p: &Placed| -> usize {
                if p.hidden { return 0 }
                match &units[p.u] { Unit::Text { start, end, trail_bytes, .. } => { let e = if p.drop_trail { end - trail_bytes } else { *end }; buf[*start..e].matches(' ').count() } _ => 0 }
            };
            let total: usize = placed.iter().map(spaces).sum();
            if total > 0 {
                let extra = free / total as f32;
                let mut acc = 0.0;
                for p in placed.iter_mut() { p.x += acc; let n = spaces(p) as f32; p.extra = extra; p.w += n * extra; acc += n * extra }
                content_w += acc; free = 0.0;
            }
        }
        let any_bidi = rtl || placed.iter().any(|p| units[p.u].level() > 0);
        if any_bidi {
            let base_lvl = if rtl { 1u8 } else { 0u8 };
            let mut lvls: Vec<u8> = placed.iter().map(|p| if p.hidden { base_lvl } else { units[p.u].level() }).collect();
            // UAX #9 Rule L1: trailing whitespace on the line resets to paragraph embedding level.
            for idx in (0..placed.len()).rev() {
                if placed[idx].hidden { continue }
                match &units[placed[idx].u] {
                    Unit::Text { start, end, trail_bytes, .. } => {
                        let e = if placed[idx].drop_trail { end - trail_bytes } else { *end };
                        if buf[*start..e].chars().all(|c| c == ' ' || c == '\t' || c == '\n') {
                            lvls[idx] = base_lvl;
                        } else {
                            break;
                        }
                    }
                    Unit::Open { w, .. } | Unit::Close { w, .. } if *w == 0.0 => {}
                    _ => break,
                }
            }
            let vis = anvil_text::reorder_visual_levels(&lvls);
            let mut cx = if rtl { 0.0 } else { lb.indent };
            for &idx in &vis {
                placed[idx].x = cx;
                cx += placed[idx].w;
            }
            content_w = if rtl { (cx + lb.indent - hang).max(0.0) } else { (cx - hang).max(0.0) };
            free = avail - content_w;
        }
        let offset = lb.left + match align { TextAlign::Right => free, TextAlign::Center => free / 2.0, _ => 0.0 };
        for p in placed.iter_mut() { p.x += offset }

        // ---- fragments ----
        let mut frags = std::mem::take(&mut self.items[id].frags).into_vec();
        let mut last_text_start: Option<(usize, usize)> = None;
        let mut entries: Vec<Entry> = vec![];
        let line_start_x = if rtl { offset + content_w } else { offset };
        let new_box = |frags: &mut Vec<Frag>, item: ItemId, parent: Option<usize>| { frags.push(Frag { item, rect: Rect::default(), kind: FragKind::Box, parent }); frags.len() - 1 };
        for &it in &lb.open {
            let parent = entries.last().map(|e| e.frag);
            let f = new_box(&mut frags, it, parent);
            entries.push(Entry { item: it, frag: f, x0: f32::INFINITY, x1: f32::NEG_INFINITY, opened: false, closed: false, start_edge: 0.0, end_edge: 0.0, anchor: line_start_x });
        }
        let mut finished: Vec<Entry> = vec![];
        for p in &placed {
            let parent = entries.last().map(|e| e.frag);
            match &units[p.u] {
                Unit::Open { item, edge, .. } => {
                    let f = new_box(&mut frags, *item, parent);
                    let item_rtl = self.items[*item].style.rtl;
                    entries.push(Entry { item: *item, frag: f, x0: f32::INFINITY, x1: f32::NEG_INFINITY, opened: true, closed: false, start_edge: *edge, end_edge: 0.0, anchor: if item_rtl { p.x } else { p.x + p.w } });
                }
                Unit::Close { edge, .. } => {
                    if let Some(mut e) = entries.pop() {
                        e.closed = true; e.end_edge = *edge;
                        if e.x0 > e.x1 { e.x0 = e.anchor; e.x1 = e.anchor }
                        let (x0, x1) = (e.x0, e.x1);
                        let item_rtl = self.items[e.item].style.rtl;
                        if let Some(par) = entries.last_mut() { par.x0 = par.x0.min(x0 - if item_rtl { *edge } else { e.start_edge }); par.x1 = par.x1.max(x1 + if item_rtl { e.start_edge } else { *edge }) }
                        finished.push(e);
                    }
                }
                Unit::Text { item, start, end, trail, trail_bytes, shaped, g_start, g_end, base_x, base_cluster, level, .. } => {
                    if p.hidden { continue }
                    let mut e = if p.drop_trail { end - trail_bytes } else { *end };
                    while e > *start && buf[..e].ends_with('\n') { e -= 1 }
                    if e <= *start { continue }
                    let st = self.items[*item].style.clone();
                    let m = self.metrics(&st);
                    let g_slice = &shaped.glyphs[*g_start..*g_end];
                    let keep = p.cut.unwrap_or(usize::MAX);
                    let text_end = match p.cut { Some(k) => g_slice.get(k).map_or(e, |g| (*start + (g.cluster - *base_cluster) as usize).min(e)), None => e };
                    let rect = Rect::new(p.x, baseline + p.shift - m.ascent, p.w, m.ascent + m.descent);
                    if let Some(e) = entries.last_mut() { e.x0 = e.x0.min(p.x); e.x1 = e.x1.max(p.x + p.w) }
                    let li = frags.len().wrapping_sub(1);
                    let merge_fs = if !any_bidi && *level == 0 {
                        last_text_start.and_then(|(idx, fs)| {
                            (idx == li && frags.last().is_some_and(|f| f.item == *item && f.parent == parent && matches!(f.kind, FragKind::Text { .. }) && (f.rect.x + f.rect.w - p.x).abs() < 0.01)).then_some(fs)
                        })
                    } else { None };
                    let limit_cluster = (e - start) as u32;
                    if let Some(fs) = merge_fs {
                        let f = frags.last_mut().unwrap();
                        let dx = p.x - f.rect.x - *base_x;
                        let cl_off = (*start - fs) as u32;
                        if let FragKind::Text { text, shaped: s, .. } = &mut f.kind {
                            text.push_str(&buf[*start..text_end]);
                            let mut acc = 0.0;
                            for &g0 in g_slice.iter().take(keep) {
                                let cl = g0.cluster - *base_cluster;
                                if cl >= limit_cluster { continue }
                                let mut g = g0;
                                g.cluster = cl + cl_off;
                                if p.extra > 0.0 {
                                    g.x += acc;
                                    if buf[*start + cl as usize..].starts_with(' ') { g.advance += p.extra; acc += p.extra }
                                }
                                g.x += dx;
                                s.glyphs.push(g);
                            }
                            s.width += p.w;
                        }
                        f.rect.w += p.w;
                    } else {
                        let mut glyphs: Vec<anvil_text::Glyph> = Vec::with_capacity(g_slice.len().min(keep));
                        let rtl_shift = if p.drop_trail && (*level % 2 == 1) && *trail > 0.0 { *trail } else { 0.0 };
                        let x_shift = *base_x + rtl_shift;
                        let mut acc = 0.0;
                        for &g0 in g_slice.iter().take(keep) {
                            let cl = g0.cluster - *base_cluster;
                            if cl >= limit_cluster { continue }
                            let mut g = g0;
                            g.cluster = cl;
                            if x_shift != 0.0 { g.x -= x_shift }
                            if p.extra > 0.0 {
                                g.x += acc;
                                if buf[*start + cl as usize..].starts_with(' ') { g.advance += p.extra; acc += p.extra }
                            }
                            glyphs.push(g);
                        }
                        let s = anvil_text::ShapedText { glyphs, width: p.w, ascent: m.ascent, descent: m.descent, line_gap: shaped.line_gap };
                        frags.push(Frag { item: *item, rect, kind: FragKind::Text { text: buf[*start..text_end].to_string(), shaped: s, baseline: m.ascent }, parent });
                        last_text_start = Some((frags.len() - 1, *start));
                    }
                }
                Unit::Atomic { item, .. } => {
                    if p.hidden { self.items[*item].size = Size::default(); continue }
                    let it = &mut self.items[*item];
                    it.cb = Some(id);
                    it.offset = Point { x: p.x + it.margin.left, y: baseline + p.top + it.margin.top };
                    let rect = Rect::new(it.offset.x, it.offset.y, it.size.w, it.size.h);
                    if let Some(e) = entries.last_mut() { e.x0 = e.x0.min(p.x); e.x1 = e.x1.max(p.x + p.w) }
                    frags.push(Frag { item: *item, rect, kind: FragKind::Atomic, parent });
                }
                _ => {}
            }
        }
        if let Some((x, item, s)) = ellipsis {
            let m = self.metrics(&cst);
            let parent = entries.last().map(|e| e.frag);
            let w = s.width;
            frags.push(Frag { item, rect: Rect::new(x + offset, baseline - m.ascent, w, m.ascent + m.descent), kind: FragKind::Text { text: "\u{2026}".into(), shaped: s, baseline: m.ascent }, parent });
        }
        lb.open = entries.iter().map(|e| e.item).collect();
        while let Some(mut e) = entries.pop() {
            if e.x0 > e.x1 { e.x0 = e.anchor; e.x1 = e.anchor }
            let (x0, x1, se) = (e.x0, e.x1, e.start_edge);
            let item_rtl = self.items[e.item].style.rtl;
            if let Some(par) = entries.last_mut() { par.x0 = par.x0.min(x0 - if item_rtl { 0.0 } else { se }); par.x1 = par.x1.max(x1 + if item_rtl { se } else { 0.0 }) }
            finished.push(e);
        }
        for e in finished {
            let (s, m) = elem.iter().rev().find(|(it, _, _)| *it == e.item).map(|&(_, s, m)| (s, m)).unwrap_or((0.0, strut));
            let bp = self.items[e.item].bp;
            let (mut x0, mut x1) = (e.x0, e.x1);
            let item_rtl = self.items[e.item].style.rtl;
            let (ls, rs) = if item_rtl { (e.end_edge * e.closed as u8 as f32, e.start_edge * e.opened as u8 as f32) } else { (e.start_edge * e.opened as u8 as f32, e.end_edge * e.closed as u8 as f32) };
            x0 -= ls; x1 += rs;
            frags[e.frag].rect = Rect::new(x0, baseline + s - m.ascent - bp.top, (x1 - x0).max(0.0), m.ascent + m.descent + bp.top + bp.bottom);
        }
        self.items[id].frags = frags.into();
        if has_content {
            if lb.first_baseline.is_none() { lb.first_baseline = Some(baseline) }
            lb.last_baseline = Some(baseline);
            lb.had_content = true;
        }
        lb.y += line_h;
        lb.x = 0.0;
        lb.indent = 0.0;
    }
}
