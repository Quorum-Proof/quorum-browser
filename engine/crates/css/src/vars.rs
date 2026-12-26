//! Custom properties (`--*`), `var()` substitution, fallback handling, and cycle safety.

use crate::property::{CssWide, CustomValue};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub(crate) const MAX_VAR_DEPTH: usize = 32;
pub(crate) const MAX_EXPANDED_BYTES: usize = 16 * 1024;

/// Fast ASCII case-insensitive check for `var(`.
pub(crate) fn contains_var(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 4 {
        return false;
    }
    for i in 0..=b.len() - 4 {
        if b[i].eq_ignore_ascii_case(&b'v')
            && b[i + 1].eq_ignore_ascii_case(&b'a')
            && b[i + 2].eq_ignore_ascii_case(&b'r')
            && b[i + 3] == b'('
            && (i == 0 || !is_ident_char(b[i - 1]))
        {
            return true;
        }
    }
    false
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

/// Resolve custom properties for an element.
/// Reuses `parent` Arc directly when `declared` is empty.
pub(crate) fn resolve_custom_map(
    parent: &Arc<BTreeMap<String, String>>,
    declared: &HashMap<String, CustomValue>,
) -> Arc<BTreeMap<String, String>> {
    if declared.is_empty() {
        return Arc::clone(parent);
    }

    // Build raw candidate map (inherited + declared).
    // `None` means guaranteed-invalid (explicit `initial`, or cycle / failed substitution).
    let mut raw_map: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (k, v) in parent.iter() {
        raw_map.insert(k.clone(), Some(v.clone()));
    }
    for (name, val) in declared {
        match val {
            CustomValue::Wide(CssWide::Initial) => {
                raw_map.insert(name.clone(), None);
            }
            CustomValue::Wide(CssWide::Inherit | CssWide::Unset) => {
                // Keep parent's value (already copied above, or absent)
            }
            CustomValue::Wide(CssWide::Revert | CssWide::RevertLayer) => {
                // Revert for custom properties already resolved by cascade before calling here
            }
            CustomValue::Raw(s) => {
                raw_map.insert(name.clone(), Some(s.clone()));
            }
        }
    }

    // Fast path: if none of the newly declared raw values contain `var(`, no cycle check needed.
    let any_var = declared
        .values()
        .any(|v| matches!(v, CustomValue::Raw(s) if contains_var(s)));
    if !any_var {
        let mut out = BTreeMap::new();
        for (k, v) in raw_map {
            if let Some(s) = v {
                out.insert(k, s);
            }
        }
        return Arc::new(out);
    }

    // Full dependency resolution with cycle detection.
    let mut resolved: HashMap<String, Option<String>> = HashMap::with_capacity(raw_map.len());
    let mut visiting: HashSet<String> = HashSet::new();

    let keys: Vec<String> = raw_map.keys().cloned().collect();
    for k in keys {
        resolve_one_custom(&k, &raw_map, &mut resolved, &mut visiting, 0);
    }

    let mut out = BTreeMap::new();
    for (k, v) in resolved {
        if let Some(s) = v {
            out.insert(k, s);
        }
    }
    Arc::new(out)
}

#[derive(Debug, Clone)]
enum LookupResult {
    Found(String),
    Missing,
    Cycle,
}

fn resolve_one_custom(
    name: &str,
    raw_map: &BTreeMap<String, Option<String>>,
    resolved: &mut HashMap<String, Option<String>>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> LookupResult {
    if let Some(cached) = resolved.get(name) {
        return match cached {
            Some(s) => LookupResult::Found(s.clone()),
            None => LookupResult::Missing,
        };
    }
    if depth >= MAX_VAR_DEPTH {
        resolved.insert(name.to_string(), None);
        return LookupResult::Missing;
    }
    if !visiting.insert(name.to_string()) {
        resolved.insert(name.to_string(), None);
        return LookupResult::Cycle;
    }

    let result = match raw_map.get(name) {
        Some(Some(raw)) => {
            if contains_var(raw) {
                substitute_with_lookup(raw, depth + 1, &mut |ref_name, d| {
                    if visiting.contains(ref_name) {
                        resolved.insert(ref_name.to_string(), None);
                        LookupResult::Cycle
                    } else {
                        resolve_one_custom(ref_name, raw_map, resolved, visiting, d)
                    }
                })
            } else {
                LookupResult::Found(raw.clone())
            }
        }
        _ => LookupResult::Missing,
    };

    visiting.remove(name);
    match result {
        LookupResult::Cycle => {
            resolved.insert(name.to_string(), None);
            LookupResult::Cycle
        }
        LookupResult::Missing => {
            resolved.insert(name.to_string(), None);
            LookupResult::Missing
        }
        LookupResult::Found(s) => {
            if let Some(None) = resolved.get(name) {
                return LookupResult::Missing;
            }
            resolved.insert(name.to_string(), Some(s.clone()));
            LookupResult::Found(s)
        }
    }
}

/// Substitute `var(...)` functions in a regular property value using an already-resolved custom map.
pub(crate) fn substitute_vars(raw: &str, vars: &BTreeMap<String, String>) -> Option<String> {
    if !contains_var(raw) {
        return Some(raw.to_string());
    }
    match substitute_with_lookup(raw, 0, &mut |name, _| match vars.get(name) {
        Some(v) => LookupResult::Found(v.clone()),
        None => LookupResult::Missing,
    }) {
        LookupResult::Found(s) => Some(s),
        LookupResult::Missing | LookupResult::Cycle => None,
    }
}

fn substitute_with_lookup<F>(raw: &str, depth: usize, lookup: &mut F) -> LookupResult
where
    F: FnMut(&str, usize) -> LookupResult,
{
    if depth >= MAX_VAR_DEPTH || raw.len() > MAX_EXPANDED_BYTES {
        return LookupResult::Missing;
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;

    while i < bytes.len() {
        // Preserve strings verbatim
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&raw[start..i]);
            if out.len() > MAX_EXPANDED_BYTES {
                return LookupResult::Missing;
            }
            continue;
        }
        // Skip comments
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            continue;
        }
        // Detect `var(` at identifier boundary
        if i + 4 <= bytes.len()
            && bytes[i].eq_ignore_ascii_case(&b'v')
            && bytes[i + 1].eq_ignore_ascii_case(&b'a')
            && bytes[i + 2].eq_ignore_ascii_case(&b'r')
            && bytes[i + 3] == b'('
            && (i == 0 || !is_ident_char(bytes[i - 1]))
        {
            let args_start = i + 4;
            let Some((args_end, next_i)) = find_matching_paren(raw, args_start) else {
                return LookupResult::Missing;
            };
            let inner = &raw[args_start..args_end];
            let Some((var_name, fallback)) = parse_var_args(inner) else {
                return LookupResult::Missing;
            };
            let replacement = match lookup(var_name, depth + 1) {
                LookupResult::Found(val) => val,
                LookupResult::Cycle => return LookupResult::Cycle,
                LookupResult::Missing => match fallback {
                    Some(fb) => match substitute_with_lookup(fb, depth + 1, lookup) {
                        LookupResult::Found(v) => v,
                        other => return other,
                    },
                    None => return LookupResult::Missing,
                },
            };
            if out.len().saturating_add(replacement.len()) > MAX_EXPANDED_BYTES {
                return LookupResult::Missing;
            }
            out.push_str(&replacement);
            i = next_i;
            continue;
        }

        // Copy one UTF-8 char
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
        if out.len() > MAX_EXPANDED_BYTES {
            return LookupResult::Missing;
        }
    }

    LookupResult::Found(out)
}

fn find_matching_paren(s: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = start;
    let mut depth = 1u32;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((i, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_var_args(inner: &str) -> Option<(&str, Option<&str>)> {
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let mut depth_paren = 0u32;
    let mut depth_brack = 0u32;
    let mut comma_pos = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            b'(' => depth_paren += 1,
            b')' => depth_paren = depth_paren.saturating_sub(1),
            b'[' => depth_brack += 1,
            b']' => depth_brack = depth_brack.saturating_sub(1),
            b',' if depth_paren == 0 && depth_brack == 0 => {
                comma_pos = Some(i);
                break;
            }
            _ => {}
        }
        i += 1;
    }

    let (name_part, fb_part) = match comma_pos {
        Some(pos) => (inner[..pos].trim(), Some(inner[pos + 1..].trim())),
        None => (inner.trim(), None),
    };
    if !name_part.starts_with("--") || name_part.len() < 3 {
        return None;
    }
    if name_part.bytes().any(|b| b.is_ascii_whitespace() || b == b'(' || b == b')' || b == b';') {
        return None;
    }
    Some((name_part, fb_part))
}
