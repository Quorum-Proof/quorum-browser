//! Canvas 2D paint styles (colors, linear/radial/conic gradients, patterns),
//! composite operations, line styles, and shadow helpers.

use crate::geometry::to_skia_color;
use anvil_types::Color;
use std::sync::Arc;
use tiny_skia::{
    BlendMode, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint,
    Path, PathBuilder, Pattern, Pixmap, Point as SkPoint, RadialGradient, SpreadMode, Stroke,
    StrokeDash, Transform as SkTransform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

impl RepeatMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "" | "repeat" => Some(Self::Repeat),
            "repeat-x" => Some(Self::RepeatX),
            "repeat-y" => Some(Self::RepeatY),
            "no-repeat" => Some(Self::NoRepeat),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum GradientKind {
    Linear {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Radial {
        x0: f32,
        y0: f32,
        r0: f32,
        x1: f32,
        y1: f32,
        r1: f32,
    },
    Conic {
        start_angle: f32,
        x: f32,
        y: f32,
    },
}

#[derive(Debug, Clone)]
pub struct GradientDef {
    pub kind: GradientKind,
    pub stops: Vec<(f32, Color)>,
}

impl GradientDef {
    pub fn add_stop(&mut self, offset: f32, color: Color) {
        if self.stops.len() >= 1024 {
            return;
        }
        self.stops.push((offset.clamp(0.0, 1.0), color));
    }

    pub fn sorted_stops(&self) -> Vec<(f32, Color)> {
        let mut s = self.stops.clone();
        // Stable sort preserves insertion order for identical offsets (per Canvas 2D spec).
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        s
    }
}

#[derive(Clone)]
pub struct PatternDef {
    pub pixmap: Arc<Pixmap>,
    pub repeat: RepeatMode,
    pub transform: SkTransform,
    pub tainted: bool,
}

#[derive(Clone)]
pub enum PaintStyle {
    Color(Color),
    Gradient(u32),
    Pattern(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositeOp {
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl CompositeOp {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "source-over" => Self::SourceOver,
            "source-in" => Self::SourceIn,
            "source-out" => Self::SourceOut,
            "source-atop" => Self::SourceAtop,
            "destination-over" => Self::DestinationOver,
            "destination-in" => Self::DestinationIn,
            "destination-out" => Self::DestinationOut,
            "destination-atop" => Self::DestinationAtop,
            "lighter" => Self::Lighter,
            "copy" => Self::Copy,
            "xor" => Self::Xor,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            "overlay" => Self::Overlay,
            "darken" => Self::Darken,
            "lighten" => Self::Lighten,
            "color-dodge" => Self::ColorDodge,
            "color-burn" => Self::ColorBurn,
            "hard-light" => Self::HardLight,
            "soft-light" => Self::SoftLight,
            "difference" => Self::Difference,
            "exclusion" => Self::Exclusion,
            "hue" => Self::Hue,
            "saturation" => Self::Saturation,
            "color" => Self::Color,
            "luminosity" => Self::Luminosity,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceOver => "source-over",
            Self::SourceIn => "source-in",
            Self::SourceOut => "source-out",
            Self::SourceAtop => "source-atop",
            Self::DestinationOver => "destination-over",
            Self::DestinationIn => "destination-in",
            Self::DestinationOut => "destination-out",
            Self::DestinationAtop => "destination-atop",
            Self::Lighter => "lighter",
            Self::Copy => "copy",
            Self::Xor => "xor",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::HardLight => "hard-light",
            Self::SoftLight => "soft-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }

    pub fn to_skia(self) -> BlendMode {
        match self {
            Self::SourceOver => BlendMode::SourceOver,
            Self::SourceIn => BlendMode::SourceIn,
            Self::SourceOut => BlendMode::SourceOut,
            Self::SourceAtop => BlendMode::SourceAtop,
            Self::DestinationOver => BlendMode::DestinationOver,
            Self::DestinationIn => BlendMode::DestinationIn,
            Self::DestinationOut => BlendMode::DestinationOut,
            Self::DestinationAtop => BlendMode::DestinationAtop,
            Self::Lighter => BlendMode::Plus,
            Self::Copy => BlendMode::Source,
            Self::Xor => BlendMode::Xor,
            Self::Multiply => BlendMode::Multiply,
            Self::Screen => BlendMode::Screen,
            Self::Overlay => BlendMode::Overlay,
            Self::Darken => BlendMode::Darken,
            Self::Lighten => BlendMode::Lighten,
            Self::ColorDodge => BlendMode::ColorDodge,
            Self::ColorBurn => BlendMode::ColorBurn,
            Self::HardLight => BlendMode::HardLight,
            Self::SoftLight => BlendMode::SoftLight,
            Self::Difference => BlendMode::Difference,
            Self::Exclusion => BlendMode::Exclusion,
            Self::Hue => BlendMode::Hue,
            Self::Saturation => BlendMode::Saturation,
            Self::Color => BlendMode::Color,
            Self::Luminosity => BlendMode::Luminosity,
        }
    }

    /// True for Porter-Duff modes where transparent source pixels affect the whole clipped canvas.
    pub fn is_unbounded(self) -> bool {
        matches!(
            self,
            Self::Copy
                | Self::SourceIn
                | Self::SourceOut
                | Self::DestinationIn
                | Self::DestinationAtop
        )
    }
}

pub fn build_stroke(
    width: f32,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dash: &[f32],
    dash_offset: f32,
) -> Stroke {
    let mut stroke = Stroke {
        width,
        line_cap: cap,
        line_join: join,
        miter_limit,
        dash: None,
    };
    if !dash.is_empty() && dash.iter().any(|&v| v > 0.0) {
        let intervals: Vec<f32> = if dash.len() % 2 == 1 {
            dash.iter().chain(dash.iter()).copied().collect()
        } else {
            dash.to_vec()
        };
        stroke.dash = StrokeDash::new(intervals, dash_offset);
    }
    stroke
}

/// Resolved paint plus optional extra clip mask (for non-repeating patterns) or temporary shader pixmap.
pub struct ResolvedPaint<'a> {
    pub paint: Paint<'a>,
    pub extra_clip: Option<Path>,
}

/// Evaluates a stop list at `t in [0, 1]` (clamped) returning premultiplied-ready RGBA color.
pub fn sample_stops(stops: &[(f32, Color)], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    if t <= stops[0].0 {
        return stops[0].1;
    }
    let last = stops.len() - 1;
    if t >= stops[last].0 {
        return stops[last].1;
    }
    for i in 0..last {
        let (t0, c0) = stops[i];
        let (t1, c1) = stops[i + 1];
        if t >= t0 && t <= t1 {
            let span = t1 - t0;
            if span <= 1e-6 {
                return c1;
            }
            let u = ((t - t0) / span).clamp(0.0, 1.0);
            // Interpolate in premultiplied sRGB (matches Skia / Chrome).
            let a0 = c0.a as f32 / 255.0;
            let a1 = c1.a as f32 / 255.0;
            let a = a0 + (a1 - a0) * u;
            if a <= 1e-6 {
                return Color::TRANSPARENT;
            }
            let r = (c0.r as f32 * a0 + (c1.r as f32 * a1 - c0.r as f32 * a0) * u) / a;
            let g = (c0.g as f32 * a0 + (c1.g as f32 * a1 - c0.g as f32 * a0) * u) / a;
            let b = (c0.b as f32 * a0 + (c1.b as f32 * a1 - c0.b as f32 * a0) * u) / a;
            return Color {
                r: r.round().clamp(0.0, 255.0) as u8,
                g: g.round().clamp(0.0, 255.0) as u8,
                b: b.round().clamp(0.0, 255.0) as u8,
                a: (a * 255.0).round().clamp(0.0, 255.0) as u8,
            };
        }
    }
    stops[last].1
}

/// Applies `global_alpha` to a Color.
#[inline]
pub fn apply_alpha(c: Color, alpha: f32) -> Color {
    let a = ((c.a as f32) * alpha.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    Color { a, ..c }
}

/// Builds a `tiny_skia::Paint` for a color, linear gradient, concentric/zero-r0 radial gradient,
/// or returns `None` when a custom pixel shader (`rasterize_custom_gradient`) is needed.
pub fn build_skia_gradient_paint<'a>(
    grad: &GradientDef,
    global_alpha: f32,
    blend_mode: BlendMode,
) -> Option<Paint<'a>> {
    let sorted = grad.sorted_stops();
    if sorted.is_empty() {
        let mut p = Paint::default();
        p.set_color(to_skia_color(Color::TRANSPARENT));
        p.blend_mode = blend_mode;
        p.anti_alias = true;
        return Some(p);
    }

    let make_stops = |list: &[(f32, Color)]| -> Vec<GradientStop> {
        list.iter()
            .map(|&(pos, col)| GradientStop::new(pos, to_skia_color(apply_alpha(col, global_alpha))))
            .collect()
    };

    match grad.kind {
        GradientKind::Linear { x0, y0, x1, y1 } => {
            if (x1 - x0).hypot(y1 - y0) < 1e-6 {
                let mut p = Paint::default();
                p.set_color(to_skia_color(Color::TRANSPARENT));
                p.blend_mode = blend_mode;
                p.anti_alias = true;
                return Some(p);
            }
            let shader = LinearGradient::new(
                SkPoint::from_xy(x0, y0),
                SkPoint::from_xy(x1, y1),
                make_stops(&sorted),
                SpreadMode::Pad,
                SkTransform::identity(),
            )?;
            Some(Paint {
                shader,
                blend_mode,
                anti_alias: true,
                ..Default::default()
            })
        }
        GradientKind::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
        } => {
            if let Some(shader) = RadialGradient::new(
                SkPoint::from_xy(x0, y0),
                r0,
                SkPoint::from_xy(x1, y1),
                r1,
                make_stops(&sorted),
                SpreadMode::Pad,
                SkTransform::identity(),
            ) {
                return Some(Paint {
                    shader,
                    blend_mode,
                    anti_alias: true,
                    ..Default::default()
                });
            }
            None
        }
        GradientKind::Conic { .. } => None,
    }
}

/// Evaluates general two-circle radial gradients and conic gradients directly in canvas device space.
pub fn rasterize_custom_gradient(
    grad: &GradientDef,
    width: u32,
    height: u32,
    ctm: SkTransform,
    global_alpha: f32,
) -> Option<Pixmap> {
    let inv = ctm.invert()?;
    let sorted = grad.sorted_stops();
    let mut pm = Pixmap::new(width, height)?;
    if sorted.is_empty() {
        return Some(pm);
    }

    let data = pm.data_mut();
    let w = width as usize;
    let h = height as usize;

    match grad.kind {
        GradientKind::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
        } => {
            let dx = x1 - x0;
            let dy = y1 - y0;
            let dr = r1 - r0;
            if dx.abs() < 1e-6 && dy.abs() < 1e-6 && dr.abs() < 1e-6 {
                return Some(pm);
            }
            let a = dx * dx + dy * dy - dr * dr;
            for py in 0..h {
                let y = py as f32 + 0.5;
                for px in 0..w {
                    let x = px as f32 + 0.5;
                    let ux = inv.sx * x + inv.kx * y + inv.tx;
                    let uy = inv.ky * x + inv.sy * y + inv.ty;
                    let px0 = ux - x0;
                    let py0 = uy - y0;
                    let b = -2.0 * (px0 * dx + py0 * dy + r0 * dr);
                    let c = px0 * px0 + py0 * py0 - r0 * r0;
                    let t_opt = if a.abs() < 1e-7 {
                        if b.abs() < 1e-7 {
                            None
                        } else {
                            let t = -c / b;
                            (r0 + t * dr >= 0.0).then_some(t)
                        }
                    } else {
                        let disc = b * b - 4.0 * a * c;
                        if disc < 0.0 {
                            None
                        } else {
                            let sq = disc.sqrt();
                            let t_hi = (-b + sq) / (2.0 * a);
                            let t_lo = (-b - sq) / (2.0 * a);
                            let (first, second) = if t_hi >= t_lo { (t_hi, t_lo) } else { (t_lo, t_hi) };
                            if r0 + first * dr >= 0.0 {
                                Some(first)
                            } else if r0 + second * dr >= 0.0 {
                                Some(second)
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(t) = t_opt {
                        let col = apply_alpha(sample_stops(&sorted, t), global_alpha);
                        write_premul(data, (py * w + px) * 4, col);
                    }
                }
            }
        }
        GradientKind::Conic { start_angle, x: gx, y: gy } => {
            let tau = std::f32::consts::TAU;
            for py in 0..h {
                let y = py as f32 + 0.5;
                for px in 0..w {
                    let x = px as f32 + 0.5;
                    let ux = inv.sx * x + inv.kx * y + inv.tx;
                    let uy = inv.ky * x + inv.sy * y + inv.ty;
                    let angle = (uy - gy).atan2(ux - gx);
                    let t = (angle - start_angle).rem_euclid(tau) / tau;
                    let col = apply_alpha(sample_stops(&sorted, t), global_alpha);
                    write_premul(data, (py * w + px) * 4, col);
                }
            }
        }
        GradientKind::Linear { .. } => return None,
    }
    Some(pm)
}

#[inline]
fn write_premul(data: &mut [u8], off: usize, col: Color) {
    let a = col.a as u32;
    data[off] = ((col.r as u32 * a + 127) / 255) as u8;
    data[off + 1] = ((col.g as u32 * a + 127) / 255) as u8;
    data[off + 2] = ((col.b as u32 * a + 127) / 255) as u8;
    data[off + 3] = col.a;
}

/// Builds a pattern `Paint` and optional repeat-clipping `Mask` for `no-repeat`, `repeat-x`, `repeat-y`.
pub fn build_pattern_paint<'a>(
    pat: &'a PatternDef,
    global_alpha: f32,
    blend_mode: BlendMode,
    quality: FilterQuality,
    canvas_w: u32,
    canvas_h: u32,
    ctm: SkTransform,
) -> (Paint<'a>, Option<Mask>) {
    let spread = match pat.repeat {
        RepeatMode::Repeat | RepeatMode::RepeatX | RepeatMode::RepeatY => SpreadMode::Repeat,
        RepeatMode::NoRepeat => SpreadMode::Pad,
    };
    let paint = Paint {
        shader: Pattern::new(
            (*pat.pixmap).as_ref(),
            spread,
            quality,
            global_alpha.clamp(0.0, 1.0),
            pat.transform,
        ),
        blend_mode,
        anti_alias: true,
        ..Default::default()
    };

    let pw = pat.pixmap.width() as f32;
    let ph = pat.pixmap.height() as f32;
    let strip = match pat.repeat {
        RepeatMode::Repeat => return (paint, None),
        RepeatMode::NoRepeat => tiny_skia::Rect::from_xywh(0.0, 0.0, pw, ph),
        RepeatMode::RepeatX => tiny_skia::Rect::from_xywh(-1e6, 0.0, 2e6, ph),
        RepeatMode::RepeatY => tiny_skia::Rect::from_xywh(0.0, -1e6, pw, 2e6),
    };
    let mask = strip.and_then(|r| {
        let path = PathBuilder::from_rect(r);
        let mut m = Mask::new(canvas_w, canvas_h)?;
        let ts = ctm.pre_concat(pat.transform);
        m.fill_path(&path, tiny_skia::FillRule::Winding, true, ts);
        Some(m)
    });
    (paint, mask)
}
