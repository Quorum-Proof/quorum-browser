//! Inline `<svg>` DOM serialization and rasterisation via `anvil-image` + `anvil-text`.
//! Resolves CSS `currentColor`, cross-document `<use href="#id">` sprites, and viewBox sizing.

use crate::context::PaintContext;
use crate::geometry::{
    bitmap_to_pixmap, border_widths, is_axis_aligned, is_valid_rect, padding_box, rect_path, Radii,
};
use anvil_dom::{Document, NodeData};
use anvil_types::{Color, ComputedStyle, NodeId, Size, StyleMap, Visibility};
use std::collections::{HashMap, HashSet};
use tiny_skia::{FillRule, FilterQuality, Paint, Pattern, SpreadMode, Transform as SkTransform};

const MAX_EXTERNAL_DEFS: usize = 64;
const MAX_SERIALIZE_NODES: usize = 20_000;

pub(crate) fn is_inline_svg(doc: &Document, nid: NodeId) -> bool {
    doc.element(nid)
        .is_some_and(|e| e.tag == "svg" && (e.ns == "svg" || e.ns == "html"))
}

pub(crate) fn paint_inline_svg(ctx: &mut PaintContext<'_>, box_idx: usize) {
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible {
        return;
    }
    let b = &ctx.layout.boxes[box_idx];
    let Some(nid) = b.node else {
        return;
    };
    let dest = if is_valid_rect(b.content) {
        b.content
    } else {
        padding_box(b.rect, &style)
    };
    if !is_valid_rect(dest) {
        return;
    }

    let sx = ctx.transform.sx.hypot(ctx.transform.ky);
    let sy = ctx.transform.kx.hypot(ctx.transform.sy);
    let eff_scale = sx.max(sy).clamp(0.25, 8.0);
    let px_w = (dest.w * eff_scale).ceil().clamp(1.0, 4096.0);
    let px_h = (dest.h * eff_scale).ceil().clamp(1.0, 4096.0);

    let xml = serialize_inline_svg(ctx.doc, ctx.styles, nid, &style, dest.w, dest.h);
    let Ok(bmp) = anvil_image::decode_svg_with_fonts(
        xml.as_bytes(),
        Some(Size { w: px_w, h: px_h }),
        ctx.fonts,
    ) else {
        return;
    };
    let Some(pixmap) = bitmap_to_pixmap(&bmp) else {
        return;
    };

    ctx.stats.boxes_painted += 1;

    let outer_r = Radii::resolve(&style.radius, b.rect.w, b.rect.h);
    let bw = border_widths(&style);
    let inset_left = (dest.x - b.rect.x).max(bw.left);
    let inset_top = (dest.y - b.rect.y).max(bw.top);
    let inset_right = ((b.rect.x + b.rect.w) - (dest.x + dest.w)).max(bw.right);
    let inset_bottom = ((b.rect.y + b.rect.h) - (dest.y + dest.h)).max(bw.bottom);
    let content_r = outer_r.inset(inset_top, inset_right, inset_bottom, inset_left);

    let saved = ctx.save_state();
    ctx.push_clip_rect(dest, content_r);
    if is_valid_rect(ctx.clip_dev_bounds) {
        if let Some(path) = rect_path(dest) {
            let pat_ts = SkTransform::from_scale(
                dest.w / pixmap.width() as f32,
                dest.h / pixmap.height() as f32,
            )
            .post_translate(dest.x, dest.y);
            let paint = Paint {
                shader: Pattern::new(
                    pixmap.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.0,
                    pat_ts,
                ),
                anti_alias: !is_axis_aligned(ctx.transform),
                ..Default::default()
            };
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }
    ctx.restore_state(saved);
}

fn serialize_inline_svg(
    doc: &Document,
    styles: &StyleMap,
    svg_root: NodeId,
    root_style: &ComputedStyle,
    dest_w: f32,
    dest_h: f32,
) -> String {
    // 1. Collect IDs already inside this <svg> and any external `#id` references (e.g. `<use href="#icon">`).
    let mut local_ids = HashSet::new();
    let mut needed_refs = Vec::new();
    collect_ids_and_refs(doc, svg_root, &mut local_ids, &mut needed_refs);

    let external_defs = collect_external_defs(doc, &local_ids, &needed_refs);

    let mut out = String::with_capacity(512);
    let mut node_budget = MAX_SERIALIZE_NODES;
    write_svg_element(
        doc,
        styles,
        svg_root,
        true,
        Some(root_style),
        Some(root_style.color),
        false,
        Some((dest_w, dest_h)),
        &external_defs,
        &mut out,
        &mut node_budget,
        0,
    );
    out
}

fn collect_ids_and_refs(
    doc: &Document,
    root: NodeId,
    ids: &mut HashSet<String>,
    refs: &mut Vec<String>,
) {
    for n in doc.walk(root) {
        let Some(el) = doc.element(n) else { continue };
        for (k, v) in &el.attrs {
            if k == "id" && !v.is_empty() {
                ids.insert(v.clone());
            } else if k == "href" || k == "xlink:href" {
                if let Some(target) = v.trim().strip_prefix('#') {
                    if !target.is_empty() {
                        refs.push(target.to_string());
                    }
                }
            } else if v.contains("url(#") {
                extract_url_refs(v, refs);
            }
        }
    }
}

fn extract_url_refs(val: &str, out: &mut Vec<String>) {
    let mut rest = val;
    while let Some(idx) = rest.find("url(#") {
        let after = &rest[idx + 5..];
        if let Some(end) = after.find(')') {
            let id = after[..end].trim().trim_matches(|c| c == '\'' || c == '"');
            if !id.is_empty() {
                out.push(id.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
}

fn collect_external_defs(
    doc: &Document,
    local_ids: &HashSet<String>,
    initial_refs: &[String],
) -> Vec<NodeId> {
    let mut missing: Vec<String> = initial_refs
        .iter()
        .filter(|id| !local_ids.contains(*id))
        .cloned()
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }

    // Build ID index of the whole document only when an external reference is actually needed.
    let mut doc_ids: HashMap<String, NodeId> = HashMap::new();
    for n in doc.walk(Document::ROOT) {
        if let Some(id) = doc.attr(n, "id") {
            if !id.is_empty() {
                doc_ids.entry(id.to_string()).or_insert(n);
            }
        }
    }

    let mut seen: HashSet<String> = local_ids.clone();
    let mut resolved = Vec::new();
    while let Some(target_id) = missing.pop() {
        if resolved.len() >= MAX_EXTERNAL_DEFS {
            break;
        }
        if !seen.insert(target_id.clone()) {
            continue;
        }
        let Some(&target_node) = doc_ids.get(&target_id) else {
            continue;
        };
        resolved.push(target_node);
        let mut sub_ids = HashSet::new();
        let mut sub_refs = Vec::new();
        collect_ids_and_refs(doc, target_node, &mut sub_ids, &mut sub_refs);
        for r in sub_refs {
            if !seen.contains(&r) {
                missing.push(r);
            }
        }
    }
    resolved
}

#[allow(clippy::too_many_arguments)]
fn write_svg_element(
    doc: &Document,
    styles: &StyleMap,
    nid: NodeId,
    is_root_svg: bool,
    root_style: Option<&ComputedStyle>,
    parent_color: Option<Color>,
    in_def: bool,
    dest_size: Option<(f32, f32)>,
    external_defs: &[NodeId],
    out: &mut String,
    budget: &mut usize,
    depth: usize,
) {
    if *budget == 0 || depth > 128 {
        return;
    }
    *budget -= 1;

    match &doc.node(nid).data {
        NodeData::Text(t) => {
            escape_xml_text(t, out);
            return;
        }
        NodeData::Element(_) => {}
        _ => return,
    }

    let Some(el) = doc.element(nid) else { return };
    let tag = normalize_svg_tag(&el.tag);
    out.push('<');
    out.push_str(tag);

    // What a stylesheet says about this element beats its attributes; what it only inherits does not.
    let mut from_css: Vec<(&str, &str)> = Vec::new();
    if let Some(st) = styles.get(nid) {
        let above = doc.parent(nid).and_then(|p| styles.get(p));
        for name in anvil_css::SVG_PROPERTIES {
            let key = anvil_css::svg_property_key(name);
            let Some(v) = st.custom.get(&key) else { continue };
            let inherited = above.and_then(|a| a.custom.get(&key)) == Some(v);
            if !inherited || (is_root_svg && !el.attrs.iter().any(|(k, _)| k == name)) {
                from_css.push((name, v));
            }
        }
    }

    let mut has_xmlns = false;
    let mut has_xmlns_xlink = false;
    let mut has_color_attr = false;
    let mut has_viewbox = false;
    let mut has_width = false;
    let mut has_height = false;

    for (k, v) in &el.attrs {
        let norm_k = normalize_svg_attr(k);
        if norm_k == "xmlns" {
            has_xmlns = true;
        } else if norm_k == "xmlns:xlink" {
            has_xmlns_xlink = true;
        } else if norm_k == "color" {
            has_color_attr = true;
        } else if norm_k == "viewBox" {
            has_viewbox = true;
        } else if norm_k == "width" {
            has_width = true;
        } else if norm_k == "height" {
            has_height = true;
        }
        // On root <svg> with viewBox, replace width/height with layout box size so preserveAspectRatio fits cleanly.
        if is_root_svg && dest_size.is_some() && (norm_k == "width" || norm_k == "height") {
            continue;
        }
        if from_css.iter().any(|(name, _)| *name == norm_k) {
            continue;
        }
        // Skip invalid XML attribute names.
        if !is_valid_xml_attr_name(norm_k) {
            continue;
        }
        out.push(' ');
        out.push_str(norm_k);
        out.push_str("=\"");
        escape_xml_attr(v, out);
        out.push('"');
    }

    for (name, v) in from_css {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape_xml_attr(v.trim(), out);
        out.push('"');
    }

    let child_in_def = in_def || tag == "defs" || tag == "symbol";
    let mut own_color = parent_color;

    if is_root_svg {
        if !has_xmlns {
            out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        }
        if !has_xmlns_xlink {
            out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
        }
        if let Some((dw, dh)) = dest_size {
            if has_viewbox || (!has_width && !has_height) {
                out.push_str(&format!(" width=\"{dw}\" height=\"{dh}\""));
            } else {
                // Keep original width/height if no viewBox so resvg scales intrinsic coordinate system to dest.
                for (k, v) in &el.attrs {
                    let norm_k = normalize_svg_attr(k);
                    if norm_k == "width" || norm_k == "height" {
                        out.push(' ');
                        out.push_str(norm_k);
                        out.push_str("=\"");
                        escape_xml_attr(v, out);
                        out.push('"');
                    }
                }
            }
        }
        if let Some(st) = root_style {
            own_color = Some(st.color);
            if !has_color_attr {
                push_color_attr(st.color, out);
            }
        }
    } else if !has_color_attr && !child_in_def {
        if let Some(st) = styles.get(nid) {
            if Some(st.color) != parent_color {
                push_color_attr(st.color, out);
                own_color = Some(st.color);
            }
        }
    }

    let kids = doc.children(nid);
    if kids.is_empty() && (!is_root_svg || external_defs.is_empty()) {
        out.push_str("/>");
        return;
    }
    out.push('>');

    if is_root_svg && !external_defs.is_empty() {
        out.push_str("<defs>");
        for &def_node in external_defs {
            write_svg_element(
                doc,
                styles,
                def_node,
                false,
                None,
                None,
                true,
                None,
                &[],
                out,
                budget,
                depth + 1,
            );
        }
        out.push_str("</defs>");
    }

    for &cid in kids {
        write_svg_element(
            doc,
            styles,
            cid,
            false,
            None,
            own_color,
            child_in_def,
            None,
            &[],
            out,
            budget,
            depth + 1,
        );
    }

    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn push_color_attr(c: Color, out: &mut String) {
    out.push_str(&format!(" color=\"rgb({},{},{})\"", c.r, c.g, c.b));
}

fn is_valid_xml_attr_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == ':') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn escape_xml_attr(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

fn escape_xml_text(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn normalize_svg_tag(tag: &str) -> &str {
    match tag {
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "clippath" => "clipPath",
        "textpath" => "textPath",
        "foreignobject" => "foreignObject",
        "fegaussianblur" => "feGaussianBlur",
        "fedropshadow" => "feDropShadow",
        "fecolormatrix" => "feColorMatrix",
        "feoffset" => "feOffset",
        "feblend" => "feBlend",
        "fecomposite" => "feComposite",
        "feflood" => "feFlood",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "femorphology" => "feMorphology",
        "feconvolvematrix" => "feConvolveMatrix",
        "feturbulence" => "feTurbulence",
        "fedisplacementmap" => "feDisplacementMap",
        "fecomponenttransfer" => "feComponentTransfer",
        "fefuncr" => "feFuncR",
        "fefuncg" => "feFuncG",
        "fefuncb" => "feFuncB",
        "fefunca" => "feFuncA",
        "fediffuselighting" => "feDiffuseLighting",
        "fespecularlighting" => "feSpecularLighting",
        "fepointlight" => "fePointLight",
        "fedistantlight" => "feDistantLight",
        "fespotlight" => "feSpotLight",
        "feimage" => "feImage",
        "fetile" => "feTile",
        _ => tag,
    }
}

fn normalize_svg_attr(attr: &str) -> &str {
    match attr {
        "viewbox" => "viewBox",
        "preserveaspectratio" => "preserveAspectRatio",
        "gradientunits" => "gradientUnits",
        "gradienttransform" => "gradientTransform",
        "spreadmethod" => "spreadMethod",
        "patternunits" => "patternUnits",
        "patterncontentunits" => "patternContentUnits",
        "patterntransform" => "patternTransform",
        "clippathunits" => "clipPathUnits",
        "maskunits" => "maskUnits",
        "maskcontentunits" => "maskContentUnits",
        "filterunits" => "filterUnits",
        "primitiveunits" => "primitiveUnits",
        "stddeviation" => "stdDeviation",
        "markerwidth" => "markerWidth",
        "markerheight" => "markerHeight",
        "markerunits" => "markerUnits",
        "refx" => "refX",
        "refy" => "refY",
        "pathlength" => "pathLength",
        "startoffset" => "startOffset",
        "textlength" => "textLength",
        "lengthadjust" => "lengthAdjust",
        _ => attr,
    }
}
