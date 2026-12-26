use std::collections::HashMap;

use anvil_text::Fonts;
use anvil_types::{Error, ErrorKind, Result, Size};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{filtra_types::Primitive, ImageHrefResolver, Node, Options, Resolvers, Tree};

use crate::{
    check_limits, svg_text, Bitmap, MAX_DIMENSION, MAX_SVG_BLUR_STD_DEV, MAX_SVG_DEPTH,
    MAX_SVG_ELEMENTS, MAX_SVG_FILTER_PIXELS, MAX_SVG_FILTER_PRIMITIVES, MAX_SVG_TOTAL_BLUR_WORK,
};

const MAX_USE_EXPANSIONS: usize = MAX_SVG_ELEMENTS;
const MAX_XML_FILTER_PRIMITIVES: usize = 256;

pub(crate) fn svg_dimensions(bytes: &[u8]) -> Option<Size> {
    let text = std::str::from_utf8(bytes).ok()?;
    let doc = parse_and_validate(text).ok()?;
    let root = doc.root_element();
    let (w, h) = intrinsic_svg_size(root)?;
    let wi = size_to_u32(w).ok()?;
    let hi = size_to_u32(h).ok()?;
    check_limits(wi, hi).ok()?;
    Some(Size { w, h })
}

pub(crate) fn decode_svg(
    bytes: &[u8],
    svg_size: Option<Size>,
    fonts: Option<&Fonts>,
) -> Result<Bitmap> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("SVG is not valid UTF-8: {e}")))?;
    let doc = parse_and_validate(text)?;
    let root = doc.root_element();

    // Check target dimensions before building the tree or allocating a pixmap.
    let pre_target = if let Some(req) = svg_size {
        let w = size_to_u32(req.w)?;
        let h = size_to_u32(req.h)?;
        check_limits(w, h)?;
        Some((w, h))
    } else if let Some((iw, ih)) = intrinsic_svg_size(root) {
        let w = size_to_u32(iw)?;
        let h = size_to_u32(ih)?;
        check_limits(w, h)?;
        Some((w, h))
    } else {
        None
    };

    let options = Options {
        resources_dir: None,
        ..Options::default()
    };
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };

    let tree = Tree::from_str(text, &options, &resolvers)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("SVG parse failed: {e}")))?;

    let tree_size = tree.size();
    let (target_w, target_h) = match pre_target {
        Some(dims) => dims,
        None => {
            let w = size_to_u32(tree_size.width())?;
            let h = size_to_u32(tree_size.height())?;
            check_limits(w, h)?;
            (w, h)
        }
    };

    let sx = if tree_size.width() > 0.0 && tree_size.width().is_finite() {
        (target_w as f32) / tree_size.width()
    } else {
        return Err(Error::new(
            ErrorKind::Parse,
            "SVG has invalid intrinsic width",
        ));
    };
    let sy = if tree_size.height() > 0.0 && tree_size.height().is_finite() {
        (target_h as f32) / tree_size.height()
    } else {
        return Err(Error::new(
            ErrorKind::Parse,
            "SVG has invalid intrinsic height",
        ));
    };

    check_tree_filters(&tree, target_w, target_h, sx, sy)?;

    let mut pixmap = Pixmap::new(target_w, target_h).ok_or_else(|| {
        Error::new(
            ErrorKind::Memory,
            format!("failed to allocate {target_w}x{target_h} SVG canvas"),
        )
    })?;

    let render_ts = Transform::from_scale(sx, sy);
    resvg::render(&tree, render_ts, &mut pixmap.as_mut());

    if let Some(f) = fonts {
        svg_text::render_svg_text(
            &doc,
            tree_size.width(),
            tree_size.height(),
            render_ts,
            f,
            &mut pixmap,
        );
    }

    Ok(Bitmap {
        width: target_w,
        height: target_h,
        rgba: unpremultiply_rgba(pixmap.data()),
    })
}

fn parse_and_validate(text: &str) -> Result<roxmltree::Document<'_>> {
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_SVG_ELEMENTS as u32,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opts).map_err(|e| {
        let kind = match e {
            roxmltree::Error::NodesLimitReached => ErrorKind::Memory,
            _ => ErrorKind::Parse,
        };
        Error::new(kind, format!("SVG XML error: {e}"))
    })?;

    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("expected <svg> root element, got <{}>", root.tag_name().name()),
        ));
    }

    // Iterative walk so deeply nested input cannot overflow the stack.
    let mut stack = vec![(root, 1usize)];
    let mut elements = 0usize;
    let mut filter_primitives = 0usize;
    let mut id_nodes: HashMap<&str, roxmltree::Node<'_, '_>> = HashMap::new();
    let mut use_nodes: Vec<roxmltree::Node<'_, '_>> = Vec::new();

    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_SVG_DEPTH {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("SVG nesting depth exceeds limit of {MAX_SVG_DEPTH}"),
            ));
        }
        elements += 1;
        if elements > MAX_SVG_ELEMENTS {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("SVG element count exceeds limit of {MAX_SVG_ELEMENTS}"),
            ));
        }
        let tag = node.tag_name().name();
        if tag.starts_with("fe") {
            filter_primitives += 1;
            if filter_primitives > MAX_XML_FILTER_PRIMITIVES {
                return Err(Error::new(
                    ErrorKind::Memory,
                    format!("SVG filter primitive count exceeds limit of {MAX_XML_FILTER_PRIMITIVES}"),
                ));
            }
            if matches!(tag, "feGaussianBlur" | "feDropShadow") {
                if let Some(sd) = node.attribute("stdDeviation") {
                    for part in sd
                        .split(|c: char| c.is_ascii_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                    {
                        if let Ok(v) = part.parse::<f32>() {
                            if !v.is_finite() || v.abs() > MAX_SVG_BLUR_STD_DEV * 8.0 {
                                return Err(Error::new(
                                    ErrorKind::Memory,
                                    format!("SVG blur stdDeviation {v} exceeds safety limit"),
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Some(id) = node.attribute("id") {
            id_nodes.entry(id).or_insert(node);
        }
        if tag == "use" {
            use_nodes.push(node);
        }
        for child in node.children().filter(|c| c.is_element()) {
            stack.push((child, depth + 1));
        }
    }

    check_use_expansion(&use_nodes, &id_nodes)?;
    Ok(doc)
}

fn check_tree_filters(
    tree: &Tree,
    target_w: u32,
    target_h: u32,
    sx: f32,
    sy: f32,
) -> Result<()> {
    let mut total_primitives = 0usize;
    let mut total_blur_work = 0.0f64;
    let mut stack = vec![tree.root()];

    while let Some(group) = stack.pop() {
        for filter in group.filters() {
            let rect = filter.rect();
            let fw = (rect.width() * sx).min(target_w as f32 * 4.0).max(0.0);
            let fh = (rect.height() * sy).min(target_h as f32 * 4.0).max(0.0);
            let area = (fw.ceil() as u64).saturating_mul(fh.ceil() as u64);
            if area > MAX_SVG_FILTER_PIXELS {
                return Err(Error::new(
                    ErrorKind::Memory,
                    format!("SVG filter region {area}px exceeds limit of {MAX_SVG_FILTER_PIXELS}px"),
                ));
            }
            for fnode in filter.nodes() {
                total_primitives += 1;
                if total_primitives > MAX_SVG_FILTER_PRIMITIVES {
                    return Err(Error::new(
                        ErrorKind::Memory,
                        format!(
                            "SVG active filter primitive count exceeds limit of {MAX_SVG_FILTER_PRIMITIVES}"
                        ),
                    ));
                }
                match &fnode.primitive {
                    Primitive::GaussianBlur(b) => {
                        let bx = (b.std_dev_x * sx).abs();
                        let by = (b.std_dev_y * sy).abs();
                        if !bx.is_finite()
                            || !by.is_finite()
                            || bx > MAX_SVG_BLUR_STD_DEV
                            || by > MAX_SVG_BLUR_STD_DEV
                        {
                            return Err(Error::new(
                                ErrorKind::Memory,
                                format!(
                                    "SVG Gaussian blur stdDeviation ({bx:.1}, {by:.1}) exceeds limit {MAX_SVG_BLUR_STD_DEV}"
                                ),
                            ));
                        }
                        total_blur_work += area as f64 * (1.0 + bx.max(by) as f64 * 0.1);
                    }
                    Primitive::DropShadow(ds) => {
                        let bx = (ds.std_dev_x * sx).abs();
                        let by = (ds.std_dev_y * sy).abs();
                        if !bx.is_finite()
                            || !by.is_finite()
                            || bx > MAX_SVG_BLUR_STD_DEV
                            || by > MAX_SVG_BLUR_STD_DEV
                        {
                            return Err(Error::new(
                                ErrorKind::Memory,
                                format!(
                                    "SVG drop-shadow blur ({bx:.1}, {by:.1}) exceeds limit {MAX_SVG_BLUR_STD_DEV}"
                                ),
                            ));
                        }
                        total_blur_work += area as f64 * (1.0 + bx.max(by) as f64 * 0.1);
                    }
                    Primitive::Morphology(m) => {
                        let rx = (m.radius_x * sx).abs();
                        let ry = (m.radius_y * sy).abs();
                        if !rx.is_finite() || !ry.is_finite() || rx > 64.0 || ry > 64.0 {
                            return Err(Error::new(
                                ErrorKind::Memory,
                                format!("SVG morphology radius ({rx:.1}, {ry:.1}) exceeds limit"),
                            ));
                        }
                        total_blur_work += area as f64 * (1.0 + rx.max(ry) as f64 * 0.25);
                    }
                    Primitive::ConvolveMatrix(cm) => {
                        let k = (cm.order_x as u64).saturating_mul(cm.order_y as u64);
                        if k > 49 {
                            return Err(Error::new(
                                ErrorKind::Memory,
                                format!("SVG convolve matrix kernel size {k} exceeds limit 49"),
                            ));
                        }
                        total_blur_work += area as f64 * (k as f64 * 0.2);
                    }
                    _ => {}
                }
                if total_blur_work > MAX_SVG_TOTAL_BLUR_WORK {
                    return Err(Error::new(
                        ErrorKind::Memory,
                        "SVG cumulative filter blur work exceeds safety limit",
                    ));
                }
            }
        }
        for child in group.children() {
            if let Node::Group(sub) = child {
                stack.push(sub);
            }
        }
    }
    Ok(())
}

fn check_use_expansion(
    use_nodes: &[roxmltree::Node<'_, '_>],
    id_nodes: &HashMap<&str, roxmltree::Node<'_, '_>>,
) -> Result<()> {
    if use_nodes.is_empty() {
        return Ok(());
    }
    let mut budget = MAX_USE_EXPANSIONS;
    let mut stack: Vec<(roxmltree::Node<'_, '_>, usize)> =
        use_nodes.iter().map(|&n| (n, 0)).collect();
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_SVG_DEPTH {
            return Err(Error::new(
                ErrorKind::Memory,
                "SVG <use> nesting exceeds depth limit",
            ));
        }
        let href = node
            .attribute("href")
            .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")));
        let Some(target_id) = href.and_then(|h| h.strip_prefix('#')) else {
            continue;
        };
        let Some(&target) = id_nodes.get(target_id) else {
            continue;
        };
        for desc in target.descendants().filter(|d| d.is_element()) {
            if budget == 0 {
                return Err(Error::new(
                    ErrorKind::Memory,
                    "SVG <use> expansion exceeds element limit",
                ));
            }
            budget -= 1;
            if desc.tag_name().name() == "use" {
                stack.push((desc, depth + 1));
            }
        }
    }
    Ok(())
}

fn intrinsic_svg_size(root: roxmltree::Node<'_, '_>) -> Option<(f32, f32)> {
    let view_box = root.attribute("viewBox").and_then(parse_view_box);
    let w = root.attribute("width").and_then(parse_svg_length);
    let h = root.attribute("height").and_then(parse_svg_length);
    match (w, h, view_box) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some((vw, vh))) if vw > 0.0 => Some((w, w * (vh / vw))),
        (None, Some(h), Some((vw, vh))) if vh > 0.0 => Some((h * (vw / vh), h)),
        (None, None, Some((vw, vh))) => Some((vw, vh)),
        _ => None,
    }
}

fn parse_view_box(raw: &str) -> Option<(f32, f32)> {
    let nums: Vec<f32> = raw
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() == 4 && nums[2].is_finite() && nums[3].is_finite() && nums[2] > 0.0 && nums[3] > 0.0 {
        Some((nums[2], nums[3]))
    } else {
        None
    }
}

fn parse_svg_length(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() || s.ends_with('%') {
        return None;
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '+' || c == '-' || c == 'e' || c == 'E'))
        .unwrap_or(s.len());
    let num = s[..split].parse::<f32>().ok()?;
    if !num.is_finite() || num <= 0.0 {
        return None;
    }
    let unit = s[split..].trim();
    let scale = match unit {
        "" | "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "Q" | "q" => 96.0 / 101.6,
        _ => return None,
    };
    let px = num * scale;
    (px.is_finite() && px > 0.0).then_some(px)
}

fn size_to_u32(val: f32) -> Result<u32> {
    if !val.is_finite() || val <= 0.0 {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("invalid SVG dimension: {val}"),
        ));
    }
    let ceiled = val.ceil();
    if ceiled > MAX_DIMENSION as f32 {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("SVG dimension {ceiled} exceeds {MAX_DIMENSION}px side limit"),
        ));
    }
    Ok(ceiled as u32)
}

fn unpremultiply_rgba(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for px in data.as_chunks::<4>().0 {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(&[r, g, b, 255]);
        } else {
            let af = a as u32;
            let ur = ((r as u32 * 255 + af / 2) / af).min(255) as u8;
            let ug = ((g as u32 * 255 + af / 2) / af).min(255) as u8;
            let ub = ((b as u32 * 255 + af / 2) / af).min(255) as u8;
            out.extend_from_slice(&[ur, ug, ub, a]);
        }
    }
    out
}
