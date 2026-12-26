//! Builds the scripts the server evaluates in a page. All values cross as JSON text.
use serde_json::Value as J;
use std::sync::OnceLock;

const HELPER: &str = include_str!("../js/helper.js");

/// An expression that yields the installed helper, installing it first in a fresh document.
pub fn prelude() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| format!("(globalThis.__anvilCdp||({HELPER})())"))
}

/// A JavaScript string literal holding `s`.
pub fn lit(s: &str) -> String { serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()) }

/// `JSON.parse("...")` of a value, so object keys like `__proto__` keep their JSON meaning.
pub fn json_arg(v: &J) -> String { format!("JSON.parse({})", lit(&v.to_string())) }

/// Calls a helper method that returns a string; failures come back as `{"perr": message}`.
pub fn helper_call(method: &str, args: &[String]) -> String {
    format!(
        "(()=>{{try{{return JSON.stringify({{ok:{}.{}({})}})}}catch(e){{return JSON.stringify({{perr:String(e&&e.message||e)}})}}}})()",
        prelude(), method, args.join(",")
    )
}

/// Calls a helper method whose result is returned as is (used for nodes, which cross as ids).
pub fn helper_raw(method: &str, args: &[String]) -> String {
    format!("(()=>{{try{{return {}.{}({})}}catch(e){{return 'perr:'+String(e&&e.message||e)}}}})()", prelude(), method, args.join(","))
}

pub const TOKEN: &str = "(globalThis.__anvilCdp?globalThis.__anvilCdp.token:'')";
pub const TICK: &str = "(globalThis.__anvilCdp?globalThis.__anvilCdp.tick():'')";
