use crate::effects;
use crate::geometry::{
    bitmap_to_pixmap, intersect_rect, is_axis_aligned, is_valid_rect, rects_intersect,
    rounded_rect_path, transform_rect_bounds, Radii,
};
use crate::{GlyphProvider, PaintStats};
use anvil_dom::Document;
use anvil_image::Bitmap;
use anvil_layout::{BoxKind, LayoutTree};
use anvil_text::Fonts;
use anvil_types::{
    BlendMode as CssBlendMode, ComputedStyle, FilterOp, NodeId, Point, Rect, StyleMap, Viewport,
};
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::{
    FillRule, FilterQuality, Mask, Pixmap, PixmapPaint, Transform as SkTransform,
};

/// Upper bound on intermediate offscreen buffers (opacity groups, shadows) per strip.
pub(crate) const MAX_TEMP_BYTES: u64 = 128 * 1024 * 1024;
/// Upper bound on nested offscreen opacity groups to defeat pathological input.
pub(crate) const MAX_OPACITY_DEPTH: u32 = 32;

#[derive(Debug, Clone)]
pub(crate) struct ClipSpec {
    pub rect: Rect,
    pub radii: Radii,
    pub clip_x: bool,
    pub clip_y: bool,
}

pub(crate) struct SavedState {
    pub transform: SkTransform,
    pub mask: Option<Mask>,
    pub clip_dev_bounds: Rect,
}

pub(crate) struct PaintContext<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleMap,
    pub layout: &'a LayoutTree,
    pub fonts: &'a Fonts,
    pub glyphs: &'a dyn GlyphProvider,
    pub images: &'a HashMap<String, Arc<Bitmap>>,
    pub node_images: &'a HashMap<NodeId, String>,
    pub form_values: Option<&'a HashMap<NodeId, String>>,
    pub view: Viewport,
    pub scroll: Point,
    pub strip_clip_css: Rect,
    pub propagated_bg_node: Option<NodeId>,
    pub default_style: ComputedStyle,
    pixmap_cache: HashMap<String, Option<Arc<Pixmap>>>,
    pub target: Pixmap,
    pub transform: SkTransform,
    pub mask: Option<Mask>,
    pub clip_dev_bounds: Rect,
    pub temp_bytes_used: u64,
    pub opacity_depth: u32,
    pub stats: PaintStats,
}

impl<'a> PaintContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: &'a Document,
        styles: &'a StyleMap,
        layout: &'a LayoutTree,
        fonts: &'a Fonts,
        glyphs: &'a dyn GlyphProvider,
        images: &'a HashMap<String, Arc<Bitmap>>,
        node_images: &'a HashMap<NodeId, String>,
        form_values: Option<&'a HashMap<NodeId, String>>,
        view: Viewport,
        scroll: Point,
        scale: f32,
        strip_clip_css: Rect,
        propagated_bg_node: Option<NodeId>,
        target: Pixmap,
    ) -> Self {
        let w = target.width() as f32;
        let h = target.height() as f32;
        let transform = SkTransform::from_scale(scale, scale)
            .pre_translate(-strip_clip_css.x, -strip_clip_css.y);
        Self {
            doc,
            styles,
            layout,
            fonts,
            glyphs,
            images,
            node_images,
            form_values,
            view,
            scroll,
            strip_clip_css,
            propagated_bg_node,
            default_style: ComputedStyle::default(),
            pixmap_cache: HashMap::new(),
            target,
            transform,
            mask: None,
            clip_dev_bounds: Rect::new(0.0, 0.0, w, h),
            temp_bytes_used: 0,
            opacity_depth: 0,
            stats: PaintStats::default(),
        }
    }

    pub fn style_of(&self, box_idx: usize) -> &ComputedStyle {
        resolve_style(self.layout, self.styles, self.doc, box_idx, &self.default_style)
    }

    pub fn image_pixmap(&mut self, url: &str) -> Option<Arc<Pixmap>> {
        if let Some(entry) = self.pixmap_cache.get(url) {
            return entry.clone();
        }
        let converted = self
            .images
            .get(url)
            .and_then(|bmp| bitmap_to_pixmap(bmp))
            .map(Arc::new);
        self.pixmap_cache.insert(url.to_string(), converted.clone());
        converted
    }

    pub fn is_culled(&self, page_bounds: Rect) -> bool {
        if !is_valid_rect(page_bounds) || !is_valid_rect(self.clip_dev_bounds) {
            return true;
        }
        let dev = transform_rect_bounds(page_bounds, self.transform);
        !rects_intersect(dev, self.clip_dev_bounds)
    }

    pub fn save_state(&self) -> SavedState {
        SavedState {
            transform: self.transform,
            mask: self.mask.clone(),
            clip_dev_bounds: self.clip_dev_bounds,
        }
    }

    pub fn restore_state(&mut self, saved: SavedState) {
        self.transform = saved.transform;
        self.mask = saved.mask;
        self.clip_dev_bounds = saved.clip_dev_bounds;
    }

    pub fn push_clip_spec(&mut self, spec: &ClipSpec) {
        let clip_rect = match (spec.clip_x, spec.clip_y) {
            (true, true) => spec.rect,
            (true, false) => Rect::new(spec.rect.x, -1e6, spec.rect.w, 2e6),
            (false, true) => Rect::new(-1e6, spec.rect.y, 2e6, spec.rect.h),
            (false, false) => return,
        };
        let radii = if spec.clip_x && spec.clip_y {
            spec.radii
        } else {
            Radii::ZERO
        };
        self.push_clip_rect(clip_rect, radii);
    }

    pub fn push_clip_rect(&mut self, rect: Rect, radii: Radii) {
        if !is_valid_rect(self.clip_dev_bounds) {
            return;
        }
        if !is_valid_rect(rect) {
            self.clip_dev_bounds = Rect::default();
            return;
        }
        let dev = transform_rect_bounds(rect, self.transform);
        match intersect_rect(self.clip_dev_bounds, dev) {
            Some(inter) => self.clip_dev_bounds = inter,
            None => {
                self.clip_dev_bounds = Rect::default();
                return;
            }
        }
        let Some(path) = rounded_rect_path(rect, radii) else {
            self.clip_dev_bounds = Rect::default();
            return;
        };
        let aa = !radii.is_zero() || !is_axis_aligned(self.transform);
        if let Some(mask) = &mut self.mask {
            mask.intersect_path(&path, FillRule::Winding, aa, self.transform);
        } else if let Some(mut mask) = Mask::new(self.target.width(), self.target.height()) {
            mask.fill_path(&path, FillRule::Winding, aa, self.transform);
            self.mask = Some(mask);
        }
    }

    pub fn push_clip_path(&mut self, path: &tiny_skia::Path, page_bounds: Rect, aa: bool) {
        self.push_clip_path_rule(path, FillRule::Winding, page_bounds, aa);
    }

    pub fn push_clip_path_rule(
        &mut self,
        path: &tiny_skia::Path,
        fill_rule: FillRule,
        page_bounds: Rect,
        aa: bool,
    ) {
        if !is_valid_rect(self.clip_dev_bounds) {
            return;
        }
        let dev = transform_rect_bounds(page_bounds, self.transform);
        match intersect_rect(self.clip_dev_bounds, dev) {
            Some(inter) => self.clip_dev_bounds = inter,
            None => {
                self.clip_dev_bounds = Rect::default();
                return;
            }
        }
        if let Some(mask) = &mut self.mask {
            mask.intersect_path(path, fill_rule, aa, self.transform);
        } else if let Some(mut mask) = Mask::new(self.target.width(), self.target.height()) {
            mask.fill_path(path, fill_rule, aa, self.transform);
            self.mask = Some(mask);
        }
    }

    pub fn apply_clips(&mut self, clips: &[ClipSpec]) -> bool {
        for c in clips {
            self.push_clip_spec(c);
            if !is_valid_rect(self.clip_dev_bounds) {
                return false;
            }
        }
        true
    }

    /// Runs `f` inside a tightly-bounded offscreen layer, applies CSS `filter` operations,
    /// then composites onto `self.target` with `opacity` and `blend_mode`.
    pub fn with_effect_layer<F>(
        &mut self,
        opacity: f32,
        blend_mode: CssBlendMode,
        filter: &[FilterOp],
        page_bounds: Rect,
        f: F,
    ) where
        F: FnOnce(&mut Self),
    {
        if opacity <= 0.0 || !opacity.is_finite() {
            return;
        }
        let has_effect = opacity < 1.0 || blend_mode != CssBlendMode::Normal || !filter.is_empty();
        if !has_effect || self.opacity_depth >= MAX_OPACITY_DEPTH {
            f(self);
            return;
        }

        let dev_raw = transform_rect_bounds(page_bounds, self.transform);
        let expanded_page = effects::expand_rect_by_filter(page_bounds, filter);
        let dev_exp = transform_rect_bounds(expanded_page, self.transform);
        let Some(vis) = intersect_rect(dev_exp, self.clip_dev_bounds) else {
            return;
        };

        let sx = self.transform.sx.hypot(self.transform.ky);
        let sy = self.transform.kx.hypot(self.transform.sy);
        let eff_scale = sx.max(sy).clamp(0.1, 16.0);
        let (el, et, er, eb) = effects::filter_bounds_expansion(filter);
        let pad_x = (el.max(er) * eff_scale).ceil().min(256.0) as i32;
        let pad_y = (et.max(eb) * eff_scale).ceil().min(256.0) as i32;

        let vis_x0 = vis.x.floor().max(0.0) as i32;
        let vis_y0 = vis.y.floor().max(0.0) as i32;
        let vis_x1 = (vis.x + vis.w).ceil().min(self.target.width() as f32) as i32;
        let vis_y1 = (vis.y + vis.h).ceil().min(self.target.height() as f32) as i32;
        if vis_x1 <= vis_x0 || vis_y1 <= vis_y0 {
            return;
        }

        let need_x0 = dev_exp.x.floor().min(dev_raw.x.floor()) as i32;
        let need_y0 = dev_exp.y.floor().min(dev_raw.y.floor()) as i32;
        let need_x1 = (dev_exp.x + dev_exp.w)
            .ceil()
            .max((dev_raw.x + dev_raw.w).ceil()) as i32;
        let need_y1 = (dev_exp.y + dev_exp.h)
            .ceil()
            .max((dev_raw.y + dev_raw.h).ceil()) as i32;

        let mut lx = (vis_x0 - pad_x).max(need_x0);
        let mut ly = (vis_y0 - pad_y).max(need_y0);
        let mut rx = (vis_x1 + pad_x).min(need_x1);
        let mut ry = (vis_y1 + pad_y).min(need_y1);
        if rx <= lx || ry <= ly {
            lx = vis_x0;
            ly = vis_y0;
            rx = vis_x1;
            ry = vis_y1;
        }
        let mut lw = (rx - lx) as u32;
        let mut lh = (ry - ly) as u32;
        let mut bytes = lw as u64 * lh as u64 * 4;
        if self.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
            lx = vis_x0;
            ly = vis_y0;
            rx = vis_x1;
            ry = vis_y1;
            lw = (rx - lx) as u32;
            lh = (ry - ly) as u32;
            bytes = lw as u64 * lh as u64 * 4;
            if self.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
                return;
            }
        }
        let Some(layer) = Pixmap::new(lw, lh) else {
            return;
        };

        self.temp_bytes_used += bytes;
        self.opacity_depth += 1;

        let saved_target = std::mem::replace(&mut self.target, layer);
        let saved_transform = self.transform;
        let saved_mask = self.mask.take();
        let saved_clip = self.clip_dev_bounds;

        self.transform = self.transform.post_translate(-(lx as f32), -(ly as f32));
        self.clip_dev_bounds = Rect::new(0.0, 0.0, lw as f32, lh as f32);

        f(self);

        let mut rendered_layer = std::mem::replace(&mut self.target, saved_target);
        self.transform = saved_transform;
        self.mask = saved_mask;
        self.clip_dev_bounds = saved_clip;
        self.opacity_depth -= 1;
        self.temp_bytes_used -= bytes;

        if !filter.is_empty() {
            effects::apply_filters(&mut rendered_layer, filter, eff_scale);
        }

        let paint = PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            blend_mode: effects::to_skia_blend_mode(blend_mode),
            quality: FilterQuality::Nearest,
        };
        self.target.draw_pixmap(
            lx,
            ly,
            rendered_layer.as_ref(),
            &paint,
            SkTransform::identity(),
            self.mask.as_ref(),
        );
    }
}

pub(crate) fn resolve_style<'a>(
    layout: &LayoutTree,
    styles: &'a StyleMap,
    doc: &Document,
    box_idx: usize,
    default_style: &'a ComputedStyle,
) -> &'a ComputedStyle {
    let Some(b) = layout.boxes.get(box_idx) else {
        return default_style;
    };
    if let (Some(nid), Some(pseudo)) = (b.node, b.pseudo) {
        if let Some(s) = styles.pseudo.get(&(nid, pseudo)) {
            return s;
        }
    }
    if let Some(nid) = b.node {
        if let Some(s) = styles.get(nid) {
            return s;
        }
    }
    // Anonymous boxes, text nodes, and markers inherit style from their nearest styled ancestor.
    if b.node.is_none() || matches!(b.kind, BoxKind::Text { .. } | BoxKind::Marker { .. }) {
        let mut cur = b.parent;
        let mut hops = 0u32;
        while let Some(pidx) = cur {
            if hops > 256 {
                break;
            }
            hops += 1;
            let Some(pb) = layout.boxes.get(pidx) else {
                break;
            };
            if let (Some(nid), Some(pseudo)) = (pb.node, pb.pseudo) {
                if let Some(s) = styles.pseudo.get(&(nid, pseudo)) {
                    return s;
                }
            }
            if let Some(nid) = pb.node {
                if let Some(s) = styles.get(nid) {
                    return s;
                }
            }
            cur = pb.parent;
        }
        if let Some(mut nid) = b.node {
            let mut dom_hops = 0u32;
            while let Some(pnid) = doc.get(nid).and_then(|n| n.parent) {
                if dom_hops > 256 {
                    break;
                }
                dom_hops += 1;
                if let Some(s) = styles.get(pnid) {
                    return s;
                }
                nid = pnid;
            }
        }
    }
    default_style
}
