//! Parsers for visual effects and decoration CSS properties:
//! `clip-path`, `filter`, `mix-blend-mode`, `outline`, `background-clip`/`origin`/`attachment`,
//! `text-decoration-style`, `color-scheme`.

use crate::calc::{
    parse_angle_deg, parse_length_or_pct, parse_number_or_pct_unit, LengthExpr, Unit,
};
use crate::color::{parse_color, CssColor};
use crate::property::*;
use crate::values::{parse_border_style, parse_border_width};
use crate::values_complex::parse_bg_position_pair;
use anvil_types::{
    BackgroundAttachment, BackgroundBox, BlendMode, BorderStyle, ClipFillRule, GeometryBox,
    TextDecorationStyle,
};
use cssparser::{ParseError, Parser, Token};

// ---------------------------------------------------------------------------
// Background-clip, background-origin, background-attachment
// ---------------------------------------------------------------------------

pub(crate) fn parse_bg_box_list(
    input: &mut Parser<'_>,
    allow_text: bool,
) -> Result<Vec<BackgroundBox>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_box_single(input, allow_text)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn parse_bg_box_single(
    input: &mut Parser<'_>,
    allow_text: bool,
) -> Result<BackgroundBox, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "border-box" => Ok(BackgroundBox::BorderBox),
        "padding-box" => Ok(BackgroundBox::PaddingBox),
        "content-box" => Ok(BackgroundBox::ContentBox),
        "text" if allow_text => Ok(BackgroundBox::Text),
        _ => Err(()),
    }
}

pub(crate) fn parse_bg_attachment_list(
    input: &mut Parser<'_>,
) -> Result<Vec<BackgroundAttachment>, ()> {
    let mut out = Vec::new();
    loop {
        out.push(parse_bg_attachment_single(input)?);
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn parse_bg_attachment_single(
    input: &mut Parser<'_>,
) -> Result<BackgroundAttachment, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "scroll" => Ok(BackgroundAttachment::Scroll),
        "fixed" => Ok(BackgroundAttachment::Fixed),
        "local" => Ok(BackgroundAttachment::Local),
        _ => Err(()),
    }
}

// ---------------------------------------------------------------------------
// clip-path
// ---------------------------------------------------------------------------

fn parse_geometry_box(input: &mut Parser<'_>) -> Result<GeometryBox, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "border-box" => Ok(GeometryBox::BorderBox),
        "padding-box" => Ok(GeometryBox::PaddingBox),
        "content-box" => Ok(GeometryBox::ContentBox),
        "margin-box" => Ok(GeometryBox::MarginBox),
        "fill-box" => Ok(GeometryBox::FillBox),
        "stroke-box" => Ok(GeometryBox::StrokeBox),
        "view-box" => Ok(GeometryBox::ViewBox),
        _ => Err(()),
    }
}

fn parse_shape_radius(input: &mut Parser<'_>) -> Result<ShapeRadiusSpec, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "closest-side" => Ok(ShapeRadiusSpec::ClosestSide),
            "farthest-side" => Ok(ShapeRadiusSpec::FarthestSide),
            _ => Err(()),
        };
    }
    let len = parse_length_or_pct(input, true)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(ShapeRadiusSpec::Length(len))
}

fn parse_1_to_4_lengths(
    input: &mut Parser<'_>,
    non_neg: bool,
) -> Result<[LengthExpr; 4], ()> {
    let mut vals = Vec::with_capacity(4);
    let first = parse_length_or_pct(input, true)?;
    if non_neg && !first.is_non_negative_guaranteed() {
        return Err(());
    }
    vals.push(first);
    while vals.len() < 4 {
        let Ok(v) = input.try_parse(|p| -> Result<LengthExpr, ParseError<()>> {
            let l = parse_length_or_pct(p, true).map_err(|_| ParseError::unexpected_token())?;
            if non_neg && !l.is_non_negative_guaranteed() {
                return Err(ParseError::unexpected_token());
            }
            Ok(l)
        }) else {
            break;
        };
        vals.push(v);
    }
    Ok(match vals.len() {
        1 => [vals[0].clone(), vals[0].clone(), vals[0].clone(), vals[0].clone()],
        2 => [vals[0].clone(), vals[1].clone(), vals[0].clone(), vals[1].clone()],
        3 => [vals[0].clone(), vals[1].clone(), vals[2].clone(), vals[1].clone()],
        _ => [vals[0].clone(), vals[1].clone(), vals[2].clone(), vals[3].clone()],
    })
}

fn parse_basic_shape(input: &mut Parser<'_>, box_: GeometryBox) -> Result<ClipPathSpec, ()> {
    let state = input.state();
    let fn_name = match input.next() {
        Ok(Token::Function(name)) => name.to_ascii_lowercase(),
        _ => {
            input.reset(&state);
            return Err(());
        }
    };
    let res = input
        .parse_nested_block(|p| -> Result<ClipPathSpec, ParseError<()>> {
            let err = || ParseError::unexpected_token();
            let shape = match fn_name.as_str() {
                "inset" => {
                    let sides = parse_1_to_4_lengths(p, false).map_err(|_| err())?;
                    let radius = if p.try_parse(|p| p.expect_ident_matching("round")).is_ok() {
                        let r = parse_1_to_4_lengths(p, true).map_err(|_| err())?;
                        // Optional `/ vertical-radii`
                        if p.try_parse(|p| p.expect_delim('/')).is_ok() {
                            let _ = parse_1_to_4_lengths(p, true).map_err(|_| err())?;
                        }
                        r
                    } else {
                        [LengthExpr::Zero, LengthExpr::Zero, LengthExpr::Zero, LengthExpr::Zero]
                    };
                    ClipPathSpec::Inset {
                        top: sides[0].clone(),
                        right: sides[1].clone(),
                        bottom: sides[2].clone(),
                        left: sides[3].clone(),
                        radius,
                        box_,
                    }
                }
                "circle" => {
                    let radius = p
                        .try_parse(|p| parse_shape_radius(p).map_err(|_| err()))
                        .unwrap_or(ShapeRadiusSpec::ClosestSide);
                    let center = if p.try_parse(|p| p.expect_ident_matching("at")).is_ok() {
                        parse_bg_position_pair(p).map_err(|_| err())?
                    } else {
                        (
                            LengthExpr::Dim(50.0, Unit::Percent),
                            LengthExpr::Dim(50.0, Unit::Percent),
                        )
                    };
                    ClipPathSpec::Circle {
                        radius,
                        center,
                        box_,
                    }
                }
                "ellipse" => {
                    let (rx, ry) = p
                        .try_parse(|p| -> Result<(ShapeRadiusSpec, ShapeRadiusSpec), ParseError<()>> {
                            let a = parse_shape_radius(p).map_err(|_| err())?;
                            let b = parse_shape_radius(p).map_err(|_| err())?;
                            Ok((a, b))
                        })
                        .unwrap_or((ShapeRadiusSpec::ClosestSide, ShapeRadiusSpec::ClosestSide));
                    let center = if p.try_parse(|p| p.expect_ident_matching("at")).is_ok() {
                        parse_bg_position_pair(p).map_err(|_| err())?
                    } else {
                        (
                            LengthExpr::Dim(50.0, Unit::Percent),
                            LengthExpr::Dim(50.0, Unit::Percent),
                        )
                    };
                    ClipPathSpec::Ellipse {
                        rx,
                        ry,
                        center,
                        box_,
                    }
                }
                "polygon" => {
                    let fill_rule = p
                        .try_parse(|p| -> Result<ClipFillRule, ParseError<()>> {
                            let kw = p.expect_ident().map_err(|_| err())?.to_ascii_lowercase();
                            let fr = match kw.as_str() {
                                "nonzero" => ClipFillRule::NonZero,
                                "evenodd" => ClipFillRule::EvenOdd,
                                _ => return Err(err()),
                            };
                            p.expect_comma().map_err(|_| err())?;
                            Ok(fr)
                        })
                        .unwrap_or(ClipFillRule::NonZero);
                    let mut points = Vec::new();
                    loop {
                        let x = parse_length_or_pct(p, true).map_err(|_| err())?;
                        let y = parse_length_or_pct(p, true).map_err(|_| err())?;
                        points.push((x, y));
                        if points.len() > 4096 {
                            return Err(err());
                        }
                        if p.try_parse(|p| p.expect_comma()).is_err() {
                            break;
                        }
                    }
                    if points.is_empty() {
                        return Err(err());
                    }
                    ClipPathSpec::Polygon {
                        fill_rule,
                        points,
                        box_,
                    }
                }
                _ => return Err(err()),
            };
            p.expect_exhausted().map_err(|_| err())?;
            Ok(shape)
        })
        .map_err(|_| ());
    if res.is_err() {
        input.reset(&state);
    }
    res
}

pub(crate) fn parse_clip_path(input: &mut Parser<'_>) -> Result<Option<ClipPathSpec>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(None);
    }
    // Either `<geometry-box> [<basic-shape>]?` or `<basic-shape> [<geometry-box>]?`.
    if let Ok(gb) = input.try_parse(|p| {
        parse_geometry_box(p).map_err(|_| ParseError::<()>::unexpected_token())
    }) {
        if input.is_exhausted() {
            return Ok(Some(ClipPathSpec::BoxOnly(gb)));
        }
        let shape = parse_basic_shape(input, gb)?;
        return Ok(Some(shape));
    }
    let mut shape = parse_basic_shape(input, GeometryBox::BorderBox)?;
    if let Ok(gb) = input.try_parse(|p| {
        parse_geometry_box(p).map_err(|_| ParseError::<()>::unexpected_token())
    }) {
        match &mut shape {
            ClipPathSpec::Inset { box_, .. }
            | ClipPathSpec::Circle { box_, .. }
            | ClipPathSpec::Ellipse { box_, .. }
            | ClipPathSpec::Polygon { box_, .. } => *box_ = gb,
            ClipPathSpec::BoxOnly(b) => *b = gb,
        }
    }
    Ok(Some(shape))
}

// ---------------------------------------------------------------------------
// filter
// ---------------------------------------------------------------------------

pub(crate) fn parse_filter_list(input: &mut Parser<'_>) -> Result<Vec<FilterOpSpec>, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    while !input.is_exhausted() {
        let name = input
            .expect_function()
            .map_err(|_| ())?
            .to_ascii_lowercase();
        let op = input
            .parse_nested_block(|p| -> Result<FilterOpSpec, ParseError<()>> {
                let err = || ParseError::unexpected_token();
                let res = match name.as_str() {
                    "blur" => {
                        if p.is_exhausted() {
                            FilterOpSpec::Blur(LengthExpr::Zero)
                        } else {
                            let len = parse_length_or_pct(p, false).map_err(|_| err())?;
                            if !len.is_non_negative_guaranteed() {
                                return Err(err());
                            }
                            FilterOpSpec::Blur(len)
                        }
                    }
                    "brightness" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x
                        };
                        FilterOpSpec::Brightness(v)
                    }
                    "contrast" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x
                        };
                        FilterOpSpec::Contrast(v)
                    }
                    "grayscale" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x.clamp(0.0, 1.0)
                        };
                        FilterOpSpec::Grayscale(v)
                    }
                    "sepia" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x.clamp(0.0, 1.0)
                        };
                        FilterOpSpec::Sepia(v)
                    }
                    "saturate" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x
                        };
                        FilterOpSpec::Saturate(v)
                    }
                    "hue-rotate" => {
                        let deg = if p.is_exhausted() {
                            0.0
                        } else {
                            parse_angle_deg(p, false).map_err(|_| err())?
                        };
                        FilterOpSpec::HueRotate(deg)
                    }
                    "invert" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x.clamp(0.0, 1.0)
                        };
                        FilterOpSpec::Invert(v)
                    }
                    "opacity" => {
                        let v = if p.is_exhausted() {
                            1.0
                        } else {
                            let x = parse_number_or_pct_unit(p, 1.0).map_err(|_| err())?;
                            if x < 0.0 || !x.is_finite() {
                                return Err(err());
                            }
                            x.clamp(0.0, 1.0)
                        };
                        FilterOpSpec::Opacity(v)
                    }
                    "drop-shadow" => parse_drop_shadow_args(p).map_err(|_| err())?,
                    _ => return Err(err()),
                };
                p.expect_exhausted().map_err(|_| err())?;
                Ok(res)
            })
            .map_err(|_| ())?;
        out.push(op);
        if out.len() > 64 {
            return Err(());
        }
    }
    if out.is_empty() {
        return Err(());
    }
    Ok(out)
}

fn parse_drop_shadow_args(input: &mut Parser<'_>) -> Result<FilterOpSpec, ()> {
    let mut color: Option<CssColor> = None;
    let mut lengths: Vec<LengthExpr> = Vec::new();
    while !input.is_exhausted() {
        if color.is_none() {
            if let Ok(c) = input
                .try_parse(|p| parse_color(p).map_err(|_| ParseError::<()>::unexpected_token()))
            {
                color = Some(c);
                continue;
            }
        }
        if lengths.is_empty() {
            while lengths.len() < 3 {
                if let Ok(len) = input.try_parse(|p| {
                    parse_length_or_pct(p, false)
                        .map_err(|_| ParseError::<()>::unexpected_token())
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
    if !blur.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(FilterOpSpec::DropShadow {
        dx,
        dy,
        blur,
        color: color.unwrap_or(CssColor::CurrentColor),
    })
}

// ---------------------------------------------------------------------------
// mix-blend-mode, outline, text-decoration-style, color-scheme
// ---------------------------------------------------------------------------

pub(crate) fn parse_mix_blend_mode(input: &mut Parser<'_>) -> Result<BlendMode, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "normal" => Ok(BlendMode::Normal),
        "multiply" => Ok(BlendMode::Multiply),
        "screen" => Ok(BlendMode::Screen),
        "overlay" => Ok(BlendMode::Overlay),
        "darken" => Ok(BlendMode::Darken),
        "lighten" => Ok(BlendMode::Lighten),
        "color-dodge" => Ok(BlendMode::ColorDodge),
        "color-burn" => Ok(BlendMode::ColorBurn),
        "hard-light" => Ok(BlendMode::HardLight),
        "soft-light" => Ok(BlendMode::SoftLight),
        "difference" => Ok(BlendMode::Difference),
        "exclusion" => Ok(BlendMode::Exclusion),
        "hue" => Ok(BlendMode::Hue),
        "saturation" => Ok(BlendMode::Saturation),
        "color" => Ok(BlendMode::Color),
        "luminosity" => Ok(BlendMode::Luminosity),
        _ => Err(()),
    }
}

pub(crate) fn parse_outline_style(input: &mut Parser<'_>) -> Result<OutlineStyleSpec, ()> {
    if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
        return Ok(OutlineStyleSpec::Auto);
    }
    let bs = parse_border_style(input)?;
    if bs == BorderStyle::Hidden {
        return Err(());
    }
    Ok(OutlineStyleSpec::Style(bs))
}

pub(crate) fn parse_outline_color(input: &mut Parser<'_>) -> Result<CssColor, ()> {
    if input.try_parse(|p| p.expect_ident_matching("invert")).is_ok() {
        return Ok(CssColor::CurrentColor);
    }
    parse_color(input)
}

pub(crate) fn expand_outline_shorthand(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut width: Option<LengthExpr> = None;
    let mut style: Option<OutlineStyleSpec> = None;
    let mut color: Option<CssColor> = None;
    let mut any = false;

    while !input.is_exhausted() {
        if width.is_none() {
            if let Ok(w) = input.try_parse(|p| {
                parse_border_width(p).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                width = Some(w);
                any = true;
                continue;
            }
        }
        if style.is_none() {
            if let Ok(s) = input.try_parse(|p| {
                parse_outline_style(p).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                style = Some(s);
                any = true;
                continue;
            }
        }
        if color.is_none() {
            if let Ok(c) = input.try_parse(|p| {
                parse_outline_color(p).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                color = Some(c);
                any = true;
                continue;
            }
        }
        return Err(());
    }
    if !any {
        return Err(());
    }
    out.push(Declaration::Longhand {
        prop: PropertyId::OutlineWidth,
        value: LonghandValue::Specified(SpecifiedValue::Length(
            width.unwrap_or(LengthExpr::Dim(3.0, Unit::Px)),
        )),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::OutlineStyle,
        value: LonghandValue::Specified(SpecifiedValue::OutlineStyle(
            style.unwrap_or(OutlineStyleSpec::Style(BorderStyle::None)),
        )),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::OutlineColor,
        value: LonghandValue::Specified(SpecifiedValue::Color(
            color.unwrap_or(CssColor::CurrentColor),
        )),
        important,
    });
    Ok(())
}

pub(crate) fn parse_text_decoration_style(
    input: &mut Parser<'_>,
) -> Result<TextDecorationStyle, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "solid" => Ok(TextDecorationStyle::Solid),
        "double" => Ok(TextDecorationStyle::Double),
        "dotted" => Ok(TextDecorationStyle::Dotted),
        "dashed" => Ok(TextDecorationStyle::Dashed),
        "wavy" => Ok(TextDecorationStyle::Wavy),
        _ => Err(()),
    }
}

pub(crate) fn parse_color_scheme(input: &mut Parser<'_>) -> Result<bool, ()> {
    if input
        .try_parse(|p| p.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(false);
    }
    let mut has_light = false;
    let mut has_dark = false;
    let mut any = false;
    while !input.is_exhausted() {
        let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        match kw.as_str() {
            "light" => {
                has_light = true;
                any = true;
            }
            "dark" => {
                has_dark = true;
                any = true;
            }
            "only" => {
                any = true;
            }
            _ => {
                // Unknown custom color-scheme identifiers are valid per spec.
                any = true;
            }
        }
    }
    if !any {
        return Err(());
    }
    // Anvil's preferred color scheme is light: pick dark only when dark is requested without light.
    Ok(has_dark && !has_light)
}
