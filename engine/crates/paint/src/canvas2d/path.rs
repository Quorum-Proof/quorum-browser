//! Canvas 2D path builder (`CanvasPath`) and SVG `d` parser for `Path2D`.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use tiny_skia::{Path, PathBuilder, Transform as SkTransform};

const MAX_PATH_VERBS: usize = 200_000;
const KAPPA: f64 = 0.552_284_749_830_793_6;

#[derive(Debug, Clone, Copy)]
pub enum PathVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, Clone, Default)]
pub struct CanvasPath {
    verbs: Vec<PathVerb>,
    subpath_start: Option<(f64, f64)>,
    current: Option<(f64, f64)>,
}

impl CanvasPath {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_svg_d(d: &str) -> Self {
        let mut p = Self::new();
        parse_svg_path(d, &mut p);
        p
    }

    pub fn clear(&mut self) {
        self.verbs.clear();
        self.subpath_start = None;
        self.current = None;
    }

    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    fn push(&mut self, v: PathVerb) {
        if self.verbs.len() < MAX_PATH_VERBS {
            self.verbs.push(v);
        }
    }

    pub fn move_to(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.push(PathVerb::MoveTo(x as f32, y as f32));
        self.subpath_start = Some((x, y));
        self.current = Some((x, y));
    }

    pub fn line_to(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.current.is_none() {
            self.move_to(x, y);
            return;
        }
        self.push(PathVerb::LineTo(x as f32, y as f32));
        self.current = Some((x, y));
    }

    pub fn close_path(&mut self) {
        if let Some((sx, sy)) = self.subpath_start {
            self.push(PathVerb::Close);
            self.push(PathVerb::MoveTo(sx as f32, sy as f32));
            self.current = Some((sx, sy));
        }
    }

    pub fn quadratic_curve_to(&mut self, cpx: f64, cpy: f64, x: f64, y: f64) {
        if !cpx.is_finite() || !cpy.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.current.is_none() {
            self.move_to(cpx, cpy);
        }
        self.push(PathVerb::QuadTo(cpx as f32, cpy as f32, x as f32, y as f32));
        self.current = Some((x, y));
    }

    pub fn bezier_curve_to(
        &mut self,
        cp1x: f64,
        cp1y: f64,
        cp2x: f64,
        cp2y: f64,
        x: f64,
        y: f64,
    ) {
        if !cp1x.is_finite()
            || !cp1y.is_finite()
            || !cp2x.is_finite()
            || !cp2y.is_finite()
            || !x.is_finite()
            || !y.is_finite()
        {
            return;
        }
        if self.current.is_none() {
            self.move_to(cp1x, cp1y);
        }
        self.push(PathVerb::CubicTo(
            cp1x as f32,
            cp1y as f32,
            cp2x as f32,
            cp2y as f32,
            x as f32,
            y as f32,
        ));
        self.current = Some((x, y));
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return;
        }
        self.move_to(x, y);
        self.line_to(x + w, y);
        self.line_to(x + w, y + h);
        self.line_to(x, y + h);
        self.close_path();
    }

    /// HTML Canvas 2D `roundRect(x, y, w, h, radii)` where `radii` has 4 `(rx, ry)` corners
    /// in order `[upper_left, upper_right, lower_right, lower_left]`.
    pub fn round_rect(&mut self, x: f64, y: f64, w: f64, h: f64, mut radii: [(f64, f64); 4]) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return;
        }
        for (rx, ry) in &mut radii {
            if !rx.is_finite() || !ry.is_finite() || *rx < 0.0 || *ry < 0.0 {
                return;
            }
        }
        // Negative width/height flips corner order per spec.
        let (x0, x1, flip_x) = if w < 0.0 { (x + w, x, true) } else { (x, x + w, false) };
        let (y0, y1, flip_y) = if h < 0.0 { (y + h, y, true) } else { (y, y + h, false) };
        let aw = (x1 - x0).abs();
        let ah = (y1 - y0).abs();

        if flip_x {
            radii.swap(0, 1);
            radii.swap(3, 2);
        }
        if flip_y {
            radii.swap(0, 3);
            radii.swap(1, 2);
        }

        // Scale radii proportionally so adjacent corners never overlap.
        let mut scale = 1.0f64;
        let top = radii[0].0 + radii[1].0;
        let bot = radii[3].0 + radii[2].0;
        let left = radii[0].1 + radii[3].1;
        let right = radii[1].1 + radii[2].1;
        if top > aw && top > 0.0 {
            scale = scale.min(aw / top);
        }
        if bot > aw && bot > 0.0 {
            scale = scale.min(aw / bot);
        }
        if left > ah && left > 0.0 {
            scale = scale.min(ah / left);
        }
        if right > ah && right > 0.0 {
            scale = scale.min(ah / right);
        }
        if scale < 1.0 {
            for (rx, ry) in &mut radii {
                *rx *= scale;
                *ry *= scale;
            }
        }

        let (ulx, uly) = radii[0];
        let (urx, ury) = radii[1];
        let (lrx, lry) = radii[2];
        let (llx, lly) = radii[3];

        self.move_to(x0 + ulx, y0);
        self.line_to(x1 - urx, y0);
        if urx > 0.0 && ury > 0.0 {
            self.bezier_curve_to(
                x1 - urx + urx * KAPPA,
                y0,
                x1,
                y0 + ury - ury * KAPPA,
                x1,
                y0 + ury,
            );
        }
        self.line_to(x1, y1 - lry);
        if lrx > 0.0 && lry > 0.0 {
            self.bezier_curve_to(
                x1,
                y1 - lry + lry * KAPPA,
                x1 - lrx + lrx * KAPPA,
                y1,
                x1 - lrx,
                y1,
            );
        }
        self.line_to(x0 + llx, y1);
        if llx > 0.0 && lly > 0.0 {
            self.bezier_curve_to(
                x0 + llx - llx * KAPPA,
                y1,
                x0,
                y1 - lly + lly * KAPPA,
                x0,
                y1 - lly,
            );
        }
        self.line_to(x0, y0 + uly);
        if ulx > 0.0 && uly > 0.0 {
            self.bezier_curve_to(
                x0,
                y0 + uly - uly * KAPPA,
                x0 + ulx - ulx * KAPPA,
                y0,
                x0 + ulx,
                y0,
            );
        }
        self.close_path();
        self.move_to(x, y);
    }

    pub fn arc(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        counterclockwise: bool,
    ) -> Result<(), &'static str> {
        if !x.is_finite()
            || !y.is_finite()
            || !radius.is_finite()
            || !start_angle.is_finite()
            || !end_angle.is_finite()
        {
            return Ok(());
        }
        if radius < 0.0 {
            return Err("IndexSizeError: arc radius cannot be negative");
        }
        self.ellipse(x, y, radius, radius, 0.0, start_angle, end_angle, counterclockwise)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        x: f64,
        y: f64,
        rx: f64,
        ry: f64,
        rotation: f64,
        start_angle: f64,
        end_angle: f64,
        counterclockwise: bool,
    ) -> Result<(), &'static str> {
        if !x.is_finite()
            || !y.is_finite()
            || !rx.is_finite()
            || !ry.is_finite()
            || !rotation.is_finite()
            || !start_angle.is_finite()
            || !end_angle.is_finite()
        {
            return Ok(());
        }
        if rx < 0.0 || ry < 0.0 {
            return Err("IndexSizeError: ellipse radius cannot be negative");
        }

        let (sin_r, cos_r) = rotation.sin_cos();
        let eval = |theta: f64| -> (f64, f64) {
            let ex = rx * theta.cos();
            let ey = ry * theta.sin();
            (x + ex * cos_r - ey * sin_r, y + ex * sin_r + ey * cos_r)
        };

        let mut sweep = end_angle - start_angle;
        if !counterclockwise {
            if sweep >= TAU {
                sweep = TAU;
            } else if sweep < 0.0 {
                sweep = sweep.rem_euclid(TAU);
                if sweep == 0.0 && end_angle != start_angle {
                    sweep = TAU;
                }
            }
        } else if sweep <= -TAU {
            sweep = -TAU;
        } else if sweep > 0.0 {
            sweep = -((-sweep).rem_euclid(TAU));
            if sweep == 0.0 && end_angle != start_angle {
                sweep = -TAU;
            }
        }

        let (sx, sy) = eval(start_angle);
        if self.current.is_some() {
            self.line_to(sx, sy);
        } else {
            self.move_to(sx, sy);
        }

        if sweep.abs() < 1e-12 || (rx == 0.0 && ry == 0.0) {
            return Ok(());
        }

        let segments = (sweep.abs() / FRAC_PI_2).ceil().clamp(1.0, 16.0) as usize;
        let delta = sweep / segments as f64;
        let alpha = (4.0 / 3.0) * (delta / 4.0).tan();

        let mut t0 = start_angle;
        for _ in 0..segments {
            let t1 = t0 + delta;
            let (s0, c0) = t0.sin_cos();
            let (s1, c1) = t1.sin_cos();

            // Unit circle cubic control points scaled by (rx, ry) then rotated + translated.
            let p1x = rx * (c0 - alpha * s0);
            let p1y = ry * (s0 + alpha * c0);
            let p2x = rx * (c1 + alpha * s1);
            let p2y = ry * (s1 - alpha * c1);
            let p3x = rx * c1;
            let p3y = ry * s1;

            let cp1x = x + p1x * cos_r - p1y * sin_r;
            let cp1y = y + p1x * sin_r + p1y * cos_r;
            let cp2x = x + p2x * cos_r - p2y * sin_r;
            let cp2y = y + p2x * sin_r + p2y * cos_r;
            let ex = x + p3x * cos_r - p3y * sin_r;
            let ey = y + p3x * sin_r + p3y * cos_r;

            self.bezier_curve_to(cp1x, cp1y, cp2x, cp2y, ex, ey);
            t0 = t1;
        }
        Ok(())
    }

    pub fn arc_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, r: f64) -> Result<(), &'static str> {
        if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() || !r.is_finite()
        {
            return Ok(());
        }
        if r < 0.0 {
            return Err("IndexSizeError: arcTo radius cannot be negative");
        }
        let (x0, y0) = match self.current {
            Some(p) => p,
            None => {
                self.move_to(x1, y1);
                return Ok(());
            }
        };

        let dx0 = x0 - x1;
        let dy0 = y0 - y1;
        let dx2 = x2 - x1;
        let dy2 = y2 - y1;
        let len0 = dx0.hypot(dy0);
        let len2 = dx2.hypot(dy2);
        if r == 0.0 || len0 < 1e-12 || len2 < 1e-12 {
            self.line_to(x1, y1);
            return Ok(());
        }

        let ux0 = dx0 / len0;
        let uy0 = dy0 / len0;
        let ux2 = dx2 / len2;
        let uy2 = dy2 / len2;

        let cross = ux0 * uy2 - uy0 * ux2;
        if cross.abs() < 1e-12 {
            self.line_to(x1, y1);
            return Ok(());
        }

        let dot = (ux0 * ux2 + uy0 * uy2).clamp(-1.0, 1.0);
        let half_angle = dot.acos() * 0.5;
        let tan_half = half_angle.tan();
        if tan_half.abs() < 1e-12 {
            self.line_to(x1, y1);
            return Ok(());
        }

        let dist = r / tan_half;
        let t1x = x1 + ux0 * dist;
        let t1y = y1 + uy0 * dist;
        let t2x = x1 + ux2 * dist;
        let t2y = y1 + uy2 * dist;

        // Bisector direction from P1 toward circle center.
        let bx = ux0 + ux2;
        let by = uy0 + uy2;
        let blen = bx.hypot(by);
        if blen < 1e-12 {
            self.line_to(x1, y1);
            return Ok(());
        }
        let center_dist = r / half_angle.sin();
        let cx = x1 + (bx / blen) * center_dist;
        let cy = y1 + (by / blen) * center_dist;

        let start_angle = (t1y - cy).atan2(t1x - cx);
        let end_angle = (t2y - cy).atan2(t2x - cx);
        // If P0->P1->P2 turns counter-clockwise (cross > 0 in Y-down), arc runs clockwise (ccw=false)
        // Wait: check sign directly using cross of (T1-C) x (T2-C) vs (P0-P1) x (P2-P1).
        let counterclockwise = cross > 0.0;
        self.line_to(t1x, t1y);
        self.arc(cx, cy, r, start_angle, end_angle, counterclockwise)
    }

    pub fn add_path(&mut self, other: &CanvasPath, transform: Option<SkTransform>) {
        let ts = transform.unwrap_or(SkTransform::identity());
        let map = |x: f32, y: f32| -> (f32, f32) {
            (ts.sx * x + ts.kx * y + ts.tx, ts.ky * x + ts.sy * y + ts.ty)
        };
        for &verb in &other.verbs {
            if self.verbs.len() >= MAX_PATH_VERBS {
                break;
            }
            match verb {
                PathVerb::MoveTo(x, y) => {
                    let (nx, ny) = map(x, y);
                    self.move_to(nx as f64, ny as f64);
                }
                PathVerb::LineTo(x, y) => {
                    let (nx, ny) = map(x, y);
                    self.line_to(nx as f64, ny as f64);
                }
                PathVerb::QuadTo(cx, cy, x, y) => {
                    let (ncx, ncy) = map(cx, cy);
                    let (nx, ny) = map(x, y);
                    self.quadratic_curve_to(ncx as f64, ncy as f64, nx as f64, ny as f64);
                }
                PathVerb::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (nc1x, nc1y) = map(c1x, c1y);
                    let (nc2x, nc2y) = map(c2x, c2y);
                    let (nx, ny) = map(x, y);
                    self.bezier_curve_to(
                        nc1x as f64,
                        nc1y as f64,
                        nc2x as f64,
                        nc2y as f64,
                        nx as f64,
                        ny as f64,
                    );
                }
                PathVerb::Close => self.close_path(),
            }
        }
    }

    /// Converts verbs into a `tiny_skia::Path` (already in user coordinates; pass `ts` to tiny-skia).
    pub fn to_skia_path(&self) -> Option<Path> {
        if self.verbs.is_empty() {
            return None;
        }
        let mut pb = PathBuilder::new();
        for &v in &self.verbs {
            match v {
                PathVerb::MoveTo(x, y) => pb.move_to(x, y),
                PathVerb::LineTo(x, y) => pb.line_to(x, y),
                PathVerb::QuadTo(cx, cy, x, y) => pb.quad_to(cx, cy, x, y),
                PathVerb::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    pb.cubic_to(c1x, c1y, c2x, c2y, x, y)
                }
                PathVerb::Close => pb.close(),
            }
        }
        pb.finish()
    }
}

/// Minimal SVG path `d` parser supporting all SVG 1.1 / 2 commands for `new Path2D(d)`.
fn parse_svg_path(d: &str, out: &mut CanvasPath) {
    let bytes = d.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    let skip_ws_comma = |i: &mut usize| {
        while *i < len && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') {
            *i += 1;
        }
    };

    let parse_num = |i: &mut usize| -> Option<f64> {
        skip_ws_comma(i);
        if *i >= len {
            return None;
        }
        let start = *i;
        if bytes[*i] == b'+' || bytes[*i] == b'-' {
            *i += 1;
        }
        let mut has_digit = false;
        while *i < len && bytes[*i].is_ascii_digit() {
            has_digit = true;
            *i += 1;
        }
        if *i < len && bytes[*i] == b'.' {
            *i += 1;
            while *i < len && bytes[*i].is_ascii_digit() {
                has_digit = true;
                *i += 1;
            }
        }
        if !has_digit {
            *i = start;
            return None;
        }
        if *i < len && (bytes[*i] == b'e' || bytes[*i] == b'E') {
            let exp_start = *i;
            *i += 1;
            if *i < len && (bytes[*i] == b'+' || bytes[*i] == b'-') {
                *i += 1;
            }
            let mut exp_digits = false;
            while *i < len && bytes[*i].is_ascii_digit() {
                exp_digits = true;
                *i += 1;
            }
            if !exp_digits {
                *i = exp_start;
            }
        }
        d[start..*i].parse::<f64>().ok()
    };

    let parse_flag = |i: &mut usize| -> Option<bool> {
        skip_ws_comma(i);
        if *i < len && (bytes[*i] == b'0' || bytes[*i] == b'1') {
            let v = bytes[*i] == b'1';
            *i += 1;
            Some(v)
        } else {
            None
        }
    };

    let mut cx = 0.0f64;
    let mut cy = 0.0f64;
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    let mut last_ctrl_c: Option<(f64, f64)> = None;
    let mut last_ctrl_q: Option<(f64, f64)> = None;
    let mut cmd = 0u8;

    while i < len {
        skip_ws_comma(&mut i);
        if i >= len {
            break;
        }
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == 0 {
            break;
        }

        match cmd {
            b'M' | b'm' => {
                let Some(x) = parse_num(&mut i) else { break };
                let Some(y) = parse_num(&mut i) else { break };
                if cmd == b'm' {
                    cx += x;
                    cy += y;
                } else {
                    cx = x;
                    cy = y;
                }
                sx = cx;
                sy = cy;
                out.move_to(cx, cy);
                last_ctrl_c = None;
                last_ctrl_q = None;
                // Subsequent coordinate pairs are implicit L/l.
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let Some(x) = parse_num(&mut i) else { break };
                let Some(y) = parse_num(&mut i) else { break };
                if cmd == b'l' {
                    cx += x;
                    cy += y;
                } else {
                    cx = x;
                    cy = y;
                }
                out.line_to(cx, cy);
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            b'H' | b'h' => {
                let Some(x) = parse_num(&mut i) else { break };
                cx = if cmd == b'h' { cx + x } else { x };
                out.line_to(cx, cy);
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            b'V' | b'v' => {
                let Some(y) = parse_num(&mut i) else { break };
                cy = if cmd == b'v' { cy + y } else { y };
                out.line_to(cx, cy);
                last_ctrl_c = None;
                last_ctrl_q = None;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let (bx, by) = if cmd == b'c' { (cx, cy) } else { (0.0, 0.0) };
                let (c1x, c1y, c2x, c2y, ex, ey) =
                    (bx + x1, by + y1, bx + x2, by + y2, bx + x, by + y);
                out.bezier_curve_to(c1x, c1y, c2x, c2y, ex, ey);
                last_ctrl_c = Some((c2x, c2y));
                last_ctrl_q = None;
                cx = ex;
                cy = ey;
            }
            b'S' | b's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let (c1x, c1y) = match last_ctrl_c {
                    Some((lx, ly)) => (2.0 * cx - lx, 2.0 * cy - ly),
                    None => (cx, cy),
                };
                let (bx, by) = if cmd == b's' { (cx, cy) } else { (0.0, 0.0) };
                let (c2x, c2y, ex, ey) = (bx + x2, by + y2, bx + x, by + y);
                out.bezier_curve_to(c1x, c1y, c2x, c2y, ex, ey);
                last_ctrl_c = Some((c2x, c2y));
                last_ctrl_q = None;
                cx = ex;
                cy = ey;
            }
            b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let (bx, by) = if cmd == b'q' { (cx, cy) } else { (0.0, 0.0) };
                let (qx, qy, ex, ey) = (bx + x1, by + y1, bx + x, by + y);
                out.quadratic_curve_to(qx, qy, ex, ey);
                last_ctrl_q = Some((qx, qy));
                last_ctrl_c = None;
                cx = ex;
                cy = ey;
            }
            b'T' | b't' => {
                let (Some(x), Some(y)) = (parse_num(&mut i), parse_num(&mut i)) else {
                    break;
                };
                let (qx, qy) = match last_ctrl_q {
                    Some((lx, ly)) => (2.0 * cx - lx, 2.0 * cy - ly),
                    None => (cx, cy),
                };
                let (ex, ey) = if cmd == b't' { (cx + x, cy + y) } else { (x, y) };
                out.quadratic_curve_to(qx, qy, ex, ey);
                last_ctrl_q = Some((qx, qy));
                last_ctrl_c = None;
                cx = ex;
                cy = ey;
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(x_rot), Some(large_arc), Some(sweep), Some(x), Some(y)) = (
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                    parse_flag(&mut i),
                    parse_flag(&mut i),
                    parse_num(&mut i),
                    parse_num(&mut i),
                ) else {
                    break;
                };
                let (ex, ey) = if cmd == b'a' { (cx + x, cy + y) } else { (x, y) };
                svg_arc_to_ellipse(out, cx, cy, rx, ry, x_rot, large_arc, sweep, ex, ey);
                last_ctrl_c = None;
                last_ctrl_q = None;
                cx = ex;
                cy = ey;
            }
            b'Z' | b'z' => {
                out.close_path();
                cx = sx;
                cy = sy;
                last_ctrl_c = None;
                last_ctrl_q = None;
                cmd = 0;
            }
            _ => break,
        }
    }
}

/// Converts an SVG endpoint-parameterized arc into center-parameterized `CanvasPath::ellipse`.
#[allow(clippy::too_many_arguments)]
fn svg_arc_to_ellipse(
    out: &mut CanvasPath,
    x1: f64,
    y1: f64,
    rx_in: f64,
    ry_in: f64,
    phi_deg: f64,
    large_arc: bool,
    sweep: bool,
    x2: f64,
    y2: f64,
) {
    if (x1 - x2).abs() < 1e-12 && (y1 - y2).abs() < 1e-12 {
        return;
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-12 || ry < 1e-12 {
        out.line_to(x2, y2);
        return;
    }
    let phi = phi_deg.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();

    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-18);
    let coef = (num / den).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 };

    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);
    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) * 0.5;

    let vec_angle = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let cos_a = (dot / len.max(1e-18)).clamp(-1.0, 1.0);
        let sign = if ux * vy - uy * vx < 0.0 { -1.0 } else { 1.0 };
        sign * cos_a.acos()
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }
    let _ = out.ellipse(cx, cy, rx, ry, phi, theta1, theta1 + dtheta, !sweep);
    let _ = PI;
}
