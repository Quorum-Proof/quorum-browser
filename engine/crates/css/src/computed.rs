use anvil_types::*;

/// One property as `getComputedStyle` prints it.
pub fn computed_value(style: &ComputedStyle, property: &str) -> Option<String> {
    if property.starts_with("--") {
        return style.custom.get(property).cloned();
    }

    let prop = property.to_ascii_lowercase();
    if crate::SVG_PROPERTIES.contains(&prop.as_str()) {
        let initial = match prop.as_str() {
            "fill" => "rgb(0, 0, 0)",
            "stroke" | "stroke-dasharray" => "none",
            "fill-rule" | "clip-rule" => "nonzero",
            "fill-opacity" | "stroke-opacity" => "1",
            "stroke-width" => "1px",
            "stroke-linecap" => "butt",
            "stroke-linejoin" => "miter",
            "stroke-miterlimit" => "4",
            _ => "0px",
        };
        return Some(style.custom.get(&crate::svg_property_key(&prop)).cloned().unwrap_or_else(|| initial.into()));
    }
    let val = match prop.as_str() {
        "display" => fmt_display(style.display).into(),
        "position" => fmt_position(style.position).into(),
        "float" => fmt_float(style.float).into(),
        "clear" => fmt_clear(style.clear).into(),
        "box-sizing" => fmt_box_sizing(style.box_sizing).into(),
        "overflow-x" => fmt_overflow(style.overflow_x).into(),
        "overflow-y" => fmt_overflow(style.overflow_y).into(),
        "overflow" => collapse_2(fmt_overflow(style.overflow_x), fmt_overflow(style.overflow_y)),
        "visibility" => fmt_visibility(style.visibility).into(),
        "opacity" => fmt_num(style.opacity),
        "z-index" => match style.z_index {
            Some(z) => z.to_string(),
            None => "auto".into(),
        },

        "width" => fmt_len(style.width),
        "height" => fmt_len(style.height),
        "min-width" => fmt_len(style.min_width),
        "min-height" => fmt_len(style.min_height),
        "max-width" => style.max_width.map(fmt_len).unwrap_or_else(|| "none".into()),
        "max-height" => style.max_height.map(fmt_len).unwrap_or_else(|| "none".into()),
        "aspect-ratio" => match style.aspect_ratio {
            Some(r) => format!("{} / 1", fmt_num(r)),
            None => "auto".into(),
        },

        "top" => fmt_len(style.inset.top),
        "right" => fmt_len(style.inset.right),
        "bottom" => fmt_len(style.inset.bottom),
        "left" => fmt_len(style.inset.left),
        "inset" => fmt_sides_len(&style.inset),
        "inset-block" => collapse_2(&fmt_len(style.inset.top), &fmt_len(style.inset.bottom)),
        "inset-inline" => fmt_inline_pair(style.rtl, style.inset.left, style.inset.right),
        "inset-block-start" => fmt_len(style.inset.top),
        "inset-block-end" => fmt_len(style.inset.bottom),
        "inset-inline-start" => {
            fmt_len(if style.rtl { style.inset.right } else { style.inset.left })
        }
        "inset-inline-end" => {
            fmt_len(if style.rtl { style.inset.left } else { style.inset.right })
        }

        "margin-top" => fmt_len(style.margin.top),
        "margin-right" => fmt_len(style.margin.right),
        "margin-bottom" => fmt_len(style.margin.bottom),
        "margin-left" => fmt_len(style.margin.left),
        "margin" => fmt_sides_len(&style.margin),
        "margin-block" => collapse_2(&fmt_len(style.margin.top), &fmt_len(style.margin.bottom)),
        "margin-inline" => fmt_inline_pair(style.rtl, style.margin.left, style.margin.right),
        "margin-block-start" => fmt_len(style.margin.top),
        "margin-block-end" => fmt_len(style.margin.bottom),
        "margin-inline-start" => {
            fmt_len(if style.rtl { style.margin.right } else { style.margin.left })
        }
        "margin-inline-end" => {
            fmt_len(if style.rtl { style.margin.left } else { style.margin.right })
        }

        "padding-top" => fmt_len(style.padding.top),
        "padding-right" => fmt_len(style.padding.right),
        "padding-bottom" => fmt_len(style.padding.bottom),
        "padding-left" => fmt_len(style.padding.left),
        "padding" => fmt_sides_len(&style.padding),
        "padding-block" => collapse_2(&fmt_len(style.padding.top), &fmt_len(style.padding.bottom)),
        "padding-inline" => fmt_inline_pair(style.rtl, style.padding.left, style.padding.right),
        "padding-block-start" => fmt_len(style.padding.top),
        "padding-block-end" => fmt_len(style.padding.bottom),
        "padding-inline-start" => {
            fmt_len(if style.rtl { style.padding.right } else { style.padding.left })
        }
        "padding-inline-end" => {
            fmt_len(if style.rtl { style.padding.left } else { style.padding.right })
        }

        "border-top-width" => fmt_px(style.border.top.width),
        "border-right-width" => fmt_px(style.border.right.width),
        "border-bottom-width" => fmt_px(style.border.bottom.width),
        "border-left-width" => fmt_px(style.border.left.width),
        "border-width" => collapse_4(
            &fmt_px(style.border.top.width),
            &fmt_px(style.border.right.width),
            &fmt_px(style.border.bottom.width),
            &fmt_px(style.border.left.width),
        ),
        "border-top-style" => fmt_border_style(style.border.top.style).into(),
        "border-right-style" => fmt_border_style(style.border.right.style).into(),
        "border-bottom-style" => fmt_border_style(style.border.bottom.style).into(),
        "border-left-style" => fmt_border_style(style.border.left.style).into(),
        "border-style" => collapse_4(
            fmt_border_style(style.border.top.style),
            fmt_border_style(style.border.right.style),
            fmt_border_style(style.border.bottom.style),
            fmt_border_style(style.border.left.style),
        ),
        "border-top-color" => fmt_color(style.border.top.color),
        "border-right-color" => fmt_color(style.border.right.color),
        "border-bottom-color" => fmt_color(style.border.bottom.color),
        "border-left-color" => fmt_color(style.border.left.color),
        "border-color" => collapse_4(
            &fmt_color(style.border.top.color),
            &fmt_color(style.border.right.color),
            &fmt_color(style.border.bottom.color),
            &fmt_color(style.border.left.color),
        ),
        "border-top" => fmt_border(&style.border.top),
        "border-right" => fmt_border(&style.border.right),
        "border-bottom" => fmt_border(&style.border.bottom),
        "border-left" => fmt_border(&style.border.left),
        "border" => {
            if style.border.top == style.border.right
                && style.border.right == style.border.bottom
                && style.border.bottom == style.border.left
            {
                fmt_border(&style.border.top)
            } else {
                String::new()
            }
        }

        "border-top-left-radius" => fmt_len(style.radius[0]),
        "border-top-right-radius" => fmt_len(style.radius[1]),
        "border-bottom-right-radius" => fmt_len(style.radius[2]),
        "border-bottom-left-radius" => fmt_len(style.radius[3]),
        "border-radius" => collapse_4(
            &fmt_len(style.radius[0]),
            &fmt_len(style.radius[1]),
            &fmt_len(style.radius[2]),
            &fmt_len(style.radius[3]),
        ),

        "color" => fmt_color(style.color),
        "background-color" => fmt_color(style.background_color),
        "background-image" => fmt_bg_images(&style.background),
        "background-size" => fmt_bg_sizes(&style.background),
        "background-position" => fmt_bg_positions(&style.background),
        "background-position-x" => fmt_bg_pos_axis(&style.background, true),
        "background-position-y" => fmt_bg_pos_axis(&style.background, false),
        "background-repeat" => fmt_bg_repeats(&style.background),
        "background-clip" | "-webkit-background-clip" => fmt_bg_clips(style),
        "background-origin" => fmt_bg_origins(style),
        "background-attachment" => fmt_bg_attachments(style),
        "background" => fmt_background_shorthand(style),

        "box-shadow" => fmt_box_shadows(&style.shadows),
        "text-shadow" => fmt_text_shadows(&style.text_shadows),
        "clip-path" | "-webkit-clip-path" => fmt_clip_path(style.clip_path.as_ref()),
        "filter" | "-webkit-filter" => fmt_filters(&style.filter),
        "mix-blend-mode" => fmt_blend_mode(style.mix_blend_mode).into(),
        "isolation" => if style.isolate { "isolate" } else { "auto" }.into(),
        "outline-width" => fmt_px(style.outline.width),
        "outline-style" => fmt_outline_style(&style.outline).into(),
        "outline-color" => fmt_color(style.outline.color),
        "outline-offset" => fmt_px(style.outline.offset),
        "outline" => format!(
            "{} {} {}",
            fmt_color(style.outline.color),
            fmt_outline_style(&style.outline),
            fmt_px(style.outline.width)
        ),

        "font-family" => fmt_font_families(&style.font.families),
        "font-size" => fmt_px(style.font.size),
        "font-weight" => style.font.weight.to_string(),
        "font-style" => if style.font.italic { "italic" } else { "normal" }.into(),
        "letter-spacing" => {
            if style.font.letter_spacing == 0.0 {
                "normal".into()
            } else {
                fmt_px(style.font.letter_spacing)
            }
        }
        "word-spacing" => fmt_px(style.font.word_spacing),
        "line-height" => match style.line_height {
            Some(px) => fmt_px(px),
            None => "normal".into(),
        },
        "font" => fmt_font_shorthand(style),

        "text-align" => fmt_text_align(style.text_align).into(),
        "text-indent" => fmt_len(style.text_indent),
        "text-transform" => fmt_text_transform(style.text_transform).into(),
        "white-space" => fmt_white_space(style.white_space).into(),
        "vertical-align" => fmt_vertical_align(style.vertical_align),
        "text-decoration-line" => fmt_text_decoration_line(style),
        "text-decoration-style" => fmt_text_decoration_style(style.text_decoration_style).into(),
        "text-decoration-color" => fmt_color(style.text_decoration_color.unwrap_or(style.color)),
        "text-underline-offset" => style
            .text_underline_offset
            .map(fmt_len)
            .unwrap_or_else(|| "auto".into()),
        "text-decoration-thickness" => style
            .text_decoration_thickness
            .map(fmt_len)
            .unwrap_or_else(|| "auto".into()),
        "text-decoration" => {
            format!(
                "{} {} {}",
                fmt_text_decoration_line(style),
                fmt_text_decoration_style(style.text_decoration_style),
                fmt_color(style.text_decoration_color.unwrap_or(style.color))
            )
        }
        "-webkit-text-fill-color" => fmt_color(style.text_fill_color.unwrap_or(style.color)),
        "color-scheme" => if style.color_scheme_dark { "dark" } else { "normal" }.into(),
        "text-overflow" => if style.text_overflow_ellipsis { "ellipsis" } else { "clip" }.into(),
        "overflow-wrap" | "word-wrap" => {
            if style.overflow_wrap_anywhere { "anywhere" } else { "normal" }.into()
        }
        "word-break" => if style.word_break_all { "break-all" } else { "normal" }.into(),
        "direction" => if style.rtl { "rtl" } else { "ltr" }.into(),

        "list-style-type" => style.list_style.clone(),
        "list-style" => format!("outside none {}", style.list_style),

        "flex-direction" | "-webkit-flex-direction" => {
            fmt_flex_direction(style.flex_direction).into()
        }
        "flex-wrap" | "-webkit-flex-wrap" => fmt_flex_wrap(style.flex_wrap).into(),
        "flex-flow" | "-webkit-flex-flow" => {
            format!("{} {}", fmt_flex_direction(style.flex_direction), fmt_flex_wrap(style.flex_wrap))
        }
        "flex-grow" | "-webkit-flex-grow" => fmt_non_neg_num(style.flex_grow),
        "flex-shrink" | "-webkit-flex-shrink" => fmt_non_neg_num(style.flex_shrink),
        "flex-basis" | "-webkit-flex-basis" => fmt_flex_basis(style),
        "flex" | "-webkit-flex" => format!(
            "{} {} {}",
            fmt_non_neg_num(style.flex_grow),
            fmt_non_neg_num(style.flex_shrink),
            fmt_flex_basis(style)
        ),
        "order" | "-webkit-order" => style.order.to_string(),

        "justify-content" | "-webkit-justify-content" => fmt_align(style.justify_content).into(),
        "align-items" | "-webkit-align-items" => fmt_align(style.align_items).into(),
        "align-self" | "-webkit-align-self" => fmt_align(style.align_self).into(),
        "align-content" | "-webkit-align-content" => fmt_align(style.align_content).into(),
        "justify-items" => fmt_align(style.justify_items).into(),
        "justify-self" => fmt_align(style.justify_self).into(),
        "place-content" => {
            collapse_2(fmt_align(style.align_content), fmt_align(style.justify_content))
        }
        "place-items" => collapse_2(fmt_align(style.align_items), fmt_align(style.justify_items)),
        "place-self" => collapse_2(fmt_align(style.align_self), fmt_align(style.justify_self)),

        "row-gap" | "grid-row-gap" => fmt_gap(style.row_gap),
        "column-gap" | "grid-column-gap" => fmt_gap(style.column_gap),
        "gap" | "grid-gap" => collapse_2(&fmt_gap(style.row_gap), &fmt_gap(style.column_gap)),

        "grid-template-columns" => fmt_grid_template_axis(style, true),
        "grid-template-rows" => fmt_grid_template_axis(style, false),
        "grid-auto-columns" => fmt_auto_tracks(&style.grid_auto_columns),
        "grid-auto-rows" => fmt_auto_tracks(&style.grid_auto_rows),
        "grid-template-areas" => fmt_grid_areas(&style.grid_areas),
        "grid-template" => fmt_grid_template(style),
        "grid" => fmt_grid(style),
        "grid-auto-flow" => match (style.grid_auto_flow_column, style.grid_auto_flow_dense) {
            (false, false) => "row".into(),
            (false, true) => "dense".into(),
            (true, false) => "column".into(),
            (true, true) => "column dense".into(),
        },
        "grid-row-start" => fmt_grid_line(&style.grid_row.0),
        "grid-row-end" => fmt_grid_line(&style.grid_row.1),
        "grid-row" => fmt_grid_line_pair(&style.grid_row.0, &style.grid_row.1),
        "grid-column-start" => fmt_grid_line(&style.grid_column.0),
        "grid-column-end" => fmt_grid_line(&style.grid_column.1),
        "grid-column" => fmt_grid_line_pair(&style.grid_column.0, &style.grid_column.1),
        "grid-area" => fmt_grid_area(&style.grid_row, &style.grid_column),

        "object-fit" => fmt_object_fit(style.object_fit).into(),
        "object-position" => {
            format!("{} {}", fmt_len(style.object_position.0), fmt_len(style.object_position.1))
        }
        "transform" => fmt_transform(style.transform.as_ref()),
        "transform-origin" => {
            format!("{} {}", fmt_len(style.transform_origin.0), fmt_len(style.transform_origin.1))
        }
        "table-layout" => if style.table_fixed { "fixed" } else { "auto" }.into(),
        "caption-side" => if style.caption_bottom { "bottom" } else { "top" }.into(),
        "border-collapse" => if style.border_collapse { "collapse" } else { "separate" }.into(),
        "border-spacing" => {
            format!("{} {}", fmt_px(style.border_spacing.0), fmt_px(style.border_spacing.1))
        }
        "pointer-events" => if style.pointer_events_none { "none" } else { "auto" }.into(),
        "cursor" => style.cursor.clone(),
        "content" => match &style.content {
            None => "normal".into(),
            Some(s) => fmt_css_string(s),
        },

        _ => return None,
    };
    Some(val)
}

fn fmt_num(v: f32) -> String {
    if !v.is_finite() || v == 0.0 {
        return "0".into();
    }
    let d = v as f64;
    if (d - d.round()).abs() < 1e-5 && d.abs() < 1e15 {
        let n = d.round() as i64;
        return if n == 0 { "0".into() } else { n.to_string() };
    }
    let s = format!("{d:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() { "0".into() } else { trimmed.into() }
}

fn sanitize_non_neg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn fmt_non_neg_num(v: f32) -> String {
    fmt_num(sanitize_non_neg(v))
}

fn fmt_px(v: f32) -> String {
    format!("{}px", fmt_num(v))
}

fn fmt_len(l: Length) -> String {
    match l {
        Length::Auto => "auto".into(),
        Length::Px(v) => fmt_px(v),
        Length::Percent(v) => format!("{}%", fmt_num(v)),
        Length::Calc(px, pct) => {
            let px_v = if px.is_finite() { px } else { 0.0 };
            let pct_v = if pct.is_finite() { pct } else { 0.0 };
            let pct_s = fmt_num(pct_v);
            let px_abs_s = fmt_num(px_v.abs());
            if pct_s == "0" {
                fmt_px(px_v)
            } else if px_abs_s == "0" {
                format!("{pct_s}%")
            } else if px_v < 0.0 {
                format!("calc({pct_s}% - {px_abs_s}px)")
            } else {
                format!("calc({pct_s}% + {px_abs_s}px)")
            }
        }
        Length::MinContent => "min-content".into(),
        Length::MaxContent => "max-content".into(),
        Length::FitContent => "fit-content".into(),
    }
}

fn fmt_non_neg_len(l: Length) -> String {
    match l {
        Length::Px(v) => fmt_px(sanitize_non_neg(v)),
        Length::Percent(v) => format!("{}%", fmt_num(sanitize_non_neg(v))),
        Length::Calc(px, pct) => {
            let px_v = if px.is_finite() { px } else { 0.0 };
            let pct_v = if pct.is_finite() { pct } else { 0.0 };
            let pct_s = fmt_num(pct_v);
            let px_abs_s = fmt_num(px_v.abs());
            if pct_s == "0" {
                fmt_px(px_v.max(0.0))
            } else if px_abs_s == "0" {
                format!("{}%", fmt_num(pct_v.max(0.0)))
            } else if px_v < 0.0 {
                format!("calc({pct_s}% - {px_abs_s}px)")
            } else {
                format!("calc({pct_s}% + {px_abs_s}px)")
            }
        }
        other => fmt_len(other),
    }
}

fn fmt_flex_basis(style: &ComputedStyle) -> String {
    use anvil_types::FlexBasisKind as Kind;
    let arg = fmt_non_neg_len(style.flex_basis);
    match style.flex_basis_kind {
        Kind::Content => "content".into(),
        Kind::Fit => format!("fit-content({arg})"),
        Kind::Stretch => format!("stretch({arg})"),
        Kind::MixedZeroPercent => format!("calc(0% + {arg})"),
        Kind::Normal => arg,
    }
}

fn fmt_gap(l: Length) -> String {
    match l {
        Length::Auto => "normal".into(),
        other => fmt_non_neg_len(other),
    }
}

fn collapse_2(a: &str, b: &str) -> String {
    if a == b { a.into() } else { format!("{a} {b}") }
}

fn collapse_4(top: &str, right: &str, bottom: &str, left: &str) -> String {
    if top == right && right == bottom && bottom == left {
        top.into()
    } else if top == bottom && left == right {
        format!("{top} {right}")
    } else if left == right {
        format!("{top} {right} {bottom}")
    } else {
        format!("{top} {right} {bottom} {left}")
    }
}

fn fmt_sides_len(s: &Sides<Length>) -> String {
    collapse_4(&fmt_len(s.top), &fmt_len(s.right), &fmt_len(s.bottom), &fmt_len(s.left))
}

fn fmt_inline_pair(rtl: bool, left: Length, right: Length) -> String {
    let (start, end) = if rtl { (right, left) } else { (left, right) };
    collapse_2(&fmt_len(start), &fmt_len(end))
}

fn fmt_color(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else if c.a == 0 {
        format!("rgba({}, {}, {}, 0)", c.r, c.g, c.b)
    } else {
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, fmt_alpha(c.a))
    }
}

/// Shortest 1-, 2-, or 3-decimal alpha that round-trips to `a` under `round(x * 255)`, matching Chrome.
fn fmt_alpha(a: u8) -> String {
    let target = a as f64 / 255.0;
    for (scale, prec) in [(10.0, 1usize), (100.0, 2), (1000.0, 3)] {
        let rounded = (target * scale).round() / scale;
        if (rounded * 255.0 + 0.5).floor() as u8 == a {
            let s = format!("{rounded:.prec$}");
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            return trimmed.into();
        }
    }
    let s = format!("{target:.3}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}

fn fmt_border(b: &Border) -> String {
    format!("{} {} {}", fmt_px(b.width), fmt_border_style(b.style), fmt_color(b.color))
}

fn fmt_display(d: Display) -> &'static str {
    match d {
        Display::None => "none",
        Display::Contents => "contents",
        Display::Block => "block",
        Display::Inline => "inline",
        Display::InlineBlock => "inline-block",
        Display::FlowRoot => "flow-root",
        Display::Flex => "flex",
        Display::InlineFlex => "inline-flex",
        Display::Grid => "grid",
        Display::InlineGrid => "inline-grid",
        Display::ListItem => "list-item",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRowGroup => "table-row-group",
        Display::TableHeaderGroup => "table-header-group",
        Display::TableFooterGroup => "table-footer-group",
        Display::TableRow => "table-row",
        Display::TableCell => "table-cell",
        Display::TableCaption => "table-caption",
        Display::TableColumn => "table-column",
        Display::TableColumnGroup => "table-column-group",
    }
}

fn fmt_position(p: Position) -> &'static str {
    match p {
        Position::Static => "static",
        Position::Relative => "relative",
        Position::Absolute => "absolute",
        Position::Fixed => "fixed",
        Position::Sticky => "sticky",
    }
}

fn fmt_float(f: Float) -> &'static str {
    match f {
        Float::None => "none",
        Float::Left => "left",
        Float::Right => "right",
    }
}

fn fmt_clear(c: Clear) -> &'static str {
    match c {
        Clear::None => "none",
        Clear::Left => "left",
        Clear::Right => "right",
        Clear::Both => "both",
    }
}

fn fmt_box_sizing(b: BoxSizing) -> &'static str {
    match b {
        BoxSizing::ContentBox => "content-box",
        BoxSizing::BorderBox => "border-box",
    }
}

fn fmt_overflow(o: Overflow) -> &'static str {
    match o {
        Overflow::Visible => "visible",
        Overflow::Hidden => "hidden",
        Overflow::Clip => "clip",
        Overflow::Scroll => "scroll",
        Overflow::Auto => "auto",
    }
}

fn fmt_visibility(v: Visibility) -> &'static str {
    match v {
        Visibility::Visible => "visible",
        Visibility::Hidden => "hidden",
        Visibility::Collapse => "collapse",
    }
}

fn fmt_border_style(s: BorderStyle) -> &'static str {
    match s {
        BorderStyle::None => "none",
        BorderStyle::Hidden => "hidden",
        BorderStyle::Solid => "solid",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
        BorderStyle::Groove => "groove",
        BorderStyle::Ridge => "ridge",
        BorderStyle::Inset => "inset",
        BorderStyle::Outset => "outset",
    }
}

fn fmt_text_align(a: TextAlign) -> &'static str {
    match a {
        TextAlign::Start => "start",
        TextAlign::End => "end",
        TextAlign::Left => "left",
        TextAlign::Right => "right",
        TextAlign::Center => "center",
        TextAlign::Justify => "justify",
    }
}

fn fmt_text_transform(t: TextTransform) -> &'static str {
    match t {
        TextTransform::None => "none",
        TextTransform::Uppercase => "uppercase",
        TextTransform::Lowercase => "lowercase",
        TextTransform::Capitalize => "capitalize",
    }
}

fn fmt_white_space(w: WhiteSpace) -> &'static str {
    match w {
        WhiteSpace::Normal => "normal",
        WhiteSpace::NoWrap => "nowrap",
        WhiteSpace::Pre => "pre",
        WhiteSpace::PreWrap => "pre-wrap",
        WhiteSpace::PreLine => "pre-line",
        WhiteSpace::BreakSpaces => "break-spaces",
    }
}

fn fmt_vertical_align(v: VerticalAlign) -> String {
    match v {
        VerticalAlign::Baseline => "baseline".into(),
        VerticalAlign::Sub => "sub".into(),
        VerticalAlign::Super => "super".into(),
        VerticalAlign::Top => "top".into(),
        VerticalAlign::TextTop => "text-top".into(),
        VerticalAlign::Middle => "middle".into(),
        VerticalAlign::Bottom => "bottom".into(),
        VerticalAlign::TextBottom => "text-bottom".into(),
        VerticalAlign::Px(px) => fmt_px(px),
    }
}

fn fmt_text_decoration_line(style: &ComputedStyle) -> String {
    let mut parts = Vec::new();
    if style.underline {
        parts.push("underline");
    }
    if style.overline {
        parts.push("overline");
    }
    if style.line_through {
        parts.push("line-through");
    }
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(" ")
    }
}

fn fmt_text_decoration_style(s: TextDecorationStyle) -> &'static str {
    match s {
        TextDecorationStyle::Solid => "solid",
        TextDecorationStyle::Double => "double",
        TextDecorationStyle::Dotted => "dotted",
        TextDecorationStyle::Dashed => "dashed",
        TextDecorationStyle::Wavy => "wavy",
    }
}

fn fmt_bg_box(b: BackgroundBox) -> &'static str {
    match b {
        BackgroundBox::BorderBox => "border-box",
        BackgroundBox::PaddingBox => "padding-box",
        BackgroundBox::ContentBox => "content-box",
        BackgroundBox::Text => "text",
    }
}

fn fmt_bg_attachment(a: BackgroundAttachment) -> &'static str {
    match a {
        BackgroundAttachment::Scroll => "scroll",
        BackgroundAttachment::Fixed => "fixed",
        BackgroundAttachment::Local => "local",
    }
}

fn fmt_blend_mode(m: BlendMode) -> &'static str {
    match m {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    }
}

fn fmt_outline_style(o: &Outline) -> &'static str {
    if o.auto {
        "auto"
    } else {
        fmt_border_style(o.style)
    }
}

fn fmt_geometry_box(g: GeometryBox) -> &'static str {
    match g {
        GeometryBox::BorderBox => "border-box",
        GeometryBox::PaddingBox => "padding-box",
        GeometryBox::ContentBox => "content-box",
        GeometryBox::MarginBox => "margin-box",
        GeometryBox::FillBox => "fill-box",
        GeometryBox::StrokeBox => "stroke-box",
        GeometryBox::ViewBox => "view-box",
    }
}

fn fmt_shape_radius(r: ShapeRadius) -> String {
    match r {
        ShapeRadius::Length(l) => fmt_len(l),
        ShapeRadius::ClosestSide => "closest-side".into(),
        ShapeRadius::FarthestSide => "farthest-side".into(),
    }
}

fn fmt_clip_path(cp: Option<&ClipPath>) -> String {
    let Some(cp) = cp else {
        return "none".into();
    };
    let box_suffix = |b: GeometryBox| {
        if b == GeometryBox::BorderBox {
            String::new()
        } else {
            format!(" {}", fmt_geometry_box(b))
        }
    };
    match cp {
        ClipPath::BoxOnly(b) => fmt_geometry_box(*b).into(),
        ClipPath::Inset {
            top,
            right,
            bottom,
            left,
            radius,
            box_,
        } => {
            let sides = collapse_4(&fmt_len(*top), &fmt_len(*right), &fmt_len(*bottom), &fmt_len(*left));
            let has_r = radius.iter().any(|r| !matches!(*r, Length::Px(v) if v == 0.0));
            let r_str = if has_r {
                format!(
                    " round {}",
                    collapse_4(
                        &fmt_len(radius[0]),
                        &fmt_len(radius[1]),
                        &fmt_len(radius[2]),
                        &fmt_len(radius[3])
                    )
                )
            } else {
                String::new()
            };
            format!("inset({sides}{r_str}){}", box_suffix(*box_))
        }
        ClipPath::Circle {
            radius,
            center,
            box_,
        } => {
            format!(
                "circle({} at {} {}){}",
                fmt_shape_radius(*radius),
                fmt_len(center.0),
                fmt_len(center.1),
                box_suffix(*box_)
            )
        }
        ClipPath::Ellipse {
            rx,
            ry,
            center,
            box_,
        } => {
            format!(
                "ellipse({} {} at {} {}){}",
                fmt_shape_radius(*rx),
                fmt_shape_radius(*ry),
                fmt_len(center.0),
                fmt_len(center.1),
                box_suffix(*box_)
            )
        }
        ClipPath::Polygon {
            fill_rule,
            points,
            box_,
        } => {
            let pts: Vec<String> = points
                .iter()
                .map(|(x, y)| format!("{} {}", fmt_len(*x), fmt_len(*y)))
                .collect();
            let fr = if *fill_rule == ClipFillRule::EvenOdd {
                "evenodd, "
            } else {
                ""
            };
            format!("polygon({fr}{}){}", pts.join(", "), box_suffix(*box_))
        }
    }
}

fn fmt_filters(ops: &[FilterOp]) -> String {
    if ops.is_empty() {
        return "none".into();
    }
    ops.iter()
        .map(|op| match op {
            FilterOp::Blur(px) => format!("blur({})", fmt_px(*px)),
            FilterOp::Brightness(v) => format!("brightness({})", fmt_num(*v)),
            FilterOp::Contrast(v) => format!("contrast({})", fmt_num(*v)),
            FilterOp::Grayscale(v) => format!("grayscale({})", fmt_num(*v)),
            FilterOp::Sepia(v) => format!("sepia({})", fmt_num(*v)),
            FilterOp::Saturate(v) => format!("saturate({})", fmt_num(*v)),
            FilterOp::HueRotate(d) => format!("hue-rotate({}deg)", fmt_num(*d)),
            FilterOp::Invert(v) => format!("invert({})", fmt_num(*v)),
            FilterOp::Opacity(v) => format!("opacity({})", fmt_num(*v)),
            FilterOp::DropShadow {
                dx,
                dy,
                blur,
                color,
            } => format!(
                "drop-shadow({} {} {} {})",
                fmt_color(*color),
                fmt_px(*dx),
                fmt_px(*dy),
                fmt_px(*blur)
            ),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn fmt_flex_direction(d: FlexDirection) -> &'static str {
    match d {
        FlexDirection::Row => "row",
        FlexDirection::RowReverse => "row-reverse",
        FlexDirection::Column => "column",
        FlexDirection::ColumnReverse => "column-reverse",
    }
}

fn fmt_flex_wrap(w: FlexWrap) -> &'static str {
    match w {
        FlexWrap::NoWrap => "nowrap",
        FlexWrap::Wrap => "wrap",
        FlexWrap::WrapReverse => "wrap-reverse",
    }
}

fn fmt_align(a: Align) -> &'static str {
    match a {
        Align::Normal => "normal",
        Align::Auto => "auto",
        Align::Start => "start",
        Align::End => "end",
        Align::FlexStart => "flow-start",
        Align::FlexEnd => "flow-end",
        Align::Center => "center",
        Align::Baseline => "baseline",
        Align::Stretch => "stretch",
        Align::SpaceBetween => "space-between",
        Align::SpaceAround => "space-around",
        Align::SpaceEvenly => "space-evenly",
    }
}

fn fmt_object_fit(o: ObjectFit) -> &'static str {
    match o {
        ObjectFit::Fill => "fill",
        ObjectFit::Contain => "contain",
        ObjectFit::Cover => "cover",
        ObjectFit::None => "none",
        ObjectFit::ScaleDown => "scale-down",
    }
}

fn fmt_css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\a "),
            '\r' => out.push_str("\\d "),
            '\x0c' => out.push_str("\\c "),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn fmt_color_stop(s: &ColorStop) -> String {
    match s.pos {
        Some(l) => format!("{} {}", fmt_color(s.color), fmt_len(l)),
        None => fmt_color(s.color),
    }
}

fn fmt_radial_extent(e: RadialExtent) -> &'static str {
    match e {
        RadialExtent::ClosestSide => "closest-side",
        RadialExtent::FarthestSide => "farthest-side",
        RadialExtent::ClosestCorner => "closest-corner",
        RadialExtent::FarthestCorner => "farthest-corner",
    }
}

fn fmt_bg_image(img: &BackgroundImage) -> String {
    match img {
        BackgroundImage::Url(u) => format!("url({})", fmt_css_string(u)),
        BackgroundImage::Linear {
            dir,
            stops,
            repeating,
        } => {
            let prefix = if *repeating {
                "repeating-linear-gradient"
            } else {
                "linear-gradient"
            };
            let dir_str = match *dir {
                LinearDirection::Angle(a) => format!("{}deg", fmt_num(a)),
                LinearDirection::Corner {
                    to_right,
                    to_bottom,
                } => match (to_right, to_bottom) {
                    (true, false) => "to right top".into(),
                    (true, true) => "to right bottom".into(),
                    (false, true) => "to left bottom".into(),
                    (false, false) => "to left top".into(),
                },
            };
            let stops_str: Vec<String> = stops.iter().map(fmt_color_stop).collect();
            if stops_str.is_empty() {
                format!("{prefix}({dir_str})")
            } else {
                format!("{prefix}({dir_str}, {})", stops_str.join(", "))
            }
        }
        BackgroundImage::Radial {
            stops,
            circle,
            size,
            center,
            repeating,
        } => {
            let prefix = if *repeating {
                "repeating-radial-gradient"
            } else {
                "radial-gradient"
            };
            let stops_str: Vec<String> = stops.iter().map(fmt_color_stop).collect();
            let mut head = Vec::new();
            if *circle {
                head.push("circle".to_string());
            }
            match *size {
                RadialSize::Extent(RadialExtent::FarthestCorner) => {}
                RadialSize::Extent(e) => head.push(fmt_radial_extent(e).into()),
                RadialSize::CircleRadius(r) => head.push(fmt_len(r)),
                RadialSize::EllipseRadii(rx, ry) => {
                    head.push(format!("{} {}", fmt_len(rx), fmt_len(ry)))
                }
            }
            if *center != (Length::Percent(50.0), Length::Percent(50.0)) {
                head.push(format!("at {} {}", fmt_len(center.0), fmt_len(center.1)));
            }
            if head.is_empty() {
                format!("{prefix}({})", stops_str.join(", "))
            } else if stops_str.is_empty() {
                format!("{prefix}({})", head.join(" "))
            } else {
                format!("{prefix}({}, {})", head.join(" "), stops_str.join(", "))
            }
        }
        BackgroundImage::Conic {
            from_angle,
            center,
            stops,
            repeating,
        } => {
            let prefix = if *repeating {
                "repeating-conic-gradient"
            } else {
                "conic-gradient"
            };
            let stops_str: Vec<String> = stops.iter().map(fmt_color_stop).collect();
            let mut head = Vec::new();
            if *from_angle != 0.0 {
                head.push(format!("from {}deg", fmt_num(*from_angle)));
            }
            if *center != (Length::Percent(50.0), Length::Percent(50.0)) {
                head.push(format!("at {} {}", fmt_len(center.0), fmt_len(center.1)));
            }
            if head.is_empty() {
                format!("{prefix}({})", stops_str.join(", "))
            } else if stops_str.is_empty() {
                format!("{prefix}({})", head.join(" "))
            } else {
                format!("{prefix}({}, {})", head.join(" "), stops_str.join(", "))
            }
        }
    }
}

fn fmt_bg_size(s: BgSize) -> String {
    match s {
        BgSize::Auto => "auto".into(),
        BgSize::Cover => "cover".into(),
        BgSize::Contain => "contain".into(),
        BgSize::Fixed(w, h) => {
            if h == Length::Auto {
                fmt_len(w)
            } else {
                format!("{} {}", fmt_len(w), fmt_len(h))
            }
        }
    }
}

fn fmt_bg_repeat(r: (bool, bool)) -> &'static str {
    match r {
        (true, true) => "repeat",
        (true, false) => "repeat-x",
        (false, true) => "repeat-y",
        (false, false) => "no-repeat",
    }
}

fn fmt_bg_images(layers: &[BackgroundLayer]) -> String {
    if layers.is_empty() {
        return "none".into();
    }
    layers.iter().map(|l| fmt_bg_image(&l.image)).collect::<Vec<_>>().join(", ")
}

fn fmt_bg_sizes(layers: &[BackgroundLayer]) -> String {
    if layers.is_empty() {
        return "auto".into();
    }
    layers.iter().map(|l| fmt_bg_size(l.size)).collect::<Vec<_>>().join(", ")
}

fn fmt_bg_positions(layers: &[BackgroundLayer]) -> String {
    if layers.is_empty() {
        return "0% 0%".into();
    }
    layers
        .iter()
        .map(|l| format!("{} {}", fmt_len(l.pos.0), fmt_len(l.pos.1)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_bg_pos_axis(layers: &[BackgroundLayer], is_x: bool) -> String {
    if layers.is_empty() {
        return "0%".into();
    }
    layers
        .iter()
        .map(|l| fmt_len(if is_x { l.pos.0 } else { l.pos.1 }))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_bg_repeats(layers: &[BackgroundLayer]) -> String {
    if layers.is_empty() {
        return "repeat".into();
    }
    layers.iter().map(|l| fmt_bg_repeat(l.repeat)).collect::<Vec<_>>().join(", ")
}

fn fmt_bg_clips(style: &ComputedStyle) -> String {
    if style.background.is_empty() {
        return fmt_bg_box(style.background_clip).into();
    }
    style
        .background
        .iter()
        .map(|l| fmt_bg_box(l.clip))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_bg_origins(style: &ComputedStyle) -> String {
    if style.background.is_empty() {
        return fmt_bg_box(style.background_origin).into();
    }
    style
        .background
        .iter()
        .map(|l| fmt_bg_box(l.origin))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_bg_attachments(style: &ComputedStyle) -> String {
    if style.background.is_empty() {
        return fmt_bg_attachment(style.background_attachment).into();
    }
    style
        .background
        .iter()
        .map(|l| fmt_bg_attachment(l.attachment))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_background_shorthand(style: &ComputedStyle) -> String {
    let color = fmt_color(style.background_color);
    if style.background.is_empty() {
        return format!(
            "{color} none repeat {} 0% 0% / auto {} {}",
            fmt_bg_attachment(style.background_attachment),
            fmt_bg_box(style.background_origin),
            fmt_bg_box(style.background_clip)
        );
    }
    let last = style.background.len() - 1;
    style
        .background
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let img = fmt_bg_image(&l.image);
            let rep = fmt_bg_repeat(l.repeat);
            let att = fmt_bg_attachment(l.attachment);
            let pos = format!("{} {}", fmt_len(l.pos.0), fmt_len(l.pos.1));
            let size = fmt_bg_size(l.size);
            let orig = fmt_bg_box(l.origin);
            let clip = fmt_bg_box(l.clip);
            if i == last {
                format!("{color} {img} {rep} {att} {pos} / {size} {orig} {clip}")
            } else {
                format!("{img} {rep} {att} {pos} / {size} {orig} {clip}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_box_shadows(shadows: &[Shadow]) -> String {
    if shadows.is_empty() {
        return "none".into();
    }
    shadows
        .iter()
        .map(|s| {
            let inset = if s.inset { " inset" } else { "" };
            format!(
                "{} {} {} {} {}{}",
                fmt_color(s.color),
                fmt_px(s.dx),
                fmt_px(s.dy),
                fmt_px(s.blur),
                fmt_px(s.spread),
                inset
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_text_shadows(shadows: &[Shadow]) -> String {
    if shadows.is_empty() {
        return "none".into();
    }
    shadows
        .iter()
        .map(|s| format!("{} {} {} {}", fmt_color(s.color), fmt_px(s.dx), fmt_px(s.dy), fmt_px(s.blur)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_font_families(families: &[String]) -> String {
    families
        .iter()
        .map(|f| {
            let needs_quote = f.is_empty()
                || f.as_bytes()[0].is_ascii_digit()
                || f.bytes().any(|b| !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
            if needs_quote && !(f.starts_with('"') && f.ends_with('"') && f.len() >= 2) {
                fmt_css_string(f)
            } else {
                f.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_font_shorthand(style: &ComputedStyle) -> String {
    let mut parts = Vec::new();
    if style.font.italic {
        parts.push("italic".to_string());
    }
    if style.font.weight != 400 {
        parts.push(style.font.weight.to_string());
    }
    match style.line_height {
        Some(lh) => parts.push(format!("{} / {}", fmt_px(style.font.size), fmt_px(lh))),
        None => parts.push(fmt_px(style.font.size)),
    }
    parts.push(fmt_font_families(&style.font.families));
    parts.join(" ")
}

/// Matches layout's grid track cap.
const MAX_EXPANDED_GRID_TRACKS: usize = 4096;

/// CSSOM §2.1 "Serialize an identifier".
fn fmt_css_ident(s: &str) -> String {
    if s == "-" {
        return "\\-".into();
    }
    let mut out = String::with_capacity(s.len());
    let mut first: Option<char> = None;
    for (i, ch) in s.chars().enumerate() {
        if i == 0 {
            first = Some(ch);
        }
        let cp = ch as u32;
        if cp == 0 {
            out.push('\u{FFFD}');
        } else if (0x0001..=0x001F).contains(&cp)
            || cp == 0x007F
            || (i == 0 && ch.is_ascii_digit())
            || (i == 1 && ch.is_ascii_digit() && first == Some('-'))
        {
            use std::fmt::Write;
            let _ = write!(out, "\\{cp:x} ");
        } else if cp >= 0x0080 || ch == '-' || ch == '_' || ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('\\');
            out.push(ch);
        }
    }
    out
}

fn fmt_track(t: &Track) -> String {
    match *t {
        Track::Px(v) => fmt_px(sanitize_non_neg(v)),
        Track::Percent(v) => format!("{}%", fmt_non_neg_num(v)),
        Track::Calc(px, pct) => fmt_non_neg_len(Length::Calc(px, pct)),
        Track::Fr(v) => format!("{}fr", fmt_non_neg_num(v)),
        Track::Auto => "auto".into(),
        Track::MinContent => "min-content".into(),
        Track::MaxContent => "max-content".into(),
        Track::MinMaxFr(min_px, max_fr) => {
            format!("minmax({}, {}fr)", fmt_px(sanitize_non_neg(min_px)), fmt_non_neg_num(max_fr))
        }
        Track::MinMaxPx(min_px, max_px) => format!(
            "minmax({}, {})",
            fmt_px(sanitize_non_neg(min_px)),
            fmt_px(sanitize_non_neg(max_px))
        ),
        Track::FitContent(px) => format!("fit-content({})", fmt_px(sanitize_non_neg(px))),
        Track::FitContentLimit(limit) => format!("fit-content({})", fmt_non_neg_len(limit)),
        Track::MinMax(min, max) => format!("minmax({}, {})", fmt_non_neg_len(min), fmt_non_neg_len(max)),
        Track::MinMaxFlex(min, fr) => format!("minmax({}, {}fr)", fmt_non_neg_len(min), fmt_non_neg_num(fr)),
    }
}

fn fmt_track_resolved(t: &Track, definite_axis_px: Option<f32>) -> String {
    match (*t, definite_axis_px) {
        (Track::Percent(p), Some(axis)) if p.is_finite() => {
            fmt_px((axis * p.max(0.0) / 100.0).max(0.0))
        }
        (Track::Calc(px, pct), Some(axis)) => fmt_px(sanitize_non_neg(px + axis * pct / 100.0)),
        _ => fmt_track(t),
    }
}

fn collect_grid_line_names(lines: &[(u16, String)]) -> std::collections::BTreeMap<usize, Vec<&str>> {
    let mut map: std::collections::BTreeMap<usize, Vec<&str>> = std::collections::BTreeMap::new();
    for (idx, name) in lines {
        if !name.is_empty() {
            map.entry(*idx as usize).or_default().push(name.as_str());
        }
    }
    map
}

fn fmt_line_name_set(names: &[&str]) -> String {
    let mut out = String::from("[");
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&fmt_css_ident(name));
    }
    out.push(']');
    out
}

/// Definite content-box size along a grid container's inline (columns) or block (rows) axis,
/// returned only when fully determined by `ComputedStyle` without parent or child layout.
fn definite_grid_axis_px(style: &ComputedStyle, is_columns: bool) -> Option<f32> {
    if !matches!(style.display, Display::Grid | Display::InlineGrid) {
        return None;
    }
    let (size, min_s, max_s, pad_a, pad_b, border_a, border_b) = if is_columns {
        (
            style.width,
            style.min_width,
            style.max_width,
            style.padding.left,
            style.padding.right,
            style.border.left.width,
            style.border.right.width,
        )
    } else {
        (
            style.height,
            style.min_height,
            style.max_height,
            style.padding.top,
            style.padding.bottom,
            style.border.top.width,
            style.border.bottom.width,
        )
    };
    let Length::Px(mut px) = size else {
        return None;
    };
    if !px.is_finite() {
        return None;
    }
    if let Some(max_len) = max_s {
        match max_len {
            Length::Px(m) if m.is_finite() => px = px.min(m.max(0.0)),
            _ => return None,
        }
    }
    match min_s {
        Length::Auto => {}
        Length::Px(m) if m.is_finite() => px = px.max(m.max(0.0)),
        _ => return None,
    }
    if style.box_sizing == BoxSizing::BorderBox {
        let (Length::Px(pa), Length::Px(pb)) = (pad_a, pad_b) else {
            return None;
        };
        if !pa.is_finite() || !pb.is_finite() || !border_a.is_finite() || !border_b.is_finite() {
            return None;
        }
        px -= pa.max(0.0) + pb.max(0.0) + border_a.max(0.0) + border_b.max(0.0);
    }
    Some(px.max(0.0))
}

fn definite_gap_px(gap: Length, definite_axis_px: f32) -> Option<f32> {
    match gap {
        Length::Auto => Some(0.0),
        Length::Px(v) if v.is_finite() => Some(v.max(0.0)),
        Length::Percent(p) if p.is_finite() => Some((definite_axis_px * p / 100.0).max(0.0)),
        Length::Calc(px, pct) if px.is_finite() && pct.is_finite() => {
            Some((px + definite_axis_px * pct / 100.0).max(0.0))
        }
        _ => None,
    }
}

/// CSS Grid 1 §7.2.3.2 track size contribution for auto-repeat calculation.
fn track_auto_repeat_size(t: &Track, avail: f32) -> Option<f32> {
    match *t {
        Track::Px(v) if v.is_finite() => Some(v.max(0.0)),
        Track::Percent(p) if p.is_finite() => Some((avail * p / 100.0).max(0.0)),
        Track::MinMaxPx(min_px, max_px) if min_px.is_finite() && max_px.is_finite() => {
            Some(max_px.max(min_px).max(0.0))
        }
        Track::MinMaxFr(min_px, _) if min_px.is_finite() => Some(min_px.max(0.0)),
        Track::Calc(px, pct) => Some(sanitize_non_neg(px + avail * pct / 100.0)),
        Track::MinMax(lo, hi) => match (lo.resolve(avail), hi.resolve(avail)) {
            (Some(a), Some(b)) => Some(sanitize_non_neg(a.max(b))),
            (Some(v), None) | (None, Some(v)) => Some(sanitize_non_neg(v)),
            _ => None,
        },
        Track::MinMaxFlex(lo, _) | Track::FitContentLimit(lo) => lo.resolve(avail).map(sanitize_non_neg),
        _ => None,
    }
}

/// Repetition count for a single `repeat(auto-fill, ...)` with definite tracks and container size.
fn compute_auto_fill_count(tracks: &[GridTrack], avail: f32, gap: f32) -> Option<usize> {
    let mut pat_sum = 0.0f32;
    let mut pat_count = 0usize;
    let mut auto_fill_seen = false;
    let mut other_sum = 0.0f32;
    let mut other_count = 0usize;

    for gt in tracks {
        let (count, pattern) = gt.pattern();
        if pattern.is_empty() { continue; }
        let mut sum = 0.0;
        for track in pattern { sum += track_auto_repeat_size(track, avail)?; }
        match count {
            GridRepeatCount::Exact(n) => {
                let copies = (n as usize).min(MAX_EXPANDED_GRID_TRACKS / pattern.len());
                other_sum += sum * copies as f32;
                other_count += copies * pattern.len();
            }
            GridRepeatCount::AutoFill if !auto_fill_seen => {
                auto_fill_seen = true;
                pat_sum = sum;
                pat_count = pattern.len();
            }
            _ => return None,
        }
    }

    if !auto_fill_seen || pat_count == 0 {
        return None;
    }
    let unit = pat_sum + pat_count as f32 * gap;
    if !unit.is_finite() || unit <= 0.0 {
        return None;
    }
    let remaining = avail - other_sum - (other_count as f32 - 1.0) * gap;
    let max_reps = (MAX_EXPANDED_GRID_TRACKS.saturating_sub(other_count) / pat_count).max(1);
    let reps = if remaining <= 0.0 {
        1
    } else {
        let raw = ((remaining as f64) / (unit as f64) + 1e-6).floor();
        if !raw.is_finite() || raw <= 1.0 {
            1
        } else {
            raw.min(max_reps as f64) as usize
        }
    };
    Some(reps)
}

fn fmt_grid_tracks_with_lines(
    tracks: &[GridTrack],
    lines: &[(u16, String)],
    is_grid_container: bool,
    definite_axis_px: Option<f32>,
    gap: Option<f32>,
) -> String {
    if tracks.is_empty() {
        return "none".into();
    }
    let mut line_map = collect_grid_line_names(lines);
    let auto_fill_reps = if is_grid_container {
        match (definite_axis_px, gap) {
            (Some(avail), Some(g)) => compute_auto_fill_count(tracks, avail, g),
            _ => None,
        }
    } else {
        None
    };

    // With enough size information, expand once before interleaving names.
    // Adjacent groups at copy boundaries share one bracketed line-name list.
    if is_grid_container && tracks.iter().any(|t| matches!(t, GridTrack::Pattern(_))) {
        let mut expanded = Vec::new();
        let mut known = true;
        for group in tracks {
            let (count, pattern) = group.pattern();
            if pattern.is_empty() { continue; }
            let copies = match count {
                GridRepeatCount::Exact(n) => n as usize,
                GridRepeatCount::AutoFill if auto_fill_reps.is_some() => auto_fill_reps.unwrap_or(1),
                _ => { known = false; break; }
            };
            let limit = (MAX_EXPANDED_GRID_TRACKS - expanded.len()) / pattern.len();
            for _ in 0..copies.min(limit) {
                expanded.extend(pattern.iter().copied().map(GridTrack::One));
            }
        }
        if known {
            let mut names = lines.to_vec();
            GridTrack::visit_repeat_lines(tracks, expanded.len(), |line, name| names.push((line, name.to_owned())));
            return fmt_grid_tracks_with_lines(&expanded, &names, true, definite_axis_px, gap);
        }
    }

    let mut parts: Vec<String> = Vec::new();
    let mut line: usize = 1;
    let mut stopped_lines = false;
    let mut emitted_tracks: usize = 0;

    for gt in tracks {
        if !stopped_lines {
            if let Some(names) = line_map.remove(&line) {
                parts.push(fmt_line_name_set(&names));
            }
        }
        match gt {
            GridTrack::One(t) => {
                parts.push(fmt_track_resolved(t, definite_axis_px));
                line += 1;
                emitted_tracks += 1;
            }
            GridTrack::Repeat(n, list) => {
                if list.is_empty() {
                    continue;
                }
                if is_grid_container {
                    let remaining = MAX_EXPANDED_GRID_TRACKS.saturating_sub(emitted_tracks);
                    let reps = (*n as usize).min(remaining / list.len());
                    for r in 0..reps {
                        for (j, t) in list.iter().enumerate() {
                            if (r > 0 || j > 0) && !stopped_lines {
                                if let Some(names) = line_map.remove(&line) {
                                    parts.push(fmt_line_name_set(&names));
                                }
                            }
                            parts.push(fmt_track_resolved(t, definite_axis_px));
                            line += 1;
                            emitted_tracks += 1;
                        }
                    }
                    let skipped = (*n as usize).saturating_sub(reps) * list.len();
                    line += skipped;
                } else {
                    let inner: Vec<String> = list.iter().map(fmt_track).collect();
                    parts.push(format!("repeat({}, {})", n, inner.join(" ")));
                    line += *n as usize * list.len();
                    emitted_tracks += *n as usize * list.len();
                }
            }
            GridTrack::AutoFill(list) => {
                stopped_lines = true;
                if let Some(reps) = auto_fill_reps {
                    for _ in 0..reps {
                        for t in list {
                            parts.push(fmt_track_resolved(t, definite_axis_px));
                            emitted_tracks += 1;
                        }
                    }
                } else {
                    let inner: Vec<String> = list.iter().map(fmt_track).collect();
                    parts.push(format!("repeat(auto-fill, {})", inner.join(" ")));
                }
            }
            GridTrack::Pattern(rep) => {
                let repeat = match rep.count {
                    GridRepeatCount::AutoFit => "auto-fit".into(),
                    GridRepeatCount::AutoFill => "auto-fill".into(),
                    GridRepeatCount::Exact(n) => n.to_string(),
                };
                let mut pattern_lines = collect_grid_line_names(&rep.lines);
                let mut inner = Vec::new();
                for (index, track) in rep.tracks.iter().enumerate() {
                    if let Some(names) = pattern_lines.remove(&index) {
                        inner.push(fmt_line_name_set(&names));
                    }
                    inner.push(fmt_track_resolved(track, definite_axis_px));
                }
                if let Some(names) = pattern_lines.remove(&rep.tracks.len()) {
                    inner.push(fmt_line_name_set(&names));
                }
                parts.push(format!("repeat({repeat}, {})", inner.join(" ")));
                let expanded = rep.tracks.len();
                line += expanded;
                emitted_tracks += expanded;
                for (offset, name) in &rep.following {
                    line_map.entry(line + *offset as usize).or_default().push(name);
                }
            }
            GridTrack::AutoFit(list) => {
                stopped_lines = true;
                let inner: Vec<String> = list.iter().map(fmt_track).collect();
                parts.push(format!("repeat(auto-fit, {})", inner.join(" ")));
            }
        }
    }

    if !stopped_lines {
        if let Some(names) = line_map.remove(&line) {
            parts.push(fmt_line_name_set(&names));
        }
    }

    parts.join(" ")
}

fn fmt_grid_template_axis(style: &ComputedStyle, is_columns: bool) -> String {
    let is_grid = matches!(style.display, Display::Grid | Display::InlineGrid);
    let definite_axis = definite_grid_axis_px(style, is_columns);
    let gap = definite_axis.and_then(|avail| {
        definite_gap_px(if is_columns { style.column_gap } else { style.row_gap }, avail)
    });
    if is_columns {
        fmt_grid_tracks_with_lines(
            &style.grid_columns,
            &style.grid_column_lines,
            is_grid,
            definite_axis,
            gap,
        )
    } else {
        fmt_grid_tracks_with_lines(
            &style.grid_rows,
            &style.grid_row_lines,
            is_grid,
            definite_axis,
            gap,
        )
    }
}

fn fmt_auto_tracks(tracks: &[Track]) -> String {
    if tracks.is_empty() {
        return "auto".into();
    }
    tracks.iter().map(fmt_track).collect::<Vec<_>>().join(" ")
}

/// Tokenizes one `grid-template-areas` row string per CSS Grid 1 §7.3.1,
/// collapsing runs of `.` null-cell tokens into `.` and normalizing whitespace.
fn fmt_grid_area_row(row: &[String]) -> String {
    let mut tokens: Vec<&str> = Vec::new();
    for cell in row {
        let bytes = cell.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'.' {
                while i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                }
                tokens.push(".");
            } else {
                let start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'.' {
                    i += 1;
                }
                tokens.push(&cell[start..i]);
            }
        }
    }
    fmt_css_string(&tokens.join(" "))
}

fn fmt_grid_areas(areas: &[Vec<String>]) -> String {
    if areas.is_empty() {
        return "none".into();
    }
    areas.iter().map(|row| fmt_grid_area_row(row)).collect::<Vec<_>>().join(" ")
}

fn has_grid_repeat(tracks: &[GridTrack]) -> bool {
    tracks.iter().any(|gt| !matches!(gt, GridTrack::One(_)))
}

fn fmt_grid_template(style: &ComputedStyle) -> String {
    if style.grid_areas.is_empty() {
        if style.grid_rows.is_empty() && style.grid_columns.is_empty() {
            return "none".into();
        }
        return format!(
            "{} / {}",
            fmt_grid_template_axis(style, false),
            fmt_grid_template_axis(style, true)
        );
    }

    // Area template syntax cannot represent repeat() in rows or columns,
    // nor a mismatch between explicit row track count and area row count.
    if has_grid_repeat(&style.grid_rows)
        || has_grid_repeat(&style.grid_columns)
        || style.grid_rows.len() != style.grid_areas.len()
    {
        return String::new();
    }

    let row_lines = collect_grid_line_names(&style.grid_row_lines);
    let row_axis = definite_grid_axis_px(style, false);
    let mut parts: Vec<String> = Vec::new();
    for (i, (area_row, gt)) in style.grid_areas.iter().zip(style.grid_rows.iter()).enumerate() {
        let line = i + 1;
        if let Some(names) = row_lines.get(&line) {
            parts.push(fmt_line_name_set(names));
        }
        parts.push(fmt_grid_area_row(area_row));
        if let GridTrack::One(track) = gt {
            if *track != Track::Auto {
                parts.push(fmt_track_resolved(track, row_axis));
            }
        }
    }
    let last_line = style.grid_areas.len() + 1;
    if let Some(names) = row_lines.get(&last_line) {
        parts.push(fmt_line_name_set(names));
    }

    if !style.grid_columns.is_empty() {
        parts.push("/".into());
        parts.push(fmt_grid_template_axis(style, true));
    }
    parts.join(" ")
}

fn is_initial_auto_tracks(tracks: &[Track]) -> bool {
    tracks.is_empty() || matches!(tracks, [Track::Auto])
}

fn fmt_grid(style: &ComputedStyle) -> String {
    let auto_rows_initial = is_initial_auto_tracks(&style.grid_auto_rows);
    let auto_cols_initial = is_initial_auto_tracks(&style.grid_auto_columns);

    if !style.grid_auto_flow_column
        && !style.grid_auto_flow_dense
        && auto_rows_initial
        && auto_cols_initial
    {
        return fmt_grid_template(style);
    }

    if !style.grid_areas.is_empty() {
        return String::new();
    }

    if !style.grid_auto_flow_column {
        if !style.grid_rows.is_empty() || !auto_cols_initial {
            return String::new();
        }
        let mut lhs = String::from("auto-flow");
        if style.grid_auto_flow_dense {
            lhs.push_str(" dense");
        }
        if !auto_rows_initial {
            lhs.push(' ');
            lhs.push_str(&fmt_auto_tracks(&style.grid_auto_rows));
        }
        format!("{lhs} / {}", fmt_grid_template_axis(style, true))
    } else {
        if !style.grid_columns.is_empty() || !auto_rows_initial {
            return String::new();
        }
        let mut rhs = String::from("auto-flow");
        if style.grid_auto_flow_dense {
            rhs.push_str(" dense");
        }
        if !auto_cols_initial {
            rhs.push(' ');
            rhs.push_str(&fmt_auto_tracks(&style.grid_auto_columns));
        }
        format!("{} / {rhs}", fmt_grid_template_axis(style, false))
    }
}

fn fmt_grid_line(line: &GridLine) -> String {
    match line {
        GridLine::Auto => "auto".into(),
        GridLine::Line(n) => n.to_string(),
        GridLine::Span(n) => format!("span {}", (*n).max(1)),
        GridLine::Named(s) => fmt_css_ident(s),
        GridLine::NamedLine(n, s) => format!("{n} {}", fmt_css_ident(s)),
        GridLine::NamedSpan(0 | 1, s) => format!("span {}", fmt_css_ident(s)),
        GridLine::NamedSpan(n, s) => format!("span {n} {}", fmt_css_ident(s)),
    }
}

fn grid_line_can_omit(start: &GridLine, end: &GridLine) -> bool {
    match start {
        GridLine::Named(_) => end == start,
        _ => *end == GridLine::Auto,
    }
}

fn fmt_grid_line_pair(start: &GridLine, end: &GridLine) -> String {
    if grid_line_can_omit(start, end) {
        fmt_grid_line(start)
    } else {
        format!("{} / {}", fmt_grid_line(start), fmt_grid_line(end))
    }
}

fn fmt_grid_area(row: &(GridLine, GridLine), col: &(GridLine, GridLine)) -> String {
    let (rs, re) = (&row.0, &row.1);
    let (cs, ce) = (&col.0, &col.1);
    if !grid_line_can_omit(cs, ce) {
        return format!(
            "{} / {} / {} / {}",
            fmt_grid_line(rs),
            fmt_grid_line(cs),
            fmt_grid_line(re),
            fmt_grid_line(ce)
        );
    }
    if !grid_line_can_omit(rs, re) {
        return format!("{} / {} / {}", fmt_grid_line(rs), fmt_grid_line(cs), fmt_grid_line(re));
    }
    if !grid_line_can_omit(rs, cs) {
        return format!("{} / {}", fmt_grid_line(rs), fmt_grid_line(cs));
    }
    fmt_grid_line(rs)
}

fn fmt_transform(t: Option<&Transform>) -> String {
    let Some(t) = t else {
        return "none".into();
    };
    let m = t.m;
    let is_identity = (m[0] - 1.0).abs() < 1e-6
        && m[1].abs() < 1e-6
        && m[2].abs() < 1e-6
        && (m[3] - 1.0).abs() < 1e-6
        && m[4].abs() < 1e-6
        && m[5].abs() < 1e-6;
    let has_pct = t.translate_percent.0 != 0.0 || t.translate_percent.1 != 0.0;
    if has_pct && is_identity {
        return format!(
            "translate({}%, {}%)",
            fmt_num(t.translate_percent.0),
            fmt_num(t.translate_percent.1)
        );
    }
    let mat = format!(
        "matrix({}, {}, {}, {}, {}, {})",
        fmt_num(m[0]),
        fmt_num(m[1]),
        fmt_num(m[2]),
        fmt_num(m[3]),
        fmt_num(m[4]),
        fmt_num(m[5])
    );
    if has_pct {
        format!(
            "{mat} translate({}%, {}%)",
            fmt_num(t.translate_percent.0),
            fmt_num(t.translate_percent.1)
        )
    } else {
        mat
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_display_position_float_clear_box_sizing() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "display").as_deref(), Some("inline"));
        assert_eq!(computed_value(&s, "position").as_deref(), Some("static"));
        assert_eq!(computed_value(&s, "float").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "clear").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "box-sizing").as_deref(), Some("content-box"));
    }

    #[test]
    fn default_overflow_visibility_opacity_z_index() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "overflow-x").as_deref(), Some("visible"));
        assert_eq!(computed_value(&s, "overflow-y").as_deref(), Some("visible"));
        assert_eq!(computed_value(&s, "overflow").as_deref(), Some("visible"));
        assert_eq!(computed_value(&s, "visibility").as_deref(), Some("visible"));
        assert_eq!(computed_value(&s, "opacity").as_deref(), Some("1"));
        assert_eq!(computed_value(&s, "z-index").as_deref(), Some("auto"));
    }

    #[test]
    fn default_sizing_and_aspect_ratio() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "width").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "height").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "min-width").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "min-height").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "max-width").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "max-height").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "aspect-ratio").as_deref(), Some("auto"));
    }

    #[test]
    fn default_borders_colors_and_backgrounds() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "border").as_deref(), Some("0px none rgba(0, 0, 0, 0)"));
        assert_eq!(computed_value(&s, "border-radius").as_deref(), Some("0px"));
        assert_eq!(computed_value(&s, "color").as_deref(), Some("rgb(0, 0, 0)"));
        assert_eq!(computed_value(&s, "background-color").as_deref(), Some("rgba(0, 0, 0, 0)"));
        assert_eq!(computed_value(&s, "background-image").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "background-size").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "background-position").as_deref(), Some("0% 0%"));
        assert_eq!(computed_value(&s, "background-repeat").as_deref(), Some("repeat"));
    }

    #[test]
    fn default_shadows_fonts_and_text() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "box-shadow").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "text-shadow").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "font").as_deref(), Some("16px serif"));
        assert_eq!(computed_value(&s, "letter-spacing").as_deref(), Some("normal"));
        assert_eq!(computed_value(&s, "word-spacing").as_deref(), Some("0px"));
        assert_eq!(computed_value(&s, "line-height").as_deref(), Some("normal"));
        assert_eq!(computed_value(&s, "text-decoration").as_deref(), Some("none solid rgb(0, 0, 0)"));
    }

    #[test]
    fn default_flex_grid_and_misc() {
        let s = ComputedStyle::default();
        assert_eq!(computed_value(&s, "flex-flow").as_deref(), Some("row nowrap"));
        assert_eq!(computed_value(&s, "flex").as_deref(), Some("0 1 auto"));
        assert_eq!(computed_value(&s, "gap").as_deref(), Some("0px"));
        assert_eq!(computed_value(&s, "grid-template").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("row"));
        assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "transform").as_deref(), Some("none"));
        assert_eq!(computed_value(&s, "transform-origin").as_deref(), Some("50% 50%"));
        assert_eq!(computed_value(&s, "border-collapse").as_deref(), Some("separate"));
        assert_eq!(computed_value(&s, "border-spacing").as_deref(), Some("0px 0px"));
        assert_eq!(computed_value(&s, "pointer-events").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "cursor").as_deref(), Some("auto"));
        assert_eq!(computed_value(&s, "content").as_deref(), Some("normal"));
    }

    #[test]
    fn negative_zero_nan_and_inf_safe() {
        let mut s = ComputedStyle::default();
        s.opacity = -0.0;
        s.width = Length::Px(f32::NAN);
        s.height = Length::Px(f32::INFINITY);
        assert_eq!(computed_value(&s, "opacity").as_deref(), Some("0"));
        assert_eq!(computed_value(&s, "width").as_deref(), Some("0px"));
        assert_eq!(computed_value(&s, "height").as_deref(), Some("0px"));
    }

    #[test]
    fn calc_zero_terms_simplify() {
        let mut s = ComputedStyle::default();
        s.width = Length::Calc(12.0, 0.0);
        s.height = Length::Calc(0.0, 75.0);
        assert_eq!(computed_value(&s, "width").as_deref(), Some("12px"));
        assert_eq!(computed_value(&s, "height").as_deref(), Some("75%"));
    }

    #[test]
    fn border_styles_all_variants() {
        let cases = [
            (BorderStyle::None, "none"),
            (BorderStyle::Hidden, "hidden"),
            (BorderStyle::Solid, "solid"),
            (BorderStyle::Dashed, "dashed"),
            (BorderStyle::Dotted, "dotted"),
            (BorderStyle::Double, "double"),
            (BorderStyle::Groove, "groove"),
            (BorderStyle::Ridge, "ridge"),
            (BorderStyle::Inset, "inset"),
            (BorderStyle::Outset, "outset"),
        ];
        for (st, want) in cases {
            let mut s = ComputedStyle::default();
            s.border.top.style = st;
            assert_eq!(computed_value(&s, "border-top-style").as_deref(), Some(want));
        }
    }

    #[test]
    fn typography_and_align_enums_all_variants() {
        let mut s = ComputedStyle::default();
        for (v, want) in [
            (TextAlign::Start, "start"),
            (TextAlign::End, "end"),
            (TextAlign::Left, "left"),
            (TextAlign::Right, "right"),
            (TextAlign::Center, "center"),
            (TextAlign::Justify, "justify"),
        ] {
            s.text_align = v;
            assert_eq!(computed_value(&s, "text-align").as_deref(), Some(want));
        }
        for (v, want) in [
            (WhiteSpace::Normal, "normal"),
            (WhiteSpace::NoWrap, "nowrap"),
            (WhiteSpace::Pre, "pre"),
            (WhiteSpace::PreWrap, "pre-wrap"),
            (WhiteSpace::PreLine, "pre-line"),
            (WhiteSpace::BreakSpaces, "break-spaces"),
        ] {
            s.white_space = v;
            assert_eq!(computed_value(&s, "white-space").as_deref(), Some(want));
        }
        for (v, want) in [
            (Align::Normal, "normal"),
            (Align::Auto, "auto"),
            (Align::Start, "start"),
            (Align::End, "end"),
            (Align::FlexStart, "flow-start"),
            (Align::FlexEnd, "flow-end"),
            (Align::Center, "center"),
            (Align::Baseline, "baseline"),
            (Align::Stretch, "stretch"),
            (Align::SpaceBetween, "space-between"),
            (Align::SpaceAround, "space-around"),
            (Align::SpaceEvenly, "space-evenly"),
        ] {
            s.justify_content = v;
            assert_eq!(computed_value(&s, "justify-content").as_deref(), Some(want));
        }
    }

    #[test]
    fn grid_area_2_and_4_part_forms() {
        let mut s = ComputedStyle::default();
        s.grid_row = (GridLine::Line(2), GridLine::Auto);
        s.grid_column = (GridLine::Line(3), GridLine::Auto);
        assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("2 / 3"));

        s.grid_row = (GridLine::Line(1), GridLine::Line(4));
        s.grid_column = (GridLine::Line(2), GridLine::Line(5));
        assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("1 / 2 / 4 / 5"));
    }

    #[test]
    fn transform_matrix_and_percent_combined() {
        let mut s = ComputedStyle::default();
        s.transform =
            Some(Transform { m: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], translate_percent: (50.0, -25.0) });
        assert_eq!(
            computed_value(&s, "transform").as_deref(),
            Some("matrix(2, 0, 0, 2, 0, 0) translate(50%, -25%)")
        );
    }

    #[test]
    fn content_escapes_backslash_and_newlines() {
        let mut s = ComputedStyle::default();
        s.content = Some("a\\b\nc".into());
        assert_eq!(computed_value(&s, "content").as_deref(), Some("\"a\\\\b\\a c\""));
    }

    #[test]
    fn radial_gradient_ellipse_and_fixed_bg_size_auto_height() {
        let mut s = ComputedStyle::default();
        s.background = vec![BackgroundLayer {
            image: BackgroundImage::Radial {
                stops: vec![
                    ColorStop { color: Color::BLACK, pos: Some(Length::Percent(0.0)) },
                    ColorStop { color: Color::WHITE, pos: Some(Length::Percent(100.0)) },
                ],
                circle: false,
                size: RadialSize::Extent(RadialExtent::FarthestCorner),
                center: (Length::Percent(50.0), Length::Percent(50.0)),
                repeating: false,
            },
            size: BgSize::Fixed(Length::Px(80.0), Length::Auto),
            pos: (Length::Px(5.0), Length::Px(10.0)),
            repeat: (true, true),
            clip: BackgroundBox::BorderBox,
            origin: BackgroundBox::PaddingBox,
            attachment: BackgroundAttachment::Scroll,
        }];
        assert_eq!(
            computed_value(&s, "background-image").as_deref(),
            Some("radial-gradient(rgb(0, 0, 0) 0%, rgb(255, 255, 255) 100%)")
        );
        assert_eq!(computed_value(&s, "background-size").as_deref(), Some("80px"));
        assert_eq!(computed_value(&s, "background-repeat").as_deref(), Some("repeat"));
    }

    #[test]
    fn logical_padding_and_inset_in_rtl() {
        let mut s = ComputedStyle::default();
        s.rtl = true;
        s.padding = Sides {
            top: Length::Px(1.0),
            right: Length::Px(2.0),
            bottom: Length::Px(3.0),
            left: Length::Px(4.0),
        };
        s.inset = Sides {
            top: Length::Px(10.0),
            right: Length::Px(20.0),
            bottom: Length::Px(30.0),
            left: Length::Px(40.0),
        };
        assert_eq!(computed_value(&s, "padding-inline").as_deref(), Some("2px 4px"));
        assert_eq!(computed_value(&s, "padding-inline-start").as_deref(), Some("2px"));
        assert_eq!(computed_value(&s, "inset-inline").as_deref(), Some("20px 40px"));
        assert_eq!(computed_value(&s, "inset-inline-end").as_deref(), Some("40px"));
    }
}
