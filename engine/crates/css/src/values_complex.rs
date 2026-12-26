//! Complex CSS property value parsers: backgrounds/gradients, shadows, grid, transforms, font shorthand, content.

use crate::calc::{
    parse_angle_deg, parse_length_or_pct, parse_number, parse_number_or_pct_unit, CalcNode,
    LengthExpr, Unit,
};
use crate::color::{parse_color, CssColor};
use crate::property::*;
use crate::values::{
    parse_font_family_list, parse_font_size, parse_font_weight, parse_line_height, resolve_url,
};
use crate::values_effects::{parse_bg_attachment_single, parse_bg_box_single};
use anvil_types::{
    BackgroundAttachment, BackgroundBox, GridLine, LinearDirection, RadialExtent,
};
use cssparser::{Parser, Token};

// ---------------------------------------------------------------------------
// Backgrounds & Gradients
// ---------------------------------------------------------------------------

pub(crate) fn parse_bg_image_list(
    input: &mut Parser<'_>,
    base_url: &str,
) -> Result<Vec<BgImageSpec>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_image_single(input, base_url)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn parse_bg_image_single(
    input: &mut Parser<'_>,
    base_url: &str,
) -> Result<BgImageSpec, ()> {
    let state = input.state();
    if input
        .try_parse(|p| p.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(BgImageSpec::None);
    }
    if let Ok(raw_url) = input.try_parse(|p| p.expect_url()) {
        return Ok(BgImageSpec::Url(resolve_url(base_url, &raw_url)));
    }
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Function(ref name) => {
            let lname = name.to_ascii_lowercase();
            let res = input
                .parse_nested_block(|p| -> Result<BgImageSpec, cssparser::ParseError<()>> {
                    let img = match lname.as_str() {
                        "url" => {
                            let s = p
                                .expect_string()
                                .map_err(|_| cssparser::ParseError::unexpected_token())?;
                            let resolved = resolve_url(base_url, s);
                            Ok(BgImageSpec::Url(resolved))
                        }
                        "linear-gradient" => parse_linear_gradient(p, false),
                        "repeating-linear-gradient" => parse_linear_gradient(p, true),
                        "radial-gradient" => parse_radial_gradient(p, false),
                        "repeating-radial-gradient" => parse_radial_gradient(p, true),
                        "conic-gradient" => parse_conic_gradient(p, false),
                        "repeating-conic-gradient" => parse_conic_gradient(p, true),
                        _ => Err(()),
                    }
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_exhausted()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    Ok(img)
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

fn skip_color_interpolation_method(input: &mut Parser<'_>) -> bool {
    input
        .try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
            let err = || cssparser::ParseError::unexpected_token();
            p.expect_ident_matching("in").map_err(|_| err())?;
            let space = p.expect_ident().map_err(|_| err())?.to_ascii_lowercase();
            let polar = matches!(space.as_str(), "hsl" | "hwb" | "lch" | "oklch");
            let rect = matches!(
                space.as_str(),
                "srgb" | "srgb-linear" | "display-p3" | "a98-rgb" | "prophoto-rgb" | "rec2020"
                    | "lab" | "oklab" | "xyz" | "xyz-d50" | "xyz-d65"
            );
            if !polar && !rect {
                return Err(err());
            }
            if polar {
                let _ = p.try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
                    let m = p.expect_ident().map_err(|_| err())?.to_ascii_lowercase();
                    if matches!(m.as_str(), "shorter" | "longer" | "increasing" | "decreasing") {
                        p.expect_ident_matching("hue").map_err(|_| err())?;
                        Ok(())
                    } else {
                        Err(err())
                    }
                });
            }
            Ok(())
        })
        .is_ok()
}

fn parse_linear_gradient(input: &mut Parser<'_>, repeating: bool) -> Result<BgImageSpec, ()> {
    let mut dir = LinearDirection::Angle(180.0);
    let _ = input.try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
        let err = || cssparser::ParseError::unexpected_token();
        let mut saw_dir = false;
        let mut saw_interp = false;
        let mut parsed_dir = dir;
        loop {
            if p.try_parse(|p| p.expect_comma()).is_ok() {
                if saw_dir || saw_interp {
                    dir = parsed_dir;
                    return Ok(());
                }
                return Err(err());
            }
            if !saw_interp && skip_color_interpolation_method(p) {
                saw_interp = true;
                continue;
            }
            if !saw_dir {
                if p.try_parse(|p| p.expect_ident_matching("to")).is_ok() {
                    let s1 = p.expect_ident().map_err(|_| err())?.to_ascii_lowercase();
                    let s2 = p
                        .try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase()))
                        .ok();
                    parsed_dir = match (s1.as_str(), s2.as_deref()) {
                        ("top", None) => LinearDirection::Angle(0.0),
                        ("right", None) => LinearDirection::Angle(90.0),
                        ("bottom", None) => LinearDirection::Angle(180.0),
                        ("left", None) => LinearDirection::Angle(270.0),
                        ("top", Some("right")) | ("right", Some("top")) => {
                            LinearDirection::Corner { to_right: true, to_bottom: false }
                        }
                        ("bottom", Some("right")) | ("right", Some("bottom")) => {
                            LinearDirection::Corner { to_right: true, to_bottom: true }
                        }
                        ("bottom", Some("left")) | ("left", Some("bottom")) => {
                            LinearDirection::Corner { to_right: false, to_bottom: true }
                        }
                        ("top", Some("left")) | ("left", Some("top")) => {
                            LinearDirection::Corner { to_right: false, to_bottom: false }
                        }
                        _ => return Err(err()),
                    };
                    saw_dir = true;
                    continue;
                }
                if let Ok(a) = p.try_parse(|p| parse_angle_deg(p, false).map_err(|_| err())) {
                    parsed_dir = LinearDirection::Angle(a);
                    saw_dir = true;
                    continue;
                }
            }
            return Err(err());
        }
    });
    let stops = parse_color_stops(input)?;
    Ok(BgImageSpec::Linear {
        dir,
        stops,
        repeating,
    })
}

fn parse_radial_gradient(input: &mut Parser<'_>, repeating: bool) -> Result<BgImageSpec, ()> {
    let mut circle: Option<bool> = None;
    let mut size: Option<RadialSizeSpec> = None;
    let mut center = (
        LengthExpr::Dim(50.0, Unit::Percent),
        LengthExpr::Dim(50.0, Unit::Percent),
    );

    let _ = input.try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
        let err = || cssparser::ParseError::unexpected_token();
        let mut saw_any = false;
        let mut saw_at = false;
        let mut parsed_circle = None;
        let mut parsed_size: Option<RadialSizeSpec> = None;
        let mut parsed_center = (
            LengthExpr::Dim(50.0, Unit::Percent),
            LengthExpr::Dim(50.0, Unit::Percent),
        );
        loop {
            if p.try_parse(|p| p.expect_comma()).is_ok() {
                if saw_any {
                    circle = parsed_circle;
                    size = parsed_size;
                    center = parsed_center;
                    return Ok(());
                }
                return Err(err());
            }
            if skip_color_interpolation_method(p) {
                saw_any = true;
                continue;
            }
            if !saw_at && p.try_parse(|p| p.expect_ident_matching("at")).is_ok() {
                parsed_center = parse_bg_position_pair(p).map_err(|_| err())?;
                saw_at = true;
                saw_any = true;
                continue;
            }
            if !saw_at && parsed_circle.is_none() {
                if p.try_parse(|p| p.expect_ident_matching("circle")).is_ok() {
                    parsed_circle = Some(true);
                    saw_any = true;
                    continue;
                }
                if p.try_parse(|p| p.expect_ident_matching("ellipse")).is_ok() {
                    parsed_circle = Some(false);
                    saw_any = true;
                    continue;
                }
            }
            if !saw_at && parsed_size.is_none() {
                if let Ok(ext) = p.try_parse(|p| -> Result<RadialExtent, cssparser::ParseError<()>> {
                    let ident = p.expect_ident().map_err(|_| err())?.to_ascii_lowercase();
                    match ident.as_str() {
                        "closest-side" => Ok(RadialExtent::ClosestSide),
                        "farthest-side" => Ok(RadialExtent::FarthestSide),
                        "closest-corner" => Ok(RadialExtent::ClosestCorner),
                        "farthest-corner" => Ok(RadialExtent::FarthestCorner),
                        _ => Err(err()),
                    }
                }) {
                    parsed_size = Some(RadialSizeSpec::Extent(ext));
                    saw_any = true;
                    continue;
                }
                if let Ok(first) = p.try_parse(|p| -> Result<LengthExpr, cssparser::ParseError<()>> {
                    let l = parse_length_or_pct(p, true).map_err(|_| err())?;
                    if !l.is_non_negative_guaranteed() {
                        return Err(err());
                    }
                    Ok(l)
                }) {
                    if let Ok(second) = p.try_parse(|p| -> Result<LengthExpr, cssparser::ParseError<()>> {
                        let l = parse_length_or_pct(p, true).map_err(|_| err())?;
                        if !l.is_non_negative_guaranteed() {
                            return Err(err());
                        }
                        Ok(l)
                    }) {
                        if parsed_circle == Some(true) {
                            return Err(err());
                        }
                        parsed_size = Some(RadialSizeSpec::EllipseRadii(first, second));
                    } else {
                        // Single radius is only valid for circles and cannot be a percentage.
                        if matches!(first, LengthExpr::Dim(_, Unit::Percent)) || parsed_circle == Some(false) {
                            return Err(err());
                        }
                        parsed_size = Some(RadialSizeSpec::CircleRadius(first));
                    }
                    saw_any = true;
                    continue;
                }
            }
            return Err(err());
        }
    });

    let final_size = size.unwrap_or(RadialSizeSpec::Extent(RadialExtent::FarthestCorner));
    let final_circle = match circle {
        Some(c) => c,
        None => matches!(final_size, RadialSizeSpec::CircleRadius(_)),
    };
    let stops = parse_color_stops(input)?;
    Ok(BgImageSpec::Radial {
        stops,
        circle: final_circle,
        size: final_size,
        center,
        repeating,
    })
}

fn parse_conic_gradient(input: &mut Parser<'_>, repeating: bool) -> Result<BgImageSpec, ()> {
    let mut from_angle = 0.0f32;
    let mut center = (
        LengthExpr::Dim(50.0, Unit::Percent),
        LengthExpr::Dim(50.0, Unit::Percent),
    );

    let _ = input.try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
        let err = || cssparser::ParseError::unexpected_token();
        let mut saw_any = false;
        let mut saw_from = false;
        let mut saw_at = false;
        let mut parsed_from = 0.0f32;
        let mut parsed_center = (
            LengthExpr::Dim(50.0, Unit::Percent),
            LengthExpr::Dim(50.0, Unit::Percent),
        );
        loop {
            if p.try_parse(|p| p.expect_comma()).is_ok() {
                if saw_any {
                    from_angle = parsed_from;
                    center = parsed_center;
                    return Ok(());
                }
                return Err(err());
            }
            if skip_color_interpolation_method(p) {
                saw_any = true;
                continue;
            }
            if !saw_from && !saw_at && p.try_parse(|p| p.expect_ident_matching("from")).is_ok() {
                parsed_from = parse_angle_deg(p, false).map_err(|_| err())?;
                saw_from = true;
                saw_any = true;
                continue;
            }
            if !saw_at && p.try_parse(|p| p.expect_ident_matching("at")).is_ok() {
                parsed_center = parse_bg_position_pair(p).map_err(|_| err())?;
                saw_at = true;
                saw_any = true;
                continue;
            }
            return Err(err());
        }
    });

    let stops = parse_conic_color_stops(input)?;
    Ok(BgImageSpec::Conic {
        from_angle,
        center,
        stops,
        repeating,
    })
}

fn parse_color_stops(input: &mut Parser<'_>) -> Result<Vec<ColorStopSpec>, ()> {
    let mut stops = Vec::new();
    let mut prev_was_hint = false;
    loop {
        if !stops.is_empty() && !prev_was_hint {
            // Optional color transition hint (`<length-percentage>` between two stops).
            let st = input.state();
            if let Ok(_hint) = input.try_parse(|p| -> Result<LengthExpr, cssparser::ParseError<()>> {
                let l = parse_length_or_pct(p, true)
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                p.expect_comma()
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                Ok(l)
            }) {
                prev_was_hint = true;
                continue;
            }
            input.reset(&st);
        }
        prev_was_hint = false;
        let color = parse_color(input)?;
        let p1 = parse_stop_len(input);
        let p2 = if p1.is_some() {
            parse_stop_len(input)
        } else {
            None
        };
        stops.push(ColorStopSpec {
            color: color.clone(),
            pos: p1,
        });
        if let Some(second) = p2 {
            stops.push(ColorStopSpec {
                color,
                pos: Some(second),
            });
        }
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    if stops.len() < 2 {
        return Err(());
    }
    Ok(stops)
}

fn parse_stop_len(input: &mut Parser<'_>) -> Option<LengthExpr> {
    input
        .try_parse(|p| {
            parse_length_or_pct(p, true)
                .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
        })
        .ok()
}

fn parse_conic_color_stops(input: &mut Parser<'_>) -> Result<Vec<ColorStopSpec>, ()> {
    let mut stops = Vec::new();
    let mut prev_was_hint = false;
    loop {
        if !stops.is_empty() && !prev_was_hint {
            let st = input.state();
            if let Ok(_hint) = input.try_parse(|p| -> Result<LengthExpr, cssparser::ParseError<()>> {
                let a = parse_conic_stop_pos(p)
                    .ok_or_else(cssparser::ParseError::unexpected_token)?;
                p.expect_comma()
                    .map_err(|_| cssparser::ParseError::unexpected_token())?;
                Ok(a)
            }) {
                prev_was_hint = true;
                continue;
            }
            input.reset(&st);
        }
        prev_was_hint = false;
        let color = parse_color(input)?;
        let p1 = parse_conic_stop_pos(input);
        let p2 = if p1.is_some() {
            parse_conic_stop_pos(input)
        } else {
            None
        };
        stops.push(ColorStopSpec {
            color: color.clone(),
            pos: p1,
        });
        if let Some(second) = p2 {
            stops.push(ColorStopSpec {
                color,
                pos: Some(second),
            });
        }
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    if stops.len() < 2 {
        return Err(());
    }
    Ok(stops)
}

fn parse_conic_stop_pos(input: &mut Parser<'_>) -> Option<LengthExpr> {
    input
        .try_parse(|p| -> Result<LengthExpr, cssparser::ParseError<()>> {
            let err = || cssparser::ParseError::unexpected_token();
            let st = p.state();
            if let Ok(Token::Percentage { unit_value, .. }) = p.next() {
                return Ok(LengthExpr::Dim(*unit_value * 100.0, Unit::Percent));
            }
            p.reset(&st);
            let deg = parse_angle_deg(p, false).map_err(|_| err())?;
            Ok(LengthExpr::Dim(deg * 100.0 / 360.0, Unit::Percent))
        })
        .ok()
}

pub(crate) fn parse_bg_size_list(input: &mut Parser<'_>) -> Result<Vec<BgSizeSpec>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_size_single(input)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn parse_bg_size_single(input: &mut Parser<'_>) -> Result<BgSizeSpec, ()> {
    if input.try_parse(|p| p.expect_ident_matching("cover")).is_ok() {
        return Ok(BgSizeSpec::Cover);
    }
    if input.try_parse(|p| p.expect_ident_matching("contain")).is_ok() {
        return Ok(BgSizeSpec::Contain);
    }
    let first = if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
        None
    } else {
        Some(parse_length_or_pct(input, true)?)
    };
    let second = if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
        Some(None)
    } else if let Ok(len) = input.try_parse(|p| parse_length_or_pct(p, true).map_err(|_| cssparser::ParseError::<()>::unexpected_token())) {
        Some(Some(len))
    } else {
        None
    };
    match (first, second) {
        (None, None) | (None, Some(None)) => Ok(BgSizeSpec::Auto),
        (w, Some(h)) => Ok(BgSizeSpec::Fixed(w, h)),
        (w, None) => Ok(BgSizeSpec::Fixed(w, None)),
    }
}

pub(crate) fn parse_bg_repeat_list(input: &mut Parser<'_>) -> Result<Vec<(bool, bool)>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_repeat_single(input)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn parse_bg_repeat_single(input: &mut Parser<'_>) -> Result<(bool, bool), ()> {
    let first = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match first.as_str() {
        "repeat-x" => Ok((true, false)),
        "repeat-y" => Ok((false, true)),
        "repeat" | "space" | "round" | "no-repeat" => {
            let rx = first != "no-repeat";
            let second = input
                .try_parse(|p| -> Result<bool, cssparser::ParseError<()>> {
                    let s = p
                        .expect_ident()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?
                        .to_ascii_lowercase();
                    match s.as_str() {
                        "repeat" | "space" | "round" => Ok(true),
                        "no-repeat" => Ok(false),
                        _ => Err(cssparser::ParseError::unexpected_token()),
                    }
                })
                .ok();
            Ok((rx, second.unwrap_or(rx)))
        }
        _ => Err(()),
    }
}

pub(crate) fn parse_bg_pos_axis_list(
    input: &mut Parser<'_>,
    horizontal: bool,
) -> Result<Vec<LengthExpr>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_pos_single_axis(input, horizontal)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

fn parse_bg_pos_single_axis(input: &mut Parser<'_>, horizontal: bool) -> Result<LengthExpr, ()> {
    if let Ok(len) = input.try_parse(|p| {
        parse_length_or_pct(p, true).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
    }) {
        return Ok(len);
    }
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match (horizontal, kw.as_str()) {
        (true, "left") | (false, "top") => Ok(LengthExpr::Dim(0.0, Unit::Percent)),
        (_, "center") => Ok(LengthExpr::Dim(50.0, Unit::Percent)),
        (true, "right") | (false, "bottom") => Ok(LengthExpr::Dim(100.0, Unit::Percent)),
        _ => Err(()),
    }
}

pub(crate) fn parse_bg_position_pair(input: &mut Parser<'_>) -> Result<(LengthExpr, LengthExpr), ()> {
    #[derive(Clone)]
    enum PosTok {
        Left,
        Right,
        Top,
        Bottom,
        Center,
        Len(LengthExpr),
    }
    let mut toks = Vec::new();
    while toks.len() < 4 {
        let parsed = input.try_parse(|p| -> Result<PosTok, cssparser::ParseError<()>> {
            if let Ok(len) = parse_length_or_pct(p, true) {
                return Ok(PosTok::Len(len));
            }
            let kw = p
                .expect_ident()
                .map_err(|_| cssparser::ParseError::unexpected_token())?
                .to_ascii_lowercase();
            match kw.as_str() {
                "left" => Ok(PosTok::Left),
                "right" => Ok(PosTok::Right),
                "top" => Ok(PosTok::Top),
                "bottom" => Ok(PosTok::Bottom),
                "center" => Ok(PosTok::Center),
                _ => Err(cssparser::ParseError::unexpected_token()),
            }
        });
        match parsed {
            Ok(t) => toks.push(t),
            Err(_) => break,
        }
    }
    if toks.is_empty() {
        return Err(());
    }
    let pct = |v: f32| LengthExpr::Dim(v, Unit::Percent);
    match toks.as_slice() {
        [PosTok::Left] => Ok((pct(0.0), pct(50.0))),
        [PosTok::Right] => Ok((pct(100.0), pct(50.0))),
        [PosTok::Top] => Ok((pct(50.0), pct(0.0))),
        [PosTok::Bottom] => Ok((pct(50.0), pct(100.0))),
        [PosTok::Center] => Ok((pct(50.0), pct(50.0))),
        [PosTok::Len(x)] => Ok((x.clone(), pct(50.0))),
        [a, b] => {
            let x_of = |t: &PosTok| -> Option<LengthExpr> {
                match t {
                    PosTok::Left => Some(pct(0.0)),
                    PosTok::Right => Some(pct(100.0)),
                    PosTok::Center => Some(pct(50.0)),
                    PosTok::Len(l) => Some(l.clone()),
                    _ => None,
                }
            };
            let y_of = |t: &PosTok| -> Option<LengthExpr> {
                match t {
                    PosTok::Top => Some(pct(0.0)),
                    PosTok::Bottom => Some(pct(100.0)),
                    PosTok::Center => Some(pct(50.0)),
                    PosTok::Len(l) => Some(l.clone()),
                    _ => None,
                }
            };
            if let (Some(x), Some(y)) = (x_of(a), y_of(b)) {
                Ok((x, y))
            } else if let (Some(y), Some(x)) = (y_of(a), x_of(b)) {
                Ok((x, y))
            } else {
                Err(())
            }
        }
        _ => {
            // 3 or 4 value syntax: extract x/y edges + offsets
            let mut x = pct(50.0);
            let mut y = pct(50.0);
            let mut i = 0;
            while i < toks.len() {
                match &toks[i] {
                    PosTok::Left => {
                        x = if let Some(PosTok::Len(l)) = toks.get(i + 1) {
                            i += 1;
                            l.clone()
                        } else {
                            pct(0.0)
                        };
                    }
                    PosTok::Right => {
                        x = if let Some(PosTok::Len(l)) = toks.get(i + 1) {
                            i += 1;
                            offset_from_100pct(l)
                        } else {
                            pct(100.0)
                        };
                    }
                    PosTok::Top => {
                        y = if let Some(PosTok::Len(l)) = toks.get(i + 1) {
                            i += 1;
                            l.clone()
                        } else {
                            pct(0.0)
                        };
                    }
                    PosTok::Bottom => {
                        y = if let Some(PosTok::Len(l)) = toks.get(i + 1) {
                            i += 1;
                            offset_from_100pct(l)
                        } else {
                            pct(100.0)
                        };
                    }
                    PosTok::Center => {}
                    PosTok::Len(_) => return Err(()),
                }
                i += 1;
            }
            Ok((x, y))
        }
    }
}

pub(crate) fn expand_background_shorthand(
    input: &mut Parser<'_>,
    base_url: &str,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut color = CssColor::Rgba(anvil_types::Color::TRANSPARENT);
    let mut images = Vec::new();
    let mut sizes = Vec::new();
    let mut pos_x = Vec::new();
    let mut pos_y = Vec::new();
    let mut repeats = Vec::new();
    let mut clips = Vec::new();
    let mut origins = Vec::new();
    let mut attachments = Vec::new();

    let mut layer_idx = 0usize;
    loop {
        let mut layer_color: Option<CssColor> = None;
        let mut layer_img: Option<BgImageSpec> = None;
        let mut layer_pos: Option<(LengthExpr, LengthExpr)> = None;
        let mut layer_size: Option<BgSizeSpec> = None;
        let mut layer_rep: Option<(bool, bool)> = None;
        let mut layer_attach: Option<BackgroundAttachment> = None;
        let mut layer_boxes: Vec<BackgroundBox> = Vec::new();
        let mut any = false;

        loop {
            if input.is_exhausted() {
                break;
            }
            let st = input.state();
            if input.try_parse(|p| p.expect_comma()).is_ok() {
                input.reset(&st);
                break;
            }
            if layer_img.is_none() {
                if let Ok(img) = input.try_parse(|p| {
                    parse_bg_image_single(p, base_url)
                        .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    layer_img = Some(img);
                    any = true;
                    continue;
                }
            }
            if layer_rep.is_none() {
                if let Ok(rep) = input.try_parse(|p| {
                    parse_bg_repeat_single(p)
                        .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    layer_rep = Some(rep);
                    any = true;
                    continue;
                }
            }
            if layer_attach.is_none() {
                if let Ok(att) = input.try_parse(|p| {
                    parse_bg_attachment_single(p)
                        .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    layer_attach = Some(att);
                    any = true;
                    continue;
                }
            }
            if layer_boxes.len() < 2 {
                if let Ok(b) = input.try_parse(|p| {
                    parse_bg_box_single(p, true)
                        .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    // `text` is only valid as background-clip (either alone or as the 2nd box).
                    if b == BackgroundBox::Text && layer_boxes.iter().any(|&x| x == BackgroundBox::Text) {
                        input.reset(&st);
                        return Err(());
                    }
                    layer_boxes.push(b);
                    any = true;
                    continue;
                }
            }
            if layer_color.is_none() {
                if let Ok(c) = input.try_parse(|p| {
                    parse_color(p).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    layer_color = Some(c);
                    any = true;
                    continue;
                }
            }
            if layer_pos.is_none() {
                if let Ok(pos) = input.try_parse(|p| {
                    parse_bg_position_pair(p)
                        .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    layer_pos = Some(pos);
                    any = true;
                    if input.try_parse(|p| p.expect_delim('/')).is_ok() {
                        layer_size = Some(parse_bg_size_single(input)?);
                    }
                    continue;
                }
            }
            return Err(());
        }

        if !any {
            return Err(());
        }

        let has_more = input.try_parse(|p| p.expect_comma()).is_ok();
        if layer_color.is_some() && has_more {
            // Color is only valid on the final layer
            return Err(());
        }
        if let Some(c) = layer_color {
            color = c;
        }
        let (origin, clip) = match layer_boxes.as_slice() {
            [] => (BackgroundBox::PaddingBox, BackgroundBox::BorderBox),
            [BackgroundBox::Text] => (BackgroundBox::PaddingBox, BackgroundBox::Text),
            [b] => (*b, *b),
            [BackgroundBox::Text, b] => (*b, BackgroundBox::Text),
            [a, b] => (*a, *b),
            _ => (BackgroundBox::PaddingBox, BackgroundBox::BorderBox),
        };
        images.push(layer_img.unwrap_or(BgImageSpec::None));
        sizes.push(layer_size.unwrap_or(BgSizeSpec::Auto));
        let (px, py) = layer_pos.unwrap_or((
            LengthExpr::Dim(0.0, Unit::Percent),
            LengthExpr::Dim(0.0, Unit::Percent),
        ));
        pos_x.push(px);
        pos_y.push(py);
        repeats.push(layer_rep.unwrap_or((true, true)));
        origins.push(origin);
        clips.push(clip);
        attachments.push(layer_attach.unwrap_or(BackgroundAttachment::Scroll));

        layer_idx += 1;
        if !has_more {
            break;
        }
        if layer_idx > 64 {
            return Err(());
        }
    }

    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundColor,
        value: LonghandValue::Specified(SpecifiedValue::Color(color)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundImage,
        value: LonghandValue::Specified(SpecifiedValue::BgImages(images)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundSize,
        value: LonghandValue::Specified(SpecifiedValue::BgSizes(sizes)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundPositionX,
        value: LonghandValue::Specified(SpecifiedValue::BgPosList(pos_x)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundPositionY,
        value: LonghandValue::Specified(SpecifiedValue::BgPosList(pos_y)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundRepeat,
        value: LonghandValue::Specified(SpecifiedValue::BgRepeats(repeats)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundOrigin,
        value: LonghandValue::Specified(SpecifiedValue::BgBoxes(origins)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundClip,
        value: LonghandValue::Specified(SpecifiedValue::BgBoxes(clips)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::BackgroundAttachment,
        value: LonghandValue::Specified(SpecifiedValue::BgAttachments(attachments)),
        important,
    });
    Ok(())
}

fn offset_from_100pct(l: &LengthExpr) -> LengthExpr {
    let sub = match l {
        LengthExpr::Zero => return LengthExpr::Dim(100.0, Unit::Percent),
        LengthExpr::Dim(v, Unit::Percent) => return LengthExpr::Dim(100.0 - v, Unit::Percent),
        LengthExpr::Dim(v, u) => CalcNode::Dim(*v, *u),
        LengthExpr::Calc(n) => (**n).clone(),
    };
    LengthExpr::Calc(Box::new(CalcNode::Sub(
        Box::new(CalcNode::Dim(100.0, Unit::Percent)),
        Box::new(sub),
    )))
}

// ---------------------------------------------------------------------------
// Shadows
// ---------------------------------------------------------------------------

pub(crate) fn parse_shadows(input: &mut Parser<'_>, is_box: bool) -> Result<Vec<ShadowSpec>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    loop {
        let mut inset = false;
        let mut color: Option<CssColor> = None;
        let mut lengths: Vec<LengthExpr> = Vec::new();

        loop {
            if input.is_exhausted() {
                break;
            }
            let st = input.state();
            if input.try_parse(|p| p.expect_comma()).is_ok() {
                input.reset(&st);
                break;
            }
            if is_box && !inset && input.try_parse(|p| p.expect_ident_matching("inset")).is_ok() {
                inset = true;
                continue;
            }
            if color.is_none() {
                if let Ok(c) = input.try_parse(|p| {
                    parse_color(p).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                }) {
                    color = Some(c);
                    continue;
                }
            }
            if lengths.is_empty() {
                let max_l = if is_box { 4 } else { 3 };
                while lengths.len() < max_l {
                    if let Ok(len) = input.try_parse(|p| {
                        parse_length_or_pct(p, false)
                            .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                    }) {
                        lengths.push(len);
                    } else {
                        break;
                    }
                }
                if !lengths.is_empty() {
                    continue;
                }
            }
            return Err(());
        }

        if lengths.len() < 2 {
            return Err(());
        }
        let dx = lengths[0].clone();
        let dy = lengths[1].clone();
        let blur = lengths.get(2).cloned().unwrap_or(LengthExpr::Zero);
        let spread = lengths.get(3).cloned().unwrap_or(LengthExpr::Zero);
        if !blur.is_non_negative_guaranteed() {
            return Err(());
        }
        out.push(ShadowSpec {
            dx,
            dy,
            blur,
            spread,
            color: color.unwrap_or(CssColor::CurrentColor),
            inset,
        });
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// CSS Grid
// ---------------------------------------------------------------------------

fn skip_line_names(input: &mut Parser<'_>) {
    parse_line_names(input);
}

/// `[a b] [c]` in front of a track, or nothing.
fn parse_line_names(input: &mut Parser<'_>) -> Vec<String> {
    let mut names = Vec::new();
    while input.try_parse(|p| p.expect_square_bracket_block()).is_ok() {
        let _ = input.parse_nested_block(|p| -> Result<(), cssparser::ParseError<()>> {
            while let Ok(name) = p.try_parse(|p| p.expect_ident().map(|n| n.to_string())) {
                names.push(name);
            }
            Ok(())
        });
    }
    names
}

fn parse_track_breadth(p: &mut Parser<'_>) -> Result<SizeSpec, ()> {
    if p.try_parse(|p| p.expect_ident_matching("auto")).is_ok() { return Ok(SizeSpec::Auto); }
    if p.try_parse(|p| p.expect_ident_matching("min-content")).is_ok() { return Ok(SizeSpec::MinContent); }
    if p.try_parse(|p| p.expect_ident_matching("max-content")).is_ok() { return Ok(SizeSpec::MaxContent); }
    parse_length_or_pct(p, true).map(SizeSpec::Len)
}

pub(crate) fn parse_track_spec(input: &mut Parser<'_>) -> Result<TrackSpec, ()> {
    if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
        return Ok(TrackSpec::Auto);
    }
    if input
        .try_parse(|p| p.expect_ident_matching("min-content"))
        .is_ok()
    {
        return Ok(TrackSpec::MinContent);
    }
    if input
        .try_parse(|p| p.expect_ident_matching("max-content"))
        .is_ok()
    {
        return Ok(TrackSpec::MaxContent);
    }
    if let Ok(fr) = input.try_parse(|p| -> Result<f32, cssparser::ParseError<()>> {
        match p.next().map_err(|_| cssparser::ParseError::unexpected_token())? {
            Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("fr") && *value >= 0.0 => {
                Ok(*value)
            }
            _ => Err(cssparser::ParseError::unexpected_token()),
        }
    }) {
        return Ok(TrackSpec::Fr(fr));
    }
    let state = input.state();
    if let Ok(fn_name) = input.try_parse(|p| p.expect_function().map(|f| f.to_ascii_lowercase())) {
        if fn_name == "minmax" {
            let res = input
                .parse_nested_block(|p| -> Result<TrackSpec, cssparser::ParseError<()>> {
                    let min_len = parse_track_breadth(p)
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_comma()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    let max_track = if let Ok(fr) = p.try_parse(|p| -> Result<f32, cssparser::ParseError<()>> {
                        match p.next().map_err(|_| cssparser::ParseError::unexpected_token())? {
                            Token::Dimension { value, unit, .. }
                                if unit.eq_ignore_ascii_case("fr") && *value >= 0.0 =>
                            {
                                Ok(*value)
                            }
                            _ => Err(cssparser::ParseError::unexpected_token()),
                        }
                    }) {
                        TrackSpec::MinMaxFr(min_len, fr)
                    } else {
                        let max_len = parse_track_breadth(p)
                            .map_err(|_| cssparser::ParseError::unexpected_token())?;
                        TrackSpec::MinMaxLen(min_len, max_len)
                    };
                    p.expect_exhausted()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    Ok(max_track)
                })
                .map_err(|_| ());
            return res;
        } else if fn_name == "fit-content" {
            let res = input
                .parse_nested_block(|p| -> Result<TrackSpec, cssparser::ParseError<()>> {
                    let len = parse_length_or_pct(p, true)
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_exhausted()
                        .map_err(|_| cssparser::ParseError::unexpected_token())?;
                    Ok(TrackSpec::FitContent(len))
                })
                .map_err(|_| ());
            return res;
        }
        input.reset(&state);
    }
    let len = parse_length_or_pct(input, true)?;
    Ok(TrackSpec::Len(len))
}

pub(crate) fn parse_grid_track_list(input: &mut Parser<'_>) -> Result<Vec<GridTrackSpec>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    loop {
        let names = parse_line_names(input);
        if !names.is_empty() {
            out.push(GridTrackSpec::Names(names));
        }
        if input.is_exhausted() {
            break;
        }
        let st = input.state();
        if let Ok(fn_name) = input.try_parse(|p| p.expect_function().map(|f| f.to_ascii_lowercase())) {
            if fn_name == "repeat" {
                let rep = input
                    .parse_nested_block(|p| -> Result<_, cssparser::ParseError<()>> {
                        parse_repeat(p).map_err(|_| cssparser::ParseError::unexpected_token())
                    })
                    .map_err(|_| ())?;
                out.extend(rep);
                continue;
            }
            input.reset(&st);
        }
        if let Ok(t) = input.try_parse(|p| {
            parse_track_spec(p).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
        }) {
            out.push(GridTrackSpec::One(t));
        } else {
            break;
        }
    }
    if out.iter().all(|t| matches!(t, GridTrackSpec::Names(_))) {
        return Err(());
    }
    Ok(out)
}

/// Integer literals stay strict. CSS math rounds to the nearest integer
/// with half ties toward positive infinity.
fn parse_grid_integer(p: &mut Parser<'_>) -> Result<(i32, bool), ()> {
    if let Ok(i) = p.try_parse(|p| p.expect_integer()) { return Ok((i, false)); }
    let start = p.state();
    let is_function = matches!(p.next(), Ok(Token::Function(_)));
    p.reset(&start);
    if !is_function { return Err(()); }
    let value = parse_number(p)?;
    Ok((((value as f64) + 0.5).floor() as i32, true))
}

/// Keep a counted pattern compact as well as automatic repeats. This
/// preserves the computed repeat() syntax outside a grid formatting context.
fn parse_repeat(p: &mut Parser<'_>) -> Result<Vec<GridTrackSpec>, ()> {
    use anvil_types::GridRepeatCount;
    let count = if p.try_parse(|p| p.expect_ident_matching("auto-fill")).is_ok() {
        GridRepeatCount::AutoFill
    } else if p.try_parse(|p| p.expect_ident_matching("auto-fit")).is_ok() {
        GridRepeatCount::AutoFit
    } else {
        let (n, math) = parse_grid_integer(p)?;
        if !math && n <= 0 { return Err(()); }
        GridRepeatCount::Exact(n.clamp(1, u16::MAX as i32) as u16)
    };
    p.expect_comma().map_err(|_| ())?;
    let (mut tracks, mut lines) = (Vec::new(), Vec::new());
    loop {
        let offset = tracks.len().min(u16::MAX as usize) as u16;
        lines.extend(parse_line_names(p).into_iter().map(|name| (offset, name)));
        if p.is_exhausted() { break; }
        tracks.push(parse_track_spec(p)?);
    }
    if tracks.is_empty() { return Err(()); }
    if let GridRepeatCount::Exact(n) = count {
        if lines.is_empty() { return Ok(vec![GridTrackSpec::Repeat(n, tracks)]); }
    }
    Ok(vec![GridTrackSpec::Pattern { count, tracks, lines }])
}

pub(crate) fn parse_auto_track_list(input: &mut Parser<'_>) -> Result<Vec<TrackSpec>, ()> {
    let mut out = Vec::new();
    while !input.is_exhausted() {
        out.push(parse_track_spec(input)?);
    }
    if out.is_empty() {
        return Err(());
    }
    Ok(out)
}

pub(crate) fn parse_grid_template_areas(input: &mut Parser<'_>) -> Result<Vec<Vec<String>>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    while !input.is_exhausted() {
        let s = input.expect_string().map_err(|_| ())?;
        let cols: Vec<String> = s.split_ascii_whitespace().map(|w| w.to_string()).collect();
        if cols.is_empty() {
            return Err(());
        }
        rows.push(cols);
    }
    if rows.is_empty() {
        return Err(());
    }
    Ok(rows)
}

pub(crate) fn parse_grid_auto_flow(input: &mut Parser<'_>) -> Result<(bool, bool), ()> {
    let mut column: Option<bool> = None;
    let mut dense = false;
    while !input.is_exhausted() {
        let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        match kw.as_str() {
            "row" if column.is_none() => column = Some(false),
            "column" if column.is_none() => column = Some(true),
            "dense" if !dense => dense = true,
            _ => return Err(()),
        }
    }
    if column.is_none() && !dense {
        return Err(());
    }
    Ok((column.unwrap_or(false), dense))
}

pub(crate) fn parse_grid_line(input: &mut Parser<'_>) -> Result<GridLine, ()> {
    if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
        return Ok(GridLine::Auto);
    }
    let (mut span, mut number, mut name, mut math) = (false, None, None, false);
    while !input.is_exhausted() {
        if input.try_parse(|p| p.expect_ident_matching("span")).is_ok() {
            if span { return Err(()); }
            span = true;
        } else if let Ok((n, from_math)) = input.try_parse(parse_grid_integer) {
            if (n == 0 && !from_math) || number.replace(n).is_some() { return Err(()); }
            math = from_math;
        } else if let Ok(ident) = input.try_parse(|p| p.expect_ident_cloned()) {
            if name.is_some() || matches!(ident.to_ascii_lowercase().as_str(),
                "auto" | "default" | "initial" | "inherit" | "unset" | "revert" | "revert-layer") {
                return Err(());
            }
            name = Some(ident.to_string());
        } else {
            break; // leave the shorthand delimiter for the caller
        }
    }
    if span {
        if number.is_none() && name.is_none() { return Err(()); }
        let n = number.unwrap_or(1);
        if n < 1 && !math { return Err(()); }
        let n = n.max(1);
        let count = n.min(u16::MAX as i32) as u16;
        return Ok(match name {
            Some(s) => GridLine::NamedSpan(count, s),
            None => GridLine::Span(count),
        });
    }
    let line = number.map(|n| if n == 0 { 1 } else { n.clamp(i16::MIN as i32, i16::MAX as i32) as i16 });
    match (line, name) {
        (Some(n), Some(s)) => Ok(GridLine::NamedLine(n, s)),
        (Some(n), None) => Ok(GridLine::Line(n)),
        (None, Some(s)) => Ok(GridLine::Named(s)),
        (None, None) => Err(()),
    }
}

pub(crate) fn expand_grid_line_pair(
    input: &mut Parser<'_>,
    start_prop: PropertyId,
    end_prop: PropertyId,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let start = parse_grid_line(input)?;
    let end = if input.try_parse(|p| p.expect_delim('/')).is_ok() {
        parse_grid_line(input)?
    } else if matches!(start, GridLine::Named(_)) {
        start.clone()
    } else {
        GridLine::Auto
    };
    out.push(Declaration::Longhand {
        prop: start_prop,
        value: LonghandValue::Specified(SpecifiedValue::GridLine(start)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: end_prop,
        value: LonghandValue::Specified(SpecifiedValue::GridLine(end)),
        important,
    });
    Ok(())
}

pub(crate) fn expand_grid_area(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut lines = vec![parse_grid_line(input)?];
    while lines.len() < 4 && input.try_parse(|p| p.expect_delim('/')).is_ok() {
        lines.push(parse_grid_line(input)?);
    }
    let default_from = |l: &GridLine| match l {
        GridLine::Named(_) => l.clone(),
        _ => GridLine::Auto,
    };
    let rs = lines[0].clone();
    let cs = lines.get(1).cloned().unwrap_or_else(|| default_from(&rs));
    let re = lines.get(2).cloned().unwrap_or_else(|| default_from(&rs));
    let ce = lines.get(3).cloned().unwrap_or_else(|| default_from(&cs));
    for (prop, gl) in [
        (PropertyId::GridRowStart, rs),
        (PropertyId::GridColumnStart, cs),
        (PropertyId::GridRowEnd, re),
        (PropertyId::GridColumnEnd, ce),
    ] {
        out.push(Declaration::Longhand {
            prop,
            value: LonghandValue::Specified(SpecifiedValue::GridLine(gl)),
            important,
        });
    }
    Ok(())
}

pub(crate) fn expand_grid_template(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        for (prop, val) in [
            (PropertyId::GridTemplateRows, SpecifiedValue::GridTracks(vec![])),
            (PropertyId::GridTemplateColumns, SpecifiedValue::GridTracks(vec![])),
            (PropertyId::GridTemplateAreas, SpecifiedValue::GridAreas(vec![])),
        ] {
            out.push(Declaration::Longhand {
                prop,
                value: LonghandValue::Specified(val),
                important,
            });
        }
        return Ok(());
    }
    // Try `<rows> / <columns>`
    let st = input.state();
    if let Ok((rows, cols)) = input.try_parse(|p| -> Result<(Vec<GridTrackSpec>, Vec<GridTrackSpec>), cssparser::ParseError<()>> {
        let r = parse_grid_track_list(p).map_err(|_| cssparser::ParseError::unexpected_token())?;
        p.expect_delim('/').map_err(|_| cssparser::ParseError::unexpected_token())?;
        let c = parse_grid_track_list(p).map_err(|_| cssparser::ParseError::unexpected_token())?;
        Ok((r, c))
    }) {
        out.push(Declaration::Longhand {
            prop: PropertyId::GridTemplateRows,
            value: LonghandValue::Specified(SpecifiedValue::GridTracks(rows)),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridTemplateColumns,
            value: LonghandValue::Specified(SpecifiedValue::GridTracks(cols)),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridTemplateAreas,
            value: LonghandValue::Specified(SpecifiedValue::GridAreas(vec![])),
            important,
        });
        return Ok(());
    }
    input.reset(&st);
    // Area template syntax: `"a b" <track>? ... [/ <columns>]?`
    let mut areas = Vec::new();
    let mut rows = Vec::new();
    while !input.is_exhausted() {
        skip_line_names(input);
        if input.try_parse(|p| p.expect_delim('/')).is_ok() {
            let cols = parse_grid_track_list(input)?;
            out.push(Declaration::Longhand {
                prop: PropertyId::GridTemplateColumns,
                value: LonghandValue::Specified(SpecifiedValue::GridTracks(cols)),
                important,
            });
            break;
        }
        let s = input.expect_string().map_err(|_| ())?;
        let row_names: Vec<String> = s.split_ascii_whitespace().map(|w| w.to_string()).collect();
        if row_names.is_empty() {
            return Err(());
        }
        areas.push(row_names);
        let row_track = input
            .try_parse(|p| {
                parse_track_spec(p).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
            })
            .unwrap_or(TrackSpec::Auto);
        rows.push(GridTrackSpec::One(row_track));
        skip_line_names(input);
    }
    if areas.is_empty() {
        return Err(());
    }
    out.push(Declaration::Longhand {
        prop: PropertyId::GridTemplateAreas,
        value: LonghandValue::Specified(SpecifiedValue::GridAreas(areas)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::GridTemplateRows,
        value: LonghandValue::Specified(SpecifiedValue::GridTracks(rows)),
        important,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// Transforms & Transform-Origin
// ---------------------------------------------------------------------------

pub(crate) fn parse_transform(input: &mut Parser<'_>) -> Result<Option<Vec<TransformOp>>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(None);
    }
    let mut ops = Vec::new();
    while !input.is_exhausted() {
        let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
        let op = input
            .parse_nested_block(|p| -> Result<TransformOp, cssparser::ParseError<()>> {
                let err = || cssparser::ParseError::unexpected_token();
                let res = match name.as_str() {
                    "translate" => {
                        let tx = parse_length_or_pct(p, true).map_err(|_| err())?;
                        let ty = if p.try_parse(|p| p.expect_comma()).is_ok() {
                            parse_length_or_pct(p, true).map_err(|_| err())?
                        } else {
                            LengthExpr::Zero
                        };
                        TransformOp::Translate(tx, ty)
                    }
                    "translatex" => {
                        let tx = parse_length_or_pct(p, true).map_err(|_| err())?;
                        TransformOp::Translate(tx, LengthExpr::Zero)
                    }
                    "translatey" => {
                        let ty = parse_length_or_pct(p, true).map_err(|_| err())?;
                        TransformOp::Translate(LengthExpr::Zero, ty)
                    }
                    "translate3d" => {
                        let tx = parse_length_or_pct(p, true).map_err(|_| err())?;
                        p.expect_comma().map_err(|_| err())?;
                        let ty = parse_length_or_pct(p, true).map_err(|_| err())?;
                        p.expect_comma().map_err(|_| err())?;
                        let _tz = parse_length_or_pct(p, false).map_err(|_| err())?;
                        TransformOp::Translate(tx, ty)
                    }
                    "translatez" | "perspective" => {
                        let _ = parse_length_or_pct(p, false).map_err(|_| err())?;
                        TransformOp::Scale(1.0, 1.0)
                    }
                    "scale" => {
                        let sx = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        let sy = if p.try_parse(|p| p.expect_comma()).is_ok() {
                            parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?
                        } else {
                            sx
                        };
                        TransformOp::Scale(sx, sy)
                    }
                    "scalex" => {
                        let sx = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        TransformOp::Scale(sx, 1.0)
                    }
                    "scaley" => {
                        let sy = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        TransformOp::Scale(1.0, sy)
                    }
                    "scalez" => {
                        let _ = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        TransformOp::Scale(1.0, 1.0)
                    }
                    "scale3d" => {
                        let sx = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        p.expect_comma().map_err(|_| err())?;
                        let sy = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        p.expect_comma().map_err(|_| err())?;
                        let _sz = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                        TransformOp::Scale(sx, sy)
                    }
                    "rotate" | "rotatez" => {
                        let a = parse_angle_deg(p, false).map_err(|_| err())?;
                        TransformOp::Rotate(a)
                    }
                    "skew" => {
                        let ax = parse_angle_deg(p, false).map_err(|_| err())?;
                        let ay = if p.try_parse(|p| p.expect_comma()).is_ok() {
                            parse_angle_deg(p, false).map_err(|_| err())?
                        } else {
                            0.0
                        };
                        TransformOp::Skew(ax, ay)
                    }
                    "skewx" => {
                        let ax = parse_angle_deg(p, false).map_err(|_| err())?;
                        TransformOp::Skew(ax, 0.0)
                    }
                    "skewy" => {
                        let ay = parse_angle_deg(p, false).map_err(|_| err())?;
                        TransformOp::Skew(0.0, ay)
                    }
                    "matrix" => {
                        let mut m = [0.0f32; 6];
                        for (idx, slot) in m.iter_mut().enumerate() {
                            if idx > 0 {
                                p.expect_comma().map_err(|_| err())?;
                            }
                            *slot = parse_number(p).map_err(|_| err())?;
                        }
                        TransformOp::Matrix(m)
                    }
                    "matrix3d" => {
                        let mut m = [0.0f32; 16];
                        for (idx, slot) in m.iter_mut().enumerate() {
                            if idx > 0 {
                                p.expect_comma().map_err(|_| err())?;
                            }
                            *slot = parse_number(p).map_err(|_| err())?;
                        }
                        TransformOp::Matrix([m[0], m[1], m[4], m[5], m[12], m[13]])
                    }
                    _ => return Err(err()),
                };
                p.expect_exhausted().map_err(|_| err())?;
                Ok(res)
            })
            .map_err(|_| ())?;
        ops.push(op);
    }
    if ops.is_empty() {
        return Err(());
    }
    Ok(Some(ops))
}

pub(crate) fn parse_transform_origin(input: &mut Parser<'_>) -> Result<(LengthExpr, LengthExpr), ()> {
    let (x, y) = parse_bg_position_pair(input)?;
    // Optional Z length ignored for 2D transform origin
    let _ = input.try_parse(|p| {
        parse_length_or_pct(p, false).map_err(|_| cssparser::ParseError::<()>::unexpected_token())
    });
    Ok((x, y))
}

// ---------------------------------------------------------------------------
// Font Shorthand
// ---------------------------------------------------------------------------

pub(crate) fn expand_font_shorthand(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    // System font keywords
    if let Ok(kw) = input.try_parse(|p| -> Result<String, cssparser::ParseError<()>> {
        let id = p
            .expect_ident()
            .map_err(|_| cssparser::ParseError::unexpected_token())?
            .to_ascii_lowercase();
        if matches!(
            id.as_str(),
            "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
        ) && p.is_exhausted()
        {
            Ok(id)
        } else {
            Err(cssparser::ParseError::unexpected_token())
        }
    }) {
        let _ = kw;
        out.push(Declaration::Longhand {
            prop: PropertyId::FontStyle,
            value: LonghandValue::Specified(SpecifiedValue::Bool(false)),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::FontWeight,
            value: LonghandValue::Specified(SpecifiedValue::FontWeight(FontWeightSpec::Num(400))),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::FontSize,
            value: LonghandValue::Specified(SpecifiedValue::FontSize(FontSizeSpec::AbsPx(16.0))),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::LineHeight,
            value: LonghandValue::Specified(SpecifiedValue::LineHeight(LineHeightSpec::Normal)),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::FontFamily,
            value: LonghandValue::Specified(SpecifiedValue::FontFamilies(vec![
                "sans-serif".to_string(),
            ])),
            important,
        });
        return Ok(());
    }

    let mut italic = false;
    let mut weight = FontWeightSpec::Num(400);
    let mut saw_style = false;
    let mut saw_weight = false;
    let mut saw_variant = false;
    let mut saw_stretch = false;

    loop {
        if !saw_style {
            if let Ok(is_it) = input.try_parse(|p| -> Result<bool, cssparser::ParseError<()>> {
                let id = p
                    .expect_ident()
                    .map_err(|_| cssparser::ParseError::unexpected_token())?
                    .to_ascii_lowercase();
                match id.as_str() {
                    "italic" => Ok(true),
                    "oblique" => {
                        let _ = p.try_parse(|p| {
                            parse_angle_deg(p, false)
                                .map_err(|_| cssparser::ParseError::<()>::unexpected_token())
                        });
                        Ok(true)
                    }
                    _ => Err(cssparser::ParseError::unexpected_token()),
                }
            }) {
                italic = is_it;
                saw_style = true;
                continue;
            }
        }
        if !saw_weight {
            if let Ok(w) = input.try_parse(|p| -> Result<FontWeightSpec, cssparser::ParseError<()>> {
                // Do not consume `normal` here unless we check it below, so `normal` works for any slot
                if p.try_parse(|p| p.expect_ident_matching("normal")).is_ok() {
                    return Err(cssparser::ParseError::unexpected_token());
                }
                parse_font_weight(p).map_err(|_| cssparser::ParseError::unexpected_token())
            }) {
                weight = w;
                saw_weight = true;
                continue;
            }
        }
        if !saw_variant
            && input
                .try_parse(|p| p.expect_ident_matching("small-caps"))
                .is_ok()
        {
            saw_variant = true;
            continue;
        }
        if !saw_stretch {
            if let Ok(()) = input.try_parse(|p| -> Result<(), cssparser::ParseError<()>> {
                let id = p
                    .expect_ident()
                    .map_err(|_| cssparser::ParseError::unexpected_token())?
                    .to_ascii_lowercase();
                if matches!(
                    id.as_str(),
                    "ultra-condensed"
                        | "extra-condensed"
                        | "condensed"
                        | "semi-condensed"
                        | "semi-expanded"
                        | "expanded"
                        | "extra-expanded"
                        | "ultra-expanded"
                ) {
                    Ok(())
                } else {
                    Err(cssparser::ParseError::unexpected_token())
                }
            }) {
                saw_stretch = true;
                continue;
            }
        }
        if input
            .try_parse(|p| p.expect_ident_matching("normal"))
            .is_ok()
        {
            continue;
        }
        break;
    }

    let size = parse_font_size(input)?;
    let lh = if input.try_parse(|p| p.expect_delim('/')).is_ok() {
        parse_line_height(input)?
    } else {
        LineHeightSpec::Normal
    };
    let families = parse_font_family_list(input)?;

    out.push(Declaration::Longhand {
        prop: PropertyId::FontStyle,
        value: LonghandValue::Specified(SpecifiedValue::Bool(italic)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FontWeight,
        value: LonghandValue::Specified(SpecifiedValue::FontWeight(weight)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FontSize,
        value: LonghandValue::Specified(SpecifiedValue::FontSize(size)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::LineHeight,
        value: LonghandValue::Specified(SpecifiedValue::LineHeight(lh)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FontFamily,
        value: LonghandValue::Specified(SpecifiedValue::FontFamilies(families)),
        important,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// Content
// ---------------------------------------------------------------------------

pub(crate) fn parse_content(input: &mut Parser<'_>) -> Result<ContentSpec, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok()
        || input
            .try_parse(|p| p.expect_ident_matching("normal"))
            .is_ok()
    {
        return Ok(ContentSpec::None);
    }
    let mut parts = Vec::new();
    while !input.is_exhausted() {
        // Optional `/ "alt text"` stops primary content list
        if input.try_parse(|p| p.expect_delim('/')).is_ok() {
            while input.next().is_ok() {}
            break;
        }
        let tok = input.next().map_err(|_| ())?.clone();
        match tok {
            Token::QuotedString(ref s) => parts.push(ContentPart::Str(s.to_string())),
            Token::Ident(ref id) => {
                if id.eq_ignore_ascii_case("open-quote") {
                    parts.push(ContentPart::Str("\u{201C}".into()));
                } else if id.eq_ignore_ascii_case("close-quote") {
                    parts.push(ContentPart::Str("\u{201D}".into()));
                } else if id.eq_ignore_ascii_case("no-open-quote")
                    || id.eq_ignore_ascii_case("no-close-quote")
                {
                    parts.push(ContentPart::Str(String::new()));
                } else {
                    return Err(());
                }
            }
            Token::Function(ref name) if name.eq_ignore_ascii_case("attr") => {
                let attr_name = input
                    .parse_nested_block(|p| -> Result<String, cssparser::ParseError<()>> {
                        let id = p
                            .expect_ident()
                            .map_err(|_| cssparser::ParseError::unexpected_token())?
                            .to_string();
                        Ok(id)
                    })
                    .map_err(|_| ())?;
                parts.push(ContentPart::Attr(attr_name));
            }
            _ => return Err(()),
        }
    }
    if parts.is_empty() {
        return Err(());
    }
    Ok(ContentSpec::Parts(parts))
}
