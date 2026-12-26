use crate::Host;
use anvil_dom::Document;
use anvil_js::Runtime;
use anvil_types::*;
use std::borrow::Cow;
use std::rc::Rc;

pub type OpFn = fn(&Host, &[Value]) -> Result<Value>;

pub fn register_ops(rt: &mut Runtime, host: &Rc<Host>, ops: &[(&str, OpFn)]) {
    for &(name, f) in ops {
        let h = Rc::clone(host);
        rt.register_op(name, Rc::new(move |args| f(&h, args)));
    }
}

pub fn arg<'a>(args: &'a [Value], idx: usize, op: &str) -> Result<&'a Value> {
    args.get(idx)
        .ok_or_else(|| Error::new(ErrorKind::Script, format!("{op}: missing argument {idx}")))
}

pub fn parse_u32_num(v: &Value, op: &str, idx: usize) -> Result<u32> {
    match v {
        Value::Num(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n <= u32::MAX as f64 => {
            Ok(*n as u32)
        }
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a non-negative 32-bit integer"),
        )),
    }
}

pub fn arg_u32(args: &[Value], idx: usize, op: &str) -> Result<u32> {
    parse_u32_num(arg(args, idx, op)?, op, idx)
}

pub fn arg_node(doc: &Document, args: &[Value], idx: usize, op: &str) -> Result<NodeId> {
    let raw = arg_u32(args, idx, op)?;
    let id = NodeId(raw);
    if doc.get(id).is_none() {
        return Err(Error::new(
            ErrorKind::NotFound,
            format!("{op}: invalid node id {raw}"),
        ));
    }
    Ok(id)
}

pub fn arg_opt_node(doc: &Document, args: &[Value], idx: usize, op: &str) -> Result<Option<NodeId>> {
    match args.get(idx) {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(None),
        Some(_) => Ok(Some(arg_node(doc, args, idx, op)?)),
    }
}

pub fn arg_str<'a>(args: &'a [Value], idx: usize, op: &str) -> Result<&'a str> {
    match arg(args, idx, op)? {
        Value::Str(s) => Ok(s.as_str()),
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a string"),
        )),
    }
}

pub fn arg_opt_str<'a>(args: &'a [Value], idx: usize, op: &str) -> Result<Option<&'a str>> {
    match args.get(idx) {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.as_str())),
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a string or null"),
        )),
    }
}

pub fn arg_bool(args: &[Value], idx: usize, op: &str) -> Result<bool> {
    match arg(args, idx, op)? {
        Value::Bool(b) => Ok(*b),
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a boolean"),
        )),
    }
}

pub fn arg_opt_bool(args: &[Value], idx: usize, default: bool, op: &str) -> Result<bool> {
    match args.get(idx) {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a boolean"),
        )),
    }
}

pub fn arg_f64(args: &[Value], idx: usize, op: &str) -> Result<f64> {
    match arg(args, idx, op)? {
        Value::Num(n) if n.is_finite() => Ok(*n),
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be a finite number"),
        )),
    }
}

pub fn value_to_bytes<'a>(v: &'a Value, op: &str, idx: usize) -> Result<Cow<'a, [u8]>> {
    match v {
        Value::Bytes(b) => Ok(Cow::Borrowed(b.as_slice())),
        Value::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Num(n)
                        if n.is_finite() && *n >= 0.0 && *n <= 255.0 && n.fract() == 0.0 =>
                    {
                        out.push(*n as u8);
                    }
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Script,
                            format!("{op}: argument {idx} contains non-byte element"),
                        ));
                    }
                }
            }
            Ok(Cow::Owned(out))
        }
        _ => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: argument {idx} must be bytes"),
        )),
    }
}

pub fn arg_bytes<'a>(args: &'a [Value], idx: usize, op: &str) -> Result<Cow<'a, [u8]>> {
    value_to_bytes(arg(args, idx, op)?, op, idx)
}

#[inline]
pub fn node_val(id: NodeId) -> Value {
    Value::Num(id.0 as f64)
}

#[inline]
pub fn opt_node_val(id: Option<NodeId>) -> Value {
    id.map(node_val).unwrap_or(Value::Null)
}
