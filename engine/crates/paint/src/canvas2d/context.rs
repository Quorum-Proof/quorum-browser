//! Core `Canvas2d` backing store and rendering state machine on `tiny-skia`.

use crate::canvas2d::color::serialize_canvas_color;
use crate::canvas2d::path::CanvasPath;
use crate::canvas2d::style::{
    apply_alpha, build_pattern_paint, build_skia_gradient_paint, build_stroke,
    rasterize_custom_gradient, CompositeOp, GradientDef, PaintStyle, PatternDef,
};
use crate::canvas2d::text::{
    default_font_spec, measure_text, parse_canvas_font, shaped_text_path, text_align_offset,
    text_baseline_offset, CanvasTextMetrics, TextAlign, TextBaseline, TextDirection,
};
use crate::geometry::{is_axis_aligned, to_skia_color, unpremultiply_pixmap_into};
use crate::shadow::{gaussian_blur_alpha, MAX_SIGMA_PX};
use anvil_image::Bitmap;
use anvil_text::Fonts;
use anvil_types::{Color, Error, ErrorKind, FontSpec, Result};
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, Path, PathBuilder,
    Pattern, Pixmap, PixmapPaint, SpreadMode, Transform as SkTransform,
};

pub const MAX_CANVAS_DIM: u32 = 8192;
pub const MAX_CANVAS_PIXELS: u64 = 16_777_216; // 16M px = 64 MiB per canvas
pub const MAX_STATE_STACK: usize = 512;

#[derive(Clone)]
pub struct CanvasState {
    pub transform: SkTransform,
    pub clip_mask: Option<Mask>,
    pub fill_style: PaintStyle,
    pub stroke_style: PaintStyle,
    pub global_alpha: f32,
    pub composite_op: CompositeOp,
    pub line_width: f32,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f32,
    pub line_dash: Vec<f32>,
    pub line_dash_offset: f32,
    pub shadow_blur: f32,
    pub shadow_color: Color,
    pub shadow_offset_x: f32,
    pub shadow_offset_y: f32,
    pub font_raw: String,
    pub font_spec: FontSpec,
    pub text_align: TextAlign,
    pub text_baseline: TextBaseline,
    pub direction: TextDirection,
    pub image_smoothing_enabled: bool,
    pub image_smoothing_quality: FilterQuality,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            transform: SkTransform::identity(),
            clip_mask: None,
            fill_style: PaintStyle::Color(Color::BLACK),
            stroke_style: PaintStyle::Color(Color::BLACK),
            global_alpha: 1.0,
            composite_op: CompositeOp::SourceOver,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            line_dash: Vec::new(),
            line_dash_offset: 0.0,
            shadow_blur: 0.0,
            shadow_color: Color::TRANSPARENT,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            font_raw: "10px sans-serif".into(),
            font_spec: default_font_spec(),
            text_align: TextAlign::Start,
            text_baseline: TextBaseline::Alphabetic,
            direction: TextDirection::Inherit,
            image_smoothing_enabled: true,
            image_smoothing_quality: FilterQuality::Bilinear,
        }
    }
}

pub struct Canvas2d {
    pub width: u32,
    pub height: u32,
    pixmap: Option<Pixmap>,
    snapshot: Option<Arc<Pixmap>>,
    pub origin_clean: bool,
    pub state: CanvasState,
    state_stack: Vec<CanvasState>,
    pub path: CanvasPath,
}

impl Canvas2d {
    pub fn new(width: u32, height: u32, allow_alloc: bool) -> Self {
        let pixmap = if allow_alloc && width > 0 && height > 0 {
            Pixmap::new(width, height)
        } else {
            None
        };
        Self {
            width,
            height,
            pixmap,
            snapshot: None,
            origin_clean: true,
            state: CanvasState::default(),
            state_stack: Vec::new(),
            path: CanvasPath::new(),
        }
    }

    pub fn allocated_pixels(&self) -> u64 {
        self.pixmap
            .as_ref()
            .map_or(0, |p| p.width() as u64 * p.height() as u64)
    }

    /// Resizes and resets backing store, state stack, state, and current path (preserving `origin_clean`).
    pub fn reset_size(&mut self, width: u32, height: u32, allow_alloc: bool) {
        self.width = width;
        self.height = height;
        self.snapshot = None;
        self.state = CanvasState::default();
        self.state_stack.clear();
        self.path.clear();
        if !allow_alloc || width == 0 || height == 0 {
            self.pixmap = None;
            return;
        }
        if let Some(pm) = self.pixmap.as_mut() {
            if pm.width() == width && pm.height() == height {
                pm.data_mut().fill(0);
                return;
            }
        }
        self.pixmap = Pixmap::new(width, height);
    }

    /// Context `reset()` method: clears bitmap to transparent and resets all context state.
    pub fn reset_context(&mut self) {
        self.snapshot = None;
        self.state = CanvasState::default();
        self.state_stack.clear();
        self.path.clear();
        if let Some(pm) = self.pixmap.as_mut() {
            pm.data_mut().fill(0);
        }
    }

    pub fn mark_tainted(&mut self) {
        self.origin_clean = false;
    }

    pub fn snapshot_pixmap(&mut self) -> Option<Arc<Pixmap>> {
        if let Some(ref snap) = self.snapshot {
            return Some(snap.clone());
        }
        let pm = self.pixmap.as_ref()?;
        let arc = Arc::new(pm.clone());
        self.snapshot = Some(arc.clone());
        Some(arc)
    }

    fn invalidate_snapshot(&mut self) {
        self.snapshot = None;
    }

    pub fn save(&mut self) {
        if self.state_stack.len() < MAX_STATE_STACK {
            self.state_stack.push(self.state.clone());
        }
    }

    pub fn restore(&mut self) {
        if let Some(prev) = self.state_stack.pop() {
            self.state = prev;
        }
    }

    pub fn scale(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.state.transform = self.state.transform.pre_scale(x, y);
        }
    }

    pub fn rotate(&mut self, angle_rad: f32) {
        if angle_rad.is_finite() {
            let (s, c) = angle_rad.sin_cos();
            let rot = SkTransform::from_row(c, s, -s, c, 0.0, 0.0);
            self.state.transform = self.state.transform.pre_concat(rot);
        }
    }

    pub fn translate(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.state.transform = self.state.transform.pre_translate(x, y);
        }
    }

    pub fn transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        if a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite() && e.is_finite() && f.is_finite() {
            let m = SkTransform::from_row(a, b, c, d, e, f);
            self.state.transform = self.state.transform.pre_concat(m);
        }
    }

    pub fn set_transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        if a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite() && e.is_finite() && f.is_finite() {
            self.state.transform = SkTransform::from_row(a, b, c, d, e, f);
        }
    }

    pub fn reset_transform(&mut self) {
        self.state.transform = SkTransform::identity();
    }

    pub fn get_transform(&self) -> [f32; 6] {
        let t = self.state.transform;
        [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty]
    }

    pub fn set_font(&mut self, font_str: &str) -> bool {
        if let Some((spec, norm)) = parse_canvas_font(font_str) {
            self.state.font_spec = spec;
            self.state.font_raw = norm;
            true
        } else {
            false
        }
    }

    pub fn serialize_color(c: Color) -> String {
        serialize_canvas_color(c)
    }

    fn is_transform_invertible(&self) -> bool {
        let t = self.state.transform;
        let det = (t.sx as f64) * (t.sy as f64) - (t.ky as f64) * (t.kx as f64);
        det.is_finite() && det.abs() > 1e-12
    }

    fn has_shadow(&self) -> bool {
        self.state.shadow_color.a > 0
            && (self.state.shadow_blur > 0.0
                || self.state.shadow_offset_x != 0.0
                || self.state.shadow_offset_y != 0.0)
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w == 0.0 || h == 0.0 {
            return;
        }
        if !self.is_transform_invertible() {
            return;
        }
        let (rx, rw) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (ry, rh) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, rw, rh) else {
            return;
        };
        let path = PathBuilder::from_rect(rect);
        let Some(pm) = self.pixmap.as_mut() else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(tiny_skia::Color::TRANSPARENT);
        paint.blend_mode = BlendMode::Clear;
        paint.anti_alias = !is_axis_aligned(self.state.transform);
        pm.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            self.state.transform,
            self.state.clip_mask.as_ref(),
        );
        self.invalidate_snapshot();
    }

    pub fn fill_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w == 0.0 || h == 0.0 {
            return;
        }
        let (rx, rw) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (ry, rh) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, rw, rh) else {
            return;
        };
        let path = PathBuilder::from_rect(rect);
        let style = self.state.fill_style.clone();
        self.render_path_fill(&path, FillRule::Winding, &style, gradients, patterns);
    }

    pub fn stroke_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return;
        }
        if w == 0.0 && h == 0.0 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.close();
        let Some(path) = pb.finish() else { return };
        let style = self.state.stroke_style.clone();
        self.render_path_stroke(&path, &style, gradients, patterns);
    }

    pub fn fill(
        &mut self,
        custom_path: Option<&CanvasPath>,
        fill_rule: FillRule,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        let sk_path = match custom_path {
            Some(p) => p.to_skia_path(),
            None => self.path.to_skia_path(),
        };
        let Some(path) = sk_path else { return };
        let style = self.state.fill_style.clone();
        self.render_path_fill(&path, fill_rule, &style, gradients, patterns);
    }

    pub fn stroke(
        &mut self,
        custom_path: Option<&CanvasPath>,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        let sk_path = match custom_path {
            Some(p) => p.to_skia_path(),
            None => self.path.to_skia_path(),
        };
        let Some(path) = sk_path else { return };
        let style = self.state.stroke_style.clone();
        self.render_path_stroke(&path, &style, gradients, patterns);
    }

    pub fn clip(&mut self, custom_path: Option<&CanvasPath>, fill_rule: FillRule) {
        let Some(ref pm) = self.pixmap else { return };
        let w = pm.width();
        let h = pm.height();
        let sk_path = match custom_path {
            Some(p) => p.to_skia_path(),
            None => self.path.to_skia_path(),
        };
        let Some(path) = sk_path else {
            // Clipping an empty path creates an empty clip region (nothing draws).
            self.state.clip_mask = Mask::new(w, h);
            return;
        };
        if let Some(mask) = self.state.clip_mask.as_mut() {
            mask.intersect_path(&path, fill_rule, true, self.state.transform);
        } else if let Some(mut mask) = Mask::new(w, h) {
            mask.fill_path(&path, fill_rule, true, self.state.transform);
            self.state.clip_mask = Some(mask);
        }
    }

    pub fn is_point_in_path(
        &self,
        custom_path: Option<&CanvasPath>,
        x: f32,
        y: f32,
        fill_rule: FillRule,
    ) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let sk_path = match custom_path {
            Some(p) => p.to_skia_path(),
            None => self.path.to_skia_path(),
        };
        let Some(path) = sk_path else { return false };
        let Some(mut mask) = Mask::new(1, 1) else { return false };
        let ts = self.state.transform.post_translate(-x, -y);
        mask.fill_path(&path, fill_rule, false, ts);
        mask.data()[0] > 0
    }

    pub fn is_point_in_stroke(&self, custom_path: Option<&CanvasPath>, x: f32, y: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let sk_path = match custom_path {
            Some(p) => p.to_skia_path(),
            None => self.path.to_skia_path(),
        };
        let Some(path) = sk_path else { return false };
        let stroke = build_stroke(
            self.state.line_width,
            self.state.line_cap,
            self.state.line_join,
            self.state.miter_limit,
            &self.state.line_dash,
            self.state.line_dash_offset,
        );
        let Some(stroked) = path.stroke(&stroke, 1.0) else {
            return false;
        };
        let Some(mut mask) = Mask::new(1, 1) else { return false };
        let ts = self.state.transform.post_translate(-x, -y);
        mask.fill_path(&stroked, FillRule::Winding, false, ts);
        mask.data()[0] > 0
    }

    fn render_path_fill(
        &mut self,
        path: &Path,
        fill_rule: FillRule,
        style: &PaintStyle,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if self.pixmap.is_none() || self.state.global_alpha <= 0.0 || !self.is_transform_invertible() {
            return;
        }
        if let PaintStyle::Pattern(pid) = style {
            if patterns.get(pid).is_some_and(|p| p.tainted) {
                self.mark_tainted();
            }
        }
        let w = self.width;
        let h = self.height;
        let ctm = self.state.transform;
        let alpha = self.state.global_alpha;
        let comp = self.state.composite_op;
        let has_shadow = self.has_shadow();
        let quality = if self.state.image_smoothing_enabled {
            self.state.image_smoothing_quality
        } else {
            FilterQuality::Nearest
        };

        let draw_into = |target: &mut Pixmap, blend: BlendMode, clip: Option<&Mask>| {
            match style {
                PaintStyle::Color(c) => {
                    let col = apply_alpha(*c, alpha);
                    if col.a == 0 && !comp.is_unbounded() {
                        return;
                    }
                    let mut p = Paint::default();
                    p.set_color(to_skia_color(col));
                    p.blend_mode = blend;
                    p.anti_alias = true;
                    target.fill_path(path, &p, fill_rule, ctm, clip);
                }
                PaintStyle::Gradient(gid) => {
                    let Some(grad) = gradients.get(gid) else { return };
                    if let Some(p) = build_skia_gradient_paint(grad, alpha, blend) {
                        target.fill_path(path, &p, fill_rule, ctm, clip);
                    } else if let Some(grad_pm) = rasterize_custom_gradient(grad, w, h, ctm, alpha) {
                        // Mask custom gradient pixmap to the transformed path.
                        if let Some(mut mask) = Mask::new(w, h) {
                            mask.fill_path(path, fill_rule, true, ctm);
                            if let Some(c) = clip {
                                intersect_masks(&mut mask, c);
                            }
                            let pp = PixmapPaint {
                                opacity: 1.0,
                                blend_mode: blend,
                                quality: FilterQuality::Nearest,
                            };
                            target.draw_pixmap(0, 0, grad_pm.as_ref(), &pp, SkTransform::identity(), Some(&mask));
                        }
                    }
                }
                PaintStyle::Pattern(pid) => {
                    let Some(pat) = patterns.get(pid) else { return };
                    let (p, pat_mask) = build_pattern_paint(pat, alpha, blend, quality, w, h, ctm);
                    match (clip, pat_mask) {
                        (None, None) => target.fill_path(path, &p, fill_rule, ctm, None),
                        (Some(c), None) => target.fill_path(path, &p, fill_rule, ctm, Some(c)),
                        (None, Some(pm)) => target.fill_path(path, &p, fill_rule, ctm, Some(&pm)),
                        (Some(c), Some(mut pm)) => {
                            intersect_masks(&mut pm, c);
                            target.fill_path(path, &p, fill_rule, ctm, Some(&pm));
                        }
                    }
                }
            }
        };

        self.apply_draw(has_shadow, comp, draw_into);
    }

    fn render_path_stroke(
        &mut self,
        path: &Path,
        style: &PaintStyle,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if self.pixmap.is_none() || self.state.global_alpha <= 0.0 || !self.is_transform_invertible() {
            return;
        }
        if let PaintStyle::Pattern(pid) = style {
            if patterns.get(pid).is_some_and(|p| p.tainted) {
                self.mark_tainted();
            }
        }
        let stroke = build_stroke(
            self.state.line_width,
            self.state.line_cap,
            self.state.line_join,
            self.state.miter_limit,
            &self.state.line_dash,
            self.state.line_dash_offset,
        );
        let w = self.width;
        let h = self.height;
        let ctm = self.state.transform;
        let alpha = self.state.global_alpha;
        let comp = self.state.composite_op;
        let has_shadow = self.has_shadow();
        let quality = if self.state.image_smoothing_enabled {
            self.state.image_smoothing_quality
        } else {
            FilterQuality::Nearest
        };

        let draw_into = |target: &mut Pixmap, blend: BlendMode, clip: Option<&Mask>| {
            match style {
                PaintStyle::Color(c) => {
                    let col = apply_alpha(*c, alpha);
                    if col.a == 0 && !comp.is_unbounded() {
                        return;
                    }
                    let mut p = Paint::default();
                    p.set_color(to_skia_color(col));
                    p.blend_mode = blend;
                    p.anti_alias = true;
                    target.stroke_path(path, &p, &stroke, ctm, clip);
                }
                PaintStyle::Gradient(gid) => {
                    let Some(grad) = gradients.get(gid) else { return };
                    if let Some(p) = build_skia_gradient_paint(grad, alpha, blend) {
                        target.stroke_path(path, &p, &stroke, ctm, clip);
                    } else if let Some(stroked) = path.stroke(&stroke, 1.0) {
                        if let Some(grad_pm) = rasterize_custom_gradient(grad, w, h, ctm, alpha) {
                            if let Some(mut mask) = Mask::new(w, h) {
                                mask.fill_path(&stroked, FillRule::Winding, true, ctm);
                                if let Some(c) = clip {
                                    intersect_masks(&mut mask, c);
                                }
                                let pp = PixmapPaint {
                                    opacity: 1.0,
                                    blend_mode: blend,
                                    quality: FilterQuality::Nearest,
                                };
                                target.draw_pixmap(0, 0, grad_pm.as_ref(), &pp, SkTransform::identity(), Some(&mask));
                            }
                        }
                    }
                }
                PaintStyle::Pattern(pid) => {
                    let Some(pat) = patterns.get(pid) else { return };
                    let (p, pat_mask) = build_pattern_paint(pat, alpha, blend, quality, w, h, ctm);
                    match (clip, pat_mask) {
                        (None, None) => target.stroke_path(path, &p, &stroke, ctm, None),
                        (Some(c), None) => target.stroke_path(path, &p, &stroke, ctm, Some(c)),
                        (None, Some(pm)) => target.stroke_path(path, &p, &stroke, ctm, Some(&pm)),
                        (Some(c), Some(mut pm)) => {
                            intersect_masks(&mut pm, c);
                            target.stroke_path(path, &p, &stroke, ctm, Some(&pm));
                        }
                    }
                }
            }
        };

        self.apply_draw(has_shadow, comp, draw_into);
    }

    /// Executes `draw_into` directly on the fast path, or via an offscreen layer when shadows
    /// or unbounded Porter-Duff composite modes are active.
    fn apply_draw<F>(&mut self, has_shadow: bool, comp: CompositeOp, draw_into: F)
    where
        F: FnOnce(&mut Pixmap, BlendMode, Option<&Mask>),
    {
        if !has_shadow && !comp.is_unbounded() {
            let clip = self.state.clip_mask.as_ref();
            let Some(pm) = self.pixmap.as_mut() else { return };
            draw_into(pm, comp.to_skia(), clip);
            self.invalidate_snapshot();
            return;
        }

        let Some(mut src_pm) = Pixmap::new(self.width, self.height) else {
            return;
        };
        draw_into(&mut src_pm, BlendMode::SourceOver, None);

        let blend = comp.to_skia();
        let pp = PixmapPaint {
            opacity: 1.0,
            blend_mode: blend,
            quality: FilterQuality::Nearest,
        };

        if has_shadow {
            let shadow_pm = build_shadow_pixmap(
                &src_pm,
                self.state.shadow_blur,
                self.state.shadow_offset_x,
                self.state.shadow_offset_y,
                self.state.shadow_color,
            );
            if let Some(sh) = shadow_pm {
                if comp.is_unbounded() {
                    // Composite src over shadow into combined layer, then apply unbounded op once.
                    let mut combined = sh;
                    let over = PixmapPaint {
                        opacity: 1.0,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Nearest,
                    };
                    combined.draw_pixmap(0, 0, src_pm.as_ref(), &over, SkTransform::identity(), None);
                    if let Some(pm) = self.pixmap.as_mut() {
                        pm.draw_pixmap(0, 0, combined.as_ref(), &pp, SkTransform::identity(), self.state.clip_mask.as_ref());
                    }
                    self.invalidate_snapshot();
                    return;
                }
                if let Some(pm) = self.pixmap.as_mut() {
                    pm.draw_pixmap(0, 0, sh.as_ref(), &pp, SkTransform::identity(), self.state.clip_mask.as_ref());
                }
            }
        }

        if let Some(pm) = self.pixmap.as_mut() {
            pm.draw_pixmap(0, 0, src_pm.as_ref(), &pp, SkTransform::identity(), self.state.clip_mask.as_ref());
        }
        self.invalidate_snapshot();
    }

    pub fn measure_text(&self, fonts: &Fonts, text: &str) -> CanvasTextMetrics {
        measure_text(
            fonts,
            text,
            &self.state.font_spec,
            self.state.text_align,
            self.state.text_baseline,
            self.state.direction,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_text(
        &mut self,
        fonts: &Fonts,
        text: &str,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if text.is_empty()
            || !x.is_finite()
            || !y.is_finite()
            || self.pixmap.is_none()
            || self.state.global_alpha <= 0.0
            || !self.is_transform_invertible()
        {
            return;
        }
        if let Some(mw) = max_width {
            if !mw.is_finite() || mw <= 0.0 {
                return;
            }
        }

        let rtl = self.state.direction.is_rtl();
        let shaped = fonts.shape(text, &self.state.font_spec, rtl);
        if shaped.glyphs.is_empty() {
            return;
        }

        let scale_x = match max_width {
            Some(mw) if shaped.width > mw && shaped.width > 0.0 => mw / shaped.width,
            _ => 1.0,
        };
        let eff_w = shaped.width * scale_x;
        let origin_x = x + text_align_offset(eff_w, self.state.text_align, rtl);
        let baseline_y = y + text_baseline_offset(&shaped, self.state.font_spec.size, self.state.text_baseline);

        // If fillStyle is a solid color, rasterize glyphs directly with swash for crisp hinting-free
        // rendering & full color emoji support!
        let style = self.state.fill_style.clone();
        if let PaintStyle::Color(c) = style {
            let col = apply_alpha(c, self.state.global_alpha);
            if col.a == 0 && !self.state.composite_op.is_unbounded() {
                return;
            }
            let ctm = self.state.transform;
            let font_size = self.state.font_spec.size;
            let has_shadow = self.has_shadow();
            let comp = self.state.composite_op;
            let draw_glyphs = |target: &mut Pixmap, blend: BlendMode, clip: Option<&Mask>| {
                let ts = if (scale_x - 1.0).abs() > 1e-4 {
                    ctm.pre_translate(origin_x, baseline_y)
                        .pre_scale(scale_x, 1.0)
                        .pre_translate(-origin_x, -baseline_y)
                } else {
                    ctm
                };
                let sx = ts.sx.hypot(ts.ky);
                let sy = ts.kx.hypot(ts.sy);
                let eff_scale = sx.max(sy).clamp(0.1, 64.0);
                let font_px = (font_size * eff_scale).clamp(0.5, 1024.0);
                let axis_ok = is_axis_aligned(ts)
                    && (ts.sx - ts.sy).abs() < 1e-4
                    && blend == BlendMode::SourceOver;

                if axis_ok {
                    let tw = target.width() as i32;
                    let th = target.height() as i32;
                    let dst = target.data_mut();
                    let mask_data = clip.map(|m| m.data());
                    for g in &shaped.glyphs {
                        let gx = origin_x + g.x;
                        let gy = baseline_y + g.y;
                        let dev_x = ts.sx * gx + ts.tx;
                        let dev_y = ts.sy * gy + ts.ty;
                        let px_x = dev_x.floor() as i32;
                        let sub_x = (dev_x - dev_x.floor()).clamp(0.0, 0.9999);
                        let px_y = dev_y.round() as i32;
                        let Some(img) = fonts.glyph(g.font, g.id, font_px, sub_x) else {
                            continue;
                        };
                        blit_glyph_to_pixmap(
                            dst,
                            tw,
                            th,
                            mask_data,
                            &img,
                            px_x + img.left,
                            px_y - img.top,
                            col,
                        );
                    }
                } else {
                    let inv_scale = 1.0 / eff_scale;
                    let pp = PixmapPaint {
                        opacity: 1.0,
                        blend_mode: blend,
                        quality: FilterQuality::Bilinear,
                    };
                    for g in &shaped.glyphs {
                        let Some(img) = fonts.glyph(g.font, g.id, font_px, 0.0) else {
                            continue;
                        };
                        let Some(gpm) = glyph_img_to_pixmap(&img, col) else {
                            continue;
                        };
                        let g_ts = ts
                            .pre_translate(origin_x + g.x, baseline_y + g.y)
                            .pre_scale(inv_scale, inv_scale)
                            .pre_translate(img.left as f32, -(img.top as f32));
                        target.draw_pixmap(0, 0, gpm.as_ref(), &pp, g_ts, clip);
                    }
                }
            };
            self.apply_draw(has_shadow, comp, draw_glyphs);
            return;
        }

        // Gradient or pattern fillText: build vector glyph path and fill with the active style!
        if let Some(path) = shaped_text_path(fonts, &shaped, self.state.font_spec.size, origin_x, baseline_y, scale_x) {
            self.render_path_fill(&path, FillRule::Winding, &style, gradients, patterns);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_text(
        &mut self,
        fonts: &Fonts,
        text: &str,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        gradients: &HashMap<u32, GradientDef>,
        patterns: &HashMap<u32, PatternDef>,
    ) {
        if text.is_empty()
            || !x.is_finite()
            || !y.is_finite()
            || self.pixmap.is_none()
            || self.state.global_alpha <= 0.0
            || !self.is_transform_invertible()
        {
            return;
        }
        if let Some(mw) = max_width {
            if !mw.is_finite() || mw <= 0.0 {
                return;
            }
        }
        let rtl = self.state.direction.is_rtl();
        let shaped = fonts.shape(text, &self.state.font_spec, rtl);
        if shaped.glyphs.is_empty() {
            return;
        }
        let scale_x = match max_width {
            Some(mw) if shaped.width > mw && shaped.width > 0.0 => mw / shaped.width,
            _ => 1.0,
        };
        let eff_w = shaped.width * scale_x;
        let origin_x = x + text_align_offset(eff_w, self.state.text_align, rtl);
        let baseline_y = y + text_baseline_offset(&shaped, self.state.font_spec.size, self.state.text_baseline);

        let style = self.state.stroke_style.clone();
        if let Some(path) = shaped_text_path(fonts, &shaped, self.state.font_spec.size, origin_x, baseline_y, scale_x) {
            self.render_path_stroke(&path, &style, gradients, patterns);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_image_pixmap(
        &mut self,
        src: &Pixmap,
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        dx: f32,
        dy: f32,
        dw: f32,
        dh: f32,
        tainted: bool,
    ) {
        if tainted {
            self.mark_tainted();
        }
        if self.pixmap.is_none() || self.state.global_alpha <= 0.0 || !self.is_transform_invertible() {
            return;
        }
        if !sx.is_finite()
            || !sy.is_finite()
            || !sw.is_finite()
            || !sh.is_finite()
            || !dx.is_finite()
            || !dy.is_finite()
            || !dw.is_finite()
            || !dh.is_finite()
            || sw == 0.0
            || sh == 0.0
            || dw == 0.0
            || dh == 0.0
        {
            return;
        }

        let iw = src.width() as f32;
        let ih = src.height() as f32;
        if iw <= 0.0 || ih <= 0.0 {
            return;
        }

        // Normalize negative source/dest extents per HTML Canvas 2D spec.
        let (mut sx0, mut sy0, mut sx1, mut sy1) = (sx, sy, sx + sw, sy + sh);
        let (mut dx0, mut dy0, mut dx1, mut dy1) = (dx, dy, dx + dw, dy + dh);
        if sx0 > sx1 {
            std::mem::swap(&mut sx0, &mut sx1);
            std::mem::swap(&mut dx0, &mut dx1);
        }
        if sy0 > sy1 {
            std::mem::swap(&mut sy0, &mut sy1);
            std::mem::swap(&mut dy0, &mut dy1);
        }

        // Clip source rectangle to [0, iw] x [0, ih] and adjust destination rectangle proportionally.
        let src_w = sx1 - sx0;
        let src_h = sy1 - sy0;
        if src_w <= 0.0 || src_h <= 0.0 {
            return;
        }
        let c_sx0 = sx0.clamp(0.0, iw);
        let c_sy0 = sy0.clamp(0.0, ih);
        let c_sx1 = sx1.clamp(0.0, iw);
        let c_sy1 = sy1.clamp(0.0, ih);
        if c_sx1 <= c_sx0 || c_sy1 <= c_sy0 {
            return;
        }

        let f_x0 = (c_sx0 - sx0) / src_w;
        let f_x1 = (c_sx1 - sx0) / src_w;
        let f_y0 = (c_sy0 - sy0) / src_h;
        let f_y1 = (c_sy1 - sy0) / src_h;
        let c_dx0 = dx0 + (dx1 - dx0) * f_x0;
        let c_dx1 = dx0 + (dx1 - dx0) * f_x1;
        let c_dy0 = dy0 + (dy1 - dy0) * f_y0;
        let c_dy1 = dy0 + (dy1 - dy0) * f_y1;

        let dest_min_x = c_dx0.min(c_dx1);
        let dest_min_y = c_dy0.min(c_dy1);
        let dest_w = (c_dx1 - c_dx0).abs();
        let dest_h = (c_dy1 - c_dy0).abs();
        let Some(rect) = tiny_skia::Rect::from_xywh(dest_min_x, dest_min_y, dest_w, dest_h) else {
            return;
        };
        let path = PathBuilder::from_rect(rect);

        let scale_x = (c_dx1 - c_dx0) / (c_sx1 - c_sx0);
        let scale_y = (c_dy1 - c_dy0) / (c_sy1 - c_sy0);
        let tx = c_dx0 - c_sx0 * scale_x;
        let ty = c_dy0 - c_sy0 * scale_y;
        let pat_ts = SkTransform::from_row(scale_x, 0.0, 0.0, scale_y, tx, ty);

        let ctm = self.state.transform;
        let alpha = self.state.global_alpha.clamp(0.0, 1.0);
        let quality = if self.state.image_smoothing_enabled {
            self.state.image_smoothing_quality
        } else {
            FilterQuality::Nearest
        };
        let has_shadow = self.has_shadow();
        let comp = self.state.composite_op;

        let draw_into = |target: &mut Pixmap, blend: BlendMode, clip: Option<&Mask>| {
            let paint = Paint {
                shader: Pattern::new(src.as_ref(), SpreadMode::Pad, quality, alpha, pat_ts),
                blend_mode: blend,
                anti_alias: !is_axis_aligned(ctm),
                ..Default::default()
            };
            target.fill_path(&path, &paint, FillRule::Winding, ctm, clip);
        };
        self.apply_draw(has_shadow, comp, draw_into);
    }

    pub fn get_image_data(&self, sx: i32, sy: i32, sw: i32, sh: i32) -> Result<(u32, u32, Vec<u8>)> {
        if !self.origin_clean {
            return Err(Error::new(
                ErrorKind::Blocked,
                "SecurityError: The canvas has been tainted by cross-origin data.",
            ));
        }
        if sw == 0 || sh == 0 {
            return Err(Error::new(
                ErrorKind::Script,
                "IndexSizeError: The source width or height is 0.",
            ));
        }
        let (x0, w) = if sw < 0 {
            (sx.saturating_add(sw), sw.unsigned_abs())
        } else {
            (sx, sw as u32)
        };
        let (y0, h) = if sh < 0 {
            (sy.saturating_add(sh), sh.unsigned_abs())
        } else {
            (sy, sh as u32)
        };
        if (w as u64).saturating_mul(h as u64) > MAX_CANVAS_PIXELS {
            return Err(Error::new(
                ErrorKind::Memory,
                "RangeError: getImageData region exceeds canvas pixel limit",
            ));
        }
        let byte_len = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::new(ErrorKind::Memory, "getImageData overflow"))?;
        let mut out = vec![0u8; byte_len];
        let Some(ref pm) = self.pixmap else {
            return Ok((w, h, out));
        };
        let pw = pm.width() as i32;
        let ph = pm.height() as i32;
        let src = pm.data();

        for row in 0..h as i32 {
            let cy = y0.saturating_add(row);
            if cy < 0 || cy >= ph {
                continue;
            }
            for col in 0..w as i32 {
                let cx = x0.saturating_add(col);
                if cx < 0 || cx >= pw {
                    continue;
                }
                let soff = ((cy as usize) * (pw as usize) + (cx as usize)) * 4;
                let doff = ((row as usize) * (w as usize) + (col as usize)) * 4;
                let a = src[soff + 3];
                if a == 0 {
                    continue;
                } else if a == 255 {
                    out[doff] = src[soff];
                    out[doff + 1] = src[soff + 1];
                    out[doff + 2] = src[soff + 2];
                    out[doff + 3] = 255;
                } else {
                    let a32 = a as u32;
                    let half = a32 / 2;
                    out[doff] = ((src[soff] as u32 * 255 + half) / a32).min(255) as u8;
                    out[doff + 1] = ((src[soff + 1] as u32 * 255 + half) / a32).min(255) as u8;
                    out[doff + 2] = ((src[soff + 2] as u32 * 255 + half) / a32).min(255) as u8;
                    out[doff + 3] = a;
                }
            }
        }
        Ok((w, h, out))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn put_image_data(
        &mut self,
        rgba: &[u8],
        img_w: u32,
        img_h: u32,
        dx: i32,
        dy: i32,
        dirty_x: i32,
        dirty_y: i32,
        dirty_w: i32,
        dirty_h: i32,
    ) {
        let Some(pm) = self.pixmap.as_mut() else {
            return;
        };
        let expected = (img_w as usize).saturating_mul(img_h as usize).saturating_mul(4);
        if rgba.len() < expected || img_w == 0 || img_h == 0 {
            return;
        }
        let (mut sx0, mut sw) = (dirty_x, dirty_w);
        let (mut sy0, mut sh) = (dirty_y, dirty_h);
        if sw < 0 {
            sx0 = sx0.saturating_add(sw);
            sw = sw.saturating_neg();
        }
        if sh < 0 {
            sy0 = sy0.saturating_add(sh);
            sh = sh.saturating_neg();
        }
        let sx1 = sx0.saturating_add(sw).min(img_w as i32);
        let sy1 = sy0.saturating_add(sh).min(img_h as i32);
        sx0 = sx0.max(0);
        sy0 = sy0.max(0);
        if sx1 <= sx0 || sy1 <= sy0 {
            return;
        }

        let pw = pm.width() as i32;
        let ph = pm.height() as i32;
        let dst = pm.data_mut();
        for sy in sy0..sy1 {
            let cy = dy.saturating_add(sy);
            if cy < 0 || cy >= ph {
                continue;
            }
            for sx in sx0..sx1 {
                let cx = dx.saturating_add(sx);
                if cx < 0 || cx >= pw {
                    continue;
                }
                let soff = ((sy as usize) * (img_w as usize) + (sx as usize)) * 4;
                let doff = ((cy as usize) * (pw as usize) + (cx as usize)) * 4;
                let a = rgba[soff + 3];
                if a == 0 {
                    dst[doff] = 0;
                    dst[doff + 1] = 0;
                    dst[doff + 2] = 0;
                    dst[doff + 3] = 0;
                } else if a == 255 {
                    dst[doff] = rgba[soff];
                    dst[doff + 1] = rgba[soff + 1];
                    dst[doff + 2] = rgba[soff + 2];
                    dst[doff + 3] = 255;
                } else {
                    let a32 = a as u32;
                    dst[doff] = ((rgba[soff] as u32 * a32 + 127) / 255) as u8;
                    dst[doff + 1] = ((rgba[soff + 1] as u32 * a32 + 127) / 255) as u8;
                    dst[doff + 2] = ((rgba[soff + 2] as u32 * a32 + 127) / 255) as u8;
                    dst[doff + 3] = a;
                }
            }
        }
        self.invalidate_snapshot();
    }

    /// Encodes canvas pixels as PNG or JPEG (`image/jpeg`), returning `(actual_mime, bytes)`.
    pub fn encode(&self, mime: &str, quality: Option<f32>) -> Result<(&'static str, Vec<u8>)> {
        if !self.origin_clean {
            return Err(Error::new(
                ErrorKind::Blocked,
                "SecurityError: Tainted canvases may not be exported.",
            ));
        }
        let Some(ref pm) = self.pixmap else {
            return Ok(("image/png", Vec::new()));
        };
        let w = pm.width();
        let h = pm.height();
        if w == 0 || h == 0 {
            return Ok(("image/png", Vec::new()));
        }
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        unpremultiply_pixmap_into(pm, &mut rgba, 0);
        let bmp = Bitmap {
            width: w,
            height: h,
            rgba,
        };
        let low = mime.trim().to_ascii_lowercase();
        if low == "image/jpeg" {
            let q = quality
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                .map(|v| (v * 100.0).round().clamp(1.0, 100.0) as u8)
                .unwrap_or(92);
            Ok(("image/jpeg", anvil_image::encode_jpeg(&bmp, q)?))
        } else {
            Ok(("image/png", anvil_image::encode_png(&bmp)?))
        }
    }
}

fn intersect_masks(target: &mut Mask, other: &Mask) {
    let dst = target.data_mut();
    let src = other.data();
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        *d = ((*d as u32 * s as u32 + 127) / 255) as u8;
    }
}

fn build_shadow_pixmap(
    src_pm: &Pixmap,
    blur: f32,
    off_x: f32,
    off_y: f32,
    color: Color,
) -> Option<Pixmap> {
    if color.a == 0 {
        return None;
    }
    let w = src_pm.width() as usize;
    let h = src_pm.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let mut alpha: Vec<u8> = src_pm
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[3])
        .collect();
    if alpha.iter().all(|&a| a == 0) {
        return None;
    }
    let sigma = (blur.max(0.0) * 0.5).min(MAX_SIGMA_PX);
    if sigma > 0.25 {
        gaussian_blur_alpha(&mut alpha, w, h, sigma);
    }

    let dx = off_x.round() as i32;
    let dy = off_y.round() as i32;
    let mut out = Pixmap::new(w as u32, h as u32)?;
    let dst = out.data_mut();
    let sr = color.r as u32;
    let sg = color.g as u32;
    let sb = color.b as u32;
    let sa = color.a as u32;

    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        let srow = sy as usize * w;
        let drow = y as usize * w;
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx < 0 || sx >= w as i32 {
                continue;
            }
            let cov = alpha[srow + sx as usize] as u32;
            if cov == 0 {
                continue;
            }
            let a = (sa * cov + 127) / 255;
            if a == 0 {
                continue;
            }
            let off = (drow + x as usize) * 4;
            dst[off] = ((sr * a + 127) / 255) as u8;
            dst[off + 1] = ((sg * a + 127) / 255) as u8;
            dst[off + 2] = ((sb * a + 127) / 255) as u8;
            dst[off + 3] = a as u8;
        }
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn blit_glyph_to_pixmap(
    dst: &mut [u8],
    tw: i32,
    th: i32,
    mask_data: Option<&[u8]>,
    img: &anvil_text::GlyphImage,
    dst_x: i32,
    dst_y: i32,
    color: Color,
) {
    if img.width == 0 || img.height == 0 {
        return;
    }
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + img.width as i32).min(tw);
    let y1 = (dst_y + img.height as i32).min(th);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let gw = img.width as usize;
    let dw = tw as usize;
    if img.color {
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let soff = (sy * gw + sx) * 4;
                if soff + 3 >= img.data.len() {
                    continue;
                }
                let mut sa = (img.data[soff + 3] as u32 * color.a as u32 + 127) / 255;
                let pix_idx = py as usize * dw + px as usize;
                if let Some(md) = mask_data {
                    sa = (sa * md[pix_idx] as u32 + 127) / 255;
                }
                if sa == 0 {
                    continue;
                }
                let pr = (img.data[soff] as u32 * sa + 127) / 255;
                let pg = (img.data[soff + 1] as u32 * sa + 127) / 255;
                let pb = (img.data[soff + 2] as u32 * sa + 127) / 255;
                blend_over(dst, pix_idx * 4, pr, pg, pb, sa);
            }
        }
    } else {
        let sr = color.r as u32;
        let sg = color.g as u32;
        let sb = color.b as u32;
        let base_a = color.a as u32;
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let idx = sy * gw + sx;
                if idx >= img.data.len() {
                    continue;
                }
                let mut cov = img.data[idx] as u32;
                if cov == 0 {
                    continue;
                }
                let pix_idx = py as usize * dw + px as usize;
                if let Some(md) = mask_data {
                    cov = (cov * md[pix_idx] as u32 + 127) / 255;
                }
                let sa = (base_a * cov + 127) / 255;
                if sa == 0 {
                    continue;
                }
                let pr = (sr * sa + 127) / 255;
                let pg = (sg * sa + 127) / 255;
                let pb = (sb * sa + 127) / 255;
                blend_over(dst, pix_idx * 4, pr, pg, pb, sa);
            }
        }
    }
}

fn glyph_img_to_pixmap(img: &anvil_text::GlyphImage, color: Color) -> Option<Pixmap> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let mut pm = Pixmap::new(img.width, img.height)?;
    let dst = pm.data_mut();
    let pixels = (img.width as usize) * (img.height as usize);
    if img.color {
        if img.data.len() < pixels * 4 {
            return None;
        }
        for (s, d) in img.data[..pixels * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = (s[3] as u32 * color.a as u32 + 127) / 255;
            d[0] = ((s[0] as u32 * a + 127) / 255) as u8;
            d[1] = ((s[1] as u32 * a + 127) / 255) as u8;
            d[2] = ((s[2] as u32 * a + 127) / 255) as u8;
            d[3] = a as u8;
        }
    } else {
        if img.data.len() < pixels {
            return None;
        }
        let (sr, sg, sb, sa) = (color.r as u32, color.g as u32, color.b as u32, color.a as u32);
        for (&cov, d) in img.data[..pixels]
            .iter()
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = (sa * cov as u32 + 127) / 255;
            d[0] = ((sr * a + 127) / 255) as u8;
            d[1] = ((sg * a + 127) / 255) as u8;
            d[2] = ((sb * a + 127) / 255) as u8;
            d[3] = a as u8;
        }
    }
    Some(pm)
}

#[inline]
fn blend_over(dst: &mut [u8], off: usize, pr: u32, pg: u32, pb: u32, sa: u32) {
    if sa == 255 {
        dst[off] = pr as u8;
        dst[off + 1] = pg as u8;
        dst[off + 2] = pb as u8;
        dst[off + 3] = 255;
    } else {
        let inv = 255 - sa;
        dst[off] = (pr + (dst[off] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 1] = (pg + (dst[off + 1] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 2] = (pb + (dst[off + 2] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 3] = (sa + (dst[off + 3] as u32 * inv + 127) / 255).min(255) as u8;
    }
}
