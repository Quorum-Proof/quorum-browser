//! CSS length, angle, number units and math functions (`calc`, `min`, `max`, `clamp`, `abs`, `sign`).

use anvil_types::{Length, Viewport};
use cssparser::{Parser, Token};

pub(crate) const MAX_CALC_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Px,
    Pt,
    Pc,
    In,
    Cm,
    Mm,
    Q,
    Em,
    Rem,
    Ex,
    Rex,
    Ch,
    Rch,
    Cap,
    Rcap,
    Ic,
    Ric,
    Lh,
    Rlh,
    Vw,
    Vh,
    Vmin,
    Vmax,
    Cqw,
    Cqh,
    Cqmin,
    Cqmax,
    Percent,
}

impl Unit {
    pub(crate) fn from_str(u: &str) -> Option<Self> {
        if u.eq_ignore_ascii_case("px") {
            Some(Self::Px)
        } else if u.eq_ignore_ascii_case("pt") {
            Some(Self::Pt)
        } else if u.eq_ignore_ascii_case("pc") {
            Some(Self::Pc)
        } else if u.eq_ignore_ascii_case("in") {
            Some(Self::In)
        } else if u.eq_ignore_ascii_case("cm") {
            Some(Self::Cm)
        } else if u.eq_ignore_ascii_case("mm") {
            Some(Self::Mm)
        } else if u.eq_ignore_ascii_case("q") {
            Some(Self::Q)
        } else if u.eq_ignore_ascii_case("em") {
            Some(Self::Em)
        } else if u.eq_ignore_ascii_case("rem") {
            Some(Self::Rem)
        } else if u.eq_ignore_ascii_case("ex") {
            Some(Self::Ex)
        } else if u.eq_ignore_ascii_case("rex") {
            Some(Self::Rex)
        } else if u.eq_ignore_ascii_case("ch") {
            Some(Self::Ch)
        } else if u.eq_ignore_ascii_case("rch") {
            Some(Self::Rch)
        } else if u.eq_ignore_ascii_case("cap") {
            Some(Self::Cap)
        } else if u.eq_ignore_ascii_case("rcap") {
            Some(Self::Rcap)
        } else if u.eq_ignore_ascii_case("ic") {
            Some(Self::Ic)
        } else if u.eq_ignore_ascii_case("ric") {
            Some(Self::Ric)
        } else if u.eq_ignore_ascii_case("lh") {
            Some(Self::Lh)
        } else if u.eq_ignore_ascii_case("rlh") {
            Some(Self::Rlh)
        } else if u.eq_ignore_ascii_case("vw")
            || u.eq_ignore_ascii_case("svw")
            || u.eq_ignore_ascii_case("lvw")
            || u.eq_ignore_ascii_case("dvw")
            || u.eq_ignore_ascii_case("vi")
            || u.eq_ignore_ascii_case("svi")
            || u.eq_ignore_ascii_case("lvi")
            || u.eq_ignore_ascii_case("dvi")
        {
            Some(Self::Vw)
        } else if u.eq_ignore_ascii_case("vh")
            || u.eq_ignore_ascii_case("svh")
            || u.eq_ignore_ascii_case("lvh")
            || u.eq_ignore_ascii_case("dvh")
            || u.eq_ignore_ascii_case("vb")
            || u.eq_ignore_ascii_case("svb")
            || u.eq_ignore_ascii_case("lvb")
            || u.eq_ignore_ascii_case("dvb")
        {
            Some(Self::Vh)
        } else if u.eq_ignore_ascii_case("vmin")
            || u.eq_ignore_ascii_case("svmin")
            || u.eq_ignore_ascii_case("lvmin")
            || u.eq_ignore_ascii_case("dvmin")
        {
            Some(Self::Vmin)
        } else if u.eq_ignore_ascii_case("vmax")
            || u.eq_ignore_ascii_case("svmax")
            || u.eq_ignore_ascii_case("lvmax")
            || u.eq_ignore_ascii_case("dvmax")
        {
            Some(Self::Vmax)
        } else if u.eq_ignore_ascii_case("cqw") || u.eq_ignore_ascii_case("cqi") {
            Some(Self::Cqw)
        } else if u.eq_ignore_ascii_case("cqh") || u.eq_ignore_ascii_case("cqb") {
            Some(Self::Cqh)
        } else if u.eq_ignore_ascii_case("cqmin") {
            Some(Self::Cqmin)
        } else if u.eq_ignore_ascii_case("cqmax") {
            Some(Self::Cqmax)
        } else {
            None
        }
    }

    pub(crate) fn to_px(self, val: f32, ctx: &ResolveCtx) -> f32 {
        match self {
            Self::Px => val,
            Self::Pt => val * (96.0 / 72.0),
            Self::Pc => val * 16.0,
            Self::In => val * 96.0,
            Self::Cm => val * (96.0 / 2.54),
            Self::Mm => val * (96.0 / 25.4),
            Self::Q => val * (96.0 / 101.6),
            Self::Em => val * ctx.font_size,
            Self::Rem => val * ctx.root_font_size,
            Self::Ex => val * ctx.font_size * 0.5,
            Self::Rex => val * ctx.root_font_size * 0.5,
            Self::Ch => val * ctx.font_size * 0.5,
            Self::Rch => val * ctx.root_font_size * 0.5,
            Self::Cap => val * ctx.font_size * 0.7,
            Self::Rcap => val * ctx.root_font_size * 0.7,
            Self::Ic => val * ctx.font_size,
            Self::Ric => val * ctx.root_font_size,
            Self::Lh => val * ctx.line_height,
            Self::Rlh => val * ctx.root_line_height,
            Self::Vw => val * ctx.view.width / 100.0,
            Self::Vh => val * ctx.view.height / 100.0,
            Self::Vmin => val * ctx.view.width.min(ctx.view.height) / 100.0,
            Self::Vmax => val * ctx.view.width.max(ctx.view.height) / 100.0,
            Self::Cqw => val * ctx.container_w / 100.0,
            Self::Cqh => val * ctx.container_h / 100.0,
            Self::Cqmin => val * ctx.container_w.min(ctx.container_h) / 100.0,
            Self::Cqmax => val * ctx.container_w.max(ctx.container_h) / 100.0,
            Self::Percent => val,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolveCtx {
    pub(crate) font_size: f32,
    pub(crate) root_font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) root_line_height: f32,
    pub(crate) view: Viewport,
    pub(crate) container_w: f32,
    pub(crate) container_h: f32,
}

impl ResolveCtx {
    pub(crate) fn for_view(view: Viewport) -> Self {
        Self {
            font_size: 16.0,
            root_font_size: 16.0,
            line_height: 19.2,
            root_line_height: 19.2,
            view,
            container_w: view.width,
            container_h: view.height,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LengthExpr {
    Zero,
    Dim(f32, Unit),
    Calc(Box<CalcNode>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CalcNode {
    Number(f32),
    Dim(f32, Unit),
    Angle(f32),
    Add(Box<CalcNode>, Box<CalcNode>),
    Sub(Box<CalcNode>, Box<CalcNode>),
    Mul(Box<CalcNode>, Box<CalcNode>),
    Div(Box<CalcNode>, Box<CalcNode>),
    Min(Vec<CalcNode>),
    Max(Vec<CalcNode>),
    Clamp(Box<CalcNode>, Box<CalcNode>, Box<CalcNode>),
    Abs(Box<CalcNode>),
    Sign(Box<CalcNode>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct EvalVal {
    px: f32,
    pct: f32,
    num: f32,
    kind: EvalKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EvalKind {
    Number,
    Length,
    Angle,
}

impl EvalVal {
    fn number(n: f32) -> Self {
        Self { px: 0.0, pct: 0.0, num: n, kind: EvalKind::Number }
    }
    fn px(px: f32) -> Self {
        Self { px, pct: 0.0, num: 0.0, kind: EvalKind::Length }
    }
    fn pct(pct: f32) -> Self {
        Self { px: 0.0, pct, num: 0.0, kind: EvalKind::Length }
    }
    fn angle(deg: f32) -> Self {
        Self { px: 0.0, pct: 0.0, num: deg, kind: EvalKind::Angle }
    }
    fn is_finite(&self) -> bool {
        self.px.is_finite() && self.pct.is_finite() && self.num.is_finite()
    }
}

pub(crate) fn sanitize_f32(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else if v.is_infinite() {
        if v.is_sign_positive() { 1e7 } else { -1e7 }
    } else {
        v.clamp(-1e7, 1e7)
    }
}

impl CalcNode {
    pub(crate) fn contains_percent(&self) -> bool {
        match self {
            Self::Dim(_, Unit::Percent) => true,
            Self::Add(a,b) | Self::Sub(a,b) | Self::Mul(a,b) | Self::Div(a,b) => a.contains_percent() || b.contains_percent(),
            Self::Min(values) | Self::Max(values) => values.iter().any(Self::contains_percent),
            Self::Clamp(a,b,c) => a.contains_percent() || b.contains_percent() || c.contains_percent(),
            Self::Abs(a) => a.contains_percent(),
            _ => false,
        }
    }
}
impl LengthExpr {
    pub(crate) fn resolve(&self, ctx: &ResolveCtx) -> Length {
        match self {
            Self::Zero => Length::Px(0.0),
            Self::Dim(v, Unit::Percent) => Length::Percent(sanitize_f32(*v)),
            Self::Dim(v, u) => Length::Px(sanitize_f32(u.to_px(*v, ctx))),
            Self::Calc(node) => {
                let Some(ev) = eval_calc(node, ctx, None, 0) else {
                    return Length::Px(0.0);
                };
                match ev.kind {
                    EvalKind::Length => {
                        let px = sanitize_f32(ev.px);
                        let pct = sanitize_f32(ev.pct);
                        if pct == 0.0 {
                            Length::Px(px)
                        } else if px == 0.0 {
                            Length::Percent(pct)
                        } else {
                            Length::Calc(px, pct)
                        }
                    }
                    EvalKind::Number => Length::Px(sanitize_f32(ev.num)),
                    EvalKind::Angle => Length::Px(0.0),
                }
            }
        }
    }

    pub(crate) fn resolve_px(&self, ctx: &ResolveCtx, percent_basis: f32) -> f32 {
        match self {
            Self::Zero => 0.0,
            Self::Dim(v, Unit::Percent) => sanitize_f32(percent_basis * (*v) / 100.0),
            Self::Dim(v, u) => sanitize_f32(u.to_px(*v, ctx)),
            Self::Calc(node) => match eval_calc(node, ctx, Some(percent_basis), 0) {
                Some(ev) => match ev.kind {
                    EvalKind::Length => sanitize_f32(ev.px + percent_basis * ev.pct / 100.0),
                    EvalKind::Number => sanitize_f32(ev.num),
                    EvalKind::Angle => 0.0,
                },
                None => 0.0,
            },
        }
    }

    pub(crate) fn is_non_negative_guaranteed(&self) -> bool {
        match self {
            Self::Zero => true,
            Self::Dim(v, _) => *v >= 0.0,
            Self::Calc(_) => true,
        }
    }
}

fn eval_calc(
    node: &CalcNode,
    ctx: &ResolveCtx,
    percent_basis: Option<f32>,
    depth: usize,
) -> Option<EvalVal> {
    if depth > MAX_CALC_DEPTH {
        return None;
    }
    match node {
        CalcNode::Number(n) => Some(EvalVal::number(*n)),
        CalcNode::Angle(deg) => Some(EvalVal::angle(*deg)),
        CalcNode::Dim(v, Unit::Percent) => {
            if let Some(basis) = percent_basis {
                Some(EvalVal::px(basis * (*v) / 100.0))
            } else {
                Some(EvalVal::pct(*v))
            }
        }
        CalcNode::Dim(v, u) => Some(EvalVal::px(u.to_px(*v, ctx))),
        CalcNode::Add(a, b) => {
            let l = eval_calc(a, ctx, percent_basis, depth + 1)?;
            let r = eval_calc(b, ctx, percent_basis, depth + 1)?;
            combine_add_sub(l, r, 1.0)
        }
        CalcNode::Sub(a, b) => {
            let l = eval_calc(a, ctx, percent_basis, depth + 1)?;
            let r = eval_calc(b, ctx, percent_basis, depth + 1)?;
            combine_add_sub(l, r, -1.0)
        }
        CalcNode::Mul(a, b) => {
            let l = eval_calc(a, ctx, percent_basis, depth + 1)?;
            let r = eval_calc(b, ctx, percent_basis, depth + 1)?;
            match (l.kind, r.kind) {
                (EvalKind::Number, EvalKind::Number) => Some(EvalVal::number(l.num * r.num)),
                (EvalKind::Number, EvalKind::Length) => Some(EvalVal {
                    px: r.px * l.num,
                    pct: r.pct * l.num,
                    num: 0.0,
                    kind: EvalKind::Length,
                }),
                (EvalKind::Length, EvalKind::Number) => Some(EvalVal {
                    px: l.px * r.num,
                    pct: l.pct * r.num,
                    num: 0.0,
                    kind: EvalKind::Length,
                }),
                (EvalKind::Number, EvalKind::Angle) => Some(EvalVal::angle(r.num * l.num)),
                (EvalKind::Angle, EvalKind::Number) => Some(EvalVal::angle(l.num * r.num)),
                _ => None,
            }
        }
        CalcNode::Div(a, b) => {
            let l = eval_calc(a, ctx, percent_basis, depth + 1)?;
            let r = eval_calc(b, ctx, percent_basis, depth + 1)?;
            if r.kind != EvalKind::Number || r.num == 0.0 {
                return None;
            }
            let out = match l.kind {
                EvalKind::Number => EvalVal::number(l.num / r.num),
                EvalKind::Length => EvalVal {
                    px: l.px / r.num,
                    pct: l.pct / r.num,
                    num: 0.0,
                    kind: EvalKind::Length,
                },
                EvalKind::Angle => EvalVal::angle(l.num / r.num),
            };
            out.is_finite().then_some(out)
        }
        CalcNode::Min(items) | CalcNode::Max(items) => {
            let is_min = matches!(node, CalcNode::Min(_));
            let mut vals = Vec::with_capacity(items.len());
            for item in items {
                vals.push(eval_calc(item, ctx, percent_basis, depth + 1)?);
            }
            if vals.is_empty() {
                return None;
            }
            let kind = vals[0].kind;
            if !vals.iter().all(|v| v.kind == kind) {
                return None;
            }
            match kind {
                EvalKind::Number | EvalKind::Angle => {
                    let mut best = vals[0].num;
                    for v in &vals[1..] {
                        best = if is_min { best.min(v.num) } else { best.max(v.num) };
                    }
                    Some(if kind == EvalKind::Angle {
                        EvalVal::angle(best)
                    } else {
                        EvalVal::number(best)
                    })
                }
                EvalKind::Length => {
                    let all_pure_px = vals.iter().all(|v| v.pct == 0.0);
                    let all_pure_pct = vals.iter().all(|v| v.px == 0.0);
                    if all_pure_px {
                        let mut best = vals[0].px;
                        for v in &vals[1..] {
                            best = if is_min { best.min(v.px) } else { best.max(v.px) };
                        }
                        Some(EvalVal::px(best))
                    } else if all_pure_pct {
                        let mut best = vals[0].pct;
                        for v in &vals[1..] {
                            best = if is_min { best.min(v.pct) } else { best.max(v.pct) };
                        }
                        Some(EvalVal::pct(best))
                    } else {
                        // Mixed % and px without a layout basis: resolve % against viewport width
                        let fallback_basis = percent_basis.unwrap_or(ctx.container_w);
                        let mut best = vals[0].px + fallback_basis * vals[0].pct / 100.0;
                        for v in &vals[1..] {
                            let cur = v.px + fallback_basis * v.pct / 100.0;
                            best = if is_min { best.min(cur) } else { best.max(cur) };
                        }
                        Some(EvalVal::px(best))
                    }
                }
            }
        }
        CalcNode::Clamp(lo, val, hi) => {
            let a = eval_calc(lo, ctx, percent_basis, depth + 1)?;
            let b = eval_calc(val, ctx, percent_basis, depth + 1)?;
            let c = eval_calc(hi, ctx, percent_basis, depth + 1)?;
            if a.kind != b.kind || b.kind != c.kind {
                return None;
            }
            match a.kind {
                EvalKind::Number => Some(EvalVal::number(a.num.max(b.num.min(c.num)))),
                EvalKind::Angle => Some(EvalVal::angle(a.num.max(b.num.min(c.num)))),
                EvalKind::Length => {
                    if a.pct == 0.0 && b.pct == 0.0 && c.pct == 0.0 {
                        Some(EvalVal::px(a.px.max(b.px.min(c.px))))
                    } else if a.px == 0.0 && b.px == 0.0 && c.px == 0.0 {
                        Some(EvalVal::pct(a.pct.max(b.pct.min(c.pct))))
                    } else {
                        let basis = percent_basis.unwrap_or(ctx.container_w);
                        let av = a.px + basis * a.pct / 100.0;
                        let bv = b.px + basis * b.pct / 100.0;
                        let cv = c.px + basis * c.pct / 100.0;
                        Some(EvalVal::px(av.max(bv.min(cv))))
                    }
                }
            }
        }
        CalcNode::Abs(inner) => {
            let v = eval_calc(inner, ctx, percent_basis, depth + 1)?;
            Some(match v.kind {
                EvalKind::Number => EvalVal::number(v.num.abs()),
                EvalKind::Angle => EvalVal::angle(v.num.abs()),
                EvalKind::Length => {
                    if v.pct == 0.0 {
                        EvalVal::px(v.px.abs())
                    } else if v.px == 0.0 {
                        EvalVal::pct(v.pct.abs())
                    } else {
                        let basis = percent_basis.unwrap_or(ctx.container_w);
                        EvalVal::px((v.px + basis * v.pct / 100.0).abs())
                    }
                }
            })
        }
        CalcNode::Sign(inner) => {
            let v = eval_calc(inner, ctx, percent_basis, depth + 1)?;
            let x = match v.kind {
                EvalKind::Number | EvalKind::Angle => v.num,
                EvalKind::Length => {
                    let basis = percent_basis.unwrap_or(ctx.container_w);
                    v.px + basis * v.pct / 100.0
                }
            };
            let s = if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            };
            Some(EvalVal::number(s))
        }
    }
}

fn combine_add_sub(l: EvalVal, r: EvalVal, sign: f32) -> Option<EvalVal> {
    match (l.kind, r.kind) {
        (EvalKind::Number, EvalKind::Number) => Some(EvalVal::number(l.num + sign * r.num)),
        (EvalKind::Length, EvalKind::Length) => Some(EvalVal {
            px: l.px + sign * r.px,
            pct: l.pct + sign * r.pct,
            num: 0.0,
            kind: EvalKind::Length,
        }),
        (EvalKind::Angle, EvalKind::Angle) => Some(EvalVal::angle(l.num + sign * r.num)),
        // Allow adding 0 (number) to length for ergonomics in edge cases
        (EvalKind::Length, EvalKind::Number) if r.num == 0.0 => Some(l),
        (EvalKind::Number, EvalKind::Length) if l.num == 0.0 => Some(EvalVal {
            px: sign * r.px,
            pct: sign * r.pct,
            num: 0.0,
            kind: EvalKind::Length,
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalcMode {
    Length,
    LengthOrPercent,
    Number,
    Angle,
}

pub(crate) fn parse_length_or_pct(input: &mut Parser<'_>, allow_pct: bool) -> Result<LengthExpr, ()> {
    let state = input.state();
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Number { value: 0.0, .. } => Ok(LengthExpr::Zero),
        Token::Percentage { unit_value, .. } if allow_pct => {
            Ok(LengthExpr::Dim(unit_value * 100.0, Unit::Percent))
        }
        Token::Dimension { value, ref unit, .. } => {
            let u = Unit::from_str(unit).ok_or(())?;
            Ok(LengthExpr::Dim(value, u))
        }
        Token::Function(ref name) if is_math_fn(name) => {
            let fn_name = name.to_ascii_lowercase();
            let mode = if allow_pct {
                CalcMode::LengthOrPercent
            } else {
                CalcMode::Length
            };
            let node = parse_math_fn(input, &fn_name, mode, 0)?;
            Ok(LengthExpr::Calc(Box::new(node)))
        }
        _ => {
            input.reset(&state);
            Err(())
        }
    }
}

pub(crate) fn parse_number(input: &mut Parser<'_>) -> Result<f32, ()> {
    let state = input.state();
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Number { value, .. } => Ok(value),
        Token::Function(ref name) if is_math_fn(name) => {
            let fn_name = name.to_ascii_lowercase();
            let node = parse_math_fn(input, &fn_name, CalcMode::Number, 0)?;
            let ctx = ResolveCtx::for_view(Viewport::default());
            let ev = eval_calc(&node, &ctx, None, 0).ok_or(())?;
            if ev.kind == EvalKind::Number && ev.num.is_finite() {
                Ok(ev.num)
            } else {
                Err(())
            }
        }
        _ => {
            input.reset(&state);
            Err(())
        }
    }
}

pub(crate) fn parse_number_or_pct_unit(input: &mut Parser<'_>, pct_scale: f32) -> Result<f32, ()> {
    let state = input.state();
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Number { value, .. } => Ok(value),
        Token::Percentage { unit_value, .. } => Ok(unit_value * pct_scale),
        Token::Function(ref name) if is_math_fn(name) => {
            let fn_name = name.to_ascii_lowercase();
            let node = parse_math_fn(input, &fn_name, CalcMode::LengthOrPercent, 0)?;
            let ctx = ResolveCtx::for_view(Viewport::default());
            let ev = eval_calc(&node, &ctx, Some(pct_scale), 0).ok_or(())?;
            match ev.kind {
                EvalKind::Number if ev.num.is_finite() => Ok(ev.num),
                EvalKind::Length if ev.px.is_finite() => Ok(ev.px),
                _ => Err(()),
            }
        }
        _ => {
            input.reset(&state);
            Err(())
        }
    }
}

pub(crate) fn parse_angle_deg(input: &mut Parser<'_>, allow_unitless: bool) -> Result<f32, ()> {
    let state = input.state();
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Dimension { value, ref unit, .. } => angle_to_deg(value, unit).ok_or(()),
        Token::Number { value, .. } if allow_unitless || value == 0.0 => Ok(value),
        Token::Function(ref name) if is_math_fn(name) => {
            let fn_name = name.to_ascii_lowercase();
            let node = parse_math_fn(input, &fn_name, CalcMode::Angle, 0)?;
            let ctx = ResolveCtx::for_view(Viewport::default());
            let ev = eval_calc(&node, &ctx, None, 0).ok_or(())?;
            match ev.kind {
                EvalKind::Angle if ev.num.is_finite() => Ok(ev.num),
                EvalKind::Number if (allow_unitless || ev.num == 0.0) && ev.num.is_finite() => {
                    Ok(ev.num)
                }
                _ => Err(()),
            }
        }
        _ => {
            input.reset(&state);
            Err(())
        }
    }
}

pub(crate) fn angle_to_deg(value: f32, unit: &str) -> Option<f32> {
    if unit.eq_ignore_ascii_case("deg") {
        Some(value)
    } else if unit.eq_ignore_ascii_case("rad") {
        Some(value.to_degrees())
    } else if unit.eq_ignore_ascii_case("grad") {
        Some(value * 0.9)
    } else if unit.eq_ignore_ascii_case("turn") {
        Some(value * 360.0)
    } else {
        None
    }
}

pub(crate) fn is_math_fn(name: &str) -> bool {
    name.eq_ignore_ascii_case("calc")
        || name.eq_ignore_ascii_case("min")
        || name.eq_ignore_ascii_case("max")
        || name.eq_ignore_ascii_case("clamp")
        || name.eq_ignore_ascii_case("abs")
        || name.eq_ignore_ascii_case("sign")
}

fn parse_math_fn(
    input: &mut Parser<'_>,
    name: &str,
    mode: CalcMode,
    depth: usize,
) -> Result<CalcNode, ()> {
    if depth >= MAX_CALC_DEPTH {
        return Err(());
    }
    input
        .parse_nested_block(|p| -> Result<CalcNode, cssparser::ParseError<()>> {
            let res = match name {
                "calc" => parse_calc_sum(p, mode, depth + 1),
                "abs" => parse_calc_sum(p, mode, depth + 1).map(|n| CalcNode::Abs(Box::new(n))),
                "sign" => parse_calc_sum(p, mode, depth + 1).map(|n| CalcNode::Sign(Box::new(n))),
                "min" | "max" => {
                    let mut items = Vec::new();
                    loop {
                        items.push(parse_calc_sum(p, mode, depth + 1).map_err(|_| cssparser::ParseError::unexpected_token())?);
                        if p.try_parse(|p| p.expect_comma()).is_err() {
                            break;
                        }
                    }
                    if items.is_empty() {
                        Err(())
                    } else if name == "min" {
                        Ok(CalcNode::Min(items))
                    } else {
                        Ok(CalcNode::Max(items))
                    }
                }
                "clamp" => {
                    let lo = parse_calc_sum(p, mode, depth + 1).map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_comma().map_err(|_| cssparser::ParseError::unexpected_token())?;
                    let val = parse_calc_sum(p, mode, depth + 1).map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_comma().map_err(|_| cssparser::ParseError::unexpected_token())?;
                    let hi = parse_calc_sum(p, mode, depth + 1).map_err(|_| cssparser::ParseError::unexpected_token())?;
                    Ok(CalcNode::Clamp(Box::new(lo), Box::new(val), Box::new(hi)))
                }
                _ => Err(()),
            };
            let node = res.map_err(|_| cssparser::ParseError::unexpected_token())?;
            p.expect_exhausted().map_err(|_| cssparser::ParseError::unexpected_token())?;
            Ok(node)
        })
        .map_err(|_| ())
}

fn parse_calc_sum(input: &mut Parser<'_>, mode: CalcMode, depth: usize) -> Result<CalcNode, ()> {
    if depth >= MAX_CALC_DEPTH {
        return Err(());
    }
    let mut left = parse_calc_product(input, mode, depth)?;
    loop {
        let state = input.state();
        match input.next() {
            Ok(Token::Delim('+')) => {
                let right = parse_calc_product(input, mode, depth)?;
                left = CalcNode::Add(Box::new(left), Box::new(right));
            }
            Ok(Token::Delim('-')) => {
                let right = parse_calc_product(input, mode, depth)?;
                left = CalcNode::Sub(Box::new(left), Box::new(right));
            }
            _ => {
                input.reset(&state);
                break;
            }
        }
    }
    Ok(left)
}

fn parse_calc_product(input: &mut Parser<'_>, mode: CalcMode, depth: usize) -> Result<CalcNode, ()> {
    let mut left = parse_calc_value(input, mode, depth)?;
    loop {
        let state = input.state();
        match input.next() {
            Ok(Token::Delim('*')) => {
                let right = parse_calc_value(input, mode, depth)?;
                left = CalcNode::Mul(Box::new(left), Box::new(right));
            }
            Ok(Token::Delim('/')) => {
                let right = parse_calc_value(input, mode, depth)?;
                left = CalcNode::Div(Box::new(left), Box::new(right));
            }
            _ => {
                input.reset(&state);
                break;
            }
        }
    }
    Ok(left)
}

fn parse_calc_value(input: &mut Parser<'_>, mode: CalcMode, depth: usize) -> Result<CalcNode, ()> {
    if depth >= MAX_CALC_DEPTH {
        return Err(());
    }
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Number { value, .. } => Ok(CalcNode::Number(value)),
        Token::Percentage { unit_value, .. } => {
            if matches!(mode, CalcMode::LengthOrPercent) {
                Ok(CalcNode::Dim(unit_value * 100.0, Unit::Percent))
            } else {
                Err(())
            }
        }
        Token::Dimension { value, ref unit, .. } => {
            if let Some(u) = Unit::from_str(unit) {
                Ok(CalcNode::Dim(value, u))
            } else if let Some(deg) = angle_to_deg(value, unit) {
                Ok(CalcNode::Angle(deg))
            } else {
                Err(())
            }
        }
        Token::Ident(ref id) => {
            if id.eq_ignore_ascii_case("pi") {
                Ok(CalcNode::Number(std::f32::consts::PI))
            } else if id.eq_ignore_ascii_case("e") {
                Ok(CalcNode::Number(std::f32::consts::E))
            } else {
                Err(())
            }
        }
        Token::ParenthesisBlock => input
            .parse_nested_block(|p| -> Result<CalcNode, cssparser::ParseError<()>> {
                let n = parse_calc_sum(p, mode, depth + 1)
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                p.expect_exhausted()
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                Ok(n)
            })
            .map_err(|_| ()),
        Token::Function(ref name) if is_math_fn(name) => {
            let fn_name = name.to_ascii_lowercase();
            parse_math_fn(input, &fn_name, mode, depth + 1)
        }
        _ => Err(()),
    }
}
