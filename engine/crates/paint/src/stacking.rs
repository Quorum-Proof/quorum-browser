use crate::context::{resolve_style, ClipSpec, PaintContext};
use crate::geometry::{
    css_transform, is_valid_rect, padding_box, transform_rect_bounds, union_rect, Radii,
};
use crate::shadow::outer_shadow_bounds;
use crate::{background, border, effects, form, inline_svg, marker, replaced, shadow, text};
use anvil_dom::Document;
use anvil_layout::{BoxKind, LayoutBox, LayoutTree};
use anvil_types::{
    BlendMode, ComputedStyle, Display, Float, Overflow, Point, Position, Rect, StyleMap, Visibility,
};

const MAX_TREE_DEPTH: u32 = 128;

fn is_element_box_ref(b: &LayoutBox) -> bool {
    b.node.is_some() && !matches!(b.kind, BoxKind::Text { .. } | BoxKind::Marker { .. })
}

fn decor_line(s: &ComputedStyle) -> text::TextDecorLine {
    text::TextDecorLine {
        color: s.text_decoration_color.unwrap_or(s.color),
        style: s.text_decoration_style,
        thickness: s
            .text_decoration_thickness
            .and_then(|l| l.resolve(s.font.size)),
        underline_offset: s
            .text_underline_offset
            .and_then(|l| l.resolve(s.font.size)),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PaintItem {
    pub box_idx: usize,
    pub clips: Vec<ClipSpec>,
    pub bounds: Option<Rect>,
}

#[derive(Debug, Clone)]
pub(crate) enum InlineOp {
    /// Inline box background & border (children follow in tree order).
    InlineBox {
        box_idx: usize,
        clips: Vec<ClipSpec>,
        bounds: Option<Rect>,
    },
    /// Atomic inline (inline-block, inline-flex, inline-grid, inline-table) painted as a unit.
    AtomicInline(PseudoSc),
    /// Text run with inherited text decorations and optional `background-clip: text` owner box.
    Text {
        box_idx: usize,
        clips: Vec<ClipSpec>,
        underline: Option<text::TextDecorLine>,
        overline: Option<text::TextDecorLine>,
        line_through: Option<text::TextDecorLine>,
        text_bg_box: Option<usize>,
        bounds: Option<Rect>,
    },
    /// Replaced element (`<img>`) foreground.
    Replaced {
        box_idx: usize,
        clips: Vec<ClipSpec>,
        bounds: Option<Rect>,
    },
    /// Form control foreground (`<input>`, `<textarea>`, `<select>`, `<button>`).
    Form {
        box_idx: usize,
        clips: Vec<ClipSpec>,
        bounds: Option<Rect>,
    },
    /// List marker (`BoxKind::Marker` or fallback `Display::ListItem` bullet).
    Marker {
        box_idx: usize,
        clips: Vec<ClipSpec>,
        fallback_bullet: bool,
        bounds: Option<Rect>,
    },
}

/// Pseudo-stacking-context for floats and atomic inlines (CSS 2.1 Appendix E.2 steps 5 and 7.2).
/// Positioned/stacking-context descendants inside it are hoisted to the enclosing stacking context.
#[derive(Debug, Clone)]
pub(crate) struct PseudoSc {
    pub box_idx: usize,
    pub clips: Vec<ClipSpec>,
    pub blocks: Vec<PaintItem>,
    pub floats: Vec<PseudoSc>,
    pub inlines: Vec<InlineOp>,
    pub own_foreground: Option<Box<InlineOp>>,
    pub bounds: Option<Rect>,
}

#[derive(Debug, Clone)]
pub(crate) struct StackingContext {
    pub box_idx: usize,
    pub z_index: i32,
    pub tree_order: usize,
    pub ancestor_clips: Vec<ClipSpec>,
    pub is_real_sc: bool,
    pub is_fixed_entry: bool,
    pub neg_z: Vec<StackingContext>,
    pub blocks: Vec<PaintItem>,
    pub floats: Vec<PseudoSc>,
    pub inlines: Vec<InlineOp>,
    pub own_foreground: Option<Box<InlineOp>>,
    pub zero_z: Vec<StackingContext>,
    pub pos_z: Vec<StackingContext>,
    pub bounds: Option<Rect>,
}

#[derive(Debug, Clone)]
struct AncestorClip {
    spec: ClipSpec,
    is_positioned: bool,
    is_transform: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct InheritedDecor {
    underline: Option<text::TextDecorLine>,
    overline: Option<text::TextDecorLine>,
    line_through: Option<text::TextDecorLine>,
    text_bg_box: Option<usize>,
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a StyleMap,
    layout: &'a LayoutTree,
    scroll: Point,
    default_style: ComputedStyle,
    visited: Vec<bool>,
    next_order: usize,
}

impl<'a> Builder<'a> {
    fn style(&self, box_idx: usize) -> &ComputedStyle {
        resolve_style(self.layout, self.styles, self.doc, box_idx, &self.default_style)
    }

    fn alloc_order(&mut self) -> usize {
        let o = self.next_order;
        self.next_order += 1;
        o
    }

    fn creates_stacking_context(&self, box_idx: usize, is_root: bool) -> bool {
        if is_root {
            return true;
        }
        let b = &self.layout.boxes[box_idx];
        if !is_element_box_ref(b) {
            return false;
        }
        let s = self.style(box_idx);
        if s.stacks_alone() {
            return true;
        }
        if matches!(s.position, Position::Fixed | Position::Sticky) || b.fixed {
            return true;
        }
        if s.position != Position::Static && s.z_index.is_some() {
            return true;
        }
        // Flex/grid items with non-auto z-index create a stacking context even when position: static.
        if s.z_index.is_some() {
            if let Some(pidx) = b.parent {
                let ps = self.style(pidx);
                if matches!(
                    ps.display,
                    Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
                ) {
                    return true;
                }
            }
        }
        false
    }

    fn is_positioned_auto_z(&self, box_idx: usize) -> bool {
        let b = &self.layout.boxes[box_idx];
        if !is_element_box_ref(b) {
            return false;
        }
        let s = self.style(box_idx);
        matches!(s.position, Position::Relative | Position::Absolute) && s.z_index.is_none()
    }

    fn is_atomic_inline(b: &LayoutBox, s: &ComputedStyle) -> bool {
        is_element_box_ref(b)
            && matches!(
                s.display,
                Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable
            )
    }

    fn box_clip_spec(&self, box_idx: usize) -> Option<AncestorClip> {
        let b = &self.layout.boxes[box_idx];
        if !is_element_box_ref(b) {
            return None;
        }
        let s = self.style(box_idx);
        let clip_x = s.overflow_x != Overflow::Visible;
        let clip_y = s.overflow_y != Overflow::Visible;
        if !clip_x && !clip_y {
            return None;
        }
        let pad = padding_box(b.rect, s);
        let outer_r = Radii::resolve(&s.radius, b.rect.w, b.rect.h);
        let bw = crate::geometry::border_widths(s);
        let inner_r = outer_r.inset(bw.top, bw.right, bw.bottom, bw.left);
        Some(AncestorClip {
            spec: ClipSpec {
                rect: pad,
                radii: inner_r,
                clip_x,
                clip_y,
            },
            is_positioned: s.position != Position::Static || b.fixed,
            is_transform: s.transform.is_some(),
        })
    }

    fn applicable_clips(
        &self,
        box_idx: usize,
        ancestors: &[AncestorClip],
        has_transform_ancestor: bool,
    ) -> Vec<ClipSpec> {
        let b = &self.layout.boxes[box_idx];
        if !is_element_box_ref(b) {
            return ancestors.iter().map(|a| a.spec.clone()).collect();
        }
        let s = self.style(box_idx);
        let is_fixed = b.fixed || (s.position == Position::Fixed && !has_transform_ancestor);
        if is_fixed {
            // Fixed boxes escape non-transformed overflow clips; keep clips inside transformed ancestors.
            if let Some(last_tr) = ancestors.iter().rposition(|a| a.is_transform) {
                return ancestors[..=last_tr].iter().map(|a| a.spec.clone()).collect();
            }
            return Vec::new();
        }
        if s.position == Position::Absolute {
            // Absolute boxes are only clipped by their containing block (nearest positioned/transformed
            // ancestor) and ancestors above it.
            if let Some(cb) = ancestors.iter().rposition(|a| a.is_positioned || a.is_transform) {
                return ancestors[..=cb].iter().map(|a| a.spec.clone()).collect();
            }
            return Vec::new();
        }
        ancestors.iter().map(|a| a.spec.clone()).collect()
    }

    fn box_visual_bounds(&self, box_idx: usize) -> Option<Rect> {
        let b = &self.layout.boxes[box_idx];
        let s = self.style(box_idx);
        let mut bounds = if is_valid_rect(b.rect) {
            Some(b.rect)
        } else if is_valid_rect(b.content) {
            Some(b.content)
        } else {
            None
        };
        if is_element_box_ref(b) {
            if let Some(sh) = outer_shadow_bounds(b.rect, &s.shadows) {
                bounds = union_rect(bounds, Some(sh));
            }
            if let Some(ob) = effects::outline_bounds(b.rect, s) {
                bounds = union_rect(bounds, Some(ob));
            }
            if s.display == Display::ListItem && s.list_style != "none" && is_valid_rect(b.rect) {
                let over = (s.font.size * 1.5).max(16.0);
                bounds = union_rect(
                    bounds,
                    Some(Rect::new(
                        b.rect.x - over,
                        b.rect.y,
                        over,
                        b.rect.h.max(s.font.size),
                    )),
                );
            }
            if !s.filter.is_empty() {
                if let Some(r) = bounds {
                    bounds = Some(effects::expand_rect_by_filter(r, &s.filter));
                }
            }
        } else if matches!(b.kind, BoxKind::Text { .. }) {
            if let Some(tsh) = shadow::text_shadow_bounds(b.rect, &s.text_shadows) {
                bounds = union_rect(bounds, Some(tsh));
            }
        }
        bounds
    }

    fn update_decor(&self, box_idx: usize, parent: InheritedDecor) -> InheritedDecor {
        let b = &self.layout.boxes[box_idx];
        if !is_element_box_ref(b) {
            return parent;
        }
        let s = self.style(box_idx);
        let dl = decor_line(s);
        InheritedDecor {
            underline: if s.underline { Some(dl) } else { parent.underline },
            overline: if s.overline { Some(dl) } else { parent.overline },
            line_through: if s.line_through { Some(dl) } else { parent.line_through },
            text_bg_box: if background::has_text_clipped_background(s) {
                Some(box_idx)
            } else {
                parent.text_bg_box
            },
        }
    }

    fn own_foreground_op(
        &self,
        box_idx: usize,
        clips: Vec<ClipSpec>,
        decor: InheritedDecor,
    ) -> Option<Box<InlineOp>> {
        let b = &self.layout.boxes[box_idx];
        let s = self.style(box_idx);
        let bounds = self.box_visual_bounds(box_idx);
        match &b.kind {
            BoxKind::Text { .. } => {
                let dl = decor_line(s);
                let u = decor.underline.or_else(|| s.underline.then_some(dl));
                let o = decor.overline.or_else(|| s.overline.then_some(dl));
                let lt = decor.line_through.or_else(|| s.line_through.then_some(dl));
                Some(Box::new(InlineOp::Text {
                    box_idx,
                    clips,
                    underline: u,
                    overline: o,
                    line_through: lt,
                    text_bg_box: decor.text_bg_box,
                    bounds,
                }))
            }
            BoxKind::Marker { .. } => Some(Box::new(InlineOp::Marker {
                box_idx,
                clips,
                fallback_bullet: false,
                bounds,
            })),
            BoxKind::Replaced => {
                if form::is_form_control(self.doc, b.node) {
                    Some(Box::new(InlineOp::Form { box_idx, clips, bounds }))
                } else {
                    Some(Box::new(InlineOp::Replaced { box_idx, clips, bounds }))
                }
            }
            BoxKind::Block | BoxKind::Inline => {
                if !is_element_box_ref(b) {
                    return None;
                }
                if form::is_form_control(self.doc, b.node) {
                    Some(Box::new(InlineOp::Form { box_idx, clips, bounds }))
                } else if self.is_replaced_img(b) || self.is_replaced_svg(b) {
                    Some(Box::new(InlineOp::Replaced { box_idx, clips, bounds }))
                } else if s.display == Display::ListItem
                    && s.list_style != "none"
                    && !self.has_marker_child(b)
                {
                    Some(Box::new(InlineOp::Marker {
                        box_idx,
                        clips,
                        fallback_bullet: true,
                        bounds,
                    }))
                } else {
                    None
                }
            }
        }
    }

    fn is_replaced_img(&self, b: &LayoutBox) -> bool {
        b.node.is_some_and(|n| self.doc.tag(n) == "img")
    }

    fn is_replaced_svg(&self, b: &LayoutBox) -> bool {
        b.node.is_some_and(|n| inline_svg::is_inline_svg(self.doc, n))
    }

    fn has_marker_child(&self, b: &LayoutBox) -> bool {
        b.children.iter().any(|&cid| {
            self.layout
                .boxes
                .get(cid)
                .is_some_and(|cb| matches!(cb.kind, BoxKind::Marker { .. }))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_sc(
        &mut self,
        box_idx: usize,
        is_root: bool,
        is_real_sc: bool,
        ancestor_clips: Vec<ClipSpec>,
        in_fixed: bool,
        has_transform_ancestor: bool,
        decor: InheritedDecor,
        depth: u32,
        hoist_target: Option<&mut HoistBuckets>,
    ) -> Option<StackingContext> {
        if depth > MAX_TREE_DEPTH || box_idx >= self.layout.boxes.len() || self.visited[box_idx] {
            return None;
        }
        let is_elem = is_element_box_ref(&self.layout.boxes[box_idx]);
        let (display, opacity, position, z_index_opt, transform, transform_origin, filter) = {
            let s = self.style(box_idx);
            (
                s.display,
                s.opacity,
                s.position,
                s.z_index,
                s.transform,
                s.transform_origin,
                s.filter.clone(),
            )
        };
        if is_elem && (display == Display::None || opacity <= 0.0 || !opacity.is_finite()) {
            return None;
        }
        self.visited[box_idx] = true;

        let b = &self.layout.boxes[box_idx];
        let is_fixed_box =
            is_elem && (b.fixed || (position == Position::Fixed && !has_transform_ancestor));
        let is_fixed_entry = is_fixed_box && !in_fixed;
        let child_in_fixed = in_fixed || is_fixed_box;
        let child_has_transform = has_transform_ancestor || (is_elem && transform.is_some());

        let tree_order = self.alloc_order();
        let z_index = if is_root { 0 } else { z_index_opt.unwrap_or(0) };

        let next_decor =
            if is_real_sc && !is_root && matches!(position, Position::Absolute | Position::Fixed) {
                self.update_decor(box_idx, InheritedDecor::default())
            } else {
                self.update_decor(box_idx, decor)
            };

        let own_foreground = self.own_foreground_op(box_idx, Vec::new(), next_decor);

        let mut sc = StackingContext {
            box_idx,
            z_index,
            tree_order,
            ancestor_clips,
            is_real_sc,
            is_fixed_entry,
            neg_z: Vec::new(),
            blocks: Vec::new(),
            floats: Vec::new(),
            inlines: Vec::new(),
            own_foreground,
            zero_z: Vec::new(),
            pos_z: Vec::new(),
            bounds: self.box_visual_bounds(box_idx),
        };

        // Clips pushed within this stacking context start fresh (ancestor_clips are applied before entering `sc`).
        let mut local_clips = Vec::new();
        if let Some(c) = self.box_clip_spec(box_idx) {
            local_clips.push(c);
        }

        let mut own_hoist = HoistBuckets::default();
        let skip_children = self.is_replaced_svg(&self.layout.boxes[box_idx]);
        let children = if skip_children {
            Vec::new()
        } else {
            self.layout.boxes[box_idx].children.clone()
        };

        if is_real_sc {
            for cid in children {
                self.collect_child(
                    cid,
                    &mut sc.blocks,
                    &mut sc.floats,
                    &mut sc.inlines,
                    &mut own_hoist,
                    &local_clips,
                    child_in_fixed,
                    child_has_transform,
                    next_decor,
                    depth + 1,
                );
            }
            sc.neg_z = own_hoist.neg_z;
            sc.zero_z = own_hoist.zero_z;
            sc.pos_z = own_hoist.pos_z;
            sc.neg_z.sort_by_key(|c| (c.z_index, c.tree_order));
            sc.pos_z.sort_by_key(|c| (c.z_index, c.tree_order));
        } else if let Some(parent_hoist) = hoist_target {
            // Positioned z-index: auto does not trap child stacking contexts: hoist them to the enclosing SC!
            for cid in children {
                self.collect_child(
                    cid,
                    &mut sc.blocks,
                    &mut sc.floats,
                    &mut sc.inlines,
                    parent_hoist,
                    &local_clips,
                    child_in_fixed,
                    child_has_transform,
                    next_decor,
                    depth + 1,
                );
            }
        }

        // Compute tight subtree bounds in parent coordinate space (accounting for filter, transform & fixed offset).
        let mut subtree = sc.bounds;
        for c in &sc.neg_z {
            subtree = union_rect(subtree, c.bounds);
        }
        for bitem in &sc.blocks {
            subtree = union_rect(subtree, bitem.bounds);
        }
        for fl in &sc.floats {
            subtree = union_rect(subtree, fl.bounds);
        }
        for op in &sc.inlines {
            subtree = union_rect(subtree, op.bounds());
        }
        for c in &sc.zero_z {
            subtree = union_rect(subtree, c.bounds);
        }
        for c in &sc.pos_z {
            subtree = union_rect(subtree, c.bounds);
        }
        if let Some(mut r) = subtree {
            if is_elem && !filter.is_empty() {
                r = effects::expand_rect_by_filter(r, &filter);
            }
            if is_elem {
                if let Some(tr) = &transform {
                    let sk = css_transform(tr, self.layout.boxes[box_idx].rect, transform_origin)?;
                    r = transform_rect_bounds(r, sk);
                }
            }
            if is_fixed_entry {
                r.x += self.scroll.x;
                r.y += self.scroll.y;
            }
            sc.bounds = Some(r);
        }

        Some(sc)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_child(
        &mut self,
        box_idx: usize,
        blocks: &mut Vec<PaintItem>,
        floats: &mut Vec<PseudoSc>,
        inlines: &mut Vec<InlineOp>,
        hoist: &mut HoistBuckets,
        ancestors: &[AncestorClip],
        in_fixed: bool,
        has_transform_ancestor: bool,
        decor: InheritedDecor,
        depth: u32,
    ) {
        if depth > MAX_TREE_DEPTH || box_idx >= self.layout.boxes.len() || self.visited[box_idx] {
            return;
        }
        let is_elem = is_element_box_ref(&self.layout.boxes[box_idx]);
        let (display, opacity, float, list_style_is_none) = {
            let s = self.style(box_idx);
            (s.display, s.opacity, s.float, s.list_style == "none")
        };
        if is_elem && (display == Display::None || opacity <= 0.0 || !opacity.is_finite()) {
            return;
        }

        // 1. Real child stacking context?
        if self.creates_stacking_context(box_idx, false) {
            let clips = self.applicable_clips(box_idx, ancestors, has_transform_ancestor);
            if let Some(child_sc) = self.build_sc(
                box_idx,
                false,
                true,
                clips,
                in_fixed,
                has_transform_ancestor,
                decor,
                depth,
                None,
            ) {
                if child_sc.z_index < 0 {
                    hoist.neg_z.push(child_sc);
                } else if child_sc.z_index == 0 {
                    hoist.zero_z.push(child_sc);
                } else {
                    hoist.pos_z.push(child_sc);
                }
            }
            return;
        }

        // 2. Positioned element with z-index: auto (step 6, non-trapping)?
        if self.is_positioned_auto_z(box_idx) {
            let clips = self.applicable_clips(box_idx, ancestors, has_transform_ancestor);
            // Notice: positioned z-index: auto hoists its own positioned/SC descendants into `hoist`,
            // while itself sitting in `hoist.zero_z` at its tree-order position!
            // Reserve its slot index so tree order stays exact.
            let slot = hoist.zero_z.len();
            let mut sub_hoist = HoistBuckets::default();
            if let Some(child_sc) = self.build_sc(
                box_idx,
                false,
                false,
                clips,
                in_fixed,
                has_transform_ancestor,
                decor,
                depth,
                Some(&mut sub_hoist),
            ) {
                hoist.neg_z.extend(sub_hoist.neg_z);
                hoist.pos_z.extend(sub_hoist.pos_z);
                hoist.zero_z.insert(slot, child_sc);
                hoist.zero_z.extend(sub_hoist.zero_z);
            }
            return;
        }

        // 3. Non-positioned float (step 4)?
        if is_elem && float != Float::None {
            if let Some(psc) = self.build_pseudo_sc(
                box_idx,
                ancestors,
                hoist,
                in_fixed,
                has_transform_ancestor,
                InheritedDecor::default(),
                depth,
            ) {
                floats.push(psc);
            }
            return;
        }

        // 4. Atomic inline (inline-block, inline-flex, inline-grid, inline-table -> step 5)?
        if Self::is_atomic_inline(&self.layout.boxes[box_idx], self.style(box_idx)) {
            if let Some(psc) = self.build_pseudo_sc(
                box_idx,
                ancestors,
                hoist,
                in_fixed,
                has_transform_ancestor,
                InheritedDecor {
                    text_bg_box: decor.text_bg_box,
                    ..InheritedDecor::default()
                },
                depth,
            ) {
                inlines.push(InlineOp::AtomicInline(psc));
            }
            return;
        }

        self.visited[box_idx] = true;
        let clips = self.applicable_clips(box_idx, ancestors, has_transform_ancestor);
        let next_decor = self.update_decor(box_idx, decor);
        let bounds = self.box_visual_bounds(box_idx);

        let b = &self.layout.boxes[box_idx];
        let is_inline_level = matches!(b.kind, BoxKind::Inline)
            || (matches!(b.kind, BoxKind::Replaced) && display == Display::Inline);

        match &b.kind {
            BoxKind::Text { .. } => {
                let s = self.style(box_idx);
                let dl = decor_line(s);
                inlines.push(InlineOp::Text {
                    box_idx,
                    clips,
                    underline: next_decor.underline.or_else(|| s.underline.then_some(dl)),
                    overline: next_decor.overline.or_else(|| s.overline.then_some(dl)),
                    line_through: next_decor
                        .line_through
                        .or_else(|| s.line_through.then_some(dl)),
                    text_bg_box: next_decor.text_bg_box,
                    bounds,
                });
            }
            BoxKind::Marker { .. } => {
                inlines.push(InlineOp::Marker {
                    box_idx,
                    clips,
                    fallback_bullet: false,
                    bounds,
                });
            }
            BoxKind::Replaced => {
                if is_inline_level {
                    inlines.push(InlineOp::InlineBox {
                        box_idx,
                        clips: clips.clone(),
                        bounds,
                    });
                } else {
                    blocks.push(PaintItem {
                        box_idx,
                        clips: clips.clone(),
                        bounds,
                    });
                }
                if form::is_form_control(self.doc, b.node) {
                    inlines.push(InlineOp::Form { box_idx, clips, bounds });
                } else {
                    inlines.push(InlineOp::Replaced { box_idx, clips, bounds });
                }
            }
            BoxKind::Inline => {
                if is_elem {
                    inlines.push(InlineOp::InlineBox {
                        box_idx,
                        clips: clips.clone(),
                        bounds,
                    });
                    if form::is_form_control(self.doc, b.node) {
                        inlines.push(InlineOp::Form {
                            box_idx,
                            clips: clips.clone(),
                            bounds,
                        });
                    } else if self.is_replaced_img(b) || self.is_replaced_svg(b) {
                        inlines.push(InlineOp::Replaced {
                            box_idx,
                            clips: clips.clone(),
                            bounds,
                        });
                    }
                }
            }
            BoxKind::Block => {
                if is_elem {
                    blocks.push(PaintItem {
                        box_idx,
                        clips: clips.clone(),
                        bounds,
                    });
                    if form::is_form_control(self.doc, b.node) {
                        inlines.push(InlineOp::Form {
                            box_idx,
                            clips: clips.clone(),
                            bounds,
                        });
                    } else if self.is_replaced_img(b) || self.is_replaced_svg(b) {
                        inlines.push(InlineOp::Replaced {
                            box_idx,
                            clips: clips.clone(),
                            bounds,
                        });
                    } else if display == Display::ListItem
                        && !list_style_is_none
                        && !self.has_marker_child(b)
                    {
                        inlines.push(InlineOp::Marker {
                            box_idx,
                            clips: clips.clone(),
                            fallback_bullet: true,
                            bounds,
                        });
                    }
                }
            }
        }

        if self.is_replaced_svg(&self.layout.boxes[box_idx]) {
            return;
        }

        let mut next_ancestors = ancestors.to_vec();
        if let Some(c) = self.box_clip_spec(box_idx) {
            next_ancestors.push(c);
        }
        let children = self.layout.boxes[box_idx].children.clone();
        for cid in children {
            self.collect_child(
                cid,
                blocks,
                floats,
                inlines,
                hoist,
                &next_ancestors,
                in_fixed,
                has_transform_ancestor,
                next_decor,
                depth + 1,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_pseudo_sc(
        &mut self,
        box_idx: usize,
        ancestors: &[AncestorClip],
        hoist: &mut HoistBuckets,
        in_fixed: bool,
        has_transform_ancestor: bool,
        decor: InheritedDecor,
        depth: u32,
    ) -> Option<PseudoSc> {
        if depth > MAX_TREE_DEPTH || box_idx >= self.layout.boxes.len() || self.visited[box_idx] {
            return None;
        }
        self.visited[box_idx] = true;
        let clips = self.applicable_clips(box_idx, ancestors, has_transform_ancestor);
        let next_decor = self.update_decor(box_idx, decor);
        let own_foreground = self.own_foreground_op(box_idx, clips.clone(), next_decor);

        let mut next_ancestors = ancestors.to_vec();
        if let Some(c) = self.box_clip_spec(box_idx) {
            next_ancestors.push(c);
        }

        let mut psc = PseudoSc {
            box_idx,
            clips,
            blocks: Vec::new(),
            floats: Vec::new(),
            inlines: Vec::new(),
            own_foreground,
            bounds: self.box_visual_bounds(box_idx),
        };

        let children = if self.is_replaced_svg(&self.layout.boxes[box_idx]) {
            Vec::new()
        } else {
            self.layout.boxes[box_idx].children.clone()
        };
        for cid in children {
            self.collect_child(
                cid,
                &mut psc.blocks,
                &mut psc.floats,
                &mut psc.inlines,
                hoist,
                &next_ancestors,
                in_fixed,
                has_transform_ancestor,
                next_decor,
                depth + 1,
            );
        }

        let mut total = psc.bounds;
        for bi in &psc.blocks {
            total = union_rect(total, bi.bounds);
        }
        for fl in &psc.floats {
            total = union_rect(total, fl.bounds);
        }
        for op in &psc.inlines {
            total = union_rect(total, op.bounds());
        }
        psc.bounds = total;
        Some(psc)
    }
}

#[derive(Default)]
struct HoistBuckets {
    neg_z: Vec<StackingContext>,
    zero_z: Vec<StackingContext>,
    pos_z: Vec<StackingContext>,
}

impl InlineOp {
    fn bounds(&self) -> Option<Rect> {
        match self {
            InlineOp::InlineBox { bounds, .. }
            | InlineOp::Text { bounds, .. }
            | InlineOp::Replaced { bounds, .. }
            | InlineOp::Form { bounds, .. }
            | InlineOp::Marker { bounds, .. } => *bounds,
            InlineOp::AtomicInline(psc) => psc.bounds,
        }
    }
}

pub(crate) fn build_stacking_tree(
    doc: &Document,
    styles: &StyleMap,
    layout: &LayoutTree,
    scroll: Point,
) -> Option<StackingContext> {
    let root_idx = layout.root?;
    if root_idx >= layout.boxes.len() {
        return None;
    }
    let mut builder = Builder {
        doc,
        styles,
        layout,
        scroll,
        default_style: ComputedStyle::default(),
        visited: vec![false; layout.boxes.len()],
        next_order: 0,
    };
    builder.build_sc(
        root_idx,
        true,
        true,
        Vec::new(),
        false,
        false,
        InheritedDecor::default(),
        0,
        None,
    )
}

pub(crate) fn paint_stacking_context(ctx: &mut PaintContext<'_>, sc: &StackingContext) {
    // Fast subtree cull before allocating any clip mask or opacity layer.
    if let Some(b) = sc.bounds {
        if ctx.is_culled(b) {
            ctx.stats.boxes_culled += 1;
            return;
        }
    }

    let saved = ctx.save_state();
    if !ctx.apply_clips(&sc.ancestor_clips) {
        ctx.restore_state(saved);
        return;
    }

    if sc.is_fixed_entry {
        ctx.transform = ctx.transform.pre_translate(ctx.scroll.x, ctx.scroll.y);
    }

    let is_elem = is_element_box_ref(&ctx.layout.boxes[sc.box_idx]);
    let style = ctx.style_of(sc.box_idx).clone();
    let rect = ctx.layout.boxes[sc.box_idx].rect;

    if is_elem {
        if let Some(tr) = &style.transform {
            let Some(sk) = css_transform(tr, rect, style.transform_origin) else {
                ctx.restore_state(saved);
                return;
            };
            ctx.transform = ctx.transform.pre_concat(sk);
        }

        if style.opacity <= 0.0 || !style.opacity.is_finite() {
            ctx.restore_state(saved);
            return;
        }

        if let Some(cp) = &style.clip_path {
            if let Some((path, fill_rule, cp_bounds)) =
                effects::build_clip_path(&ctx.layout.boxes[sc.box_idx], &style, cp)
            {
                ctx.push_clip_path_rule(&path, fill_rule, cp_bounds, true);
                if !is_valid_rect(ctx.clip_dev_bounds) {
                    ctx.restore_state(saved);
                    return;
                }
            } else {
                ctx.restore_state(saved);
                return;
            }
        }
    }

    let needs_layer = is_elem
        && sc.is_real_sc
        && (style.opacity < 1.0
            || style.mix_blend_mode != BlendMode::Normal
            || !style.filter.is_empty());

    if needs_layer {
        let layer_bounds = sc.bounds.unwrap_or(rect);
        let local_bounds = sc_local_bounds(ctx, sc).unwrap_or(layer_bounds);
        ctx.with_effect_layer(
            style.opacity,
            style.mix_blend_mode,
            &style.filter,
            local_bounds,
            |c| {
                paint_sc_contents(c, sc);
            },
        );
    } else {
        paint_sc_contents(ctx, sc);
    }

    ctx.restore_state(saved);
}

fn sc_local_bounds(ctx: &PaintContext<'_>, sc: &StackingContext) -> Option<Rect> {
    let b = &ctx.layout.boxes[sc.box_idx];
    let mut r = if is_valid_rect(b.rect) {
        Some(b.rect)
    } else {
        None
    };
    if is_element_box_ref(b) {
        let s = ctx.style_of(sc.box_idx);
        if let Some(sh) = outer_shadow_bounds(b.rect, &s.shadows) {
            r = union_rect(r, Some(sh));
        }
        if let Some(ob) = effects::outline_bounds(b.rect, s) {
            r = union_rect(r, Some(ob));
        }
    }
    for c in &sc.neg_z {
        r = union_rect(r, c.bounds);
    }
    for b in &sc.blocks {
        r = union_rect(r, b.bounds);
    }
    for f in &sc.floats {
        r = union_rect(r, f.bounds);
    }
    for op in &sc.inlines {
        r = union_rect(r, op.bounds());
    }
    for c in &sc.zero_z {
        r = union_rect(r, c.bounds);
    }
    for c in &sc.pos_z {
        r = union_rect(r, c.bounds);
    }
    r
}

fn paint_sc_contents(ctx: &mut PaintContext<'_>, sc: &StackingContext) {
    // Step 1: own background, shadows, and border.
    paint_box_chrome(ctx, sc.box_idx);

    // Step 2: child stacking contexts with z-index < 0.
    for child in &sc.neg_z {
        paint_stacking_context(ctx, child);
    }

    // Step 3: in-flow, non-inline-level, non-positioned block backgrounds & borders.
    for item in &sc.blocks {
        paint_item_chrome(ctx, item);
    }

    // Step 4: non-positioned floats.
    for fl in &sc.floats {
        paint_pseudo_sc(ctx, fl);
    }

    // Step 5: own foreground (if replaced/form/text/marker) + in-flow inline-level descendants.
    if let Some(fg) = &sc.own_foreground {
        paint_inline_op(ctx, fg);
    }
    for op in &sc.inlines {
        paint_inline_op(ctx, op);
    }

    // Step 6: z-index == 0 stacking contexts and z-index: auto positioned boxes.
    for child in &sc.zero_z {
        paint_stacking_context(ctx, child);
    }

    // Step 7: child stacking contexts with z-index > 0.
    for child in &sc.pos_z {
        paint_stacking_context(ctx, child);
    }
}

fn paint_pseudo_sc(ctx: &mut PaintContext<'_>, psc: &PseudoSc) {
    if let Some(b) = psc.bounds {
        if ctx.is_culled(b) {
            ctx.stats.boxes_culled += 1;
            return;
        }
    }
    let saved = ctx.save_state();
    if !ctx.apply_clips(&psc.clips) {
        ctx.restore_state(saved);
        return;
    }
    paint_box_chrome(ctx, psc.box_idx);
    ctx.restore_state(saved);

    for item in &psc.blocks {
        paint_item_chrome(ctx, item);
    }
    for fl in &psc.floats {
        paint_pseudo_sc(ctx, fl);
    }
    if let Some(fg) = &psc.own_foreground {
        paint_inline_op(ctx, fg);
    }
    for op in &psc.inlines {
        paint_inline_op(ctx, op);
    }
}

fn paint_item_chrome(ctx: &mut PaintContext<'_>, item: &PaintItem) {
    if let Some(b) = item.bounds {
        if ctx.is_culled(b) {
            ctx.stats.boxes_culled += 1;
            return;
        }
    }
    let saved = ctx.save_state();
    if ctx.apply_clips(&item.clips) {
        paint_box_chrome(ctx, item.box_idx);
    }
    ctx.restore_state(saved);
}

fn paint_inline_op(ctx: &mut PaintContext<'_>, op: &InlineOp) {
    if let Some(b) = op.bounds() {
        if ctx.is_culled(b) {
            ctx.stats.boxes_culled += 1;
            return;
        }
    }
    match op {
        InlineOp::InlineBox { box_idx, clips, .. } => {
            let saved = ctx.save_state();
            if ctx.apply_clips(clips) {
                paint_box_chrome(ctx, *box_idx);
            }
            ctx.restore_state(saved);
        }
        InlineOp::AtomicInline(psc) => paint_pseudo_sc(ctx, psc),
        InlineOp::Text {
            box_idx,
            clips,
            underline,
            overline,
            line_through,
            text_bg_box,
            ..
        } => {
            let saved = ctx.save_state();
            if ctx.apply_clips(clips) {
                text::paint_text_box(
                    ctx,
                    *box_idx,
                    *underline,
                    *overline,
                    *line_through,
                    *text_bg_box,
                );
            }
            ctx.restore_state(saved);
        }
        InlineOp::Replaced { box_idx, clips, .. } => {
            let saved = ctx.save_state();
            if ctx.apply_clips(clips) {
                replaced::paint_replaced(ctx, *box_idx);
            }
            ctx.restore_state(saved);
        }
        InlineOp::Form { box_idx, clips, .. } => {
            let saved = ctx.save_state();
            if ctx.apply_clips(clips) {
                form::paint_form_foreground(ctx, *box_idx);
            }
            ctx.restore_state(saved);
        }
        InlineOp::Marker {
            box_idx,
            clips,
            fallback_bullet,
            ..
        } => {
            let saved = ctx.save_state();
            if ctx.apply_clips(clips) {
                marker::paint_marker(ctx, *box_idx, *fallback_bullet);
            }
            ctx.restore_state(saved);
        }
    }
}

fn paint_box_chrome(ctx: &mut PaintContext<'_>, box_idx: usize) {
    let b = &ctx.layout.boxes[box_idx];
    if !is_element_box_ref(b) {
        return;
    }
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible {
        return;
    }
    let rect = b.rect;
    let content = b.content;
    if !is_valid_rect(rect) {
        return;
    }
    if form::is_atomic_native_control(ctx.doc, b.node) {
        // Atomic native controls (checkbox, radio, range, progress, meter) paint their own shape
        // in foreground; still draw any author outer shadow or outline.
        shadow::paint_outer_box_shadows(ctx, rect, &style);
        effects::paint_outline(ctx, rect, &style);
        return;
    }
    ctx.stats.boxes_painted += 1;

    // 1. Outer box shadows (behind background).
    shadow::paint_outer_box_shadows(ctx, rect, &style);

    // 2. Background (unless propagated to the canvas from html/body).
    let skip_bg = b.node.is_some() && b.node == ctx.propagated_bg_node && b.pseudo.is_none();
    let is_form = form::is_form_control(ctx.doc, b.node);
    if !skip_bg {
        if is_form {
            form::paint_form_chrome(ctx, box_idx, &style);
        } else {
            background::paint_box_background(ctx, rect, content, &style);
        }
    }

    // 3. Inset box shadows (above background, below border).
    shadow::paint_inset_box_shadows(ctx, rect, &style);

    // 4. Borders (unless form chrome already drew default border with no author border).
    border::paint_borders(ctx, rect, &style);

    // 5. Outlines (above border, outside border box).
    effects::paint_outline(ctx, rect, &style);
}
