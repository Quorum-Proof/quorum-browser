//! CSS property declaration parsing: all longhands, shorthands, inline styles, and `@supports` checks.

use crate::calc::{parse_angle_deg, parse_length_or_pct, parse_number, parse_number_or_pct_unit, LengthExpr, Unit};
use crate::color::{parse_color, CssColor};
use crate::property::*;
use crate::values_complex::*;
use crate::values_effects::*;
use crate::vars::contains_var;
use anvil_types::{
    Align, BorderStyle, BoxSizing, Clear, Display, FlexDirection, FlexWrap, Float, ObjectFit,
    Overflow, Position, TextAlign, TextDecorationStyle, TextTransform, Visibility, WhiteSpace,
};
use cssparser::{
    parse_important, AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, Token,
};

pub(crate) fn resolve_url(base_url: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("data:") || trimmed.starts_with("blob:") || trimmed.starts_with('#') {
        return trimmed.to_string();
    }
    if let Ok(abs) = url::Url::parse(trimmed) {
        return abs.into();
    }
    if !base_url.is_empty() {
        if let Ok(base) = url::Url::parse(base_url) {
            if let Ok(joined) = base.join(trimmed) {
                return joined.into();
            }
        }
    }
    trimmed.to_string()
}

pub(crate) fn parse_css_wide(input: &mut Parser<'_>) -> Result<CssWide, ()> {
    input
        .try_parse(|p| -> Result<CssWide, ParseError<()>> {
            let kw = p
                .expect_ident()
                .map_err(|_| ParseError::unexpected_token())?
                .to_ascii_lowercase();
            let wide = match kw.as_str() {
                "initial" => CssWide::Initial,
                "inherit" => CssWide::Inherit,
                "unset" => CssWide::Unset,
                "revert" => CssWide::Revert,
                "revert-layer" => CssWide::RevertLayer,
                _ => return Err(ParseError::unexpected_token()),
            };
            p.expect_exhausted()
                .map_err(|_| ParseError::unexpected_token())?;
            Ok(wide)
        })
        .map_err(|_| ())
}

/// Extract raw declaration value slice and trailing `!important` flag from `input`.
pub(crate) fn split_raw_value_and_important<'i>(input: &mut Parser<'i>) -> (&'i str, bool) {
    let start = input.position();
    let end_before_important;
    let mut found_important = false;

    loop {
        let pos = input.position();
        match input.next() {
            Ok(Token::Delim('!')) => {
                let after_bang = input.state();
                if input.try_parse(|p| p.expect_ident_matching("important")).is_ok()
                    && input.is_exhausted()
                {
                    end_before_important = pos;
                    found_important = true;
                    break;
                }
                input.reset(&after_bang);
            }
            Ok(_) => {}
            Err(_) => {
                end_before_important = input.position();
                break;
            }
        }
    }
    let raw = input.slice(start..end_before_important).trim();
    (raw, found_important)
}

/// Parse one declaration (`name: <value> [!important]?`) from an active `cssparser::Parser`.
pub(crate) fn parse_declaration_into(
    name: &str,
    input: &mut Parser<'_>,
    base_url: &str,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let (raw, important) = split_raw_value_and_important(input);
    parse_declaration_raw(name, raw, important, base_url, out)
}

/// Parse one declaration from a raw value string (already stripped of `!important`).
pub(crate) fn parse_declaration_raw(
    name: &str,
    raw: &str,
    important: bool,
    base_url: &str,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    // SVG's own properties travel as inherited variables under a name no page can write.
    let svg_name = crate::SVG_PROPERTIES.iter().find(|p| p.eq_ignore_ascii_case(name)).map(|p| crate::svg_property_key(p));
    let name = svg_name.as_deref().unwrap_or(name);
    if name.starts_with("--") && name.len() >= 3 {
        let mut p = Parser::new(raw);
        let value = if let Ok(wide) = parse_css_wide(&mut p) {
            CustomValue::Wide(wide)
        } else {
            CustomValue::Raw(raw.to_string())
        };
        out.push(Declaration::Custom {
            name: name.to_string(),
            value,
            important,
        });
        return Ok(());
    }

    if let Some(prop) = PropertyId::from_name(name) {
        if contains_var(raw) {
            out.push(Declaration::Longhand {
                prop,
                value: LonghandValue::RawVar {
                    raw: raw.to_string(),
                    base_url: base_url.to_string(),
                },
                important,
            });
            return Ok(());
        }
        let mut p = Parser::new(raw);
        if let Ok(wide) = parse_css_wide(&mut p) {
            out.push(Declaration::Longhand {
                prop,
                value: LonghandValue::Wide(wide),
                important,
            });
            return Ok(());
        }
        let mut p = Parser::new(raw);
        let spec = parse_longhand_value(prop, &mut p, base_url)?;
        p.expect_exhausted().map_err(|_| ())?;
        out.push(Declaration::Longhand {
            prop,
            value: LonghandValue::Specified(spec),
            important,
        });
        return Ok(());
    }

    if let Some(sh) = ShorthandId::from_name(name) {
        if contains_var(raw) {
            out.push(Declaration::VarShorthand {
                shorthand: sh,
                raw: raw.to_string(),
                base_url: base_url.to_string(),
                important,
            });
            return Ok(());
        }
        let mut p = Parser::new(raw);
        if let Ok(wide) = parse_css_wide(&mut p) {
            for &prop in sh.longhands() {
                out.push(Declaration::Longhand {
                    prop,
                    value: LonghandValue::Wide(wide),
                    important,
                });
            }
            return Ok(());
        }
        let mut p = Parser::new(raw);
        let mut temp = Vec::new();
        expand_shorthand(sh, &mut p, base_url, important, &mut temp)?;
        p.expect_exhausted().map_err(|_| ())?;
        out.extend(temp);
        return Ok(());
    }

    Err(())
}

/// Expand a shorthand after `var()` substitution (called during cascade).
pub(crate) fn parse_expanded_shorthand(
    sh: ShorthandId,
    raw: &str,
    base_url: &str,
    important: bool,
) -> Result<Vec<Declaration>, ()> {
    let mut p = Parser::new(raw);
    if let Ok(wide) = parse_css_wide(&mut p) {
        return Ok(sh
            .longhands()
            .iter()
            .map(|&prop| Declaration::Longhand {
                prop,
                value: LonghandValue::Wide(wide),
                important,
            })
            .collect());
    }
    let mut p = Parser::new(raw);
    let mut out = Vec::new();
    expand_shorthand(sh, &mut p, base_url, important, &mut out)?;
    p.expect_exhausted().map_err(|_| ())?;
    Ok(out)
}

/// Parse a substituted longhand value string (called during cascade after `var()`).
pub(crate) fn parse_substituted_longhand(
    prop: PropertyId,
    raw: &str,
    base_url: &str,
) -> Result<LonghandValue, ()> {
    let mut p = Parser::new(raw);
    if let Ok(wide) = parse_css_wide(&mut p) {
        return Ok(LonghandValue::Wide(wide));
    }
    let mut p = Parser::new(raw);
    let spec = parse_longhand_value(prop, &mut p, base_url)?;
    p.expect_exhausted().map_err(|_| ())?;
    Ok(LonghandValue::Specified(spec))
}

/// Check if `(prop: val)` is supported for `@supports`.
pub(crate) fn supports_declaration(prop: &str, val: &str) -> bool {
    let mut tmp = Vec::new();
    parse_declaration_raw(prop.trim(), val.trim(), false, "", &mut tmp).is_ok()
}

/// Parse a standalone CSS declaration list (e.g. inline `style="..."` attribute).
pub(crate) fn parse_declaration_list(css: &str, base_url: &str) -> Vec<Declaration> {
    struct InlineDeclParser<'a> {
        base_url: &'a str,
    }
    impl<'i, 'a> DeclarationParser<'i> for InlineDeclParser<'a> {
        type Declaration = Vec<Declaration>;
        type Error = ();
        fn parse_value(
            &mut self,
            name: CowRcStr<'i>,
            input: &mut Parser<'i>,
            _start: &ParserState,
        ) -> Result<Self::Declaration, ParseError<Self::Error>> {
            let mut decls = Vec::new();
            parse_declaration_into(&name, input, self.base_url, &mut decls)
                .map_err(|_| ParseError::unexpected_token())?;
            Ok(decls)
        }
    }
    impl<'i, 'a> AtRuleParser<'i> for InlineDeclParser<'a> {
        type Prelude = ();
        type AtRule = Vec<Declaration>;
        type Error = ();
    }
    impl<'i, 'a> QualifiedRuleParser<'i> for InlineDeclParser<'a> {
        type Prelude = ();
        type QualifiedRule = Vec<Declaration>;
        type Error = ();
    }
    impl<'i, 'a> RuleBodyItemParser<'i, Vec<Declaration>, ()> for InlineDeclParser<'a> {
        fn parse_declarations(&self) -> bool {
            true
        }
        fn parse_qualified(&self) -> bool {
            false
        }
    }

    let mut parser = Parser::new(css);
    let mut dp = InlineDeclParser { base_url };
    let mut out = Vec::new();
    for decls in RuleBodyParser::new(&mut parser, &mut dp).flatten() {
        out.extend(decls);
    }
    out
}

// ---------------------------------------------------------------------------
// Longhand value parsing
// ---------------------------------------------------------------------------

pub(crate) fn parse_longhand_value(
    prop: PropertyId,
    input: &mut Parser<'_>,
    base_url: &str,
) -> Result<SpecifiedValue, ()> {
    use PropertyId::*;
    match prop {
        Display => parse_display(input).map(SpecifiedValue::Display),
        Position => parse_position(input).map(SpecifiedValue::Position),
        Float => parse_float(input).map(SpecifiedValue::Float),
        Clear => parse_clear(input).map(SpecifiedValue::Clear),
        BoxSizing => parse_box_sizing(input).map(SpecifiedValue::BoxSizing),
        OverflowX | OverflowY => parse_overflow(input).map(SpecifiedValue::Overflow),
        Visibility => parse_visibility(input).map(SpecifiedValue::Visibility),
        Opacity => {
            let v = parse_number_or_pct_unit(input, 1.0)?;
            Ok(SpecifiedValue::Number(v.clamp(0.0, 1.0)))
        }
        ZIndex => {
            if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
                Ok(SpecifiedValue::ZIndex(None))
            } else {
                let n = parse_integer_or_calc(input)?;
                Ok(SpecifiedValue::ZIndex(Some(n)))
            }
        }
        Width | Height | MinWidth | MinHeight | FlexBasis => {
            parse_size_spec(input, prop == FlexBasis).map(SpecifiedValue::Size)
        }
        MaxWidth | MaxHeight => parse_max_size_spec(input).map(SpecifiedValue::MaxSize),
        AspectRatio => parse_aspect_ratio(input).map(SpecifiedValue::AspectRatio),
        Top | Right | Bottom | Left | InsetInlineStart | InsetInlineEnd | MarginTop
        | MarginRight | MarginBottom | MarginLeft | MarginInlineStart | MarginInlineEnd => {
            if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
                Ok(SpecifiedValue::LengthOrAuto(None))
            } else {
                Ok(SpecifiedValue::LengthOrAuto(Some(parse_length_or_pct(
                    input, true,
                )?)))
            }
        }
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft | PaddingInlineStart
        | PaddingInlineEnd => {
            let len = parse_length_or_pct(input, true)?;
            if !len.is_non_negative_guaranteed() {
                return Err(());
            }
            Ok(SpecifiedValue::Length(len))
        }
        BorderTopWidth
        | BorderRightWidth
        | BorderBottomWidth
        | BorderLeftWidth
        | BorderInlineStartWidth
        | BorderInlineEndWidth => parse_border_width(input).map(SpecifiedValue::Length),
        BorderTopStyle
        | BorderRightStyle
        | BorderBottomStyle
        | BorderLeftStyle
        | BorderInlineStartStyle
        | BorderInlineEndStyle => parse_border_style(input).map(SpecifiedValue::BorderStyle),
        BorderTopColor
        | BorderRightColor
        | BorderBottomColor
        | BorderLeftColor
        | BorderInlineStartColor
        | BorderInlineEndColor
        | Color
        | BackgroundColor => parse_color(input).map(SpecifiedValue::Color),
        BorderTopLeftRadius
        | BorderTopRightRadius
        | BorderBottomRightRadius
        | BorderBottomLeftRadius => {
            let first = parse_length_or_pct(input, true)?;
            if !first.is_non_negative_guaranteed() {
                return Err(());
            }
            // Optional vertical radius in 2-value longhand
            if let Ok(second) = input.try_parse(|p| {
                parse_length_or_pct(p, true).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                if !second.is_non_negative_guaranteed() {
                    return Err(());
                }
            }
            Ok(SpecifiedValue::Length(first))
        }
        BackgroundImage => parse_bg_image_list(input, base_url).map(SpecifiedValue::BgImages),
        BackgroundSize => parse_bg_size_list(input).map(SpecifiedValue::BgSizes),
        BackgroundPositionX => parse_bg_pos_axis_list(input, true).map(SpecifiedValue::BgPosList),
        BackgroundPositionY => parse_bg_pos_axis_list(input, false).map(SpecifiedValue::BgPosList),
        BackgroundRepeat => parse_bg_repeat_list(input).map(SpecifiedValue::BgRepeats),
        BackgroundClip => parse_bg_box_list(input, true).map(SpecifiedValue::BgBoxes),
        BackgroundOrigin => parse_bg_box_list(input, false).map(SpecifiedValue::BgBoxes),
        BackgroundAttachment => parse_bg_attachment_list(input).map(SpecifiedValue::BgAttachments),
        BoxShadow => parse_shadows(input, true).map(SpecifiedValue::Shadows),
        TextShadow => parse_shadows(input, false).map(SpecifiedValue::Shadows),
        ClipPath => parse_clip_path(input).map(SpecifiedValue::ClipPath),
        Filter => parse_filter_list(input).map(SpecifiedValue::Filters),
        MixBlendMode => parse_mix_blend_mode(input).map(SpecifiedValue::BlendMode),
        Isolation => match input.expect_ident().map_err(|_| ())?.to_ascii_lowercase().as_str() {
            "isolate" => Ok(SpecifiedValue::Bool(true)),
            "auto" => Ok(SpecifiedValue::Bool(false)),
            _ => Err(()),
        },
        // Only what these do to stacking is kept.
        WillChange | Contain => {
            let stacking: &[&str] = if matches!(prop, WillChange) {
                &["transform", "opacity", "filter", "backdrop-filter", "clip-path", "mask", "mask-image", "perspective", "isolation", "mix-blend-mode", "position", "z-index", "translate", "scale", "rotate"]
            } else {
                &["paint", "layout", "strict", "content"]
            };
            let mut stacks = false;
            loop {
                let name = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
                stacks |= stacking.contains(&name.as_str());
                if matches!(prop, WillChange) && !input.is_exhausted() { input.expect_comma().map_err(|_| ())? }
                if input.is_exhausted() { break }
            }
            Ok(SpecifiedValue::Bool(stacks))
        }
        OutlineWidth => parse_border_width(input).map(SpecifiedValue::Length),
        OutlineStyle => parse_outline_style(input).map(SpecifiedValue::OutlineStyle),
        OutlineColor => parse_outline_color(input).map(SpecifiedValue::Color),
        OutlineOffset => parse_length_or_pct(input, false).map(SpecifiedValue::Length),
        FontFamily => parse_font_family_list(input).map(SpecifiedValue::FontFamilies),
        FontSize => parse_font_size(input).map(SpecifiedValue::FontSize),
        FontWeight => parse_font_weight(input).map(SpecifiedValue::FontWeight),
        FontStyle => parse_font_style(input).map(SpecifiedValue::Bool),
        LetterSpacing | WordSpacing => {
            if input.try_parse(|p| p.expect_ident_matching("normal")).is_ok() {
                Ok(SpecifiedValue::Length(LengthExpr::Zero))
            } else {
                Ok(SpecifiedValue::Length(parse_length_or_pct(input, false)?))
            }
        }
        LineHeight => parse_line_height(input).map(SpecifiedValue::LineHeight),
        TextAlign => parse_text_align(input).map(SpecifiedValue::TextAlign),
        TextIndent => parse_length_or_pct(input, true).map(SpecifiedValue::Length),
        TextTransform => parse_text_transform(input).map(SpecifiedValue::TextTransform),
        WhiteSpace => parse_white_space(input).map(SpecifiedValue::WhiteSpace),
        VerticalAlign => parse_vertical_align(input).map(SpecifiedValue::VerticalAlign),
        TextDecorationLine => parse_text_decoration_line(input),
        TextDecorationColor => parse_color(input).map(|c| SpecifiedValue::OptColor(Some(c))),
        TextDecorationStyle => {
            parse_text_decoration_style(input).map(SpecifiedValue::TextDecorationStyle)
        }
        TextUnderlineOffset => {
            if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
                Ok(SpecifiedValue::LengthOrAuto(None))
            } else {
                Ok(SpecifiedValue::LengthOrAuto(Some(parse_length_or_pct(
                    input, true,
                )?)))
            }
        }
        TextDecorationThickness => {
            if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok()
                || input
                    .try_parse(|p| p.expect_ident_matching("from-font"))
                    .is_ok()
            {
                Ok(SpecifiedValue::LengthOrAuto(None))
            } else {
                let len = parse_length_or_pct(input, true)?;
                if !len.is_non_negative_guaranteed() {
                    return Err(());
                }
                Ok(SpecifiedValue::LengthOrAuto(Some(len)))
            }
        }
        WebkitTextFillColor => parse_color(input).map(|c| SpecifiedValue::OptColor(Some(c))),
        ColorScheme => parse_color_scheme(input).map(SpecifiedValue::Bool),
        TextOverflow => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "clip" => Ok(SpecifiedValue::Bool(false)),
                "ellipsis" => Ok(SpecifiedValue::Bool(true)),
                _ => Err(()),
            }
        }
        OverflowWrap => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "normal" => Ok(SpecifiedValue::Bool(false)),
                "break-word" | "anywhere" => Ok(SpecifiedValue::Bool(true)),
                _ => Err(()),
            }
        }
        WordBreak => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "normal" | "keep-all" => Ok(SpecifiedValue::Bool(false)),
                "break-all" | "break-word" => Ok(SpecifiedValue::Bool(true)),
                _ => Err(()),
            }
        }
        Direction => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "ltr" => Ok(SpecifiedValue::Bool(false)),
                "rtl" => Ok(SpecifiedValue::Bool(true)),
                _ => Err(()),
            }
        }
        ListStyleType => parse_list_style_type(input).map(SpecifiedValue::StringVal),
        FlexDirection => parse_flex_direction(input).map(SpecifiedValue::FlexDirection),
        FlexWrap => parse_flex_wrap(input).map(SpecifiedValue::FlexWrap),
        FlexGrow | FlexShrink => {
            let n = parse_number(input)?;
            if n < 0.0 || !n.is_finite() {
                return Err(());
            }
            Ok(SpecifiedValue::Number(n))
        }
        Order => parse_integer_or_calc(input).map(SpecifiedValue::Int),
        JustifyContent | AlignItems | AlignSelf | AlignContent | JustifyItems | JustifySelf => {
            parse_align(input).map(SpecifiedValue::Align)
        }
        RowGap | ColumnGap => {
            if input.try_parse(|p| p.expect_ident_matching("normal")).is_ok() {
                Ok(SpecifiedValue::Length(LengthExpr::Zero))
            } else {
                let len = parse_length_or_pct(input, true)?;
                if !len.is_non_negative_guaranteed() {
                    return Err(());
                }
                Ok(SpecifiedValue::Length(len))
            }
        }
        GridTemplateColumns | GridTemplateRows => {
            parse_grid_track_list(input).map(SpecifiedValue::GridTracks)
        }
        GridAutoColumns | GridAutoRows => parse_auto_track_list(input).map(SpecifiedValue::Tracks),
        GridTemplateAreas => parse_grid_template_areas(input).map(SpecifiedValue::GridAreas),
        GridAutoFlow => {
            let (column, dense) = parse_grid_auto_flow(input)?;
            Ok(SpecifiedValue::GridAutoFlow { column, dense })
        }
        GridRowStart | GridRowEnd | GridColumnStart | GridColumnEnd => {
            parse_grid_line(input).map(SpecifiedValue::GridLine)
        }
        ObjectFit => parse_object_fit(input).map(SpecifiedValue::ObjectFit),
        ObjectPosition => {
            let (x, y) = parse_bg_position_pair(input)?;
            Ok(SpecifiedValue::PosPair(x, y))
        }
        Transform => parse_transform(input).map(SpecifiedValue::Transform),
        TransformOrigin => {
            let (x, y) = parse_transform_origin(input)?;
            Ok(SpecifiedValue::TransformOrigin(x, y))
        }
        BorderCollapse => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "separate" => Ok(SpecifiedValue::Bool(false)),
                "collapse" => Ok(SpecifiedValue::Bool(true)),
                _ => Err(()),
            }
        }
        TableLayout | CaptionSide => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match (matches!(prop, TableLayout), kw.as_str()) {
                (true, "fixed") | (false, "bottom") => Ok(SpecifiedValue::Bool(true)),
                (true, "auto") | (false, "top") => Ok(SpecifiedValue::Bool(false)),
                _ => Err(()),
            }
        }
        BorderSpacing => {
            let h = parse_length_or_pct(input, false)?;
            if !h.is_non_negative_guaranteed() {
                return Err(());
            }
            let v = input
                .try_parse(|p| {
                    parse_length_or_pct(p, false).map_err(|_| ParseError::<()>::unexpected_token())
                })
                .unwrap_or_else(|_| h.clone());
            if !v.is_non_negative_guaranteed() {
                return Err(());
            }
            Ok(SpecifiedValue::BorderSpacing(h, v))
        }
        PointerEvents => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "none" => Ok(SpecifiedValue::Bool(true)),
                "auto" | "all" | "visible" | "visiblepainted" | "visiblefill" | "visiblestroke"
                | "painted" | "fill" | "stroke" | "bounding-box" => Ok(SpecifiedValue::Bool(false)),
                _ => Err(()),
            }
        }
        Cursor => parse_cursor(input).map(SpecifiedValue::StringVal),
        Content => parse_content(input).map(SpecifiedValue::Content),
        ContainerType => {
            let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            match kw.as_str() {
                "normal" => Ok(SpecifiedValue::ContainerType(ContainerTypeSpec::Normal)),
                "inline-size" => Ok(SpecifiedValue::ContainerType(ContainerTypeSpec::InlineSize)),
                "size" => Ok(SpecifiedValue::ContainerType(ContainerTypeSpec::Size)),
                _ => Err(()),
            }
        }
        ContainerName => {
            if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
                return Ok(SpecifiedValue::ContainerName(vec![]));
            }
            let mut names = Vec::new();
            while !input.is_exhausted() {
                names.push(input.expect_ident().map_err(|_| ())?.to_string());
            }
            if names.is_empty() {
                return Err(());
            }
            Ok(SpecifiedValue::ContainerName(names))
        }
    }
}

// ---------------------------------------------------------------------------
// Shorthand expansion
// ---------------------------------------------------------------------------

pub(crate) fn expand_shorthand(
    sh: ShorthandId,
    input: &mut Parser<'_>,
    base_url: &str,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    use PropertyId::*;
    match sh {
        ShorthandId::Overflow => {
            let x = parse_overflow(input)?;
            let y = input
                .try_parse(|p| parse_overflow(p).map_err(|_| ParseError::<()>::unexpected_token()))
                .unwrap_or(x);
            out.push(Declaration::Longhand {
                prop: OverflowX,
                value: LonghandValue::Specified(SpecifiedValue::Overflow(x)),
                important,
            });
            out.push(Declaration::Longhand {
                prop: OverflowY,
                value: LonghandValue::Specified(SpecifiedValue::Overflow(y)),
                important,
            });
            Ok(())
        }
        ShorthandId::Inset => expand_4_sides_auto(input, [Top, Right, Bottom, Left], important, out),
        ShorthandId::InsetBlock => expand_2_sides_auto(input, [Top, Bottom], important, out),
        ShorthandId::InsetInline => {
            expand_2_sides_auto(input, [InsetInlineStart, InsetInlineEnd], important, out)
        }
        ShorthandId::Margin => {
            expand_4_sides_auto(input, [MarginTop, MarginRight, MarginBottom, MarginLeft], important, out)
        }
        ShorthandId::MarginBlock => {
            expand_2_sides_auto(input, [MarginTop, MarginBottom], important, out)
        }
        ShorthandId::MarginInline => {
            expand_2_sides_auto(input, [MarginInlineStart, MarginInlineEnd], important, out)
        }
        ShorthandId::Padding => expand_4_sides_len(
            input,
            [PaddingTop, PaddingRight, PaddingBottom, PaddingLeft],
            true,
            important,
            out,
        ),
        ShorthandId::PaddingBlock => {
            expand_2_sides_len(input, [PaddingTop, PaddingBottom], true, important, out)
        }
        ShorthandId::PaddingInline => expand_2_sides_len(
            input,
            [PaddingInlineStart, PaddingInlineEnd],
            true,
            important,
            out,
        ),
        ShorthandId::Border => {
            let (w, s, c) = parse_border_triple(input)?;
            for (pw, ps, pc) in [
                (BorderTopWidth, BorderTopStyle, BorderTopColor),
                (BorderRightWidth, BorderRightStyle, BorderRightColor),
                (BorderBottomWidth, BorderBottomStyle, BorderBottomColor),
                (BorderLeftWidth, BorderLeftStyle, BorderLeftColor),
            ] {
                push_border_side(pw, ps, pc, w.clone(), s, c.clone(), important, out);
            }
            Ok(())
        }
        ShorthandId::BorderTop | ShorthandId::BorderBlockStart => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderTopWidth, BorderTopStyle, BorderTopColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderRight => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderRightWidth, BorderRightStyle, BorderRightColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderBottom | ShorthandId::BorderBlockEnd => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderBottomWidth, BorderBottomStyle, BorderBottomColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderLeft => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderLeftWidth, BorderLeftStyle, BorderLeftColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderBlock => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderTopWidth, BorderTopStyle, BorderTopColor, w.clone(), s, c.clone(), important, out);
            push_border_side(BorderBottomWidth, BorderBottomStyle, BorderBottomColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderInline => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderInlineStartWidth, BorderInlineStartStyle, BorderInlineStartColor, w.clone(), s, c.clone(), important, out);
            push_border_side(BorderInlineEndWidth, BorderInlineEndStyle, BorderInlineEndColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderInlineStart => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderInlineStartWidth, BorderInlineStartStyle, BorderInlineStartColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderInlineEnd => {
            let (w, s, c) = parse_border_triple(input)?;
            push_border_side(BorderInlineEndWidth, BorderInlineEndStyle, BorderInlineEndColor, w, s, c, important, out);
            Ok(())
        }
        ShorthandId::BorderWidth => {
            let vals = parse_1_to_4(input, parse_border_width)?;
            for (p, v) in [BorderTopWidth, BorderRightWidth, BorderBottomWidth, BorderLeftWidth]
                .into_iter()
                .zip(vals)
            {
                out.push(Declaration::Longhand {
                    prop: p,
                    value: LonghandValue::Specified(SpecifiedValue::Length(v)),
                    important,
                });
            }
            Ok(())
        }
        ShorthandId::BorderStyle => {
            let vals = parse_1_to_4(input, parse_border_style)?;
            for (p, v) in [BorderTopStyle, BorderRightStyle, BorderBottomStyle, BorderLeftStyle]
                .into_iter()
                .zip(vals)
            {
                out.push(Declaration::Longhand {
                    prop: p,
                    value: LonghandValue::Specified(SpecifiedValue::BorderStyle(v)),
                    important,
                });
            }
            Ok(())
        }
        ShorthandId::BorderColor => {
            let vals = parse_1_to_4(input, parse_color)?;
            for (p, v) in [BorderTopColor, BorderRightColor, BorderBottomColor, BorderLeftColor]
                .into_iter()
                .zip(vals)
            {
                out.push(Declaration::Longhand {
                    prop: p,
                    value: LonghandValue::Specified(SpecifiedValue::Color(v)),
                    important,
                });
            }
            Ok(())
        }
        ShorthandId::BorderRadius => {
            let parse_non_neg = |p: &mut Parser<'_>| -> Result<LengthExpr, ()> {
                let l = parse_length_or_pct(p, true)?;
                if !l.is_non_negative_guaranteed() {
                    return Err(());
                }
                Ok(l)
            };
            let vals = parse_1_to_4(input, parse_non_neg)?;
            // Optional `/ vertical-radii` validated and skipped (ComputedStyle holds single radius per corner)
            if input.try_parse(|p| p.expect_delim('/')).is_ok() {
                let _ = parse_1_to_4(input, parse_non_neg)?;
            }
            for (p, v) in [
                BorderTopLeftRadius,
                BorderTopRightRadius,
                BorderBottomRightRadius,
                BorderBottomLeftRadius,
            ]
            .into_iter()
            .zip(vals)
            {
                out.push(Declaration::Longhand {
                    prop: p,
                    value: LonghandValue::Specified(SpecifiedValue::Length(v)),
                    important,
                });
            }
            Ok(())
        }
        ShorthandId::Outline => expand_outline_shorthand(input, important, out),
        ShorthandId::Background => expand_background_shorthand(input, base_url, important, out),
        ShorthandId::BackgroundPosition => {
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            loop {
                let (x, y) = parse_bg_position_pair(input)?;
                xs.push(x);
                ys.push(y);
                if input.try_parse(|p| p.expect_comma()).is_err() {
                    break;
                }
            }
            out.push(Declaration::Longhand {
                prop: BackgroundPositionX,
                value: LonghandValue::Specified(SpecifiedValue::BgPosList(xs)),
                important,
            });
            out.push(Declaration::Longhand {
                prop: BackgroundPositionY,
                value: LonghandValue::Specified(SpecifiedValue::BgPosList(ys)),
                important,
            });
            Ok(())
        }
        ShorthandId::Font => expand_font_shorthand(input, important, out),
        ShorthandId::TextDecoration => expand_text_decoration(input, important, out),
        ShorthandId::ListStyle => expand_list_style(input, important, out),
        ShorthandId::Flex => expand_flex(input, important, out),
        ShorthandId::FlexFlow => expand_flex_flow(input, important, out),
        ShorthandId::PlaceContent => {
            expand_place(input, AlignContent, JustifyContent, important, out)
        }
        ShorthandId::PlaceItems => expand_place(input, AlignItems, JustifyItems, important, out),
        ShorthandId::PlaceSelf => expand_place(input, AlignSelf, JustifySelf, important, out),
        ShorthandId::Gap => {
            let parse_g = |p: &mut Parser<'_>| -> Result<LengthExpr, ()> {
                if p.try_parse(|p| p.expect_ident_matching("normal")).is_ok() {
                    return Ok(LengthExpr::Zero);
                }
                let l = parse_length_or_pct(p, true)?;
                if !l.is_non_negative_guaranteed() {
                    return Err(());
                }
                Ok(l)
            };
            let row = parse_g(input)?;
            let col = input
                .try_parse(|p| parse_g(p).map_err(|_| ParseError::<()>::unexpected_token()))
                .unwrap_or_else(|_| row.clone());
            out.push(Declaration::Longhand {
                prop: RowGap,
                value: LonghandValue::Specified(SpecifiedValue::Length(row)),
                important,
            });
            out.push(Declaration::Longhand {
                prop: ColumnGap,
                value: LonghandValue::Specified(SpecifiedValue::Length(col)),
                important,
            });
            Ok(())
        }
        ShorthandId::GridRow => expand_grid_line_pair(input, GridRowStart, GridRowEnd, important, out),
        ShorthandId::GridColumn => {
            expand_grid_line_pair(input, GridColumnStart, GridColumnEnd, important, out)
        }
        ShorthandId::GridArea => expand_grid_area(input, important, out),
        ShorthandId::GridTemplate => expand_grid_template(input, important, out),
        ShorthandId::Grid => expand_grid_shorthand(input, important, out),
        ShorthandId::Container => {
            let names = if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
                vec![]
            } else {
                let mut ns = Vec::new();
                while let Ok(id) = input.try_parse(|p| p.expect_ident().map(|i| i.to_string())) {
                    ns.push(id);
                }
                if ns.is_empty() {
                    return Err(());
                }
                ns
            };
            let ctype = if input.try_parse(|p| p.expect_delim('/')).is_ok() {
                let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
                match kw.as_str() {
                    "normal" => ContainerTypeSpec::Normal,
                    "inline-size" => ContainerTypeSpec::InlineSize,
                    "size" => ContainerTypeSpec::Size,
                    _ => return Err(()),
                }
            } else {
                ContainerTypeSpec::Normal
            };
            out.push(Declaration::Longhand {
                prop: ContainerName,
                value: LonghandValue::Specified(SpecifiedValue::ContainerName(names)),
                important,
            });
            out.push(Declaration::Longhand {
                prop: ContainerType,
                value: LonghandValue::Specified(SpecifiedValue::ContainerType(ctype)),
                important,
            });
            Ok(())
        }
    }
}

fn expand_grid_shorthand(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let st = input.state();
    let mut temp = Vec::new();
    if expand_grid_template(input, important, &mut temp).is_ok() && input.is_exhausted() {
        out.extend(temp);
        out.push(Declaration::Longhand {
            prop: PropertyId::GridAutoFlow,
            value: LonghandValue::Specified(SpecifiedValue::GridAutoFlow {
                column: false,
                dense: false,
            }),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridAutoRows,
            value: LonghandValue::Specified(SpecifiedValue::Tracks(vec![])),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridAutoColumns,
            value: LonghandValue::Specified(SpecifiedValue::Tracks(vec![])),
            important,
        });
        return Ok(());
    }
    input.reset(&st);
    // `auto-flow [dense]? [<auto-rows>]? / <cols>` or `<rows> / auto-flow [dense]? [<auto-cols>]?`
    if input
        .try_parse(|p| p.expect_ident_matching("auto-flow"))
        .is_ok()
    {
        let dense = input.try_parse(|p| p.expect_ident_matching("dense")).is_ok();
        let auto_rows = if input.try_parse(|p| p.expect_delim('/')).is_ok() {
            vec![]
        } else {
            let mut tr = Vec::new();
            while input.try_parse(|p| p.expect_delim('/')).is_err() {
                tr.push(parse_track_spec(input)?);
            }
            tr
        };
        let cols = parse_grid_track_list(input)?;
        out.push(Declaration::Longhand {
            prop: PropertyId::GridAutoFlow,
            value: LonghandValue::Specified(SpecifiedValue::GridAutoFlow {
                column: false,
                dense,
            }),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridAutoRows,
            value: LonghandValue::Specified(SpecifiedValue::Tracks(auto_rows)),
            important,
        });
        out.push(Declaration::Longhand {
            prop: PropertyId::GridTemplateColumns,
            value: LonghandValue::Specified(SpecifiedValue::GridTracks(cols)),
            important,
        });
        return Ok(());
    }
    let rows = parse_grid_track_list(input)?;
    input.expect_delim('/').map_err(|_| ())?;
    input.expect_ident_matching("auto-flow").map_err(|_| ())?;
    let dense = input.try_parse(|p| p.expect_ident_matching("dense")).is_ok();
    let auto_cols = if input.is_exhausted() {
        vec![]
    } else {
        parse_auto_track_list(input)?
    };
    out.push(Declaration::Longhand {
        prop: PropertyId::GridTemplateRows,
        value: LonghandValue::Specified(SpecifiedValue::GridTracks(rows)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::GridAutoFlow,
        value: LonghandValue::Specified(SpecifiedValue::GridAutoFlow {
            column: true,
            dense,
        }),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::GridAutoColumns,
        value: LonghandValue::Specified(SpecifiedValue::Tracks(auto_cols)),
        important,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// Individual value parsers
// ---------------------------------------------------------------------------

fn parse_1_to_4<T: Clone>(
    input: &mut Parser<'_>,
    mut f: impl FnMut(&mut Parser<'_>) -> Result<T, ()>,
) -> Result<[T; 4], ()> {
    let mut vals = Vec::with_capacity(4);
    vals.push(f(input)?);
    while vals.len() < 4 {
        if let Ok(v) = input.try_parse(|p| f(p).map_err(|_| ParseError::<()>::unexpected_token())) {
            vals.push(v);
        } else {
            break;
        }
    }
    Ok(match vals.len() {
        1 => [vals[0].clone(), vals[0].clone(), vals[0].clone(), vals[0].clone()],
        2 => [vals[0].clone(), vals[1].clone(), vals[0].clone(), vals[1].clone()],
        3 => [vals[0].clone(), vals[1].clone(), vals[2].clone(), vals[1].clone()],
        _ => [vals[0].clone(), vals[1].clone(), vals[2].clone(), vals[3].clone()],
    })
}

fn expand_4_sides_auto(
    input: &mut Parser<'_>,
    props: [PropertyId; 4],
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let vals = parse_1_to_4(input, |p| {
        if p.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
            Ok(None)
        } else {
            Ok(Some(parse_length_or_pct(p, true)?))
        }
    })?;
    for (prop, v) in props.into_iter().zip(vals) {
        out.push(Declaration::Longhand {
            prop,
            value: LonghandValue::Specified(SpecifiedValue::LengthOrAuto(v)),
            important,
        });
    }
    Ok(())
}

fn expand_2_sides_auto(
    input: &mut Parser<'_>,
    props: [PropertyId; 2],
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let parse_one = |p: &mut Parser<'_>| -> Result<Option<LengthExpr>, ()> {
        if p.try_parse(|p| p.expect_ident_matching("auto")).is_ok() {
            Ok(None)
        } else {
            Ok(Some(parse_length_or_pct(p, true)?))
        }
    };
    let a = parse_one(input)?;
    let b = input
        .try_parse(|p| parse_one(p).map_err(|_| ParseError::<()>::unexpected_token()))
        .unwrap_or_else(|_| a.clone());
    out.push(Declaration::Longhand {
        prop: props[0],
        value: LonghandValue::Specified(SpecifiedValue::LengthOrAuto(a)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: props[1],
        value: LonghandValue::Specified(SpecifiedValue::LengthOrAuto(b)),
        important,
    });
    Ok(())
}

fn expand_4_sides_len(
    input: &mut Parser<'_>,
    props: [PropertyId; 4],
    non_neg: bool,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let vals = parse_1_to_4(input, |p| {
        let l = parse_length_or_pct(p, true)?;
        if non_neg && !l.is_non_negative_guaranteed() {
            return Err(());
        }
        Ok(l)
    })?;
    for (prop, v) in props.into_iter().zip(vals) {
        out.push(Declaration::Longhand {
            prop,
            value: LonghandValue::Specified(SpecifiedValue::Length(v)),
            important,
        });
    }
    Ok(())
}

fn expand_2_sides_len(
    input: &mut Parser<'_>,
    props: [PropertyId; 2],
    non_neg: bool,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let parse_one = |p: &mut Parser<'_>| -> Result<LengthExpr, ()> {
        let l = parse_length_or_pct(p, true)?;
        if non_neg && !l.is_non_negative_guaranteed() {
            return Err(());
        }
        Ok(l)
    };
    let a = parse_one(input)?;
    let b = input
        .try_parse(|p| parse_one(p).map_err(|_| ParseError::<()>::unexpected_token()))
        .unwrap_or_else(|_| a.clone());
    out.push(Declaration::Longhand {
        prop: props[0],
        value: LonghandValue::Specified(SpecifiedValue::Length(a)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: props[1],
        value: LonghandValue::Specified(SpecifiedValue::Length(b)),
        important,
    });
    Ok(())
}

fn parse_border_triple(input: &mut Parser<'_>) -> Result<(LengthExpr, BorderStyle, CssColor), ()> {
    let mut width: Option<LengthExpr> = None;
    let mut style: Option<BorderStyle> = None;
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
                parse_border_style(p).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                style = Some(s);
                any = true;
                continue;
            }
        }
        if color.is_none() {
            if let Ok(c) = input
                .try_parse(|p| parse_color(p).map_err(|_| ParseError::<()>::unexpected_token()))
            {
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
    Ok((
        width.unwrap_or(LengthExpr::Dim(3.0, Unit::Px)),
        style.unwrap_or(BorderStyle::None),
        color.unwrap_or(CssColor::CurrentColor),
    ))
}

#[allow(clippy::too_many_arguments)]
fn push_border_side(
    pw: PropertyId,
    ps: PropertyId,
    pc: PropertyId,
    w: LengthExpr,
    s: BorderStyle,
    c: CssColor,
    important: bool,
    out: &mut Vec<Declaration>,
) {
    out.push(Declaration::Longhand {
        prop: pw,
        value: LonghandValue::Specified(SpecifiedValue::Length(w)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: ps,
        value: LonghandValue::Specified(SpecifiedValue::BorderStyle(s)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: pc,
        value: LonghandValue::Specified(SpecifiedValue::Color(c)),
        important,
    });
}

pub(crate) fn parse_border_width(input: &mut Parser<'_>) -> Result<LengthExpr, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "thin" => Ok(LengthExpr::Dim(1.0, Unit::Px)),
            "medium" => Ok(LengthExpr::Dim(3.0, Unit::Px)),
            "thick" => Ok(LengthExpr::Dim(5.0, Unit::Px)),
            _ => Err(()),
        };
    }
    let len = parse_length_or_pct(input, false)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(len)
}

pub(crate) fn parse_border_style(input: &mut Parser<'_>) -> Result<BorderStyle, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "none" => Ok(BorderStyle::None),
        "hidden" => Ok(BorderStyle::Hidden),
        "solid" => Ok(BorderStyle::Solid),
        "dashed" => Ok(BorderStyle::Dashed),
        "dotted" => Ok(BorderStyle::Dotted),
        "double" => Ok(BorderStyle::Double),
        "groove" => Ok(BorderStyle::Groove),
        "ridge" => Ok(BorderStyle::Ridge),
        "inset" => Ok(BorderStyle::Inset),
        "outset" => Ok(BorderStyle::Outset),
        _ => Err(()),
    }
}

fn parse_display(input: &mut Parser<'_>) -> Result<Display, ()> {
    let first = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    let second = input
        .try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase()))
        .ok();
    match (first.as_str(), second.as_deref()) {
        ("none", None) => Ok(Display::None),
        ("contents", None) => Ok(Display::Contents),
        ("block", None) | ("block", Some("flow")) | ("flow", Some("block")) => Ok(Display::Block),
        ("inline", None) | ("inline", Some("flow")) | ("flow", Some("inline")) => Ok(Display::Inline),
        ("inline-block", None) | ("inline", Some("flow-root")) | ("flow-root", Some("inline")) => {
            Ok(Display::InlineBlock)
        }
        ("flow-root", None) | ("block", Some("flow-root")) | ("flow-root", Some("block")) => {
            Ok(Display::FlowRoot)
        }
        ("flex", None) | ("block", Some("flex")) | ("flex", Some("block")) => Ok(Display::Flex),
        ("inline-flex", None) | ("inline", Some("flex")) | ("flex", Some("inline")) => {
            Ok(Display::InlineFlex)
        }
        ("grid", None) | ("block", Some("grid")) | ("grid", Some("block")) => Ok(Display::Grid),
        ("inline-grid", None) | ("inline", Some("grid")) | ("grid", Some("inline")) => {
            Ok(Display::InlineGrid)
        }
        ("list-item", None) | ("block", Some("list-item")) | ("list-item", Some("block")) => {
            Ok(Display::ListItem)
        }
        ("table", None) | ("block", Some("table")) => Ok(Display::Table),
        ("inline-table", None) | ("inline", Some("table")) => Ok(Display::InlineTable),
        ("table-row-group", None) => Ok(Display::TableRowGroup),
        ("table-header-group", None) => Ok(Display::TableHeaderGroup),
        ("table-footer-group", None) => Ok(Display::TableFooterGroup),
        ("table-row", None) => Ok(Display::TableRow),
        ("table-cell", None) => Ok(Display::TableCell),
        ("table-caption", None) => Ok(Display::TableCaption),
        ("table-column", None) => Ok(Display::TableColumn),
        ("table-column-group", None) => Ok(Display::TableColumnGroup),
        _ => Err(()),
    }
}

fn parse_position(input: &mut Parser<'_>) -> Result<Position, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "static" => Ok(Position::Static),
        "relative" => Ok(Position::Relative),
        "absolute" => Ok(Position::Absolute),
        "fixed" => Ok(Position::Fixed),
        "sticky" => Ok(Position::Sticky),
        _ => Err(()),
    }
}

fn parse_float(input: &mut Parser<'_>) -> Result<Float, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "none" => Ok(Float::None),
        "left" | "inline-start" => Ok(Float::Left),
        "right" | "inline-end" => Ok(Float::Right),
        _ => Err(()),
    }
}

fn parse_clear(input: &mut Parser<'_>) -> Result<Clear, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "none" => Ok(Clear::None),
        "left" | "inline-start" => Ok(Clear::Left),
        "right" | "inline-end" => Ok(Clear::Right),
        "both" => Ok(Clear::Both),
        _ => Err(()),
    }
}

fn parse_box_sizing(input: &mut Parser<'_>) -> Result<BoxSizing, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "content-box" => Ok(BoxSizing::ContentBox),
        "border-box" => Ok(BoxSizing::BorderBox),
        _ => Err(()),
    }
}

fn parse_overflow(input: &mut Parser<'_>) -> Result<Overflow, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "visible" => Ok(Overflow::Visible),
        "hidden" => Ok(Overflow::Hidden),
        "clip" => Ok(Overflow::Clip),
        "scroll" => Ok(Overflow::Scroll),
        "auto" | "overlay" => Ok(Overflow::Auto),
        _ => Err(()),
    }
}

fn parse_visibility(input: &mut Parser<'_>) -> Result<Visibility, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "visible" => Ok(Visibility::Visible),
        "hidden" => Ok(Visibility::Hidden),
        "collapse" => Ok(Visibility::Collapse),
        _ => Err(()),
    }
}

fn parse_integer_or_calc(input: &mut Parser<'_>) -> Result<i32, ()> {
    if let Ok(i) = input.try_parse(|p| p.expect_integer()) {
        return Ok(i);
    }
    // Bare fractional numbers are invalid. Only a math function may
    // produce a number that is rounded to satisfy an integer property.
    let checkpoint = input.state();
    let math = matches!(input.next(), Ok(Token::Function(_)));
    input.reset(&checkpoint);
    if !math { return Err(()); }
    let n = parse_number(input)?;
    if !n.is_finite() { return Err(()); }
    Ok((n + 0.5).floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
}

fn parse_size_spec(input: &mut Parser<'_>, allow_content: bool) -> Result<SizeSpec, ()> {
    if allow_content {
        let start = input.state();
        if let Ok(name) = input.try_parse(|p| p.expect_function().map(|n| n.to_ascii_lowercase())) {
            if matches!(name.as_str(), "fit-content" | "stretch") {
                return input.parse_nested_block(|p| -> Result<SizeSpec, cssparser::ParseError<()>> {
                    let length = parse_length_or_pct(p, true).map_err(|_| cssparser::ParseError::unexpected_token())?;
                    p.expect_exhausted().map_err(|_| cssparser::ParseError::unexpected_token())?;
                    if !length.is_non_negative_guaranteed() { return Err(cssparser::ParseError::unexpected_token()); }
                    Ok(if name == "stretch" { SizeSpec::Stretch(length) } else { SizeSpec::Fit(length) })
                }).map_err(|_| ());
            }
            input.reset(&start);
        }
    }
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "auto" => Ok(SizeSpec::Auto),
            "content" if allow_content => Ok(SizeSpec::Content),
            "min-content" => Ok(SizeSpec::MinContent),
            "max-content" => Ok(SizeSpec::MaxContent),
            "fit-content" => Ok(SizeSpec::FitContent),
            _ => Err(()),
        };
    }
    let len = parse_length_or_pct(input, true)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(SizeSpec::Len(len))
}

fn parse_max_size_spec(input: &mut Parser<'_>) -> Result<MaxSizeSpec, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "none" => Ok(MaxSizeSpec::None),
            "min-content" => Ok(MaxSizeSpec::MinContent),
            "max-content" => Ok(MaxSizeSpec::MaxContent),
            "fit-content" => Ok(MaxSizeSpec::FitContent),
            _ => Err(()),
        };
    }
    let len = parse_length_or_pct(input, true)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(MaxSizeSpec::Len(len))
}

fn parse_aspect_ratio(input: &mut Parser<'_>) -> Result<Option<f32>, ()> {
    let saw_auto = input.try_parse(|p| p.expect_ident_matching("auto")).is_ok();
    if saw_auto && input.is_exhausted() {
        return Ok(None);
    }
    let a = parse_number(input)?;
    if a <= 0.0 || !a.is_finite() {
        return Err(());
    }
    let ratio = if input.try_parse(|p| p.expect_delim('/')).is_ok() {
        let b = parse_number(input)?;
        if b <= 0.0 || !b.is_finite() {
            return Err(());
        }
        a / b
    } else {
        a
    };
    if !saw_auto {
        let _ = input.try_parse(|p| p.expect_ident_matching("auto"));
    }
    Ok(Some(ratio))
}

pub(crate) fn parse_font_family_list(input: &mut Parser<'_>) -> Result<Vec<String>, ()> {
    let mut families = Vec::new();
    loop {
        if let Ok(s) = input.try_parse(|p| p.expect_string().map(|s| s.to_string())) {
            families.push(s);
        } else {
            let mut parts = Vec::new();
            while let Ok(id) = input.try_parse(|p| p.expect_ident().map(|i| i.to_string())) {
                parts.push(id);
            }
            if parts.is_empty() {
                return Err(());
            }
            families.push(parts.join(" "));
        }
        if input.try_parse(|p| p.expect_comma()).is_err() {
            break;
        }
    }
    if families.is_empty() {
        return Err(());
    }
    Ok(families)
}

pub(crate) fn parse_font_size(input: &mut Parser<'_>) -> Result<FontSizeSpec, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "xx-small" => Ok(FontSizeSpec::AbsPx(9.0)),
            "x-small" => Ok(FontSizeSpec::AbsPx(10.0)),
            "small" => Ok(FontSizeSpec::AbsPx(13.0)),
            "medium" => Ok(FontSizeSpec::AbsPx(16.0)),
            "large" => Ok(FontSizeSpec::AbsPx(18.0)),
            "x-large" => Ok(FontSizeSpec::AbsPx(24.0)),
            "xx-large" => Ok(FontSizeSpec::AbsPx(32.0)),
            "xxx-large" => Ok(FontSizeSpec::AbsPx(48.0)),
            "smaller" => Ok(FontSizeSpec::Smaller),
            "larger" => Ok(FontSizeSpec::Larger),
            _ => Err(()),
        };
    }
    let len = parse_length_or_pct(input, true)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(FontSizeSpec::Len(len))
}

pub(crate) fn parse_font_weight(input: &mut Parser<'_>) -> Result<FontWeightSpec, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "normal" => Ok(FontWeightSpec::Num(400)),
            "bold" => Ok(FontWeightSpec::Num(700)),
            "bolder" => Ok(FontWeightSpec::Bolder),
            "lighter" => Ok(FontWeightSpec::Lighter),
            _ => Err(()),
        };
    }
    let n = parse_number(input)?;
    if !(1.0..=1000.0).contains(&n) {
        return Err(());
    }
    Ok(FontWeightSpec::Num(n.round() as u16))
}

fn parse_font_style(input: &mut Parser<'_>) -> Result<bool, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "normal" => Ok(false),
        "italic" => Ok(true),
        "oblique" => {
            let _ = input.try_parse(|p| {
                parse_angle_deg(p, false).map_err(|_| ParseError::<()>::unexpected_token())
            });
            Ok(true)
        }
        _ => Err(()),
    }
}

pub(crate) fn parse_line_height(input: &mut Parser<'_>) -> Result<LineHeightSpec, ()> {
    if input.try_parse(|p| p.expect_ident_matching("normal")).is_ok() {
        return Ok(LineHeightSpec::Normal);
    }
    let st = input.state();
    if let Ok(n) = input.try_parse(|p| -> Result<f32, ParseError<()>> {
        match p.next().map_err(|_| ParseError::unexpected_token())? {
            Token::Number { value, .. } if *value >= 0.0 => Ok(*value),
            _ => Err(ParseError::unexpected_token()),
        }
    }) {
        return Ok(LineHeightSpec::Number(n));
    }
    input.reset(&st);
    let len = parse_length_or_pct(input, true)?;
    if !len.is_non_negative_guaranteed() {
        return Err(());
    }
    Ok(LineHeightSpec::Len(len))
}

fn parse_text_align(input: &mut Parser<'_>) -> Result<TextAlign, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "start" => Ok(TextAlign::Start),
        "end" => Ok(TextAlign::End),
        "left" | "-webkit-left" => Ok(TextAlign::Left),
        "right" | "-webkit-right" => Ok(TextAlign::Right),
        "center" | "-webkit-center" => Ok(TextAlign::Center),
        "justify" | "justify-all" => Ok(TextAlign::Justify),
        _ => Err(()),
    }
}

fn parse_text_transform(input: &mut Parser<'_>) -> Result<TextTransform, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "none" => Ok(TextTransform::None),
        "uppercase" => Ok(TextTransform::Uppercase),
        "lowercase" => Ok(TextTransform::Lowercase),
        "capitalize" => Ok(TextTransform::Capitalize),
        _ => Err(()),
    }
}

fn parse_white_space(input: &mut Parser<'_>) -> Result<WhiteSpace, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "normal" => Ok(WhiteSpace::Normal),
        "nowrap" => Ok(WhiteSpace::NoWrap),
        "pre" => Ok(WhiteSpace::Pre),
        "pre-wrap" => Ok(WhiteSpace::PreWrap),
        "pre-line" => Ok(WhiteSpace::PreLine),
        "break-spaces" => Ok(WhiteSpace::BreakSpaces),
        _ => Err(()),
    }
}

fn parse_vertical_align(input: &mut Parser<'_>) -> Result<VerticalAlignSpec, ()> {
    if let Ok(kw) = input.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "baseline" => Ok(VerticalAlignSpec::Baseline),
            "sub" => Ok(VerticalAlignSpec::Sub),
            "super" => Ok(VerticalAlignSpec::Super),
            "top" => Ok(VerticalAlignSpec::Top),
            "text-top" => Ok(VerticalAlignSpec::TextTop),
            "middle" => Ok(VerticalAlignSpec::Middle),
            "bottom" => Ok(VerticalAlignSpec::Bottom),
            "text-bottom" => Ok(VerticalAlignSpec::TextBottom),
            _ => Err(()),
        };
    }
    Ok(VerticalAlignSpec::Len(parse_length_or_pct(input, true)?))
}

fn parse_text_decoration_line(input: &mut Parser<'_>) -> Result<SpecifiedValue, ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
        return Ok(SpecifiedValue::TextDecoration {
            underline: false,
            line_through: false,
            overline: false,
        });
    }
    let mut underline = false;
    let mut line_through = false;
    let mut overline = false;
    let mut any = false;
    while !input.is_exhausted() {
        let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        match kw.as_str() {
            "underline" => {
                underline = true;
                any = true;
            }
            "line-through" => {
                line_through = true;
                any = true;
            }
            "overline" => {
                overline = true;
                any = true;
            }
            "blink" => {
                any = true;
            }
            _ => return Err(()),
        }
    }
    if !any {
        return Err(());
    }
    Ok(SpecifiedValue::TextDecoration {
        underline,
        line_through,
        overline,
    })
}

fn expand_text_decoration(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut underline = false;
    let mut line_through = false;
    let mut overline = false;
    let mut saw_line = false;
    let mut saw_none = false;
    let mut color: Option<CssColor> = None;
    let mut style: Option<TextDecorationStyle> = None;
    let mut thickness: Option<Option<LengthExpr>> = None;
    let mut any = false;
    while !input.is_exhausted() {
        if color.is_none() {
            if let Ok(c) = input
                .try_parse(|p| parse_color(p).map_err(|_| ParseError::<()>::unexpected_token()))
            {
                color = Some(c);
                any = true;
                continue;
            }
        }
        if thickness.is_none() {
            if let Ok(l) = input.try_parse(|p| {
                let len = parse_length_or_pct(p, true)
                    .map_err(|_| ParseError::<()>::unexpected_token())?;
                if !len.is_non_negative_guaranteed() {
                    return Err(ParseError::<()>::unexpected_token());
                }
                Ok(len)
            }) {
                thickness = Some(Some(l));
                any = true;
                continue;
            }
        }
        let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        match kw.as_str() {
            "none" => {
                if saw_line {
                    return Err(());
                }
                saw_none = true;
                underline = false;
                line_through = false;
                overline = false;
                any = true;
            }
            "underline" => {
                if saw_none {
                    return Err(());
                }
                underline = true;
                saw_line = true;
                any = true;
            }
            "line-through" => {
                if saw_none {
                    return Err(());
                }
                line_through = true;
                saw_line = true;
                any = true;
            }
            "overline" => {
                if saw_none {
                    return Err(());
                }
                overline = true;
                saw_line = true;
                any = true;
            }
            "blink" => {
                any = true;
            }
            "solid" if style.is_none() => {
                style = Some(TextDecorationStyle::Solid);
                any = true;
            }
            "double" if style.is_none() => {
                style = Some(TextDecorationStyle::Double);
                any = true;
            }
            "dotted" if style.is_none() => {
                style = Some(TextDecorationStyle::Dotted);
                any = true;
            }
            "dashed" if style.is_none() => {
                style = Some(TextDecorationStyle::Dashed);
                any = true;
            }
            "wavy" if style.is_none() => {
                style = Some(TextDecorationStyle::Wavy);
                any = true;
            }
            "auto" | "from-font" if thickness.is_none() => {
                thickness = Some(None);
                any = true;
            }
            _ => return Err(()),
        }
    }
    if !any {
        return Err(());
    }
    out.push(Declaration::Longhand {
        prop: PropertyId::TextDecorationLine,
        value: LonghandValue::Specified(SpecifiedValue::TextDecoration {
            underline,
            line_through,
            overline,
        }),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::TextDecorationColor,
        value: LonghandValue::Specified(SpecifiedValue::OptColor(color)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::TextDecorationStyle,
        value: LonghandValue::Specified(SpecifiedValue::TextDecorationStyle(
            style.unwrap_or(TextDecorationStyle::Solid),
        )),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::TextDecorationThickness,
        value: LonghandValue::Specified(SpecifiedValue::LengthOrAuto(thickness.flatten())),
        important,
    });
    Ok(())
}

fn parse_list_style_type(input: &mut Parser<'_>) -> Result<String, ()> {
    if let Ok(s) = input.try_parse(|p| p.expect_string().map(|s| s.to_string())) {
        return Ok(s);
    }
    Ok(input.expect_ident().map_err(|_| ())?.to_ascii_lowercase())
}

fn expand_list_style(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut list_type: Option<String> = None;
    let mut any = false;
    while !input.is_exhausted() {
        if input.try_parse(|p| p.expect_url().map(|_| ())).is_ok() {
            any = true;
            continue;
        }
        if let Ok(s) = input.try_parse(|p| p.expect_string().map(|s| s.to_string())) {
            list_type = Some(s);
            any = true;
            continue;
        }
        let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        match kw.as_str() {
            "inside" | "outside" => {
                any = true;
            }
            "none" => {
                if list_type.is_none() {
                    list_type = Some("none".to_string());
                }
                any = true;
            }
            other => {
                if list_type.is_some() {
                    return Err(());
                }
                list_type = Some(other.to_string());
                any = true;
            }
        }
    }
    if !any {
        return Err(());
    }
    out.push(Declaration::Longhand {
        prop: PropertyId::ListStyleType,
        value: LonghandValue::Specified(SpecifiedValue::StringVal(
            list_type.unwrap_or_else(|| "disc".to_string()),
        )),
        important,
    });
    Ok(())
}

fn parse_flex_direction(input: &mut Parser<'_>) -> Result<FlexDirection, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "row" => Ok(FlexDirection::Row),
        "row-reverse" => Ok(FlexDirection::RowReverse),
        "column" => Ok(FlexDirection::Column),
        "column-reverse" => Ok(FlexDirection::ColumnReverse),
        _ => Err(()),
    }
}

fn parse_flex_wrap(input: &mut Parser<'_>) -> Result<FlexWrap, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "nowrap" => Ok(FlexWrap::NoWrap),
        "wrap" => Ok(FlexWrap::Wrap),
        "wrap-reverse" => Ok(FlexWrap::WrapReverse),
        _ => Err(()),
    }
}

fn expand_flex_flow(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let mut dir: Option<FlexDirection> = None;
    let mut wrap: Option<FlexWrap> = None;
    let mut any = false;
    while !input.is_exhausted() {
        if dir.is_none() {
            if let Ok(d) = input.try_parse(|p| {
                parse_flex_direction(p).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                dir = Some(d);
                any = true;
                continue;
            }
        }
        if wrap.is_none() {
            if let Ok(w) = input
                .try_parse(|p| parse_flex_wrap(p).map_err(|_| ParseError::<()>::unexpected_token()))
            {
                wrap = Some(w);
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
        prop: PropertyId::FlexDirection,
        value: LonghandValue::Specified(SpecifiedValue::FlexDirection(
            dir.unwrap_or(FlexDirection::Row),
        )),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FlexWrap,
        value: LonghandValue::Specified(SpecifiedValue::FlexWrap(
            wrap.unwrap_or(FlexWrap::NoWrap),
        )),
        important,
    });
    Ok(())
}

fn expand_flex(
    input: &mut Parser<'_>,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() && input.is_exhausted() {
        return push_flex(0.0, 0.0, SizeSpec::Auto, important, out);
    }
    let st = input.state();
    if input.try_parse(|p| p.expect_ident_matching("auto")).is_ok() && input.is_exhausted() {
        return push_flex(1.0, 1.0, SizeSpec::Auto, important, out);
    }
    input.reset(&st);

    let mut grow: Option<f32> = None;
    let mut shrink: Option<f32> = None;
    let mut basis: Option<SizeSpec> = None;

    // Parse `[<grow> [<shrink>]?] || <basis>`
    while !input.is_exhausted() {
        if grow.is_none() {
            if let Ok(g) = input.try_parse(|p| -> Result<f32, ParseError<()>> {
                match p.next().map_err(|_| ParseError::unexpected_token())? {
                    Token::Number { value, .. } if *value >= 0.0 => Ok(*value),
                    _ => Err(ParseError::unexpected_token()),
                }
            }) {
                grow = Some(g);
                if let Ok(s) = input.try_parse(|p| -> Result<f32, ParseError<()>> {
                    match p.next().map_err(|_| ParseError::unexpected_token())? {
                        Token::Number { value, .. } if *value >= 0.0 => Ok(*value),
                        _ => Err(ParseError::unexpected_token()),
                    }
                }) {
                    shrink = Some(s);
                }
                continue;
            }
        }
        if basis.is_none() {
            if let Ok(b) = input.try_parse(|p| {
                parse_size_spec(p, true).map_err(|_| ParseError::<()>::unexpected_token())
            }) {
                basis = Some(b);
                continue;
            }
        }
        return Err(());
    }

    if grow.is_none() && basis.is_none() {
        return Err(());
    }
    let g = grow.unwrap_or(1.0);
    let s = shrink.unwrap_or(1.0);
    // With an indefinite main size a zero percent basis is content-sized.
    // Preserve the distinction between an omitted basis and an explicit 0px.
    let b = basis.unwrap_or(SizeSpec::Len(LengthExpr::Dim(0.0, Unit::Percent)));
    push_flex(g, s, b, important, out)
}

fn push_flex(
    g: f32,
    s: f32,
    b: SizeSpec,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    out.push(Declaration::Longhand {
        prop: PropertyId::FlexGrow,
        value: LonghandValue::Specified(SpecifiedValue::Number(g)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FlexShrink,
        value: LonghandValue::Specified(SpecifiedValue::Number(s)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: PropertyId::FlexBasis,
        value: LonghandValue::Specified(SpecifiedValue::Size(b)),
        important,
    });
    Ok(())
}

fn parse_align(input: &mut Parser<'_>) -> Result<Align, ()> {
    // Optional overflow position `safe`/`unsafe` or baseline qualifier `first`/`last`
    let _ = input.try_parse(|p| -> Result<(), ParseError<()>> {
        let kw = p
            .expect_ident()
            .map_err(|_| ParseError::unexpected_token())?
            .to_ascii_lowercase();
        if matches!(kw.as_str(), "safe" | "unsafe" | "first" | "last") {
            Ok(())
        } else {
            Err(ParseError::unexpected_token())
        }
    });
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "normal" => Ok(Align::Normal),
        "auto" => Ok(Align::Auto),
        "start" | "self-start" | "left" => Ok(Align::Start),
        "end" | "self-end" | "right" => Ok(Align::End),
        "flow-start" | "flex-start" => Ok(Align::FlexStart),
        "flow-end" | "flex-end" => Ok(Align::FlexEnd),
        "center" => Ok(Align::Center),
        "baseline" => Ok(Align::Baseline),
        "stretch" => Ok(Align::Stretch),
        "space-between" => Ok(Align::SpaceBetween),
        "space-around" => Ok(Align::SpaceAround),
        "space-evenly" => Ok(Align::SpaceEvenly),
        _ => Err(()),
    }
}

fn expand_place(
    input: &mut Parser<'_>,
    first_prop: PropertyId,
    second_prop: PropertyId,
    important: bool,
    out: &mut Vec<Declaration>,
) -> Result<(), ()> {
    let a = parse_align(input)?;
    let b = input
        .try_parse(|p| parse_align(p).map_err(|_| ParseError::<()>::unexpected_token()))
        .unwrap_or(a);
    out.push(Declaration::Longhand {
        prop: first_prop,
        value: LonghandValue::Specified(SpecifiedValue::Align(a)),
        important,
    });
    out.push(Declaration::Longhand {
        prop: second_prop,
        value: LonghandValue::Specified(SpecifiedValue::Align(b)),
        important,
    });
    Ok(())
}

fn parse_object_fit(input: &mut Parser<'_>) -> Result<ObjectFit, ()> {
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    match kw.as_str() {
        "fill" => Ok(ObjectFit::Fill),
        "contain" => Ok(ObjectFit::Contain),
        "cover" => Ok(ObjectFit::Cover),
        "none" => Ok(ObjectFit::None),
        "scale-down" => Ok(ObjectFit::ScaleDown),
        _ => Err(()),
    }
}

fn parse_cursor(input: &mut Parser<'_>) -> Result<String, ()> {
    // Skip optional `url(...) [x y]?,` fallbacks before the final keyword
    loop {
        if input.try_parse(|p| p.expect_url().map(|_| ())).is_ok() {
            let _ = input.try_parse(|p| p.expect_number());
            let _ = input.try_parse(|p| p.expect_number());
            input.expect_comma().map_err(|_| ())?;
            continue;
        }
        break;
    }
    let kw = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
    Ok(kw)
}

/// Keep `parse_important` imported cleanly for callers that need it.
#[allow(dead_code)]
pub(crate) fn has_important(input: &mut Parser<'_>) -> bool {
    input.try_parse(parse_important).is_ok()
}
