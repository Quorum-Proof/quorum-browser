//! `Value` <-> V8 conversion with a depth limit and a size budget.
use anvil_types::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Deeper nesting than this is refused (this also catches cycles).
pub const MAX_DEPTH: usize = 64;
/// Most array elements plus object properties one conversion may visit.
pub const MAX_VALUES: usize = 4_000_000;

pub enum ConvError {
    /// A getter or proxy trap threw; the exception is pending in V8.
    Thrown,
    Msg(String),
}

impl ConvError {
    fn msg(s: impl Into<String>) -> Self { ConvError::Msg(s.into()) }
}

/// Strict: functions and symbols are errors. Used for op arguments.
pub fn from_v8<'s>(scope: &v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> Result<Value, ConvError> {
    let mut c = Conv { budget: MAX_VALUES, lenient: false };
    c.from(scope, v, 0)
}

/// Like JSON for script results: a function or symbol becomes `Undefined`, and an
/// object property holding one is left out.
pub fn from_v8_result<'s>(scope: &v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> Result<Value, ConvError> {
    let mut c = Conv { budget: MAX_VALUES, lenient: true };
    c.from(scope, v, 0)
}

struct Conv { budget: usize, lenient: bool }

/// Fast path for op arguments: primitives need no budget bookkeeping.
#[inline]
pub fn from_v8_arg<'s>(scope: &v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> Result<Value, ConvError> {
    if v.is_number() {
        return Ok(Value::Num(v.number_value(scope).unwrap_or(f64::NAN)));
    }
    if v.is_string() {
        return Ok(Value::Str(v.to_rust_string_lossy(scope)));
    }
    if v.is_null() { return Ok(Value::Null); }
    if v.is_undefined() { return Ok(Value::Undefined); }
    if v.is_boolean() { return Ok(Value::Bool(v.is_true())); }
    from_v8(scope, v)
}

impl Conv {
fn from<'s>(&mut self, scope: &v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>, depth: usize) -> Result<Value, ConvError> {
    if v.is_undefined() { return Ok(Value::Undefined); }
    if v.is_null() { return Ok(Value::Null); }
    if v.is_boolean() { return Ok(Value::Bool(v.is_true())); }
    if v.is_number() { return Ok(Value::Num(v.number_value(scope).unwrap_or(f64::NAN))); }
    if v.is_string() { return Ok(Value::Str(v.to_rust_string_lossy(scope))); }
    if v.is_big_int() {
        let b: v8::Local<v8::BigInt> = v.try_into().map_err(|_| ConvError::msg("bad BigInt"))?;
        let (n, lossless) = b.i64_value();
        if lossless && (n as f64) as i64 == n { return Ok(Value::Num(n as f64)); }
        return Err(ConvError::msg("BigInt does not fit a number"));
    }
    if self.lenient && (v.is_symbol() || v.is_function()) { return Ok(Value::Undefined); }
    if v.is_symbol() { return Err(ConvError::msg("a Symbol cannot cross to native code")); }
    if v.is_function() { return Err(ConvError::msg("a function cannot cross to native code")); }
    if depth >= MAX_DEPTH {
        return Err(ConvError::msg(format!("value nested deeper than {MAX_DEPTH} levels (or cyclic)")));
    }
    if v.is_array_buffer_view() {
        let view: v8::Local<v8::ArrayBufferView> = v.try_into().map_err(|_| ConvError::msg("bad view"))?;
        let mut out = vec![0u8; view.byte_length()];
        let n = view.copy_contents(&mut out);
        out.truncate(n);
        return Ok(Value::Bytes(Arc::new(out)));
    }
    if v.is_array_buffer() {
        let ab: v8::Local<v8::ArrayBuffer> = v.try_into().map_err(|_| ConvError::msg("bad buffer"))?;
        let len = ab.byte_length();
        let out = match ab.data() {
            Some(p) if len > 0 => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, len) }.to_vec(),
            _ => Vec::new(),
        };
        return Ok(Value::Bytes(Arc::new(out)));
    }
    if v.is_array() {
        let arr: v8::Local<v8::Array> = v.try_into().map_err(|_| ConvError::msg("bad array"))?;
        let len = arr.length() as usize;
        self.take(len)?;
        let mut out = Vec::with_capacity(len.min(1 << 16));
        for i in 0..len {
            let item = arr.get_index(scope, i as u32).ok_or(ConvError::Thrown)?;
            out.push(self.from(scope, item, depth + 1)?);
        }
        return Ok(Value::List(out));
    }
    if v.is_object() {
        let obj: v8::Local<v8::Object> = v.try_into().map_err(|_| ConvError::msg("bad object"))?;
        let args = v8::GetPropertyNamesArgsBuilder::new()
            .mode(v8::KeyCollectionMode::OwnOnly)
            .property_filter(v8::PropertyFilter::ONLY_ENUMERABLE | v8::PropertyFilter::SKIP_SYMBOLS)
            .key_conversion(v8::KeyConversionMode::ConvertToString)
            .build();
        let names = obj.get_own_property_names(scope, args).ok_or(ConvError::Thrown)?;
        let len = names.length() as usize;
        self.take(len)?;
        let mut out = BTreeMap::new();
        for i in 0..len {
            let key = names.get_index(scope, i as u32).ok_or(ConvError::Thrown)?;
            let val = obj.get(scope, key).ok_or(ConvError::Thrown)?;
            if self.lenient && (val.is_function() || val.is_symbol()) { continue; }
            let key = key.to_rust_string_lossy(scope);
            out.insert(key, self.from(scope, val, depth + 1)?);
        }
        return Ok(Value::Map(out));
    }
    Err(ConvError::msg("unsupported value type"))
}

fn take(&mut self, n: usize) -> Result<(), ConvError> {
    if n > self.budget {
        return Err(ConvError::msg(format!("value has more than {MAX_VALUES} elements")));
    }
    self.budget -= n;
    Ok(())
}
}

pub fn to_v8<'s>(scope: &v8::PinScope<'s, '_>, v: &Value) -> Result<v8::Local<'s, v8::Value>, String> {
    to_v8_inner(scope, v, 0)
}

fn to_v8_inner<'s>(scope: &v8::PinScope<'s, '_>, v: &Value, depth: usize) -> Result<v8::Local<'s, v8::Value>, String> {
    Ok(match v {
        Value::Undefined => v8::undefined(scope).into(),
        Value::Null => v8::null(scope).into(),
        Value::Bool(b) => v8::Boolean::new(scope, *b).into(),
        Value::Num(n) => {
            let i = *n as i32;
            if i as f64 == *n && (i != 0 || !n.is_sign_negative()) {
                v8::Integer::new(scope, i).into()
            } else {
                v8::Number::new(scope, *n).into()
            }
        }
        Value::Str(s) => v8::String::new(scope, s).ok_or("string too long for a script")?.into(),
        Value::Bytes(b) => {
            let len = b.len();
            let store = v8::ArrayBuffer::new_backing_store_from_vec(b.as_ref().clone()).make_shared();
            let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
            v8::Uint8Array::new(scope, ab, 0, len).ok_or("could not make a Uint8Array")?.into()
        }
        Value::List(items) => {
            if depth >= MAX_DEPTH { return Err(format!("value nested deeper than {MAX_DEPTH} levels")); }
            let mut els = Vec::with_capacity(items.len());
            for it in items { els.push(to_v8_inner(scope, it, depth + 1)?); }
            v8::Array::new_with_elements(scope, &els).into()
        }
        Value::Map(m) => {
            if depth >= MAX_DEPTH { return Err(format!("value nested deeper than {MAX_DEPTH} levels")); }
            let obj = v8::Object::new(scope);
            for (k, val) in m {
                let key = v8::String::new(scope, k).ok_or("key too long")?;
                let val = to_v8_inner(scope, val, depth + 1)?;
                obj.create_data_property(scope, key.into(), val).ok_or("could not set a property")?;
            }
            obj.into()
        }
    })
}
