//! Native ops backing HTML Canvas 2D (`CanvasRenderingContext2D`, `Path2D`, gradients, patterns).

use crate::cors::{check_cors_origin_headers, is_same_origin, CredentialsMode};
use crate::encoding;
use crate::util::*;
use crate::Host;
use anvil_dom::Document;
use anvil_js::Runtime;
use anvil_paint::canvas2d::color::parse_css_color;
use anvil_paint::canvas2d::context::Canvas2d;
use anvil_paint::canvas2d::path::CanvasPath;
use anvil_paint::canvas2d::style::{
    CompositeOp, GradientDef, GradientKind, PaintStyle, PatternDef, RepeatMode,
};
use anvil_paint::canvas2d::text::{TextAlign, TextBaseline, TextDirection};
use anvil_paint::canvas2d::{
    decode_image_bytes, drop_document, shared_system_fonts, with_doc_store, CachedCanvasImage,
    DocCanvasStore, FillRule, FilterQuality, LineCap, LineJoin, SkTransform,
};
use anvil_types::*;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use url::{Origin, Url};

pub const OPS: &[(&str, OpFn)] = &[
    ("canvas_init", canvas_init),
    ("canvas_reset", canvas_reset),
    ("canvas_cmd", canvas_cmd),
    ("canvas_path", canvas_path),
    ("canvas_draw_image", canvas_draw_image),
    ("canvas_create_pattern", canvas_create_pattern),
    ("canvas_get_image_data", canvas_get_image_data),
    ("canvas_put_image_data", canvas_put_image_data),
    ("canvas_measure_text", canvas_measure_text),
    ("canvas_encode", canvas_encode),
];

pub fn register(rt: &mut Runtime, host: &Rc<Host>) {
    register_ops(rt, host, OPS);
}

pub fn drop_host(host: &Host) {
    drop_document(doc_key(host));
}

#[inline]
fn doc_key(host: &Host) -> usize {
    host.doc.as_ptr() as usize
}

fn parse_canvas_dim_attr(doc: &Document, node: NodeId, attr: &str, default_val: u32) -> u32 {
    match doc.attr(node, attr) {
        None => default_val,
        Some(raw) => {
            let trimmed = raw.trim_start();
            let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                default_val
            } else {
                digits
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| v <= 0x7FFF_FFFF)
                    .unwrap_or(default_val)
            }
        }
    }
}

fn canvas_dims_from_dom(host: &Host, node: NodeId) -> (u32, u32) {
    let doc = host.doc.borrow();
    (
        parse_canvas_dim_attr(&doc, node, "width", 300),
        parse_canvas_dim_attr(&doc, node, "height", 150),
    )
}

fn log_canvas_warning(host: &Host, msg: String) {
    let mut log = host.console.borrow_mut();
    if log.len() < 10_000 {
        log.push(ConsoleMessage {
            level: "warning".into(),
            text: format!("anvil canvas: {msg}"),
        });
    }
}

fn ensure_canvas_synced(host: &Host, store: &mut DocCanvasStore, node: NodeId) {
    let (w, h) = canvas_dims_from_dom(host, node);
    if let Err(e) = store.ensure_canvas(node, w, h, false) {
        log_canvas_warning(host, e.message);
    }
}

fn f32_arg(args: &[Value], idx: usize) -> f32 {
    args.get(idx).and_then(|v| v.as_num()).unwrap_or(f64::NAN) as f32
}

fn f64_arg(args: &[Value], idx: usize) -> f64 {
    args.get(idx).and_then(|v| v.as_num()).unwrap_or(f64::NAN)
}

fn opt_f32_arg(args: &[Value], idx: usize) -> Option<f32> {
    match args.get(idx) {
        Some(Value::Num(n)) => Some(*n as f32),
        _ => None,
    }
}

fn fill_rule_arg(args: &[Value], idx: usize) -> FillRule {
    match args.get(idx).and_then(|v| v.as_str()) {
        Some("evenodd") => FillRule::EvenOdd,
        _ => FillRule::Winding,
    }
}

fn opt_u32_arg(args: &[Value], idx: usize) -> Option<u32> {
    match args.get(idx) {
        Some(Value::Num(n)) if n.is_finite() && *n >= 0.0 && *n <= u32::MAX as f64 => Some(*n as u32),
        _ => None,
    }
}

pub fn canvas_init(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_init")?
    };
    let (dw, dh) = canvas_dims_from_dom(host, node);
    let w = opt_u32_arg(args, 1).unwrap_or(dw);
    let h = opt_u32_arg(args, 2).unwrap_or(dh);
    with_doc_store(doc_key(host), |store| {
        if let Err(e) = store.ensure_canvas(node, w, h, false) {
            log_canvas_warning(host, e.message);
        }
    });
    Ok(Value::Bool(true))
}

pub fn canvas_reset(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_reset")?
    };
    let (dw, dh) = canvas_dims_from_dom(host, node);
    let w = opt_u32_arg(args, 1).unwrap_or(dw);
    let h = opt_u32_arg(args, 2).unwrap_or(dh);
    with_doc_store(doc_key(host), |store| {
        if let Err(e) = store.ensure_canvas(node, w, h, true) {
            log_canvas_warning(host, e.message);
        }
    });
    Ok(Value::Undefined)
}

pub fn canvas_path(host: &Host, args: &[Value]) -> Result<Value> {
    let op = arg_str(args, 0, "canvas_path")?;
    with_doc_store(doc_key(host), |store| -> Result<Value> {
        match op {
            "new" => {
                let p = match args.get(1) {
                    Some(Value::Str(d)) => CanvasPath::from_svg_d(d),
                    Some(Value::Num(n)) if n.is_finite() && *n > 0.0 => store
                        .paths
                        .get(&(*n as u32))
                        .cloned()
                        .unwrap_or_default(),
                    _ => CanvasPath::new(),
                };
                let id = store.insert_path(p);
                Ok(Value::Num(id as f64))
            }
            "addPath" => {
                let pid = arg_u32(args, 1, "canvas_path")?;
                let other_id = arg_u32(args, 2, "canvas_path")?;
                let ts = if args.len() >= 9 {
                    let (a, b, c, d, e, f) = (
                        f32_arg(args, 3),
                        f32_arg(args, 4),
                        f32_arg(args, 5),
                        f32_arg(args, 6),
                        f32_arg(args, 7),
                        f32_arg(args, 8),
                    );
                    if a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite() && e.is_finite() && f.is_finite() {
                        Some(SkTransform::from_row(a, b, c, d, e, f))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let Some(other) = store.paths.get(&other_id).cloned() else {
                    return Ok(Value::Undefined);
                };
                if let Some(dst) = store.paths.get_mut(&pid) {
                    dst.add_path(&other, ts);
                }
                Ok(Value::Undefined)
            }
            _ => {
                let pid = arg_u32(args, 1, "canvas_path")?;
                let Some(path) = store.paths.get_mut(&pid) else {
                    return Ok(Value::Undefined);
                };
                apply_path_op(path, op, &args[2..])?;
                Ok(Value::Undefined)
            }
        }
    })
}

fn apply_path_op(path: &mut CanvasPath, op: &str, a: &[Value]) -> Result<()> {
    let f = |i: usize| a.get(i).and_then(|v| v.as_num()).unwrap_or(f64::NAN);
    match op {
        "closePath" => path.close_path(),
        "moveTo" => path.move_to(f(0), f(1)),
        "lineTo" => path.line_to(f(0), f(1)),
        "quadraticCurveTo" => path.quadratic_curve_to(f(0), f(1), f(2), f(3)),
        "bezierCurveTo" => path.bezier_curve_to(f(0), f(1), f(2), f(3), f(4), f(5)),
        "rect" => path.rect(f(0), f(1), f(2), f(3)),
        "roundRect" => {
            // Args: x, y, w, h, ulx, uly, urx, ury, lrx, lry, llx, lly
            let radii = [
                (f(4), f(5)),
                (f(6), f(7)),
                (f(8), f(9)),
                (f(10), f(11)),
            ];
            path.round_rect(f(0), f(1), f(2), f(3), radii);
        }
        "arc" => {
            let ccw = matches!(a.get(5), Some(Value::Bool(true)));
            path.arc(f(0), f(1), f(2), f(3), f(4), ccw)
                .map_err(|m| Error::new(ErrorKind::Script, m))?;
        }
        "arcTo" => {
            path.arc_to(f(0), f(1), f(2), f(3), f(4))
                .map_err(|m| Error::new(ErrorKind::Script, m))?;
        }
        "ellipse" => {
            let ccw = matches!(a.get(7), Some(Value::Bool(true)));
            path.ellipse(f(0), f(1), f(2), f(3), f(4), f(5), f(6), ccw)
                .map_err(|m| Error::new(ErrorKind::Script, m))?;
        }
        _ => {}
    }
    Ok(())
}

pub fn canvas_cmd(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_cmd")?
    };
    let op = arg_str(args, 1, "canvas_cmd")?;
    let rest = &args[2..];

    // Text drawing may need lazy web fonts from the document before locking the store.
    if op == "fillText" || op == "strokeText" {
        ensure_canvas_web_fonts(host, node);
    }

    with_doc_store(doc_key(host), |store| -> Result<Value> {
        ensure_canvas_synced(host, store, node);

        // Handle gradient/pattern creation & mutation that do not borrow `canvases`.
        match op {
            "createLinearGradient" => {
                let (x0, y0, x1, y1) = (f32_arg(rest, 0), f32_arg(rest, 1), f32_arg(rest, 2), f32_arg(rest, 3));
                let id = store.insert_gradient(GradientDef {
                    kind: GradientKind::Linear { x0, y0, x1, y1 },
                    stops: Vec::new(),
                });
                return Ok(Value::Num(id as f64));
            }
            "createRadialGradient" => {
                let (x0, y0, r0, x1, y1, r1) = (
                    f32_arg(rest, 0),
                    f32_arg(rest, 1),
                    f32_arg(rest, 2),
                    f32_arg(rest, 3),
                    f32_arg(rest, 4),
                    f32_arg(rest, 5),
                );
                let id = store.insert_gradient(GradientDef {
                    kind: GradientKind::Radial { x0, y0, r0, x1, y1, r1 },
                    stops: Vec::new(),
                });
                return Ok(Value::Num(id as f64));
            }
            "createConicGradient" => {
                let (angle, x, y) = (f32_arg(rest, 0), f32_arg(rest, 1), f32_arg(rest, 2));
                let id = store.insert_gradient(GradientDef {
                    kind: GradientKind::Conic { start_angle: angle, x, y },
                    stops: Vec::new(),
                });
                return Ok(Value::Num(id as f64));
            }
            "gradientAddStop" => {
                let gid = arg_u32(rest, 0, "gradientAddStop")?;
                let offset = f32_arg(rest, 1);
                let color_str = arg_str(rest, 2, "gradientAddStop")?;
                if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
                    return Err(Error::new(
                        ErrorKind::Script,
                        "IndexSizeError: gradient color stop offset must be between 0 and 1",
                    ));
                }
                let Some(color) = parse_css_color(color_str) else {
                    return Err(Error::new(
                        ErrorKind::Script,
                        format!("SyntaxError: invalid color '{color_str}'"),
                    ));
                };
                if let Some(g) = store.gradients.get_mut(&gid) {
                    g.add_stop(offset, color);
                }
                return Ok(Value::Undefined);
            }
            "patternSetTransform" => {
                let pid = arg_u32(rest, 0, "patternSetTransform")?;
                let (a, b, c, d, e, f) = (
                    f32_arg(rest, 1),
                    f32_arg(rest, 2),
                    f32_arg(rest, 3),
                    f32_arg(rest, 4),
                    f32_arg(rest, 5),
                    f32_arg(rest, 6),
                );
                if a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite() && e.is_finite() && f.is_finite() {
                    if let Some(pat) = store.patterns.get_mut(&pid) {
                        pat.transform = SkTransform::from_row(a, b, c, d, e, f);
                    }
                }
                return Ok(Value::Undefined);
            }
            _ => {}
        }

        let fonts = store.fonts();
        let DocCanvasStore {
            canvases,
            gradients,
            patterns,
            paths,
            ..
        } = store;
        let Some(canvas) = canvases.get_mut(&node) else {
            return Ok(Value::Undefined);
        };

        match op {
            "save" => canvas.save(),
            "restore" => canvas.restore(),
            "reset" => canvas.reset_context(),
            "scale" => canvas.scale(f32_arg(rest, 0), f32_arg(rest, 1)),
            "rotate" => canvas.rotate(f32_arg(rest, 0)),
            "translate" => canvas.translate(f32_arg(rest, 0), f32_arg(rest, 1)),
            "transform" => canvas.transform(
                f32_arg(rest, 0),
                f32_arg(rest, 1),
                f32_arg(rest, 2),
                f32_arg(rest, 3),
                f32_arg(rest, 4),
                f32_arg(rest, 5),
            ),
            "setTransform" => canvas.set_transform(
                f32_arg(rest, 0),
                f32_arg(rest, 1),
                f32_arg(rest, 2),
                f32_arg(rest, 3),
                f32_arg(rest, 4),
                f32_arg(rest, 5),
            ),
            "resetTransform" => canvas.reset_transform(),
            "getTransform" => {
                let m = canvas.get_transform();
                return Ok(Value::List(m.into_iter().map(|v| Value::Num(v as f64)).collect()));
            }
            "setGlobalAlpha" => {
                let a = f32_arg(rest, 0);
                if a.is_finite() && (0.0..=1.0).contains(&a) {
                    canvas.state.global_alpha = a;
                }
            }
            "setComposite" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(c) = CompositeOp::parse(s) {
                        canvas.state.composite_op = c;
                        return Ok(Value::Bool(true));
                    }
                }
                return Ok(Value::Bool(false));
            }
            "setImageSmoothing" => {
                if let Some(Value::Bool(b)) = rest.first() {
                    canvas.state.image_smoothing_enabled = *b;
                }
            }
            "setImageSmoothingQuality" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    canvas.state.image_smoothing_quality = match s {
                        "high" => FilterQuality::Bicubic,
                        "medium" => FilterQuality::Bilinear,
                        "low" => FilterQuality::Bilinear,
                        _ => canvas.state.image_smoothing_quality,
                    };
                }
            }
            "setFillColor" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(c) = parse_css_color(s) {
                        canvas.state.fill_style = PaintStyle::Color(c);
                        return Ok(Value::Str(Canvas2d::serialize_color(c)));
                    }
                }
                return Ok(Value::Null);
            }
            "setStrokeColor" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(c) = parse_css_color(s) {
                        canvas.state.stroke_style = PaintStyle::Color(c);
                        return Ok(Value::Str(Canvas2d::serialize_color(c)));
                    }
                }
                return Ok(Value::Null);
            }
            "setFillGradient" => {
                if let Some(gid) = opt_u32_arg(rest, 0) {
                    canvas.state.fill_style = PaintStyle::Gradient(gid);
                }
            }
            "setStrokeGradient" => {
                if let Some(gid) = opt_u32_arg(rest, 0) {
                    canvas.state.stroke_style = PaintStyle::Gradient(gid);
                }
            }
            "setFillPattern" => {
                if let Some(pid) = opt_u32_arg(rest, 0) {
                    canvas.state.fill_style = PaintStyle::Pattern(pid);
                }
            }
            "setStrokePattern" => {
                if let Some(pid) = opt_u32_arg(rest, 0) {
                    canvas.state.stroke_style = PaintStyle::Pattern(pid);
                }
            }
            "setLineWidth" => {
                let w = f32_arg(rest, 0);
                if w.is_finite() && w > 0.0 {
                    canvas.state.line_width = w;
                }
            }
            "setLineCap" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    canvas.state.line_cap = match s {
                        "butt" => LineCap::Butt,
                        "round" => LineCap::Round,
                        "square" => LineCap::Square,
                        _ => return Ok(Value::Bool(false)),
                    };
                    return Ok(Value::Bool(true));
                }
                return Ok(Value::Bool(false));
            }
            "setLineJoin" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    canvas.state.line_join = match s {
                        "miter" => LineJoin::Miter,
                        "round" => LineJoin::Round,
                        "bevel" => LineJoin::Bevel,
                        _ => return Ok(Value::Bool(false)),
                    };
                    return Ok(Value::Bool(true));
                }
                return Ok(Value::Bool(false));
            }
            "setMiterLimit" => {
                let m = f32_arg(rest, 0);
                if m.is_finite() && m > 0.0 {
                    canvas.state.miter_limit = m;
                }
            }
            "setLineDash" => {
                if let Some(Value::List(items)) = rest.first() {
                    let mut out = Vec::with_capacity(items.len().min(256));
                    let mut valid = true;
                    for it in items.iter().take(256) {
                        match it.as_num() {
                            Some(n) if n.is_finite() && n >= 0.0 => out.push(n as f32),
                            _ => {
                                valid = false;
                                break;
                            }
                        }
                    }
                    if valid {
                        if out.len() % 2 == 1 {
                            let dup = out.clone();
                            out.extend(dup);
                        }
                        canvas.state.line_dash = out;
                    }
                }
            }
            "setLineDashOffset" => {
                let o = f32_arg(rest, 0);
                if o.is_finite() {
                    canvas.state.line_dash_offset = o;
                }
            }
            "setShadowBlur" => {
                let b = f32_arg(rest, 0);
                if b.is_finite() && b >= 0.0 {
                    canvas.state.shadow_blur = b;
                }
            }
            "setShadowOffsetX" => {
                let x = f32_arg(rest, 0);
                if x.is_finite() {
                    canvas.state.shadow_offset_x = x;
                }
            }
            "setShadowOffsetY" => {
                let y = f32_arg(rest, 0);
                if y.is_finite() {
                    canvas.state.shadow_offset_y = y;
                }
            }
            "setShadowColor" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(c) = parse_css_color(s) {
                        canvas.state.shadow_color = c;
                        return Ok(Value::Str(Canvas2d::serialize_color(c)));
                    }
                }
                return Ok(Value::Null);
            }
            "setFont" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if canvas.set_font(s) {
                        return Ok(Value::Str(canvas.state.font_raw.clone()));
                    }
                }
                return Ok(Value::Null);
            }
            "setTextAlign" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(a) = TextAlign::parse(s) {
                        canvas.state.text_align = a;
                        return Ok(Value::Bool(true));
                    }
                }
                return Ok(Value::Bool(false));
            }
            "setTextBaseline" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(b) = TextBaseline::parse(s) {
                        canvas.state.text_baseline = b;
                        return Ok(Value::Bool(true));
                    }
                }
                return Ok(Value::Bool(false));
            }
            "setDirection" => {
                if let Some(s) = rest.first().and_then(|v| v.as_str()) {
                    if let Some(d) = TextDirection::parse(s) {
                        canvas.state.direction = d;
                        return Ok(Value::Bool(true));
                    }
                }
                return Ok(Value::Bool(false));
            }
            "clearRect" => {
                canvas.clear_rect(f32_arg(rest, 0), f32_arg(rest, 1), f32_arg(rest, 2), f32_arg(rest, 3));
            }
            "fillRect" => {
                canvas.fill_rect(
                    f32_arg(rest, 0),
                    f32_arg(rest, 1),
                    f32_arg(rest, 2),
                    f32_arg(rest, 3),
                    gradients,
                    patterns,
                );
            }
            "strokeRect" => {
                canvas.stroke_rect(
                    f32_arg(rest, 0),
                    f32_arg(rest, 1),
                    f32_arg(rest, 2),
                    f32_arg(rest, 3),
                    gradients,
                    patterns,
                );
            }
            "beginPath" => canvas.path.clear(),
            "closePath" | "moveTo" | "lineTo" | "quadraticCurveTo" | "bezierCurveTo" | "rect"
            | "roundRect" | "arc" | "arcTo" | "ellipse" => {
                apply_path_op(&mut canvas.path, op, rest)?;
            }
            "fill" => {
                let path_id = opt_u32_arg(rest, 0);
                let rule = fill_rule_arg(rest, 1);
                let custom = path_id.and_then(|id| paths.get(&id));
                canvas.fill(custom, rule, gradients, patterns);
            }
            "stroke" => {
                let path_id = opt_u32_arg(rest, 0);
                let custom = path_id.and_then(|id| paths.get(&id));
                canvas.stroke(custom, gradients, patterns);
            }
            "clip" => {
                let path_id = opt_u32_arg(rest, 0);
                let rule = fill_rule_arg(rest, 1);
                let custom = path_id.and_then(|id| paths.get(&id));
                canvas.clip(custom, rule);
            }
            "isPointInPath" => {
                let path_id = opt_u32_arg(rest, 0);
                let x = f32_arg(rest, 1);
                let y = f32_arg(rest, 2);
                let rule = fill_rule_arg(rest, 3);
                let custom = path_id.and_then(|id| paths.get(&id));
                return Ok(Value::Bool(canvas.is_point_in_path(custom, x, y, rule)));
            }
            "isPointInStroke" => {
                let path_id = opt_u32_arg(rest, 0);
                let x = f32_arg(rest, 1);
                let y = f32_arg(rest, 2);
                let custom = path_id.and_then(|id| paths.get(&id));
                return Ok(Value::Bool(canvas.is_point_in_stroke(custom, x, y)));
            }
            "fillText" => {
                let text = rest.first().and_then(|v| v.as_str()).unwrap_or("");
                let x = f32_arg(rest, 1);
                let y = f32_arg(rest, 2);
                let mw = opt_f32_arg(rest, 3);
                canvas.fill_text(&fonts, text, x, y, mw, gradients, patterns);
            }
            "strokeText" => {
                let text = rest.first().and_then(|v| v.as_str()).unwrap_or("");
                let x = f32_arg(rest, 1);
                let y = f32_arg(rest, 2);
                let mw = opt_f32_arg(rest, 3);
                canvas.stroke_text(&fonts, text, x, y, mw, gradients, patterns);
            }
            "getState" => {
                let mut m = BTreeMap::new();
                m.insert("globalAlpha".into(), Value::Num(canvas.state.global_alpha as f64));
                m.insert(
                    "globalCompositeOperation".into(),
                    Value::Str(canvas.state.composite_op.as_str().into()),
                );
                m.insert("lineWidth".into(), Value::Num(canvas.state.line_width as f64));
                m.insert(
                    "lineCap".into(),
                    Value::Str(
                        match canvas.state.line_cap {
                            LineCap::Butt => "butt",
                            LineCap::Round => "round",
                            LineCap::Square => "square",
                        }
                        .into(),
                    ),
                );
                m.insert(
                    "lineJoin".into(),
                    Value::Str(
                        match canvas.state.line_join {
                            LineJoin::Miter | LineJoin::MiterClip => "miter",
                            LineJoin::Round => "round",
                            LineJoin::Bevel => "bevel",
                        }
                        .into(),
                    ),
                );
                m.insert("miterLimit".into(), Value::Num(canvas.state.miter_limit as f64));
                m.insert("lineDashOffset".into(), Value::Num(canvas.state.line_dash_offset as f64));
                m.insert(
                    "lineDash".into(),
                    Value::List(
                        canvas
                            .state
                            .line_dash
                            .iter()
                            .map(|&v| Value::Num(v as f64))
                            .collect(),
                    ),
                );
                m.insert("shadowBlur".into(), Value::Num(canvas.state.shadow_blur as f64));
                m.insert("shadowOffsetX".into(), Value::Num(canvas.state.shadow_offset_x as f64));
                m.insert("shadowOffsetY".into(), Value::Num(canvas.state.shadow_offset_y as f64));
                m.insert(
                    "shadowColor".into(),
                    Value::Str(Canvas2d::serialize_color(canvas.state.shadow_color)),
                );
                m.insert("font".into(), Value::Str(canvas.state.font_raw.clone()));
                m.insert("textAlign".into(), Value::Str(canvas.state.text_align.as_str().into()));
                m.insert("textBaseline".into(), Value::Str(canvas.state.text_baseline.as_str().into()));
                m.insert("direction".into(), Value::Str(canvas.state.direction.as_str().into()));
                m.insert(
                    "imageSmoothingEnabled".into(),
                    Value::Bool(canvas.state.image_smoothing_enabled),
                );
                return Ok(Value::Map(m));
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("canvas_cmd: unknown op '{op}'"),
                ));
            }
        }
        Ok(Value::Undefined)
    })
}

pub fn canvas_measure_text(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_measure_text")?
    };
    let text = arg_str(args, 1, "canvas_measure_text")?;
    ensure_canvas_web_fonts(host, node);

    with_doc_store(doc_key(host), |store| {
        ensure_canvas_synced(host, store, node);
        let fonts = store.fonts();
        let metrics = store
            .canvases
            .get(&node)
            .map(|c| c.measure_text(&fonts, text))
            .unwrap_or_default();
        let mut m = BTreeMap::new();
        m.insert("width".into(), Value::Num(metrics.width));
        m.insert("actualBoundingBoxLeft".into(), Value::Num(metrics.actual_bounding_box_left));
        m.insert("actualBoundingBoxRight".into(), Value::Num(metrics.actual_bounding_box_right));
        m.insert("fontBoundingBoxAscent".into(), Value::Num(metrics.font_bounding_box_ascent));
        m.insert("fontBoundingBoxDescent".into(), Value::Num(metrics.font_bounding_box_descent));
        m.insert("actualBoundingBoxAscent".into(), Value::Num(metrics.actual_bounding_box_ascent));
        m.insert("actualBoundingBoxDescent".into(), Value::Num(metrics.actual_bounding_box_descent));
        m.insert("emHeightAscent".into(), Value::Num(metrics.em_height_ascent));
        m.insert("emHeightDescent".into(), Value::Num(metrics.em_height_descent));
        m.insert("hangingBaseline".into(), Value::Num(metrics.hanging_baseline));
        m.insert("alphabeticBaseline".into(), Value::Num(metrics.alphabetic_baseline));
        m.insert("ideographicBaseline".into(), Value::Num(metrics.ideographic_baseline));
        Ok(Value::Map(m))
    })
}

pub fn canvas_get_image_data(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_get_image_data")?
    };
    let sx = f64_arg(args, 1).trunc() as i32;
    let sy = f64_arg(args, 2).trunc() as i32;
    let sw = f64_arg(args, 3).trunc() as i32;
    let sh = f64_arg(args, 4).trunc() as i32;
    with_doc_store(doc_key(host), |store| {
        ensure_canvas_synced(host, store, node);
        let Some(canvas) = store.canvases.get(&node) else {
            return Err(Error::new(ErrorKind::Other, "canvas not initialized"));
        };
        let (w, h, bytes) = canvas.get_image_data(sx, sy, sw, sh)?;
        let mut m = BTreeMap::new();
        m.insert("width".into(), Value::Num(w as f64));
        m.insert("height".into(), Value::Num(h as f64));
        m.insert("data".into(), Value::Bytes(Arc::new(bytes)));
        Ok(Value::Map(m))
    })
}

pub fn canvas_put_image_data(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_put_image_data")?
    };
    let bytes = arg_bytes(args, 1, "canvas_put_image_data")?;
    let img_w = arg_u32(args, 2, "canvas_put_image_data")?;
    let img_h = arg_u32(args, 3, "canvas_put_image_data")?;
    let dx = f64_arg(args, 4).trunc() as i32;
    let dy = f64_arg(args, 5).trunc() as i32;
    let dirty_x = args.get(6).and_then(|v| v.as_num()).map(|n| n.trunc() as i32).unwrap_or(0);
    let dirty_y = args.get(7).and_then(|v| v.as_num()).map(|n| n.trunc() as i32).unwrap_or(0);
    let dirty_w = args.get(8).and_then(|v| v.as_num()).map(|n| n.trunc() as i32).unwrap_or(img_w as i32);
    let dirty_h = args.get(9).and_then(|v| v.as_num()).map(|n| n.trunc() as i32).unwrap_or(img_h as i32);

    with_doc_store(doc_key(host), |store| {
        ensure_canvas_synced(host, store, node);
        if let Some(canvas) = store.canvases.get_mut(&node) {
            canvas.put_image_data(&bytes, img_w, img_h, dx, dy, dirty_x, dirty_y, dirty_w, dirty_h);
        }
    });
    Ok(Value::Undefined)
}

pub fn canvas_encode(host: &Host, args: &[Value]) -> Result<Value> {
    let node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_encode")?
    };
    let mime = arg_opt_str(args, 1, "canvas_encode")?.unwrap_or("image/png");
    let quality = opt_f32_arg(args, 2);

    with_doc_store(doc_key(host), |store| {
        ensure_canvas_synced(host, store, node);
        let Some(canvas) = store.canvases.get(&node) else {
            return Ok(Value::Null);
        };
        let (actual_mime, bytes) = canvas.encode(mime, quality)?;
        let mut m = BTreeMap::new();
        m.insert("mime".into(), Value::Str(actual_mime.into()));
        m.insert("bytes".into(), Value::Bytes(Arc::new(bytes)));
        Ok(Value::Map(m))
    })
}

pub fn canvas_draw_image(host: &Host, args: &[Value]) -> Result<Value> {
    // Args: dst_node, src_kind ("canvas"|"img"), src_node, has_src_rect, sx, sy, sw, sh, dx, dy, dw, dh, opt_blob_bytes
    let dst_node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_draw_image")?
    };
    let src_kind = arg_str(args, 1, "canvas_draw_image")?;
    let src_node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 2, "canvas_draw_image")?
    };
    let has_src_rect = arg_bool(args, 3, "canvas_draw_image")?;
    let sx = f32_arg(args, 4);
    let sy = f32_arg(args, 5);
    let sw = f32_arg(args, 6);
    let sh = f32_arg(args, 7);
    let dx = f32_arg(args, 8);
    let dy = f32_arg(args, 9);
    let has_dest_size = !matches!(args.get(10), None | Some(Value::Null) | Some(Value::Undefined));
    let dw = f32_arg(args, 10);
    let dh = f32_arg(args, 11);
    let blob_bytes = match args.get(12) {
        Some(Value::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    };

    let source = resolve_source_image(host, src_kind, src_node, blob_bytes)?;
    let Some(img) = source else {
        return Ok(Value::Undefined);
    };
    let iw = img.pixmap.width() as f32;
    let ih = img.pixmap.height() as f32;
    let (rsx, rsy, rsw, rsh) = if has_src_rect {
        (sx, sy, sw, sh)
    } else {
        (0.0, 0.0, iw, ih)
    };
    let (rdw, rdh) = if has_dest_size { (dw, dh) } else { (iw, ih) };

    with_doc_store(doc_key(host), |store| {
        ensure_canvas_synced(host, store, dst_node);
        if let Some(dst) = store.canvases.get_mut(&dst_node) {
            dst.draw_image_pixmap(&img.pixmap, rsx, rsy, rsw, rsh, dx, dy, rdw, rdh, img.tainted);
        }
    });
    Ok(Value::Undefined)
}

pub fn canvas_create_pattern(host: &Host, args: &[Value]) -> Result<Value> {
    // Args: dst_node, src_kind ("canvas"|"img"), src_node, repetition, opt_blob_bytes
    let _dst_node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "canvas_create_pattern")?
    };
    let src_kind = arg_str(args, 1, "canvas_create_pattern")?;
    let src_node = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 2, "canvas_create_pattern")?
    };
    let rep_str = arg_str(args, 3, "canvas_create_pattern")?;
    let Some(repeat) = RepeatMode::parse(rep_str) else {
        return Err(Error::new(
            ErrorKind::Script,
            format!("SyntaxError: invalid pattern repetition '{rep_str}'"),
        ));
    };
    let blob_bytes = match args.get(4) {
        Some(Value::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    };

    let source = resolve_source_image(host, src_kind, src_node, blob_bytes)?;
    let Some(img) = source else {
        return Ok(Value::Null);
    };

    let pid = with_doc_store(doc_key(host), |store| {
        store.insert_pattern(PatternDef {
            pixmap: img.pixmap,
            repeat,
            transform: SkTransform::identity(),
            tainted: img.tainted,
        })
    });
    Ok(Value::Num(pid as f64))
}

fn resolve_source_image(
    host: &Host,
    src_kind: &str,
    src_node: NodeId,
    blob_bytes: Option<&[u8]>,
) -> Result<Option<CachedCanvasImage>> {
    if src_kind == "canvas" {
        return Ok(with_doc_store(doc_key(host), |store| {
            ensure_canvas_synced(host, store, src_node);
            let c = store.canvases.get_mut(&src_node)?;
            let tainted = !c.origin_clean;
            let pm = c.snapshot_pixmap()?;
            Some(CachedCanvasImage { pixmap: pm, tainted })
        }));
    }

    // Source is an `<img>` element.
    let (raw_src, crossorigin, base_url) = {
        let doc = host.doc.borrow();
        let src = doc.attr(src_node, "src").unwrap_or("").trim().to_string();
        let co = doc.attr(src_node, "crossorigin").map(str::to_string);
        let page_url = host.url.borrow().clone();
        let base = doc
            .first_base_href(Document::ROOT)
            .and_then(|b| Url::parse(&page_url).ok()?.join(b).ok())
            .map(String::from)
            .unwrap_or(page_url);
        (src, co, base)
    };
    if raw_src.is_empty() {
        return Ok(None);
    }

    // Blob URL supplied from JS blob registry (same-document -> never tainted).
    if raw_src.starts_with("blob:") {
        let Some(bytes) = blob_bytes else {
            return Ok(None);
        };
        let Ok(bmp) = decode_image_bytes(bytes, None) else {
            return Ok(None);
        };
        return Ok(with_doc_store(doc_key(host), |store| {
            store.cache_image(raw_src.clone(), &bmp, false)
        }));
    }

    // Data URL (same-origin -> never tainted).
    if raw_src.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        if let Some(cached) = with_doc_store(doc_key(host), |s| s.image_cache.get(&raw_src).cloned()) {
            return Ok(Some(cached));
        }
        let Some((ct, bytes)) = decode_data_url(&raw_src) else {
            return Ok(None);
        };
        let Ok(bmp) = decode_image_bytes(&bytes, ct.as_deref()) else {
            return Ok(None);
        };
        return Ok(with_doc_store(doc_key(host), |store| {
            store.cache_image(raw_src.clone(), &bmp, false)
        }));
    }

    let resolved_url = match Url::parse(&base_url).and_then(|b| b.join(&raw_src)) {
        Ok(u) => u,
        Err(_) => match Url::parse(&raw_src) {
            Ok(u) => u,
            Err(_) => return Ok(None),
        },
    };
    let url_str = resolved_url.to_string();
    let cors_mode = crossorigin.as_deref().map(|v| {
        if v.eq_ignore_ascii_case("use-credentials") {
            CredentialsMode::Include
        } else {
            CredentialsMode::SameOrigin
        }
    });
    let cache_key = format!(
        "{url_str}\0{}",
        match cors_mode {
            None => "nocors",
            Some(CredentialsMode::SameOrigin) => "anon",
            Some(CredentialsMode::Include) => "cred",
            Some(CredentialsMode::Omit) => "omit",
        }
    );
    if let Some(cached) = with_doc_store(doc_key(host), |s| s.image_cache.get(&cache_key).cloned()) {
        return Ok(Some(cached));
    }

    let page_url_str = host.url.borrow().clone();
    let page_origin = Url::parse(&page_url_str)
        .map(|u| u.origin())
        .unwrap_or_else(|_| Origin::new_opaque());
    let origin_str = match &page_origin {
        Origin::Tuple(..) => page_origin.ascii_serialization(),
        Origin::Opaque(_) => "null".to_string(),
    };
    let initial_same = is_same_origin(&page_origin, &resolved_url.origin());

    let mut req = Request::get(url_str.clone(), ResourceKind::Image);
    if cors_mode.is_some() && !initial_same {
        req.headers.push(("Origin".into(), origin_str.clone()));
    }
    let Ok(resp) = host.fetcher.fetch_blocking(req) else {
        return Ok(None);
    };
    if !(200..300).contains(&resp.status) {
        return Ok(None);
    }

    let final_same = if !initial_same {
        false
    } else if resp.url.is_empty() {
        true
    } else {
        Url::parse(&resp.url)
            .map(|u| is_same_origin(&page_origin, &u.origin()))
            .unwrap_or(false)
    };

    let tainted = if final_same {
        false
    } else if let Some(creds) = cors_mode {
        // Explicit `crossorigin` attribute: image must pass CORS or fail to draw.
        if check_cors_origin_headers(&resp, &origin_str, creds).is_err() {
            return Ok(None);
        }
        false
    } else {
        // Cross-origin image without `crossorigin`: draws, and taints the canvas!
        true
    };

    let Ok(bmp) = decode_image_bytes(&resp.body, resp.header("content-type")) else {
        return Ok(None);
    };
    Ok(with_doc_store(doc_key(host), |store| {
        store.cache_image(cache_key, &bmp, tainted)
    }))
}

fn decode_data_url(raw: &str) -> Option<(Option<String>, Vec<u8>)> {
    let rest = raw.get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    let mut is_base64 = false;
    let mut mime: Option<String> = None;
    for (idx, part) in meta.split(';').enumerate() {
        let p = part.trim();
        if idx == 0 && !p.is_empty() && !p.eq_ignore_ascii_case("base64") {
            mime = Some(p.to_string());
        } else if p.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        }
    }
    let bytes = if is_base64 {
        let decoded = percent_decode(payload);
        let decoded_str = String::from_utf8_lossy(&decoded);
        let latin1 = encoding::atob(&decoded_str).ok()?;
        latin1.chars().map(|c| c as u8).collect()
    } else {
        percent_decode(payload)
    };
    Some((mime, bytes))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_generic_family(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "serif"
            | "sans-serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
            | "emoji"
            | "math"
            | "-apple-system"
            | "blinkmacsystemfont"
    )
}

/// If the canvas font requests a non-system family declared in the page's `@font-face` rules,
/// lazily fetches and registers that web font for the document's canvas font catalog.
fn ensure_canvas_web_fonts(host: &Host, node: NodeId) {
    let missing_families: Vec<String> = with_doc_store(doc_key(host), |store| {
        let Some(c) = store.canvases.get(&node) else {
            return Vec::new();
        };
        let sys = shared_system_fonts();
        let mut out = Vec::new();
        for fam in &c.state.font_spec.families {
            let norm = fam.trim().to_ascii_lowercase();
            if norm.is_empty() || is_generic_family(&norm) || sys.has_exact_family(&norm) {
                continue;
            }
            let check_key = format!("fam:{norm}");
            if store.loaded_font_urls.contains(&check_key) {
                continue;
            }
            store.loaded_font_urls.insert(check_key);
            out.push(norm);
        }
        out
    });

    if missing_families.is_empty() {
        return;
    }

    // Collect `@font-face` rules from inline `<style>` tags and `<link rel="stylesheet">`.
    let (style_texts, sheet_urls, base_url) = {
        let doc = host.doc.borrow();
        let page_url = host.url.borrow().clone();
        let base = doc
            .first_base_href(Document::ROOT)
            .and_then(|b| Url::parse(&page_url).ok()?.join(b).ok())
            .map(String::from)
            .unwrap_or(page_url);
        let base_parsed = Url::parse(&base).ok();
        let mut texts = Vec::new();
        let mut urls = Vec::new();
        for n in doc.walk(Document::ROOT) {
            let tag = doc.tag(n);
            if tag == "style" {
                texts.push((doc.text_content(n), base.clone()));
            } else if tag == "link" {
                let rel = doc.attr(n, "rel").unwrap_or("");
                if rel.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("stylesheet")) {
                    if let Some(href) = doc.attr(n, "href").map(str::trim).filter(|s| !s.is_empty()) {
                        let resolved = base_parsed
                            .as_ref()
                            .and_then(|b| b.join(href).ok())
                            .or_else(|| Url::parse(href).ok());
                        if let Some(u) = resolved {
                            urls.push(u.to_string());
                        }
                    }
                }
            }
        }
        (texts, urls, base)
    };

    let mut all_sheets = style_texts;
    for css_url in sheet_urls {
        let sheet_key = format!("css:{css_url}");
        let already = with_doc_store(doc_key(host), |store| {
            !store.loaded_font_urls.insert(sheet_key)
        });
        if already {
            continue;
        }
        if let Ok(resp) = host.fetcher.fetch_blocking(Request::get(css_url.clone(), ResourceKind::Stylesheet)) {
            if (200..300).contains(&resp.status) {
                let text = String::from_utf8_lossy(&resp.body).into_owned();
                let sheet_base = if resp.url.is_empty() { css_url } else { resp.url };
                all_sheets.push((text, sheet_base));
            }
        }
    }

    if all_sheets.is_empty() {
        let _ = base_url;
        return;
    }

    let mut engine = anvil_css::StyleEngine::new();
    for (css, sheet_base) in &all_sheets {
        engine.add_sheet(css, sheet_base, None);
    }
    let faces = engine.font_faces();
    let matching: Vec<(String, String, u16, bool)> = faces
        .into_iter()
        .filter(|(fam, _, _, _)| {
            let norm = fam.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
            missing_families.iter().any(|m| m == &norm)
        })
        .collect();

    if matching.is_empty() {
        return;
    }

    let mut loaded_blobs = Vec::new();
    for (fam, url, weight, italic) in matching {
        let bytes = if url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            decode_data_url(&url).map(|(_, b)| b)
        } else {
            host.fetcher
                .fetch_blocking(Request::get(url.clone(), ResourceKind::Font))
                .ok()
                .filter(|r| (200..300).contains(&r.status))
                .map(|r| r.body)
        };
        if let Some(data) = bytes {
            loaded_blobs.push((fam, weight, italic, data));
        }
    }

    if loaded_blobs.is_empty() {
        return;
    }

    with_doc_store(doc_key(host), |store| {
        for (fam, weight, italic, data) in loaded_blobs {
            store.add_web_font(&fam, weight, italic, data);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use anvil_js::RuntimeConfig;

    struct TestFetcher {
        handler: Box<dyn Fn(&Request) -> Result<Response> + Send + Sync>,
    }

    impl Fetcher for TestFetcher {
        fn fetch(&self, req: Request, done: FetchCallback) {
            done((self.handler)(&req));
        }
    }

    fn make_solid_png(r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
        let mut c = Canvas2d::new(4, 4, true);
        let grads = std::collections::HashMap::new();
        let pats = std::collections::HashMap::new();
        c.state.fill_style = PaintStyle::Color(Color { r, g, b, a });
        c.fill_rect(0.0, 0.0, 4.0, 4.0, &grads, &pats);
        c.encode("image/png", None).unwrap().1
    }

    fn make_env(
        page_url: &str,
        handler: impl Fn(&Request) -> Result<Response> + Send + Sync + 'static,
    ) -> (Runtime, Rc<Host>) {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        doc.append(Document::ROOT, html);
        let head = doc.create_element("head");
        doc.append(html, head);
        let body = doc.create_element("body");
        doc.append(html, body);
        let fetcher: Arc<dyn Fetcher> = Arc::new(TestFetcher {
            handler: Box::new(handler),
        });
        let host = Host::new(doc, page_url, Viewport::default(), fetcher);
        let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
        crate::install(&mut rt, Rc::clone(&host)).unwrap();
        (rt, host)
    }

    #[test]
    fn js_canvas_2d_full_pipeline_and_webgl_null() {
        let (mut rt, _host) = make_env("https://app.example/index.html", |_| {
            Ok(Response { status: 404, ..Default::default() })
        });
        let out = rt
            .eval(
                r#"
                (() => {
                  const c = document.createElement('canvas');
                  c.width = 120;
                  c.height = 80;
                  document.body.appendChild(c);
                  if (c.getContext('webgl') !== null) throw new Error('webgl must be null');
                  if (c.getContext('webgl2') !== null) throw new Error('webgl2 must be null');

                  const ctx = c.getContext('2d');
                  if (!(ctx instanceof CanvasRenderingContext2D)) throw new Error('missing 2d ctx');
                  if (c.getContext('2d') !== ctx) throw new Error('context not singleton');

                  // Gradient fill + transform + Path2D + clip + shadow + text + measureText
                  const lg = ctx.createLinearGradient(0, 0, 100, 0);
                  lg.addColorStop(0, '#ff0000');
                  lg.addColorStop(1, '#0000ff');
                  ctx.fillStyle = lg;
                  ctx.fillRect(0, 0, 100, 40);

                  ctx.save();
                  ctx.translate(10, 45);
                  ctx.fillStyle = '#00ff00';
                  const p = new Path2D();
                  p.roundRect(0, 0, 30, 20, 4);
                  ctx.fill(p);
                  const hit = ctx.isPointInPath(p, 25, 55);
                  ctx.restore();

                  ctx.font = 'bold 16px sans-serif';
                  const tm = ctx.measureText('Anvil');
                  ctx.fillStyle = '#ffffff';
                  ctx.fillText('Anvil', 50, 65);

                  const left = ctx.getImageData(2, 10, 1, 1).data;
                  const right = ctx.getImageData(98, 10, 1, 1).data;
                  const green = ctx.getImageData(25, 55, 1, 1).data;
                  const pngUrl = c.toDataURL('image/png');
                  const jpgUrl = c.toDataURL('image/jpeg', 0.8);

                  let blobInfo = null;
                  c.toBlob((b) => { blobInfo = b ? { size: b.size, type: b.type } : null; }, 'image/png');

                  // Resize resets backing store & JS state
                  const c2 = document.createElement('canvas');
                  c2.width = 20; c2.height = 20;
                  const ctx2 = c2.getContext('2d');
                  ctx2.fillStyle = '#ff0000';
                  ctx2.fillRect(0, 0, 20, 20);
                  c2.width = c2.width;
                  const afterReset = ctx2.getImageData(10, 10, 1, 1).data;

                  return {
                    hit,
                    tmWidth: tm.width,
                    leftR: left[0],
                    rightB: right[2],
                    greenG: green[1],
                    pngOk: pngUrl.startsWith('data:image/png;base64,') && pngUrl.length > 60,
                    jpgOk: jpgUrl.startsWith('data:image/jpeg;base64,') && jpgUrl.length > 60,
                    afterResetAlpha: afterReset[3],
                    afterResetFill: ctx2.fillStyle,
                  };
                })()
                "#,
                "test:canvas",
            )
            .unwrap();
        let Value::Map(m) = out else { panic!("expected map, got {out:?}") };
        assert_eq!(m.get("hit"), Some(&Value::Bool(true)));
        assert!(m.get("tmWidth").and_then(|v| v.as_num()).unwrap_or(0.0) > 20.0);
        assert!(m.get("leftR").and_then(|v| v.as_num()).unwrap_or(0.0) > 220.0);
        assert!(m.get("rightB").and_then(|v| v.as_num()).unwrap_or(0.0) > 220.0);
        assert_eq!(m.get("greenG"), Some(&Value::Num(255.0)));
        assert_eq!(m.get("pngOk"), Some(&Value::Bool(true)));
        assert_eq!(m.get("jpgOk"), Some(&Value::Bool(true)));
        assert_eq!(m.get("afterResetAlpha"), Some(&Value::Num(0.0)));
        assert_eq!(m.get("afterResetFill"), Some(&Value::Str("#000000".into())));
    }

    #[test]
    fn js_canvas_cross_origin_taint_and_cors() {
        let red_png = make_solid_png(220, 20, 20, 255);
        let green_png = make_solid_png(20, 200, 40, 255);
        let blue_png = make_solid_png(20, 40, 220, 255);

        let (mut rt, _host) = make_env("https://app.example/page.html", move |req| {
            if req.url == "https://app.example/same.png" {
                return Ok(Response {
                    url: req.url.clone(),
                    status: 200,
                    headers: vec![("content-type".into(), "image/png".into())],
                    body: green_png.clone(),
                });
            }
            if req.url == "https://cdn.other/no-cors.png" {
                return Ok(Response {
                    url: req.url.clone(),
                    status: 200,
                    headers: vec![("content-type".into(), "image/png".into())],
                    body: red_png.clone(),
                });
            }
            if req.url == "https://cdn.other/with-cors.png" {
                return Ok(Response {
                    url: req.url.clone(),
                    status: 200,
                    headers: vec![
                        ("content-type".into(), "image/png".into()),
                        ("access-control-allow-origin".into(), "*".into()),
                    ],
                    body: blue_png.clone(),
                });
            }
            Ok(Response { status: 404, ..Default::default() })
        });

        let out = rt
            .eval(
                r#"
                (() => {
                  function errName(fn) {
                    try { fn(); return 'OK'; } catch (e) { return e && e.name ? e.name : String(e); }
                  }

                  // 1. Same-origin image stays clean
                  const cSame = document.createElement('canvas');
                  cSame.width = 10; cSame.height = 10;
                  const imgSame = document.createElement('img');
                  imgSame.setAttribute('src', '/same.png');
                  const ctxSame = cSame.getContext('2d');
                  ctxSame.drawImage(imgSame, 0, 0);
                  const sameG = ctxSame.getImageData(1, 1, 1, 1).data[1];

                  // 2. Cross-origin image WITH crossorigin + ACAO:* stays clean
                  const cCors = document.createElement('canvas');
                  cCors.width = 10; cCors.height = 10;
                  const imgCors = document.createElement('img');
                  imgCors.setAttribute('crossorigin', 'anonymous');
                  imgCors.setAttribute('src', 'https://cdn.other/with-cors.png');
                  const ctxCors = cCors.getContext('2d');
                  ctxCors.drawImage(imgCors, 0, 0);
                  const corsB = ctxCors.getImageData(1, 1, 1, 1).data[2];

                  // 3. Cross-origin image WITHOUT crossorigin taints canvas + blocks all reads
                  const cTaint = document.createElement('canvas');
                  cTaint.width = 10; cTaint.height = 10;
                  const imgTaint = document.createElement('img');
                  imgTaint.setAttribute('src', 'https://cdn.other/no-cors.png');
                  const ctxTaint = cTaint.getContext('2d');
                  ctxTaint.drawImage(imgTaint, 0, 0);
                  const getErr = errName(() => ctxTaint.getImageData(0, 0, 1, 1));
                  const urlErr = errName(() => cTaint.toDataURL());
                  const blobErr = errName(() => cTaint.toBlob(() => {}));

                  // 4. Taint propagates when drawing tainted canvas onto a clean canvas
                  const cProp = document.createElement('canvas');
                  cProp.width = 10; cProp.height = 10;
                  const ctxProp = cProp.getContext('2d');
                  ctxProp.drawImage(cTaint, 0, 0);
                  const propErr = errName(() => ctxProp.getImageData(0, 0, 1, 1));

                  // 5. Cross-origin image WITH crossorigin but NO ACAO refuses to draw
                  const cBlocked = document.createElement('canvas');
                  cBlocked.width = 10; cBlocked.height = 10;
                  const imgBlocked = document.createElement('img');
                  imgBlocked.setAttribute('crossorigin', 'anonymous');
                  imgBlocked.setAttribute('src', 'https://cdn.other/no-cors.png');
                  const ctxBlocked = cBlocked.getContext('2d');
                  ctxBlocked.drawImage(imgBlocked, 0, 0);
                  const blockedA = ctxBlocked.getImageData(1, 1, 1, 1).data[3];

                  // 6. Oversized canvas fails gracefully without crashing
                  const cHuge = document.createElement('canvas');
                  cHuge.width = 50000; cHuge.height = 50000;
                  const ctxHuge = cHuge.getContext('2d');
                  ctxHuge.fillRect(0, 0, 10, 10);

                  return { sameG, corsB, getErr, urlErr, blobErr, propErr, blockedA, hugeAlive: true };
                })()
                "#,
                "test:taint",
            )
            .unwrap();
        let Value::Map(m) = out else { panic!("expected map, got {out:?}") };
        assert_eq!(m.get("sameG"), Some(&Value::Num(200.0)));
        assert_eq!(m.get("corsB"), Some(&Value::Num(220.0)));
        assert_eq!(m.get("getErr"), Some(&Value::Str("SecurityError".into())));
        assert_eq!(m.get("urlErr"), Some(&Value::Str("SecurityError".into())));
        assert_eq!(m.get("blobErr"), Some(&Value::Str("SecurityError".into())));
        assert_eq!(m.get("propErr"), Some(&Value::Str("SecurityError".into())));
        assert_eq!(m.get("blockedA"), Some(&Value::Num(0.0)));
        assert_eq!(m.get("hugeAlive"), Some(&Value::Bool(true)));
    }
}
