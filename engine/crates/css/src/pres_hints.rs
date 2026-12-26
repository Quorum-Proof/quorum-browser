//! HTML presentational attributes mapped to CSS presentational-hint declarations.

use crate::calc::{LengthExpr, Unit};
use crate::color::{parse_legacy_html_color, CssColor};
use crate::property::*;
use crate::values::resolve_url;
use anvil_dom::Document;
use anvil_types::{BorderStyle, Display, Float, NodeId, TextAlign, WhiteSpace};

pub(crate) fn collect_presentational_hints(
    doc: &Document,
    node: NodeId,
    base_url: &str,
    out: &mut Vec<Declaration>,
) {
    let Some(el) = doc.element(node) else {
        return;
    };
    let tag = el.tag.as_str();

    // Quirks mode: tables do not inherit text-align, font-size/weight/style, line-height, or white-space.
    if doc.quirks && tag == "table" {
        push(out, PropertyId::TextAlign, SpecifiedValue::TextAlign(TextAlign::Start));
        push(out, PropertyId::FontSize, SpecifiedValue::FontSize(FontSizeSpec::AbsPx(16.0)));
        push(out, PropertyId::FontWeight, SpecifiedValue::FontWeight(FontWeightSpec::Num(400)));
        push(out, PropertyId::FontStyle, SpecifiedValue::Bool(false));
        push(out, PropertyId::LineHeight, SpecifiedValue::LineHeight(LineHeightSpec::Normal));
        push(out, PropertyId::WhiteSpace, SpecifiedValue::WhiteSpace(WhiteSpace::Normal));
    }

    // `cellpadding` on enclosing <table> applies to <td> and <th>
    if matches!(tag, "td" | "th") {
        if let Some(table_id) = find_enclosing_table(doc, node) {
            if let Some(cp) = doc.attr(table_id, "cellpadding").and_then(parse_non_neg_px) {
                let len = LengthExpr::Dim(cp, Unit::Px);
                for prop in [
                    PropertyId::PaddingTop,
                    PropertyId::PaddingRight,
                    PropertyId::PaddingBottom,
                    PropertyId::PaddingLeft,
                ] {
                    push(out, prop, SpecifiedValue::Length(len.clone()));
                }
            }
            if let Some(b) = doc.attr(table_id, "border") {
                if parse_table_border(b).is_some_and(|w| w > 0.0) {
                    for (pw, ps) in [
                        (PropertyId::BorderTopWidth, PropertyId::BorderTopStyle),
                        (PropertyId::BorderRightWidth, PropertyId::BorderRightStyle),
                        (PropertyId::BorderBottomWidth, PropertyId::BorderBottomStyle),
                        (PropertyId::BorderLeftWidth, PropertyId::BorderLeftStyle),
                    ] {
                        push(out, pw, SpecifiedValue::Length(LengthExpr::Dim(1.0, Unit::Px)));
                        push(out, ps, SpecifiedValue::BorderStyle(BorderStyle::Inset));
                    }
                }
            }
        }
    }

    for (raw_name, val) in &el.attrs {
        let name = raw_name.as_str();
        if name.eq_ignore_ascii_case("hidden") {
            if !val.eq_ignore_ascii_case("until-found") {
                push(out, PropertyId::Display, SpecifiedValue::Display(Display::None));
            }
        } else if name.eq_ignore_ascii_case("dir") {
            if val.eq_ignore_ascii_case("rtl") {
                push(out, PropertyId::Direction, SpecifiedValue::Bool(true));
            } else if val.eq_ignore_ascii_case("ltr") {
                push(out, PropertyId::Direction, SpecifiedValue::Bool(false));
            }
        } else if name.eq_ignore_ascii_case("width")
            && matches!(
                tag,
                "img"
                    | "table"
                    | "td"
                    | "th"
                    | "hr"
                    | "iframe"
                    | "canvas"
                    | "video"
                    | "embed"
                    | "object"
                    | "col"
                    | "colgroup"
                    | "svg"
                    | "input"
                    | "marquee"
                    | "pre"
            )
        {
            if let Some(len) = parse_html_dimension(val) {
                push(out, PropertyId::Width, SpecifiedValue::Size(SizeSpec::Len(len)));
            }
        } else if name.eq_ignore_ascii_case("height")
            && matches!(
                tag,
                "img"
                    | "table"
                    | "td"
                    | "th"
                    | "tr"
                    | "thead"
                    | "tbody"
                    | "tfoot"
                    | "iframe"
                    | "canvas"
                    | "video"
                    | "embed"
                    | "object"
                    | "svg"
                    | "input"
                    | "marquee"
            )
        {
            if let Some(len) = parse_html_dimension(val) {
                push(out, PropertyId::Height, SpecifiedValue::Size(SizeSpec::Len(len)));
            }
        } else if name.eq_ignore_ascii_case("bgcolor")
            && matches!(
                tag,
                "body" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" | "marquee"
            )
        {
            if let Some(c) = parse_legacy_html_color(val) {
                push(out, PropertyId::BackgroundColor, SpecifiedValue::Color(CssColor::Rgba(c)));
            }
        } else if (name.eq_ignore_ascii_case("text") && tag == "body")
            || (name.eq_ignore_ascii_case("color") && matches!(tag, "font" | "hr"))
        {
            if let Some(c) = parse_legacy_html_color(val) {
                push(out, PropertyId::Color, SpecifiedValue::Color(CssColor::Rgba(c)));
            }
        } else if name.eq_ignore_ascii_case("face") && tag == "font" {
            let fams: Vec<String> = val
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !fams.is_empty() {
                push(out, PropertyId::FontFamily, SpecifiedValue::FontFamilies(fams));
            }
        } else if name.eq_ignore_ascii_case("size") {
            if tag == "font" {
                if let Some(px) = parse_font_size_attr(val) {
                    push(
                        out,
                        PropertyId::FontSize,
                        SpecifiedValue::FontSize(FontSizeSpec::AbsPx(px)),
                    );
                }
            } else if tag == "hr" {
                if let Some(px) = parse_non_neg_px(val) {
                    push(
                        out,
                        PropertyId::Height,
                        SpecifiedValue::Size(SizeSpec::Len(LengthExpr::Dim(px, Unit::Px))),
                    );
                }
            }
        } else if name.eq_ignore_ascii_case("align") {
            apply_align_attr(tag, val, out);
        } else if name.eq_ignore_ascii_case("valign")
            && matches!(
                tag,
                "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "col" | "colgroup"
            )
        {
            let va = match val.trim().to_ascii_lowercase().as_str() {
                "top" => Some(VerticalAlignSpec::Top),
                "middle" => Some(VerticalAlignSpec::Middle),
                "bottom" => Some(VerticalAlignSpec::Bottom),
                "baseline" => Some(VerticalAlignSpec::Baseline),
                _ => None,
            };
            if let Some(v) = va {
                push(out, PropertyId::VerticalAlign, SpecifiedValue::VerticalAlign(v));
            }
        } else if name.eq_ignore_ascii_case("border")
            && matches!(tag, "table" | "img" | "object" | "input")
        {
            if let Some(w) = parse_table_border(val) {
                let style = if w > 0.0 {
                    if tag == "table" {
                        BorderStyle::Outset
                    } else {
                        BorderStyle::Solid
                    }
                } else {
                    BorderStyle::None
                };
                for (pw, ps) in [
                    (PropertyId::BorderTopWidth, PropertyId::BorderTopStyle),
                    (PropertyId::BorderRightWidth, PropertyId::BorderRightStyle),
                    (PropertyId::BorderBottomWidth, PropertyId::BorderBottomStyle),
                    (PropertyId::BorderLeftWidth, PropertyId::BorderLeftStyle),
                ] {
                    push(out, pw, SpecifiedValue::Length(LengthExpr::Dim(w, Unit::Px)));
                    push(out, ps, SpecifiedValue::BorderStyle(style));
                }
            }
        } else if name.eq_ignore_ascii_case("cellspacing") && tag == "table" {
            if let Some(px) = parse_non_neg_px(val) {
                let l = LengthExpr::Dim(px, Unit::Px);
                push(out, PropertyId::BorderSpacing, SpecifiedValue::BorderSpacing(l.clone(), l));
            }
        } else if name.eq_ignore_ascii_case("hspace")
            && matches!(tag, "img" | "table" | "iframe" | "object" | "embed" | "marquee")
        {
            if let Some(px) = parse_non_neg_px(val) {
                let l = LengthExpr::Dim(px, Unit::Px);
                push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(Some(l.clone())));
                push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(Some(l)));
            }
        } else if name.eq_ignore_ascii_case("vspace")
            && matches!(tag, "img" | "table" | "iframe" | "object" | "embed" | "marquee")
        {
            if let Some(px) = parse_non_neg_px(val) {
                let l = LengthExpr::Dim(px, Unit::Px);
                push(out, PropertyId::MarginTop, SpecifiedValue::LengthOrAuto(Some(l.clone())));
                push(out, PropertyId::MarginBottom, SpecifiedValue::LengthOrAuto(Some(l)));
            }
        } else if tag == "body"
            && (name.eq_ignore_ascii_case("marginwidth")
                || name.eq_ignore_ascii_case("leftmargin")
                || name.eq_ignore_ascii_case("rightmargin")
                || name.eq_ignore_ascii_case("marginheight")
                || name.eq_ignore_ascii_case("topmargin")
                || name.eq_ignore_ascii_case("bottommargin"))
        {
            if let Some(px) = parse_non_neg_px(val) {
                let l = LengthExpr::Dim(px, Unit::Px);
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "marginwidth" => {
                        push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(Some(l.clone())));
                        push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    "marginheight" => {
                        push(out, PropertyId::MarginTop, SpecifiedValue::LengthOrAuto(Some(l.clone())));
                        push(out, PropertyId::MarginBottom, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    "leftmargin" => {
                        push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    "rightmargin" => {
                        push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    "topmargin" => {
                        push(out, PropertyId::MarginTop, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    "bottommargin" => {
                        push(out, PropertyId::MarginBottom, SpecifiedValue::LengthOrAuto(Some(l)));
                    }
                    _ => {}
                }
            }
        } else if name.eq_ignore_ascii_case("background")
            && matches!(
                tag,
                "body" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
            )
        {
            if !val.trim().is_empty() {
                let resolved = resolve_url(base_url, val);
                push(
                    out,
                    PropertyId::BackgroundImage,
                    SpecifiedValue::BgImages(vec![BgImageSpec::Url(resolved)]),
                );
            }
        } else if name.eq_ignore_ascii_case("nowrap") && matches!(tag, "td" | "th") {
            push(out, PropertyId::WhiteSpace, SpecifiedValue::WhiteSpace(WhiteSpace::NoWrap));
        } else if name.eq_ignore_ascii_case("type") && matches!(tag, "ul" | "ol" | "li") {
            let lt = match val.trim() {
                "1" => Some("decimal"),
                "a" => Some("lower-alpha"),
                "A" => Some("upper-alpha"),
                "i" => Some("lower-roman"),
                "I" => Some("upper-roman"),
                s if s.eq_ignore_ascii_case("disc") => Some("disc"),
                s if s.eq_ignore_ascii_case("circle") => Some("circle"),
                s if s.eq_ignore_ascii_case("square") => Some("square"),
                s if s.eq_ignore_ascii_case("none") => Some("none"),
                _ => None,
            };
            if let Some(t) = lt {
                push(out, PropertyId::ListStyleType, SpecifiedValue::StringVal(t.to_string()));
            }
        }
    }
}

fn push(out: &mut Vec<Declaration>, prop: PropertyId, val: SpecifiedValue) {
    out.push(Declaration::Longhand {
        prop,
        value: LonghandValue::Specified(val),
        important: false,
    });
}

fn find_enclosing_table(doc: &Document, node: NodeId) -> Option<NodeId> {
    let mut cur = doc.parent(node);
    for _ in 0..4 {
        let p = cur?;
        match doc.tag(p) {
            "table" => return Some(p),
            "tr" | "tbody" | "thead" | "tfoot" => cur = doc.parent(p),
            _ => return None,
        }
    }
    None
}

fn apply_align_attr(tag: &str, val: &str, out: &mut Vec<Declaration>) {
    let v = val.trim().to_ascii_lowercase();
    match tag {
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "td" | "th" | "thead"
        | "tbody" | "tfoot" | "col" | "colgroup" | "caption" => {
            let ta = match v.as_str() {
                "left" => Some(TextAlign::Left),
                "right" => Some(TextAlign::Right),
                "center" | "middle" => Some(TextAlign::Center),
                "justify" => Some(TextAlign::Justify),
                _ => None,
            };
            if let Some(t) = ta {
                push(out, PropertyId::TextAlign, SpecifiedValue::TextAlign(t));
            }
        }
        "hr" => match v.as_str() {
            "left" => {
                push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(Some(LengthExpr::Zero)));
                push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(None));
            }
            "right" => {
                push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(None));
                push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(Some(LengthExpr::Zero)));
            }
            "center" => {
                push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(None));
                push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(None));
            }
            _ => {}
        },
        "table" => match v.as_str() {
            "left" => push(out, PropertyId::Float, SpecifiedValue::Float(Float::Left)),
            "right" => push(out, PropertyId::Float, SpecifiedValue::Float(Float::Right)),
            "center" => {
                push(out, PropertyId::MarginLeft, SpecifiedValue::LengthOrAuto(None));
                push(out, PropertyId::MarginRight, SpecifiedValue::LengthOrAuto(None));
            }
            _ => {}
        },
        "img" | "iframe" | "object" | "embed" | "input" | "legend" => match v.as_str() {
            "left" => push(out, PropertyId::Float, SpecifiedValue::Float(Float::Left)),
            "right" => push(out, PropertyId::Float, SpecifiedValue::Float(Float::Right)),
            "top" => push(out, PropertyId::VerticalAlign, SpecifiedValue::VerticalAlign(VerticalAlignSpec::Top)),
            "texttop" => push(out, PropertyId::VerticalAlign, SpecifiedValue::VerticalAlign(VerticalAlignSpec::TextTop)),
            "middle" | "absmiddle" | "center" => push(out, PropertyId::VerticalAlign, SpecifiedValue::VerticalAlign(VerticalAlignSpec::Middle)),
            "bottom" | "absbottom" => push(out, PropertyId::VerticalAlign, SpecifiedValue::VerticalAlign(VerticalAlignSpec::Bottom)),
            _ => {}
        },
        _ => {}
    }
}

fn parse_html_dimension(raw: &str) -> Option<LengthExpr> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(num_str) = s.strip_suffix('%') {
        let v = num_str.trim().parse::<f32>().ok()?;
        if v >= 0.0 && v.is_finite() {
            return Some(LengthExpr::Dim(v, Unit::Percent));
        }
        return None;
    }
    let num_str = s
        .strip_suffix("px")
        .or_else(|| s.strip_suffix("PX"))
        .unwrap_or(s)
        .trim();
    let v = num_str.parse::<f32>().ok()?;
    if v >= 0.0 && v.is_finite() {
        Some(LengthExpr::Dim(v, Unit::Px))
    } else {
        None
    }
}

fn parse_non_neg_px(raw: &str) -> Option<f32> {
    let s = raw.trim();
    let num_str = s
        .strip_suffix("px")
        .or_else(|| s.strip_suffix("PX"))
        .unwrap_or(s)
        .trim();
    let v = num_str.parse::<f32>().ok()?;
    if v >= 0.0 && v.is_finite() {
        Some(v)
    } else {
        None
    }
}

fn parse_table_border(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() {
        return Some(1.0);
    }
    parse_non_neg_px(s)
}

fn parse_font_size_attr(raw: &str) -> Option<f32> {
    let s = raw.trim();
    let n = s.parse::<i32>().ok()?;
    let idx = if s.starts_with('+') || s.starts_with('-') {
        (3 + n).clamp(1, 7)
    } else {
        n.clamp(1, 7)
    };
    Some(match idx {
        1 => 10.0,
        2 => 13.0,
        3 => 16.0,
        4 => 18.0,
        5 => 24.0,
        6 => 32.0,
        _ => 48.0,
    })
}
