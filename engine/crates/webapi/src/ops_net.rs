use crate::cors::*;
use crate::url_ops::{parse_url, resolve_url_href, set_url_part};
use crate::util::*;
use crate::{Host, HostEvent};
use anvil_dom::NodeData;
use anvil_js::Runtime;
use anvil_types::fetch::{CacheMode, FetchPolicy, RedirectMode};
use anvil_types::*;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use url::{Origin, Url};

pub const OPS: &[(&str, OpFn)] = &[
    ("fetch", fetch),
    ("fetch_abort", fetch_abort),
    ("cookie", cookie),
    ("set_cookie", set_cookie),
    ("url_parse", url_parse),
    ("url_set", url_set),
];

pub fn register(rt: &mut Runtime, host: &Rc<Host>) {
    register_ops(rt, host, OPS);
    register_ops(rt, host, FAST_OPS);
}

const FAST_OPS: &[(&str, OpFn)] = &[
    ("_doc_ver", op_doc_ver),
    ("_is_connected", op_is_connected),
    ("_node_info", op_node_info),
    ("_walk", op_walk),
    ("_by_id", op_by_id),
    ("_by_tag", op_by_tag),
    ("_by_class", op_by_class),
    ("_by_name", op_by_name),
    ("_links", op_links),
    ("_anchors", op_anchors),
    ("_elem_children", op_elem_children),
    ("_first_elem_child", op_first_elem_child),
    ("_last_elem_child", op_last_elem_child),
    ("_child_elem_count", op_child_elem_count),
    ("_prev_elem_sib", op_prev_elem_sib),
    ("_next_elem_sib", op_next_elem_sib),
    ("_base_href", op_base_href),
    ("_url_resolve", op_url_resolve),
];

fn op_doc_ver(host: &Host, _args: &[Value]) -> Result<Value> {
    Ok(Value::Num(host.doc.borrow().version() as f64))
}

fn op_is_connected(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_is_connected")?;
    Ok(Value::Bool(doc.is_connected(id)))
}

fn op_node_info(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_node_info")?;
    match &doc.node(id).data {
        NodeData::Element(e) => Ok(Value::List(vec![
            Value::Num(1.0),
            Value::Str(e.ns.to_string()),
            Value::Str(e.tag.clone()),
        ])),
        NodeData::Text(_) => Ok(Value::List(vec![Value::Num(3.0)])),
        NodeData::Comment(_) => Ok(Value::List(vec![Value::Num(
            if doc.instruction_target(id).is_some() { 7.0 } else { 8.0 }
        )])),
        NodeData::Document => Ok(Value::List(vec![Value::Num(9.0)])),
        NodeData::Doctype { .. } => Ok(Value::List(vec![Value::Num(10.0)])),
        NodeData::Fragment => Ok(Value::List(vec![Value::Num(11.0)])),
    }
}

fn op_walk(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_walk")?;
    let include_shadow = arg_opt_bool(args, 1, false, "_walk")?;
    let ids = doc.walk_with_shadow(root, include_shadow);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_by_id(host: &Host, args: &[Value]) -> Result<Value> {
    let target = arg_str(args, 1, "_by_id")?;
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_by_id")?;
    Ok(opt_node_val(doc.find_by_id(root, target)))
}

fn op_by_tag(host: &Host, args: &[Value]) -> Result<Value> {
    let tag = arg_str(args, 1, "_by_tag")?;
    let html_doc = arg_opt_bool(args, 2, true, "_by_tag")?;
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_by_tag")?;
    let ids = doc.find_by_tag(root, tag, html_doc);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_by_class(host: &Host, args: &[Value]) -> Result<Value> {
    let cls = arg_str(args, 1, "_by_class")?;
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_by_class")?;
    let ids = doc.find_by_class(root, cls);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_by_name(host: &Host, args: &[Value]) -> Result<Value> {
    let name = arg_str(args, 1, "_by_name")?;
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_by_name")?;
    let ids = doc.find_by_name(root, name);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_links(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_links")?;
    let ids = doc.find_links(root);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_anchors(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_anchors")?;
    let ids = doc.find_anchors(root);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_elem_children(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_elem_children")?;
    let ids = doc.element_children(id);
    Ok(Value::List(ids.into_iter().map(node_val).collect()))
}

fn op_first_elem_child(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_first_elem_child")?;
    let hit = doc.children(id).iter().copied().find(|&c| doc.element(c).is_some());
    Ok(opt_node_val(hit))
}

fn op_last_elem_child(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_last_elem_child")?;
    let hit = doc.children(id).iter().rev().copied().find(|&c| doc.element(c).is_some());
    Ok(opt_node_val(hit))
}

fn op_child_elem_count(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_child_elem_count")?;
    let count = doc.children(id).iter().filter(|&&c| doc.element(c).is_some()).count();
    Ok(Value::Num(count as f64))
}

fn op_prev_elem_sib(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_prev_elem_sib")?;
    let Some(p) = doc.parent(id) else { return Ok(Value::Null) };
    let kids = doc.children(p);
    let Some(pos) = kids.iter().position(|&c| c == id) else { return Ok(Value::Null) };
    let hit = kids[..pos].iter().rev().copied().find(|&c| doc.element(c).is_some());
    Ok(opt_node_val(hit))
}

fn op_next_elem_sib(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let id = arg_node(&doc, args, 0, "_next_elem_sib")?;
    let Some(p) = doc.parent(id) else { return Ok(Value::Null) };
    let kids = doc.children(p);
    let Some(pos) = kids.iter().position(|&c| c == id) else { return Ok(Value::Null) };
    let hit = kids[pos + 1..].iter().copied().find(|&c| doc.element(c).is_some());
    Ok(opt_node_val(hit))
}

fn op_base_href(host: &Host, args: &[Value]) -> Result<Value> {
    let doc = host.doc.borrow();
    let root = arg_node(&doc, args, 0, "_base_href")?;
    Ok(doc
        .first_base_href(root)
        .map(|s| Value::Str(s.to_string()))
        .unwrap_or(Value::Null))
}

fn op_url_resolve(_host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "_url_resolve")?;
    let base = arg_opt_str(args, 1, "_url_resolve")?;
    Ok(resolve_url_href(s, base))
}

fn parse_kind(v: Option<&Value>) -> Result<ResourceKind> {
    match v {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(ResourceKind::Fetch),
        Some(Value::Str(s)) => match s.to_ascii_lowercase().as_str() {
            "document" => Ok(ResourceKind::Document),
            "script" => Ok(ResourceKind::Script),
            "stylesheet" | "style" => Ok(ResourceKind::Stylesheet),
            "image" | "img" => Ok(ResourceKind::Image),
            "font" => Ok(ResourceKind::Font),
            "fetch" | "xhr" => Ok(ResourceKind::Fetch),
            "other" => Ok(ResourceKind::Other),
            _ => Err(Error::new(
                ErrorKind::Script,
                format!("fetch: unknown resource kind '{s}'"),
            )),
        },
        _ => Err(Error::new(
            ErrorKind::Script,
            "fetch: kind must be a string",
        )),
    }
}

fn parse_mode(v: Option<&Value>) -> Result<FetchMode> {
    match v {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(FetchMode::Cors),
        Some(Value::Str(s)) => match s.to_ascii_lowercase().as_str() {
            "cors" => Ok(FetchMode::Cors),
            "same-origin" => Ok(FetchMode::SameOrigin),
            "no-cors" => Ok(FetchMode::NoCors),
            _ => Err(Error::new(
                ErrorKind::Script,
                format!("fetch: unknown mode '{s}'"),
            )),
        },
        _ => Err(Error::new(
            ErrorKind::Script,
            "fetch: mode must be a string",
        )),
    }
}

fn parse_credentials(v: Option<&Value>) -> Result<CredentialsMode> {
    match v {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(CredentialsMode::SameOrigin),
        Some(Value::Str(s)) => match s.to_ascii_lowercase().as_str() {
            "same-origin" => Ok(CredentialsMode::SameOrigin),
            "include" => Ok(CredentialsMode::Include),
            "omit" => Ok(CredentialsMode::Omit),
            _ => Err(Error::new(
                ErrorKind::Script,
                format!("fetch: unknown credentials mode '{s}'"),
            )),
        },
        _ => Err(Error::new(
            ErrorKind::Script,
            "fetch: credentials must be a string",
        )),
    }
}

fn parse_headers(v: Option<&Value>) -> Result<Vec<(String, String)>> {
    match v {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(Vec::new()),
        Some(Value::List(entries)) => {
            let mut out = Vec::with_capacity(entries.len());
            for entry in entries {
                let Value::List(pair) = entry else {
                    return Err(Error::new(
                        ErrorKind::Script,
                        "fetch: each header entry must be a [name, value] pair",
                    ));
                };
                if pair.len() != 2 {
                    return Err(Error::new(
                        ErrorKind::Script,
                        "fetch: each header entry must have exactly 2 elements",
                    ));
                }
                let (Value::Str(k), Value::Str(val)) = (&pair[0], &pair[1]) else {
                    return Err(Error::new(
                        ErrorKind::Script,
                        "fetch: header name and value must be strings",
                    ));
                };
                if !is_valid_http_token(k) || !is_valid_header_value(val) {
                    return Err(Error::new(
                        ErrorKind::Script,
                        format!("fetch: invalid header '{k}'"),
                    ));
                }
                out.push((k.clone(), val.clone()));
            }
            Ok(out)
        }
        Some(Value::Map(map)) => {
            let mut out = Vec::with_capacity(map.len());
            for (k, val) in map {
                let Value::Str(vs) = val else {
                    return Err(Error::new(
                        ErrorKind::Script,
                        "fetch: header value must be a string",
                    ));
                };
                if !is_valid_http_token(k) || !is_valid_header_value(vs) {
                    return Err(Error::new(
                        ErrorKind::Script,
                        format!("fetch: invalid header '{k}'"),
                    ));
                }
                out.push((k.clone(), vs.clone()));
            }
            Ok(out)
        }
        _ => Err(Error::new(
            ErrorKind::Script,
            "fetch: headers must be a list of [name, value] pairs",
        )),
    }
}

fn parse_body(v: Option<&Value>) -> Result<Option<Vec<u8>>> {
    match v {
        None | Some(Value::Null) | Some(Value::Undefined) => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.as_bytes().to_vec())),
        Some(Value::Bytes(b)) => Ok(Some(b.as_ref().clone())),
        Some(other @ Value::List(_)) => Ok(Some(value_to_bytes(other, "fetch", 1)?.into_owned())),
        _ => Err(Error::new(
            ErrorKind::Script,
            "fetch: body must be string, bytes, or null",
        )),
    }
}

fn option_string<'a>(opts: &'a BTreeMap<String, Value>, key: &str, default: &'a str) -> Result<&'a str> {
    match opts.get(key) {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(default),
        Some(Value::Str(v)) => Ok(v),
        _ => Err(Error::new(ErrorKind::Script, format!("fetch: invalid {key}"))),
    }
}

// Derive the referrer from the host document, never from a caller-provided
// Referer header. Only a same-origin URL can replace the document's address.
fn request_referrer(base: Option<&Url>, target: &Url, raw: &str, policy: &str) -> Option<String> {
    let page = base?;
    if raw.is_empty() || policy == "no-referrer" || !matches!(page.scheme(), "http" | "https") {
        return None;
    }
    let mut source = page.join(raw).ok()
        .filter(|u| is_same_origin(&page.origin(), &u.origin()))
        .unwrap_or_else(|| page.clone());
    source.set_fragment(None);
    let _ = source.set_username("");
    let _ = source.set_password(None);
    let same = is_same_origin(&source.origin(), &target.origin());
    let downgrade = source.scheme() == "https" && target.scheme() != "https";
    let origin_only = match policy {
        "same-origin" if !same => return None,
        "same-origin" | "unsafe-url" => false,
        "origin" => true,
        "origin-when-cross-origin" => !same,
        _ if downgrade => return None,
        "strict-origin" => true,
        "no-referrer-when-downgrade" => false,
        _ => !same,
    };
    Some(if origin_only || source.as_str().len() > 4096 {
        format!("{}/", source.origin().ascii_serialization())
    } else {
        source.into()
    })
}

struct FetchOpts {
    raw_url: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    kind: ResourceKind,
    mode: FetchMode,
    credentials: CredentialsMode,
    timeout_ms: u64,
}

fn parse_opts(opts: &BTreeMap<String, Value>) -> Result<FetchOpts> {
    let raw_url = match opts.get("url") {
        Some(Value::Str(s)) => s.clone(),
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "fetch: options.url must be a string",
            ));
        }
    };
    let method = match opts.get("method") {
        None | Some(Value::Null) | Some(Value::Undefined) => "GET".to_string(),
        Some(Value::Str(m)) => normalize_method(m)?,
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "fetch: options.method must be a string",
            ));
        }
    };
    let headers = parse_headers(opts.get("headers"))?;
    let body = parse_body(opts.get("body"))?;
    if matches!(method.as_str(), "GET" | "HEAD") && body.is_some() {
        return Err(Error::new(
            ErrorKind::Script,
            "fetch: GET/HEAD request cannot have a body",
        ));
    }
    let kind = parse_kind(opts.get("kind"))?;
    let mode = parse_mode(opts.get("mode"))?;
    let credentials = parse_credentials(opts.get("credentials"))?;
    let timeout_ms = match opts.get("timeout_ms") {
        None | Some(Value::Null) | Some(Value::Undefined) => 20_000,
        Some(Value::Num(n)) if n.is_finite() && *n > 0.0 => (*n as u64).min(300_000),
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "fetch: timeout_ms must be a positive number",
            ));
        }
    };
    Ok(FetchOpts {
        raw_url,
        method,
        headers,
        body,
        kind,
        mode,
        credentials,
        timeout_ms,
    })
}

fn finish_fetch(
    fetches: &Arc<std::sync::Mutex<std::collections::HashMap<u32, Arc<AtomicBool>>>>,
    done_flag: &Arc<AtomicBool>,
    tx: &std::sync::mpsc::Sender<HostEvent>,
    id: u32,
    result: Result<Response>,
) {
    if let Ok(mut map) = fetches.lock() {
        if let Some(entry) = map.get(&id) {
            if Arc::ptr_eq(entry, done_flag) {
                map.remove(&id);
            }
        }
    }
    if !done_flag.swap(true, Ordering::SeqCst) {
        let _ = tx.send(HostEvent::FetchDone { id, result });
    }
}

pub fn fetch(host: &Host, args: &[Value]) -> Result<Value> {
    let id = arg_u32(args, 0, "fetch")?;
    let Value::Map(opts) = arg(args, 1, "fetch")? else {
        return Err(Error::new(
            ErrorKind::Script,
            "fetch: argument 1 must be an options map",
        ));
    };
    let FetchOpts {
        raw_url,
        method,
        mut headers,
        body,
        kind,
        mode,
        credentials,
        timeout_ms,
    } = parse_opts(opts)?;

    // Drop host.url borrow before any network or channel call.
    let page_url = host.url.borrow().clone();
    let base = Url::parse(&page_url).ok();
    let mut resolved = match &base {
        Some(b) => b.join(&raw_url),
        None => Url::parse(&raw_url),
    }
    .map_err(|e| Error::new(ErrorKind::Parse, format!("fetch: invalid URL '{raw_url}': {e}")))?;

    let local_data = resolved.scheme() == "data" && kind == ResourceKind::Fetch;
    if !local_data && !matches!(resolved.scheme(), "http" | "https") {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("fetch: scheme '{}' is not allowed", resolved.scheme()),
        ));
    }
    if !resolved.username().is_empty() || resolved.password().is_some() {
        return Err(Error::new(ErrorKind::Blocked, "fetch: credentials in URLs are forbidden"));
    }
    resolved.set_fragment(None);

    let redirect = match option_string(opts, "redirect", "follow")? {
        "follow" => RedirectMode::Follow,
        "error" => RedirectMode::Error,
        "manual" => RedirectMode::Manual,
        _ => return Err(Error::new(ErrorKind::Script, "fetch: invalid redirect mode")),
    };
    let cache = match option_string(opts, "cache", "default")? {
        "default" => CacheMode::Default,
        "no-store" => CacheMode::NoStore,
        "no-cache" => CacheMode::NoCache,
        "reload" => CacheMode::Reload,
        "force-cache" => CacheMode::ForceCache,
        "only-if-cached" if mode == FetchMode::SameOrigin => CacheMode::OnlyIfCached,
        _ => return Err(Error::new(ErrorKind::Script, "fetch: invalid cache mode")),
    };
    let referrer = option_string(opts, "referrer", "about:client")?;
    let referrer_policy = match option_string(opts, "referrerPolicy", "")? {
        "" => crate::referrer::default_for(host),
        policy => policy,
    };
    if mode == FetchMode::NoCors && !is_cors_safelisted_method(&method) {
        return Err(Error::new(ErrorKind::Blocked, "fetch: invalid no-cors method"));
    }

    let page_origin = base
        .as_ref()
        .map(Url::origin)
        .unwrap_or_else(Origin::new_opaque);
    let target_origin = resolved.origin();
    let same_origin = is_same_origin(&page_origin, &target_origin);
    let origin_str = page_origin.ascii_serialization();

    let done_flag = Arc::new(AtomicBool::new(false));
    {
        let mut active = host
            .fetches
            .lock()
            .map_err(|_| Error::new(ErrorKind::Other, "fetch table lock poisoned"))?;
        if let Some(existing) = active.get(&id) {
            if !existing.load(Ordering::SeqCst) {
                return Err(Error::new(
                    ErrorKind::Script,
                    format!("fetch: id {id} is already in flight"),
                ));
            }
        }
        active.insert(id, Arc::clone(&done_flag));
    }
    host.in_flight.set(host.in_flight.get().saturating_add(1));

    let tx = host.events_tx.clone();
    let fetches = Arc::clone(&host.fetches);
    let fetcher = Arc::clone(&host.fetcher);

    let mut preflight_hdrs = None;
    let mut fetch_policy = None;
    if kind == ResourceKind::Fetch && !local_data {
        headers.retain(|(k, v)| !is_forbidden_request_header(k) && !forbidden_override(k, v)
            && (mode != FetchMode::NoCors || (!k.eq_ignore_ascii_case("range") && is_cors_safelisted_request_header(k, v))));
        if !same_origin && mode == FetchMode::SameOrigin {
                finish_fetch(
                    &fetches,
                    &done_flag,
                    &tx,
                    id,
                    Err(Error::new(
                        ErrorKind::Blocked,
                        "CORS: cross-origin fetch blocked in same-origin mode",
                    )),
                );
                return Ok(Value::Undefined);
        }
        // Only author-supplied headers can cause a preflight.
        let unsafe_headers = preflight_headers_if_needed(&method, &headers);
        fetch_policy = Some(FetchPolicy {
            client_origin: origin_str.clone(), mode, credentials, redirect, cache,
            needs_preflight: unsafe_headers.is_some(),
        });
        if !same_origin && mode == FetchMode::Cors {
            preflight_hdrs = unsafe_headers;
            headers.push(("Origin".into(), origin_str.clone()));
        } else if !matches!(method.as_str(), "GET" | "HEAD") {
            let downgrade = base.as_ref().is_some_and(|u| u.scheme() == "https") && resolved.scheme() != "https";
            let hide = referrer_policy == "no-referrer" || (referrer_policy == "same-origin" && !same_origin)
                || (downgrade && matches!(referrer_policy, "" | "strict-origin" | "strict-origin-when-cross-origin" | "no-referrer-when-downgrade"));
            headers.push(("Origin".into(), if hide { "null".into() } else { origin_str.clone() }));
        }
        if let Some(value) = request_referrer(base.as_ref(), &resolved, referrer, referrer_policy) {
            headers.push(("Referer".into(), value));
        }
        for (name, value) in [("Accept", "*/*"), ("Accept-Language", "en-US")] {
            if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
                headers.push((name.into(), value.into()));
            }
        }
    }

    let actual_req = Request {
        url: resolved.to_string(),
        method: method.clone(),
        headers,
        body,
        kind,
        timeout_ms,
        fetch_policy,
    };

    if let Some(req_hdrs) = preflight_hdrs {
        let mut pf_headers = vec![
            ("Origin".into(), origin_str.clone()),
            ("Access-Control-Request-Method".into(), method.clone()),
        ];
        if !req_hdrs.is_empty() {
            pf_headers.push((
                "Access-Control-Request-Headers".into(),
                req_hdrs.join(", "),
            ));
        }
        let preflight_req = Request {
            url: resolved.to_string(),
            method: "OPTIONS".into(),
            headers: pf_headers,
            body: None,
            kind: ResourceKind::Fetch,
            timeout_ms,
            fetch_policy: Some(FetchPolicy {
                client_origin: origin_str.clone(), mode: FetchMode::Cors, credentials: CredentialsMode::Omit,
                redirect: RedirectMode::Error, cache: CacheMode::NoStore, needs_preflight: false,
            }),
        };
        let fetcher2 = Arc::clone(&fetcher);
        fetcher.fetch(
            preflight_req,
            Box::new(move |pf_res| {
                if done_flag.load(Ordering::SeqCst) {
                    return;
                }
                match pf_res.and_then(|r| {
                    validate_preflight_response(&r, &origin_str, &method, &req_hdrs, credentials)
                }) {
                    Err(e) => finish_fetch(&fetches, &done_flag, &tx, id, Err(e)),
                    Ok(()) => {
                        fetcher2.fetch(
                            actual_req,
                            Box::new(move |res| {
                                let final_res = res.and_then(|resp| {
                                    apply_response_cors(
                                        resp,
                                        &page_origin,
                                        &origin_str,
                                        same_origin,
                                        mode,
                                        credentials,
                                    )
                                });
                                finish_fetch(&fetches, &done_flag, &tx, id, final_res);
                            }),
                        );
                    }
                }
            }),
        );
    } else {
        fetcher.fetch(
            actual_req,
            Box::new(move |res| {
                let final_res = if kind == ResourceKind::Fetch && !local_data {
                    res.and_then(|resp| {
                        if redirect == RedirectMode::Manual && resp.status == 0 {
                            return Ok(Response { url: resp.url, ..Response::default() });
                        }
                        apply_response_cors(
                            resp,
                            &page_origin,
                            &origin_str,
                            same_origin,
                            mode,
                            credentials,
                        )
                    })
                } else {
                    res
                };
                finish_fetch(&fetches, &done_flag, &tx, id, final_res);
            }),
        );
    }

    Ok(Value::Undefined)
}

pub fn fetch_abort(host: &Host, args: &[Value]) -> Result<Value> {
    let id = arg_u32(args, 0, "fetch_abort")?;
    let flag = host
        .fetches
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&id));
    if let Some(done_flag) = flag {
        if !done_flag.swap(true, Ordering::SeqCst) {
            let _ = host.events_tx.send(HostEvent::FetchDone {
                id,
                result: Err(Error::new(
                    ErrorKind::Other,
                    "AbortError: The operation was aborted",
                )),
            });
        }
    }
    Ok(Value::Undefined)
}

fn is_http_url(url_str: &str) -> bool {
    Url::parse(url_str)
        .map(|u| matches!(u.scheme(), "http" | "https"))
        .unwrap_or(false)
}

pub fn cookie(host: &Host, _args: &[Value]) -> Result<Value> {
    let url = host.url.borrow().clone();
    if !is_http_url(&url) {
        return Ok(Value::Str(String::new()));
    }
    Ok(Value::Str(host.fetcher.cookies_for_script(&url)))
}

pub fn set_cookie(host: &Host, args: &[Value]) -> Result<Value> {
    let cookie_str = arg_str(args, 0, "set_cookie")?;
    let url = host.url.borrow().clone();
    if is_http_url(&url) {
        host.fetcher.set_cookie_from_script(&url, cookie_str);
    }
    Ok(Value::Undefined)
}

pub fn url_parse(_host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "url_parse")?;
    let base = arg_opt_str(args, 1, "url_parse")?;
    if let Some(Value::Str(encoding)) = args.get(2) {
        if !encoding.eq_ignore_ascii_case("utf-8") {
            return Ok(crate::url_ops::parse_document_url(s, base, encoding));
        }
    }
    Ok(parse_url(s, base))
}

pub fn url_set(_host: &Host, args: &[Value]) -> Result<Value> {
    let href = arg_str(args, 0, "url_set")?;
    let part = arg_str(args, 1, "url_set")?;
    let value = arg_str(args, 2, "url_set")?;
    set_url_part(href, part, value)
}
