//! Turning exceptions into readable text with a stack and a line.

/// `stack` if the exception has one, else its string form, plus the location
/// from the message when the text doesn't already name it.
pub fn describe<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    exc: v8::Local<'s, v8::Value>,
    message: Option<v8::Local<'s, v8::Message>>,
) -> String {
    v8::tc_scope!(let tc, scope);
    let mut text = String::new();
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(exc) {
        if let Some(key) = v8::String::new(tc, "stack") {
            if let Some(stack) = obj.get(tc, key.into()) {
                if stack.is_string() { text = stack.to_rust_string_lossy(tc); }
            }
        }
    }
    if text.is_empty() {
        text = match exc.to_string(tc) {
            Some(s) => s.to_rust_string_lossy(tc),
            None => "<exception that cannot be printed>".into(),
        };
    }
    tc.reset();
    let message = message.or_else(|| Some(v8::Exception::create_message(tc, exc)));
    if let Some(m) = message {
        let res = m.get_script_resource_name(tc).filter(|r| r.is_string()).map(|r| r.to_rust_string_lossy(tc)).unwrap_or_default();
        if let Some(line) = m.get_line_number(tc).filter(|l| *l > 0) {
            let at = format!("{res}:{line}:");
            if !res.is_empty() && !text.contains(&at) {
                text.push_str(&format!("\n    at {res}:{line}:{}", m.get_start_column().saturating_add(1)));
            }
        }
    }
    text
}
