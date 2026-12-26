use anvil_dom::{Document, NodeData};
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::*;
use anvil_webapi::ops_dom;
use anvil_webapi::Host;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

struct NoopFetcher;
impl Fetcher for NoopFetcher {
    fn fetch(&self, _req: Request, done: FetchCallback) {
        done(Err(Error::new(ErrorKind::Unsupported, "noop")));
    }
}

fn new_host() -> Rc<Host> {
    Host::new(
        Document::new(),
        "https://example.com/",
        Viewport::default(),
        Arc::new(NoopFetcher),
    )
}

fn as_node(v: &Value) -> Value {
    assert!(matches!(v, Value::Num(_)), "expected node num, got {v:?}");
    v.clone()
}

#[test]
fn registry_has_all_documented_dom_ops() {
    let expected: BTreeSet<&str> = [
        "create_element", "create_text", "create_comment", "create_instruction", "create_fragment",
        "node_type", "tag", "ns", "parent", "children", "next", "prev",
        "insert", "remove", "clone", "text", "set_style_rules", "set_text", "set_text_content",
        "attr", "attr_namespace", "set_attr", "remove_attr", "attrs",
        "inner_html", "outer_html", "set_inner_html", "parse_document", "parser_form_owner", "document_info",
        "query", "query_one", "matches", "closest", "contains", "position",
        "template", "attach_shadow", "shadow", "doctype",
        "take_mutations", "observe_mutations",
        "form_value", "checked", "set_checked", "set_form_value", "focused", "set_focused",
    ]
    .into_iter()
    .collect();

    let actual: Vec<&str> = ops_dom::OPS.iter().map(|(name, _)| *name).collect();
    let unique: BTreeSet<&str> = actual.iter().copied().collect();
    assert_eq!(actual.len(), unique.len(), "duplicate op names in ops_dom");
    assert_eq!(unique, expected);

    let host = new_host();
    let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
    ops_dom::register(&mut rt, &host);
}

#[test]
fn create_nodes_and_inspect_types_tags_namespaces() {
    let host = new_host();
    let div = ops_dom::create_element(&host, &[Value::Str("DIV".into()), Value::Null]).unwrap();
    let svg = ops_dom::create_element(
        &host,
        &[
            Value::Str("linearGradient".into()),
            Value::Str("http://www.w3.org/2000/svg".into()),
        ],
    )
    .unwrap();
    let math = ops_dom::create_element(
        &host,
        &[Value::Str("mi".into()), Value::Str("mathml".into())],
    )
    .unwrap();
    let txt = ops_dom::create_text(&host, &[Value::Str("hello".into())]).unwrap();
    let cmt = ops_dom::create_comment(&host, &[Value::Str("note".into())]).unwrap();
    let frag = ops_dom::create_fragment(&host, &[]).unwrap();

    assert_eq!(ops_dom::node_type(&host, &[Value::Num(0.0)]).unwrap(), Value::Num(9.0));
    assert_eq!(ops_dom::node_type(&host, &[div.clone()]).unwrap(), Value::Num(1.0));
    assert_eq!(ops_dom::node_type(&host, &[txt.clone()]).unwrap(), Value::Num(3.0));
    assert_eq!(ops_dom::node_type(&host, &[cmt.clone()]).unwrap(), Value::Num(8.0));
    assert_eq!(ops_dom::node_type(&host, &[frag.clone()]).unwrap(), Value::Num(11.0));

    assert_eq!(ops_dom::tag(&host, &[div.clone()]).unwrap(), Value::Str("div".into()));
    assert_eq!(ops_dom::ns(&host, &[div]).unwrap(), Value::Str("html".into()));
    assert_eq!(
        ops_dom::tag(&host, &[svg.clone()]).unwrap(),
        Value::Str("linearGradient".into())
    );
    assert_eq!(ops_dom::ns(&host, &[svg]).unwrap(), Value::Str("svg".into()));
    assert_eq!(ops_dom::ns(&host, &[math]).unwrap(), Value::Str("mathml".into()));
    assert_eq!(ops_dom::tag(&host, &[txt]).unwrap(), Value::Null);
    assert_eq!(ops_dom::ns(&host, &[cmt]).unwrap(), Value::Null);

    assert!(ops_dom::create_element(&host, &[Value::Str("".into()), Value::Null]).is_err());
    assert!(ops_dom::create_element(&host, &[Value::Str("bad tag".into()), Value::Null]).is_err());
    assert!(ops_dom::create_element(&host, &[Value::Str("1div".into()), Value::Null]).is_err());
    assert!(
        ops_dom::create_element(&host, &[Value::Str("div".into()), Value::Str("unknown".into())])
            .is_err()
    );
}

#[test]
fn tree_navigation_insert_remove_fragments_and_loops() {
    let host = new_host();
    let root = Value::Num(0.0);
    let a = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let b = ops_dom::create_element(&host, &[Value::Str("span".into())]).unwrap();
    let c = ops_dom::create_element(&host, &[Value::Str("p".into())]).unwrap();

    assert_eq!(ops_dom::insert(&host, &[root.clone(), a.clone(), Value::Null]).unwrap(), Value::Bool(true));
    assert_eq!(ops_dom::insert(&host, &[a.clone(), c.clone(), Value::Null]).unwrap(), Value::Bool(true));
    assert_eq!(ops_dom::insert(&host, &[a.clone(), b.clone(), c.clone()]).unwrap(), Value::Bool(true));

    assert_eq!(ops_dom::parent(&host, &[b.clone()]).unwrap(), a);
    assert_eq!(ops_dom::children(&host, &[a.clone()]).unwrap(), Value::List(vec![b.clone(), c.clone()]));
    assert_eq!(ops_dom::prev(&host, &[b.clone()]).unwrap(), Value::Null);
    assert_eq!(ops_dom::next(&host, &[b.clone()]).unwrap(), c);
    assert_eq!(ops_dom::prev(&host, &[c.clone()]).unwrap(), b);
    assert_eq!(ops_dom::next(&host, &[c.clone()]).unwrap(), Value::Null);

    // Loop prevention and Document insertion prevention
    assert_eq!(ops_dom::insert(&host, &[b.clone(), a.clone(), Value::Null]).unwrap(), Value::Bool(false));
    assert_eq!(ops_dom::insert(&host, &[b.clone(), b.clone(), Value::Null]).unwrap(), Value::Bool(false));
    let detached = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    assert_eq!(ops_dom::insert(&host, &[detached.clone(), root.clone(), Value::Null]).unwrap(), Value::Bool(false));

    // Reference node not a child of parent -> NotFound error
    assert!(ops_dom::insert(&host, &[a.clone(), detached.clone(), a.clone()]).is_err());

    // Text node cannot be a parent
    let txt = ops_dom::create_text(&host, &[Value::Str("x".into())]).unwrap();
    assert!(ops_dom::insert(&host, &[txt.clone(), detached.clone(), Value::Null]).is_err());

    // Fragment unpacks its children
    let frag = ops_dom::create_fragment(&host, &[]).unwrap();
    let f1 = ops_dom::create_element(&host, &[Value::Str("em".into())]).unwrap();
    let f2 = ops_dom::create_element(&host, &[Value::Str("strong".into())]).unwrap();
    ops_dom::insert(&host, &[frag.clone(), f1.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[frag.clone(), f2.clone(), Value::Null]).unwrap();
    assert_eq!(ops_dom::insert(&host, &[a.clone(), frag.clone(), c.clone()]).unwrap(), Value::Bool(true));
    assert_eq!(ops_dom::children(&host, &[frag]).unwrap(), Value::List(vec![]));
    assert_eq!(
        ops_dom::children(&host, &[a.clone()]).unwrap(),
        Value::List(vec![b.clone(), f1.clone(), f2.clone(), c.clone()])
    );

    ops_dom::remove(&host, &[f1.clone()]).unwrap();
    assert_eq!(ops_dom::parent(&host, &[f1]).unwrap(), Value::Null);
    assert_eq!(
        ops_dom::children(&host, &[a]).unwrap(),
        Value::List(vec![b, f2, c])
    );
}

#[test]
fn text_attributes_and_attrs_case_rules() {
    let host = new_host();
    let div = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let svg = ops_dom::create_element(&host, &[Value::Str("svg".into()), Value::Str("svg".into())]).unwrap();
    let t = ops_dom::create_text(&host, &[Value::Str("abc".into())]).unwrap();
    let c = ops_dom::create_comment(&host, &[Value::Str("cmt".into())]).unwrap();
    ops_dom::insert(&host, &[div.clone(), t.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[div.clone(), c.clone(), Value::Null]).unwrap();

    assert_eq!(ops_dom::text(&host, &[t.clone()]).unwrap(), Value::Str("abc".into()));
    assert_eq!(ops_dom::text(&host, &[c.clone()]).unwrap(), Value::Str("cmt".into()));
    assert_eq!(ops_dom::text(&host, &[div.clone()]).unwrap(), Value::Str("abc".into()));
    assert_eq!(ops_dom::text(&host, &[Value::Num(0.0)]).unwrap(), Value::Null);

    ops_dom::set_text(&host, &[t.clone(), Value::Str("xyz".into())]).unwrap();
    ops_dom::set_text(&host, &[c.clone(), Value::Str("new".into())]).unwrap();
    assert_eq!(ops_dom::text(&host, &[t]).unwrap(), Value::Str("xyz".into()));
    assert_eq!(ops_dom::text(&host, &[c]).unwrap(), Value::Str("new".into()));
    assert!(ops_dom::set_text(&host, &[div.clone(), Value::Str("nope".into())]).is_err());

    ops_dom::set_text_content(&host, &[div.clone(), Value::Str("replaced".into())]).unwrap();
    assert_eq!(ops_dom::text(&host, &[div.clone()]).unwrap(), Value::Str("replaced".into()));
    assert_eq!(ops_dom::children(&host, &[div.clone()]).unwrap().as_num(), None);
    if let Value::List(kids) = ops_dom::children(&host, &[div.clone()]).unwrap() {
        assert_eq!(kids.len(), 1);
    }
    // Setting empty string removes children without leaving an empty text node
    ops_dom::set_text_content(&host, &[div.clone(), Value::Str("".into())]).unwrap();
    assert_eq!(ops_dom::children(&host, &[div.clone()]).unwrap(), Value::List(vec![]));

    // HTML attrs lowercase; SVG attrs preserve case
    ops_dom::set_attr(&host, &[div.clone(), Value::Str("ID".into()), Value::Str("main".into())]).unwrap();
    assert_eq!(ops_dom::attr(&host, &[div.clone(), Value::Str("id".into())]).unwrap(), Value::Str("main".into()));
    assert_eq!(ops_dom::attr(&host, &[div.clone(), Value::Str("ID".into())]).unwrap(), Value::Str("main".into()));
    assert_eq!(
        ops_dom::attrs(&host, &[div.clone()]).unwrap(),
        Value::List(vec![Value::List(vec![Value::Str("id".into()), Value::Str("main".into())])])
    );
    ops_dom::remove_attr(&host, &[div.clone(), Value::Str("ID".into())]).unwrap();
    assert_eq!(ops_dom::attr(&host, &[div.clone(), Value::Str("id".into())]).unwrap(), Value::Null);

    ops_dom::set_attr(&host, &[svg.clone(), Value::Str("viewBox".into()), Value::Str("0 0 10 10".into())]).unwrap();
    assert_eq!(ops_dom::attr(&host, &[svg.clone(), Value::Str("viewBox".into())]).unwrap(), Value::Str("0 0 10 10".into()));
    assert_eq!(ops_dom::attr(&host, &[svg, Value::Str("viewbox".into())]).unwrap(), Value::Null);

    // Invalid attr names rejected
    assert!(ops_dom::set_attr(&host, &[div.clone(), Value::Str("".into()), Value::Str("1".into())]).is_err());
    assert!(ops_dom::set_attr(&host, &[div, Value::Str("a=b".into()), Value::Str("1".into())]).is_err());
}

#[test]
fn clone_shallow_deep_template_shadow_and_deep_nesting() {
    let host = new_host();
    let tpl = ops_dom::create_element(&host, &[Value::Str("template".into())]).unwrap();
    let tpl_content = ops_dom::template(&host, &[tpl.clone()]).unwrap();
    assert_eq!(ops_dom::node_type(&host, &[tpl_content.clone()]).unwrap(), Value::Num(11.0));
    let inner = ops_dom::create_element(&host, &[Value::Str("p".into())]).unwrap();
    ops_dom::set_text_content(&host, &[inner.clone(), Value::Str("inside".into())]).unwrap();
    ops_dom::insert(&host, &[tpl_content, inner, Value::Null]).unwrap();

    let deep_tpl = ops_dom::clone(&host, &[tpl.clone(), Value::Bool(true)]).unwrap();
    let deep_content = ops_dom::template(&host, &[deep_tpl]).unwrap();
    assert_eq!(ops_dom::text(&host, &[deep_content]).unwrap(), Value::Str("inside".into()));

    let shallow_tpl = ops_dom::clone(&host, &[tpl, Value::Bool(false)]).unwrap();
    let shallow_content = ops_dom::template(&host, &[shallow_tpl]).unwrap();
    assert_eq!(ops_dom::text(&host, &[shallow_content]).unwrap(), Value::Str("".into()));

    // Shadow root is not cloned
    let div = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let sr = ops_dom::attach_shadow(&host, &[div.clone()]).unwrap();
    assert_eq!(ops_dom::shadow(&host, &[div.clone()]).unwrap(), sr);
    assert!(ops_dom::attach_shadow(&host, &[div.clone()]).is_err()); // double attach fails
    let cloned_div = ops_dom::clone(&host, &[div, Value::Bool(true)]).unwrap();
    assert_eq!(ops_dom::shadow(&host, &[cloned_div]).unwrap(), Value::Null);

    // Disallowed shadow host
    let inp = ops_dom::create_element(&host, &[Value::Str("input".into())]).unwrap();
    assert!(ops_dom::attach_shadow(&host, &[inp]).is_err());
    // Custom element allows shadow host
    let ce = ops_dom::create_element(&host, &[Value::Str("my-widget".into())]).unwrap();
    assert!(matches!(ops_dom::attach_shadow(&host, &[ce]).unwrap(), Value::Num(_)));

    // Document clone is unsupported
    assert!(ops_dom::clone(&host, &[Value::Num(0.0), Value::Bool(false)]).is_err());

    // Hostile deep tree (5,000 levels) clones iteratively without stack overflow
    let top = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let mut cur = top.clone();
    for _ in 0..5_000 {
        let next = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
        ops_dom::insert(&host, &[cur, next.clone(), Value::Null]).unwrap();
        cur = next;
    }
    let leaf = ops_dom::create_text(&host, &[Value::Str("bottom".into())]).unwrap();
    ops_dom::insert(&host, &[cur, leaf, Value::Null]).unwrap();
    let cloned_deep = ops_dom::clone(&host, &[top, Value::Bool(true)]).unwrap();
    assert_eq!(ops_dom::text(&host, &[cloned_deep]).unwrap(), Value::Str("bottom".into()));
}

#[test]
fn contains_position_and_doctype() {
    let host = new_host();
    assert_eq!(ops_dom::doctype(&host, &[]).unwrap(), Value::Null);
    let dt_id = {
        let mut doc = host.doc.borrow_mut();
        let dt = doc.create(NodeData::Doctype {
            name: "html".into(),
            public_id: "-//W3C//DTD".into(),
            system_id: "about:legacy".into(),
        });
        doc.append(Document::ROOT, dt);
        dt
    };
    let dt_val = ops_dom::doctype(&host, &[]).unwrap();
    let Value::Map(m) = dt_val else { panic!("expected map") };
    assert_eq!(m.get("id"), Some(&Value::Num(dt_id.0 as f64)));
    assert_eq!(m.get("name"), Some(&Value::Str("html".into())));
    assert_eq!(m.get("publicId"), Some(&Value::Str("-//W3C//DTD".into())));
    assert_eq!(m.get("systemId"), Some(&Value::Str("about:legacy".into())));

    let root = Value::Num(0.0);
    let a = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let b = ops_dom::create_element(&host, &[Value::Str("p".into())]).unwrap();
    let c = ops_dom::create_element(&host, &[Value::Str("span".into())]).unwrap();
    let orphan = ops_dom::create_element(&host, &[Value::Str("section".into())]).unwrap();
    ops_dom::insert(&host, &[root, a.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[a.clone(), b.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[a.clone(), c.clone(), Value::Null]).unwrap();

    assert_eq!(ops_dom::contains(&host, &[a.clone(), a.clone()]).unwrap(), Value::Bool(true));
    assert_eq!(ops_dom::contains(&host, &[a.clone(), b.clone()]).unwrap(), Value::Bool(true));
    assert_eq!(ops_dom::contains(&host, &[b.clone(), a.clone()]).unwrap(), Value::Bool(false));
    assert_eq!(ops_dom::contains(&host, &[a.clone(), Value::Null]).unwrap(), Value::Bool(false));

    // compareDocumentPosition constants
    assert_eq!(ops_dom::position(&host, &[a.clone(), a.clone()]).unwrap(), Value::Num(0.0));
    assert_eq!(ops_dom::position(&host, &[a.clone(), b.clone()]).unwrap(), Value::Num(20.0)); // CONTAINED_BY | FOLLOWING
    assert_eq!(ops_dom::position(&host, &[b.clone(), a.clone()]).unwrap(), Value::Num(10.0)); // CONTAINS | PRECEDING
    assert_eq!(ops_dom::position(&host, &[b.clone(), c.clone()]).unwrap(), Value::Num(4.0)); // FOLLOWING
    assert_eq!(ops_dom::position(&host, &[c.clone(), b.clone()]).unwrap(), Value::Num(2.0)); // PRECEDING

    let d1 = ops_dom::position(&host, &[a.clone(), orphan.clone()]).unwrap().as_num().unwrap() as u32;
    let d2 = ops_dom::position(&host, &[orphan, a]).unwrap().as_num().unwrap() as u32;
    assert_ne!(d1 & 1, 0); // DISCONNECTED
    assert_ne!(d1 & 32, 0); // IMPLEMENTATION_SPECIFIC
    assert_ne!(d1 & 6, d2 & 6); // opposite PRECEDING/FOLLOWING direction
}

#[test]
fn mutations_recorded_only_when_observed_and_bounded() {
    let host = new_host();
    let div = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let p = ops_dom::create_element(&host, &[Value::Str("p".into())]).unwrap();
    let t = ops_dom::create_text(&host, &[Value::Str("hi".into())]).unwrap();

    // Observing is off by default
    ops_dom::insert(&host, &[Value::Num(0.0), div.clone(), Value::Null]).unwrap();
    ops_dom::set_attr(&host, &[div.clone(), Value::Str("class".into()), Value::Str("a".into())]).unwrap();
    assert_eq!(ops_dom::take_mutations(&host, &[]).unwrap(), Value::List(vec![]));

    // Turn on observation
    ops_dom::observe_mutations(&host, &[Value::Bool(true)]).unwrap();
    ops_dom::insert(&host, &[div.clone(), p.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[p.clone(), t.clone(), Value::Null]).unwrap();
    ops_dom::set_attr(&host, &[div.clone(), Value::Str("class".into()), Value::Str("b".into())]).unwrap();
    ops_dom::remove_attr(&host, &[div.clone(), Value::Str("class".into())]).unwrap();
    ops_dom::remove_attr(&host, &[div.clone(), Value::Str("missing".into())]).unwrap(); // no record
    ops_dom::set_text(&host, &[t.clone(), Value::Str("bye".into())]).unwrap();
    ops_dom::remove(&host, &[p.clone()]).unwrap();

    let Value::List(recs) = ops_dom::take_mutations(&host, &[]).unwrap() else {
        panic!("expected mutation list");
    };
    assert_eq!(recs.len(), 6);
    let types: Vec<&str> = recs
        .iter()
        .map(|r| match r {
            Value::Map(m) => m.get("type").unwrap().as_str().unwrap(),
            _ => panic!("expected map"),
        })
        .collect();
    assert_eq!(
        types,
        vec!["childList", "childList", "attributes", "attributes", "characterData", "childList"]
    );

    // Check old value on attribute change & characterData
    if let Value::Map(m) = &recs[2] {
        assert_eq!(m.get("name"), Some(&Value::Str("class".into())));
        assert_eq!(m.get("old"), Some(&Value::Str("a".into())));
    }
    if let Value::Map(m) = &recs[4] {
        assert_eq!(m.get("old"), Some(&Value::Str("hi".into())));
    }

    // Drained after take_mutations
    assert_eq!(ops_dom::take_mutations(&host, &[]).unwrap(), Value::List(vec![]));

    // Limit enforcement under hostile flood
    for i in 0..12_000 {
        ops_dom::set_attr(
            &host,
            &[div.clone(), Value::Str("data-i".into()), Value::Str(i.to_string())],
        )
        .unwrap();
    }
    let Value::List(capped) = ops_dom::take_mutations(&host, &[]).unwrap() else {
        panic!("expected list");
    };
    assert_eq!(capped.len(), 10_000);

    // Turning off clears queued mutations and stops recording
    ops_dom::set_attr(&host, &[div.clone(), Value::Str("x".into()), Value::Str("1".into())]).unwrap();
    ops_dom::observe_mutations(&host, &[Value::Bool(false)]).unwrap();
    ops_dom::set_attr(&host, &[div, Value::Str("x".into()), Value::Str("2".into())]).unwrap();
    assert_eq!(ops_dom::take_mutations(&host, &[]).unwrap(), Value::List(vec![]));
}

#[test]
fn form_values_focus_and_html_selector_hooks() {
    let host = new_host();
    let div = ops_dom::create_element(&host, &[Value::Str("div".into())]).unwrap();
    let inp = ops_dom::create_element(&host, &[Value::Str("input".into())]).unwrap();
    let ta = ops_dom::create_element(&host, &[Value::Str("textarea".into())]).unwrap();
    let cb = ops_dom::create_element(&host, &[Value::Str("input".into())]).unwrap();
    ops_dom::set_attr(&host, &[inp.clone(), Value::Str("value".into()), Value::Str("init".into())]).unwrap();
    ops_dom::set_text_content(&host, &[ta.clone(), Value::Str("body".into())]).unwrap();
    ops_dom::set_attr(&host, &[cb.clone(), Value::Str("type".into()), Value::Str("checkbox".into())]).unwrap();
    ops_dom::insert(&host, &[Value::Num(0.0), div.clone(), Value::Null]).unwrap();
    ops_dom::insert(&host, &[div.clone(), inp.clone(), Value::Null]).unwrap();

    assert_eq!(ops_dom::form_value(&host, &[inp.clone()]).unwrap(), Value::Str("init".into()));
    assert_eq!(ops_dom::form_value(&host, &[ta]).unwrap(), Value::Str("body".into()));
    assert_eq!(ops_dom::form_value(&host, &[cb]).unwrap(), Value::Str("on".into()));

    ops_dom::set_form_value(&host, &[inp.clone(), Value::Str("".into())]).unwrap();
    assert_eq!(ops_dom::form_value(&host, &[inp.clone()]).unwrap(), Value::Str("".into()));

    // Focus tracking and clearing on subtree removal
    assert_eq!(ops_dom::focused(&host, &[]).unwrap(), Value::Null);
    ops_dom::set_focused(&host, &[inp.clone()]).unwrap();
    assert_eq!(ops_dom::focused(&host, &[]).unwrap(), inp);
    ops_dom::remove(&host, &[div.clone()]).unwrap();
    assert_eq!(ops_dom::focused(&host, &[]).unwrap(), Value::Null);
    ops_dom::set_focused(&host, &[Value::Null]).unwrap();
    assert_eq!(ops_dom::focused(&host, &[]).unwrap(), Value::Null);

    // HTML ops & parse_document return well-typed values without panicking
    let frag = as_node(&ops_dom::parse_document(&host, &[Value::Str("<p>hi</p>".into())]).unwrap());
    assert_eq!(ops_dom::node_type(&host, &[frag]).unwrap(), Value::Num(11.0));
    assert!(matches!(ops_dom::inner_html(&host, &[div.clone()]).unwrap(), Value::Str(_)));
    assert!(matches!(ops_dom::outer_html(&host, &[div.clone()]).unwrap(), Value::Str(_)));
    ops_dom::set_inner_html(&host, &[div.clone(), Value::Str("<span>ok</span>".into())]).unwrap();
    assert!(ops_dom::set_inner_html(&host, &[Value::Num(0.0), Value::Str("x".into())]).is_err());

    // Selector ops check node id before calling anvil-css; closest on non-element returns Null
    let txt = ops_dom::create_text(&host, &[Value::Str("hi".into())]).unwrap();
    assert_eq!(ops_dom::closest(&host, &[txt, Value::Str("div".into())]).unwrap(), Value::Null);
    assert_eq!(
        ops_dom::query(&host, &[Value::Num(9999.0), Value::Str("div".into())])
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );
    assert_eq!(
        ops_dom::query_one(&host, &[Value::Num(9999.0), Value::Str("div".into())])
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );
    assert_eq!(
        ops_dom::matches(&host, &[Value::Num(9999.0), Value::Str("div".into())])
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );
}

#[test]
fn hostile_and_invalid_node_ids_never_panic() {
    let host = new_host();
    let bad_ids = [
        Value::Null,
        Value::Undefined,
        Value::Bool(true),
        Value::Str("0".into()),
        Value::Num(-1.0),
        Value::Num(1.5),
        Value::Num(f64::NAN),
        Value::Num(f64::INFINITY),
        Value::Num(f64::NEG_INFINITY),
        Value::Num(1e20),
        Value::Num(u32::MAX as f64),
        Value::Num(42.0),
    ];

    for bad in &bad_ids {
        assert!(ops_dom::node_type(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::tag(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::ns(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::parent(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::children(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::next(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::prev(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::remove(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::clone(&host, &[bad.clone(), Value::Bool(false)]).is_err());
        assert!(ops_dom::text(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::attr(&host, &[bad.clone(), Value::Str("id".into())]).is_err());
        assert!(ops_dom::set_attr(&host, &[bad.clone(), Value::Str("id".into()), Value::Str("1".into())]).is_err());
        assert!(ops_dom::remove_attr(&host, &[bad.clone(), Value::Str("id".into())]).is_err());
        assert!(ops_dom::attrs(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::inner_html(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::outer_html(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::template(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::attach_shadow(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::shadow(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::form_value(&host, &[bad.clone()]).is_err());
        assert!(ops_dom::set_form_value(&host, &[bad.clone(), Value::Str("x".into())]).is_err());
        assert!(ops_dom::position(&host, &[Value::Num(0.0), bad.clone()]).is_err());
        if !matches!(bad, Value::Null | Value::Undefined) {
            assert!(ops_dom::contains(&host, &[Value::Num(0.0), bad.clone()]).is_err());
            assert!(ops_dom::set_focused(&host, &[bad.clone()]).is_err());
        }
    }
    assert!(ops_dom::node_type(&host, &[]).is_err());
    assert!(ops_dom::insert(&host, &[Value::Num(0.0)]).is_err());
}
