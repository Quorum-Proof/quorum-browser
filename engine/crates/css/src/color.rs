//! CSS Color Level 4 & 5 parsing, space conversion, and `color-mix()`.

use crate::calc::{parse_angle_deg, parse_number, parse_number_or_pct_unit};
use anvil_types::Color;
use cssparser::{Parser, Token};

const MAX_COLOR_MIX_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CssColor {
    Rgba(Color),
    CurrentColor,
    Mix(Box<ColorMix>),
    LightDark(Box<CssColor>, Box<CssColor>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MixSpace {
    Srgb,
    SrgbLinear,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColorMix {
    pub(crate) space: MixSpace,
    pub(crate) hue: HueMethod,
    pub(crate) c1: CssColor,
    pub(crate) p1: Option<f32>,
    pub(crate) c2: CssColor,
    pub(crate) p2: Option<f32>,
}

impl CssColor {
    #[allow(dead_code)]
    pub(crate) fn resolve(&self, current_color: Color) -> Color {
        self.resolve_with_scheme(current_color, false)
    }

    pub(crate) fn resolve_with_scheme(&self, current_color: Color, dark: bool) -> Color {
        match self {
            Self::Rgba(c) => *c,
            Self::CurrentColor => current_color,
            Self::Mix(mix) => {
                let a = mix.c1.resolve_with_scheme(current_color, dark);
                let b = mix.c2.resolve_with_scheme(current_color, dark);
                eval_color_mix(mix.space, mix.hue, a, mix.p1, b, mix.p2)
            }
            Self::LightDark(light, dark_c) => {
                if dark {
                    dark_c.resolve_with_scheme(current_color, dark)
                } else {
                    light.resolve_with_scheme(current_color, dark)
                }
            }
        }
    }
}

pub(crate) fn parse_color(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    parse_color_depth(input, 0)
}

fn parse_color_depth(input: &mut Parser<'_>, depth: usize) -> Result<CssColor, ()> {
    if depth > MAX_COLOR_MIX_DEPTH {
        return Err(());
    }
    let state = input.state();
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Ident(ref ident) => {
            if ident.eq_ignore_ascii_case("transparent") {
                Ok(CssColor::Rgba(Color::TRANSPARENT))
            } else if ident.eq_ignore_ascii_case("currentcolor") {
                Ok(CssColor::CurrentColor)
            } else if let Ok((r, g, b)) = cssparser::color::parse_named_color(ident) {
                Ok(CssColor::Rgba(Color { r, g, b, a: 255 }))
            } else {
                input.reset(&state);
                Err(())
            }
        }
        Token::IDHash(ref val) | Token::Hash(ref val) => {
            let (r, g, b, a) = cssparser::color::parse_hash_color(val.as_bytes()).map_err(|_| ())?;
            Ok(CssColor::Rgba(Color {
                r,
                g,
                b,
                a: float_to_u8(a),
            }))
        }
        Token::Function(ref name) => {
            let fn_name = name.to_ascii_lowercase();
            let res = input
                .parse_nested_block(|p| -> Result<CssColor, cssparser::ParseError<()>> {
                    let c = match fn_name.as_str() {
                        "rgb" | "rgba" => parse_rgb_args(p),
                        "hsl" | "hsla" => parse_hsl_args(p),
                        "hwb" => parse_hwb_args(p),
                        "oklab" => parse_oklab_args(p),
                        "oklch" => parse_oklch_args(p),
                        "color" => parse_color_fn_args(p),
                        "color-mix" => parse_color_mix_args(p, depth + 1),
                        "light-dark" => parse_light_dark_args(p, depth + 1),
                        _ => Err(()),
                    }
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_exhausted()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    Ok(c)
                })
                .map_err(|_| ());
            if res.is_err() {
                input.reset(&state);
            }
            res
        }
        _ => {
            input.reset(&state);
            Err(())
        }
    }
}

/// Legacy HTML color attribute parser (`bgcolor`, `text`, `color`).
pub(crate) fn parse_legacy_html_color(raw: &str) -> Option<Color> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Color::TRANSPARENT);
    }
    if let Ok((r, g, b)) = cssparser::color::parse_named_color(s) {
        return Some(Color { r, g, b, a: 255 });
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Ok((r, g, b, a)) = cssparser::color::parse_hash_color(hex.as_bytes()) {
            return Some(Color {
                r,
                g,
                b,
                a: float_to_u8(a),
            });
        }
    }
    let mut p = Parser::new(s);
    if let Ok(CssColor::Rgba(c)) = parse_color(&mut p) {
        if p.expect_exhausted().is_ok() {
            return Some(c);
        }
    }
    None
}

fn parse_none_or<T>(
    input: &mut Parser<'_>,
    f: impl FnOnce(&mut Parser<'_>) -> Result<T, ()>,
    default: T,
) -> Result<T, ()> {
    if input
        .try_parse(|p| p.expect_ident_matching("none"))
        .is_ok()
    {
        Ok(default)
    } else {
        f(input)
    }
}

fn parse_alpha(input: &mut Parser<'_>) -> Result<f32, ()> {
    let v = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?;
    Ok(v.clamp(0.0, 1.0))
}

fn parse_optional_slash_alpha(input: &mut Parser<'_>) -> Result<f32, ()> {
    if input.try_parse(|p| p.expect_delim('/')).is_ok() {
        parse_alpha(input)
    } else {
        Ok(1.0)
    }
}

fn parse_rgb_channel(input: &mut Parser<'_>) -> Result<u8, ()> {
    let v = parse_none_or(input, |p| parse_number_or_pct_unit(p, 255.0), 0.0)?;
    Ok(v.round().clamp(0.0, 255.0) as u8)
}

fn parse_rgb_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let r = parse_rgb_channel(input)?;
    let comma = input.try_parse(|p| p.expect_comma()).is_ok();
    let g = parse_rgb_channel(input)?;
    if comma {
        input.expect_comma().map_err(|_| ())?;
    }
    let b = parse_rgb_channel(input)?;
    let a = if comma {
        if input.try_parse(|p| p.expect_comma()).is_ok() {
            parse_alpha(input)?
        } else {
            1.0
        }
    } else {
        parse_optional_slash_alpha(input)?
    };
    Ok(CssColor::Rgba(Color {
        r,
        g,
        b,
        a: float_to_u8(a),
    }))
}

fn parse_hsl_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let h = parse_none_or(input, |p| parse_angle_deg(p, true), 0.0)?;
    let comma = input.try_parse(|p| p.expect_comma()).is_ok();
    let s = parse_none_or(input, |p| parse_number_or_pct_unit(p, 100.0), 0.0)?.clamp(0.0, 100.0);
    if comma {
        input.expect_comma().map_err(|_| ())?;
    }
    let l = parse_none_or(input, |p| parse_number_or_pct_unit(p, 100.0), 0.0)?.clamp(0.0, 100.0);
    let a = if comma {
        if input.try_parse(|p| p.expect_comma()).is_ok() {
            parse_alpha(input)?
        } else {
            1.0
        }
    } else {
        parse_optional_slash_alpha(input)?
    };
    let (r, g, b) = hsl_to_srgb(h, s / 100.0, l / 100.0);
    Ok(CssColor::Rgba(srgb_f32_to_color(r, g, b, a)))
}

fn parse_hwb_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let h = parse_none_or(input, |p| parse_angle_deg(p, true), 0.0)?;
    let w = parse_none_or(input, |p| parse_number_or_pct_unit(p, 100.0), 0.0)? / 100.0;
    let b = parse_none_or(input, |p| parse_number_or_pct_unit(p, 100.0), 0.0)? / 100.0;
    let a = parse_optional_slash_alpha(input)?;
    let (r, g, bl) = hwb_to_srgb(h, w.max(0.0), b.max(0.0));
    Ok(CssColor::Rgba(srgb_f32_to_color(r, g, bl, a)))
}

fn parse_oklab_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let l = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?.clamp(0.0, 1.0);
    let a = parse_none_or(input, |p| parse_number_or_pct_unit(p, 0.4), 0.0)?;
    let b = parse_none_or(input, |p| parse_number_or_pct_unit(p, 0.4), 0.0)?;
    let alpha = parse_optional_slash_alpha(input)?;
    let (r, g, bl) = oklab_to_srgb(l, a, b);
    Ok(CssColor::Rgba(srgb_f32_to_color(r, g, bl, alpha)))
}

fn parse_oklch_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let l = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?.clamp(0.0, 1.0);
    let c = parse_none_or(input, |p| parse_number_or_pct_unit(p, 0.4), 0.0)?.max(0.0);
    let h = parse_none_or(input, |p| parse_angle_deg(p, true), 0.0)?;
    let alpha = parse_optional_slash_alpha(input)?;
    let h_rad = h.to_radians();
    let (r, g, bl) = oklab_to_srgb(l, c * h_rad.cos(), c * h_rad.sin());
    Ok(CssColor::Rgba(srgb_f32_to_color(r, g, bl, alpha)))
}

fn parse_color_fn_args(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    let space = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    let c1 = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?;
    let c2 = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?;
    let c3 = parse_none_or(input, |p| parse_number_or_pct_unit(p, 1.0), 0.0)?;
    let alpha = parse_optional_slash_alpha(input)?;
    let (r, g, b) = match space.as_str() {
        "srgb" => (c1, c2, c3),
        "srgb-linear" => (linear_to_srgb(c1), linear_to_srgb(c2), linear_to_srgb(c3)),
        "display-p3" => {
            let lr = srgb_to_linear(c1);
            let lg = srgb_to_linear(c2);
            let lb = srgb_to_linear(c3);
            let sr = 1.2249401 * lr - 0.2249402 * lg;
            let sg = -0.0420569 * lr + 1.0420571 * lg;
            let sb = -0.0196376 * lr - 0.0786361 * lg + 1.0982736 * lb;
            (linear_to_srgb(sr), linear_to_srgb(sg), linear_to_srgb(sb))
        }
        _ => return Err(()),
    };
    Ok(CssColor::Rgba(srgb_f32_to_color(r, g, b, alpha)))
}

fn parse_light_dark_args(input: &mut Parser<'_>, depth: usize) -> Result<CssColor, ()> {
    let light = parse_color_depth(input, depth)?;
    input.expect_comma().map_err(|_| ())?;
    let dark = parse_color_depth(input, depth)?;
    Ok(CssColor::LightDark(Box::new(light), Box::new(dark)))
}

fn parse_color_mix_args(input: &mut Parser<'_>, depth: usize) -> Result<CssColor, ()> {
    input.expect_ident_matching("in").map_err(|_| ())?;
    let space_ident = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    let space = match space_ident.as_str() {
        "srgb" => MixSpace::Srgb,
        "srgb-linear" => MixSpace::SrgbLinear,
        "oklab" => MixSpace::Oklab,
        "oklch" => MixSpace::Oklch,
        "hsl" => MixSpace::Hsl,
        "hwb" => MixSpace::Hwb,
        _ => return Err(()),
    };
    let hue = if matches!(space, MixSpace::Oklch | MixSpace::Hsl | MixSpace::Hwb) {
        let method = input.try_parse(|p| -> Result<HueMethod, cssparser::ParseError<()>> {
            let m = p
                .expect_ident()
                .map_err(|_| cssparser::ParseError::unexpected_token())?
                .to_ascii_lowercase();
            let hm = match m.as_str() {
                "shorter" => HueMethod::Shorter,
                "longer" => HueMethod::Longer,
                "increasing" => HueMethod::Increasing,
                "decreasing" => HueMethod::Decreasing,
                _ => return Err(cssparser::ParseError::unexpected_token()),
            };
            p.expect_ident_matching("hue")
                .map_err(|_| cssparser::ParseError::unexpected_token())?;
            Ok(hm)
        });
        method.unwrap_or(HueMethod::Shorter)
    } else {
        HueMethod::Shorter
    };

    input.expect_comma().map_err(|_| ())?;
    let (c1, p1) = parse_mix_component(input, depth)?;
    input.expect_comma().map_err(|_| ())?;
    let (c2, p2) = parse_mix_component(input, depth)?;

    if let (Some(a), Some(b)) = (p1, p2) {
        if a + b <= 0.0 {
            return Err(());
        }
    }

    match (&c1, &c2) {
        (CssColor::Rgba(a), CssColor::Rgba(b)) => {
            Ok(CssColor::Rgba(eval_color_mix(space, hue, *a, p1, *b, p2)))
        }
        _ => Ok(CssColor::Mix(Box::new(ColorMix {
            space,
            hue,
            c1,
            p1,
            c2,
            p2,
        }))),
    }
}

fn parse_mix_component(input: &mut Parser<'_>, depth: usize) -> Result<(CssColor, Option<f32>), ()> {
    let parse_pct = |p: &mut Parser<'_>| -> Result<f32, cssparser::ParseError<()>> {
        let pct = p
            .expect_percentage()
            .map_err(|_| cssparser::ParseError::unexpected_token())?
            * 100.0;
        if (0.0..=100.0).contains(&pct) {
            Ok(pct)
        } else {
            Err(cssparser::ParseError::unexpected_token())
        }
    };
    if let Ok(pct) = input.try_parse(parse_pct) {
        let c = parse_color_depth(input, depth)?;
        Ok((c, Some(pct)))
    } else {
        let c = parse_color_depth(input, depth)?;
        let pct = input.try_parse(parse_pct).ok();
        Ok((c, pct))
    }
}

fn eval_color_mix(
    space: MixSpace,
    hue_method: HueMethod,
    c1: Color,
    p1: Option<f32>,
    c2: Color,
    p2: Option<f32>,
) -> Color {
    let (w1_raw, w2_raw) = match (p1, p2) {
        (None, None) => (50.0, 50.0),
        (Some(a), None) => (a, 100.0 - a),
        (None, Some(b)) => (100.0 - b, b),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = w1_raw + w2_raw;
    if sum <= 0.0 {
        return Color::TRANSPARENT;
    }
    let alpha_mult = if sum < 100.0 { sum / 100.0 } else { 1.0 };
    let w1 = w1_raw / sum;
    let w2 = w2_raw / sum;

    let a1 = c1.a as f32 / 255.0;
    let a2 = c2.a as f32 / 255.0;
    let a_interp = a1 * w1 + a2 * w2;
    let a_out = (a_interp * alpha_mult).clamp(0.0, 1.0);
    if a_interp <= 1e-6 {
        return Color::TRANSPARENT;
    }

    let r1 = c1.r as f32 / 255.0;
    let g1 = c1.g as f32 / 255.0;
    let b1 = c1.b as f32 / 255.0;
    let r2 = c2.r as f32 / 255.0;
    let g2 = c2.g as f32 / 255.0;
    let b2 = c2.b as f32 / 255.0;

    let (ro, go, bo) = match space {
        MixSpace::Srgb => {
            let r = (r1 * a1 * w1 + r2 * a2 * w2) / a_interp;
            let g = (g1 * a1 * w1 + g2 * a2 * w2) / a_interp;
            let b = (b1 * a1 * w1 + b2 * a2 * w2) / a_interp;
            (r, g, b)
        }
        MixSpace::SrgbLinear => {
            let lr = (srgb_to_linear(r1) * a1 * w1 + srgb_to_linear(r2) * a2 * w2) / a_interp;
            let lg = (srgb_to_linear(g1) * a1 * w1 + srgb_to_linear(g2) * a2 * w2) / a_interp;
            let lb = (srgb_to_linear(b1) * a1 * w1 + srgb_to_linear(b2) * a2 * w2) / a_interp;
            (linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb))
        }
        MixSpace::Oklab => {
            let (l1, oa1, ob1) = srgb_to_oklab(r1, g1, b1);
            let (l2, oa2, ob2) = srgb_to_oklab(r2, g2, b2);
            let l = (l1 * a1 * w1 + l2 * a2 * w2) / a_interp;
            let oa = (oa1 * a1 * w1 + oa2 * a2 * w2) / a_interp;
            let ob = (ob1 * a1 * w1 + ob2 * a2 * w2) / a_interp;
            oklab_to_srgb(l, oa, ob)
        }
        MixSpace::Oklch => {
            let (l1, ch1, h1) = srgb_to_oklch(r1, g1, b1);
            let (l2, ch2, h2) = srgb_to_oklch(r2, g2, b2);
            let l = (l1 * a1 * w1 + l2 * a2 * w2) / a_interp;
            let ch = (ch1 * a1 * w1 + ch2 * a2 * w2) / a_interp;
            let h = interp_hue(h1, h2, ch1 < 1e-5, ch2 < 1e-5, w2, hue_method);
            let hr = h.to_radians();
            oklab_to_srgb(l, ch * hr.cos(), ch * hr.sin())
        }
        MixSpace::Hsl => {
            let (h1, s1, l1) = srgb_to_hsl(r1, g1, b1);
            let (h2, s2, l2) = srgb_to_hsl(r2, g2, b2);
            let s = (s1 * a1 * w1 + s2 * a2 * w2) / a_interp;
            let l = (l1 * a1 * w1 + l2 * a2 * w2) / a_interp;
            let h = interp_hue(h1, h2, s1 < 1e-5, s2 < 1e-5, w2, hue_method);
            hsl_to_srgb(h, s, l)
        }
        MixSpace::Hwb => {
            let (h1, wh1, bl1) = srgb_to_hwb(r1, g1, b1);
            let (h2, wh2, bl2) = srgb_to_hwb(r2, g2, b2);
            let wh = (wh1 * a1 * w1 + wh2 * a2 * w2) / a_interp;
            let bl = (bl1 * a1 * w1 + bl2 * a2 * w2) / a_interp;
            let h = interp_hue(h1, h2, wh1 + bl1 >= 0.9999, wh2 + bl2 >= 0.9999, w2, hue_method);
            hwb_to_srgb(h, wh, bl)
        }
    };

    srgb_f32_to_color(ro, go, bo, a_out)
}

fn interp_hue(h1: f32, h2: f32, achromatic1: bool, achromatic2: bool, t: f32, m: HueMethod) -> f32 {
    if achromatic1 && achromatic2 {
        return 0.0;
    }
    if achromatic1 {
        return h2;
    }
    if achromatic2 {
        return h1;
    }
    let mut a = h1.rem_euclid(360.0);
    let mut b = h2.rem_euclid(360.0);
    let diff = b - a;
    match m {
        HueMethod::Shorter => {
            if diff > 180.0 {
                a += 360.0;
            } else if diff < -180.0 {
                b += 360.0;
            }
        }
        HueMethod::Longer => {
            if diff > 0.0 && diff < 180.0 {
                a += 360.0;
            } else if diff > -180.0 && diff <= 0.0 {
                b += 360.0;
            }
        }
        HueMethod::Increasing => {
            if b < a {
                b += 360.0;
            }
        }
        HueMethod::Decreasing => {
            if a < b {
                a += 360.0;
            }
        }
    }
    (a + (b - a) * t).rem_euclid(360.0)
}

#[inline]
fn float_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn srgb_f32_to_color(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color {
        r: float_to_u8(r),
        g: float_to_u8(g),
        b: float_to_u8(b),
        a: float_to_u8(a),
    }
}

fn hsl_to_srgb(h_deg: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = h_deg.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (r + m, g + m, b + m)
}

fn srgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) * 0.5;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l)
}

fn hwb_to_srgb(h_deg: f32, w: f32, b: f32) -> (f32, f32, f32) {
    if w + b >= 1.0 {
        let gray = w / (w + b);
        return (gray, gray, gray);
    }
    let (r, g, bl) = hsl_to_srgb(h_deg, 1.0, 0.5);
    let scale = 1.0 - w - b;
    (r * scale + w, g * scale + w, bl * scale + w)
}

fn srgb_to_hwb(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (h, _, _) = srgb_to_hsl(r, g, b);
    let w = r.min(g).min(b);
    let bl = 1.0 - r.max(g).max(b);
    (h, w, bl)
}

fn srgb_to_linear(c: f32) -> f32 {
    let sign = c.signum();
    let a = c.abs();
    let lin = if a <= 0.04045 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    sign * lin
}

fn linear_to_srgb(c: f32) -> f32 {
    let sign = c.signum();
    let a = c.abs();
    let enc = if a <= 0.0031308 {
        12.92 * a
    } else {
        1.055 * a.powf(1.0 / 2.4) - 0.055
    };
    sign * enc
}

fn oklab_to_srgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let (l, a, b) = (l as f64, a as f64, b as f64);
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;

    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;

    let lr = (4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3) as f32;
    let lg = (-1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3) as f32;
    let lb = (-0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3) as f32;

    (linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb))
}

fn srgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lr = srgb_to_linear(r) as f64;
    let lg = srgb_to_linear(g) as f64;
    let lb = srgb_to_linear(b) as f64;

    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();

    let big_l = (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s) as f32;
    let oa = (1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s) as f32;
    let ob = (0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s) as f32;
    (big_l, oa, ob)
}

fn srgb_to_oklch(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (l, a, ob) = srgb_to_oklab(r, g, b);
    let c = (a * a + ob * ob).sqrt();
    let h = ob.atan2(a).to_degrees().rem_euclid(360.0);
    (l, c, h)
}

/// Kept public for unit testing numeric parser interaction.
#[allow(dead_code)]
pub(crate) fn parse_channel_number(input: &mut Parser<'_>) -> Result<f32, ()> {
    parse_number(input)
}
