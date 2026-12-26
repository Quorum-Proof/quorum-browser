use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use anvil_css::{computed_value, matches, query_all};
use anvil_dom::{Document, Element, NodeData};
use anvil_types::*;

fn el(doc: &mut Document, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
    let id = doc.create_element(tag);
    for &(k, v) in attrs {
        doc.set_attr(id, k, v);
    }
    doc.append(parent, id);
    id
}

fn el_ns(doc: &mut Document, parent: NodeId, tag: &str, ns: &'static str) -> NodeId {
    let id = doc.create(NodeData::Element(Element {
        tag: tag.to_string(),
        ns,
        ..Default::default()
    }));
    doc.append(parent, id);
    id
}

fn txt(doc: &mut Document, parent: NodeId, s: &str) -> NodeId {
    let id = doc.create_text(s);
    doc.append(parent, id);
    id
}

fn cmt(doc: &mut Document, parent: NodeId, s: &str) -> NodeId {
    let id = doc.create(NodeData::Comment(s.into()));
    doc.append(parent, id);
    id
}

fn assert_parse_err(doc: &Document, sel: &str) {
    let err = query_all(doc, Document::ROOT, sel).expect_err(&format!("expected Err for `{sel}`"));
    assert_eq!(err.kind, ErrorKind::Parse, "expected Parse error for `{sel}`, got {err:?}");
    let err2 = matches(doc, Document::ROOT, sel).expect_err(&format!("expected Err for `{sel}`"));
    assert_eq!(err2.kind, ErrorKind::Parse, "expected Parse error for `{sel}`, got {err2:?}");
}

// =========================================================================
// 1. Fast paths, basic selectors, namespaces, comments, quirks
// =========================================================================

#[test]
fn fast_path_id_query() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[]);
    let d1 = el(&mut doc, html, "div", &[("id", "hero")]);
    let _d2 = el(&mut doc, html, "div", &[("id", "other")]);
    assert_eq!(query_all(&doc, Document::ROOT, "#hero").unwrap(), vec![d1]);
    assert_eq!(query_all(&doc, Document::ROOT, "  #hero\t").unwrap(), vec![d1]);
}

#[test]
fn fast_path_class_query() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[]);
    let d1 = el(&mut doc, html, "div", &[("class", "card primary")]);
    let p1 = el(&mut doc, d1, "p", &[("class", "lead\tprimary")]);
    let _d2 = el(&mut doc, html, "div", &[("class", "primary-alt")]);
    assert_eq!(query_all(&doc, Document::ROOT, ".primary").unwrap(), vec![d1, p1]);
}

#[test]
fn fast_path_tag_query_case_insensitive_html() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[]);
    let d1 = el(&mut doc, html, "div", &[]);
    let d2 = el(&mut doc, d1, "div", &[]);
    assert_eq!(query_all(&doc, Document::ROOT, "div").unwrap(), vec![d1, d2]);
    assert_eq!(query_all(&doc, Document::ROOT, "DIV").unwrap(), vec![d1, d2]);
    // `query_all` excludes the root element itself
    assert_eq!(query_all(&doc, d1, "div").unwrap(), vec![d2]);
}

#[test]
fn universal_selector_matches_all_descendant_elements() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "span", &[]);
    txt(&mut doc, root, "text ignored");
    cmt(&mut doc, root, "comment ignored");
    let b = el(&mut doc, a, "em", &[]);
    assert_eq!(query_all(&doc, root, "*").unwrap(), vec![a, b]);
}

#[test]
fn compound_selector_combines_tag_id_classes() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "x"), ("class", "a b c")]);
    let b = el(&mut doc, root, "span", &[("class", "a b")]);
    assert_eq!(query_all(&doc, root, "div.a.b#x").unwrap(), vec![a]);
    assert!(matches(&doc, a, "div#x.c.a").unwrap());
    assert!(!matches(&doc, b, "div.a.b").unwrap());
    assert_eq!(query_all(&doc, root, "*.a.b").unwrap(), vec![a, b]);
}

#[test]
fn selector_list_document_order_without_duplicates() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "a", &[("id", "first"), ("class", "x")]);
    let b = el(&mut doc, root, "b", &[("class", "x")]);
    let c = el(&mut doc, root, "c", &[("id", "last")]);
    assert_eq!(query_all(&doc, root, "#last, .x, a, #first, c, #last").unwrap(), vec![a, b, c]);
}

#[test]
fn quirks_mode_id_and_class_matching() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let item = el(&mut doc, root, "span", &[("id", "MyId"), ("class", "MyClass")]);
    assert!(!matches(&doc, item, "#myid").unwrap());
    assert!(!matches(&doc, item, ".myclass").unwrap());
    doc.quirks = true;
    assert!(matches(&doc, item, "#myid").unwrap());
    assert!(matches(&doc, item, ".myclass").unwrap());
    assert_eq!(query_all(&doc, root, "#myid").unwrap(), vec![item]);
    assert_eq!(query_all(&doc, root, ".myclass").unwrap(), vec![item]);
}

#[test]
fn svg_tag_case_sensitivity() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let svg = el_ns(&mut doc, root, "linearGradient", "svg");
    assert!(matches(&doc, svg, "linearGradient").unwrap());
    assert!(!matches(&doc, svg, "lineargradient").unwrap());
}

#[test]
fn namespace_any_and_empty_prefixes() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let svg = el_ns(&mut doc, root, "rect", "svg");
    let no_ns = el_ns(&mut doc, root, "box", "");
    assert!(matches(&doc, svg, "*|rect").unwrap());
    assert!(matches(&doc, svg, "*|*").unwrap());
    assert!(!matches(&doc, svg, "|rect").unwrap());
    assert!(matches(&doc, no_ns, "|box").unwrap());
    assert!(matches(&doc, no_ns, "|*").unwrap());
    assert!(!matches(&doc, root, "|div").unwrap());
}

#[test]
fn non_element_nodes_return_false_and_validate_selector() {
    let mut doc = Document::new();
    let div = el(&mut doc, Document::ROOT, "div", &[]);
    let t = txt(&mut doc, div, "hi");
    let c = cmt(&mut doc, div, "c");
    assert!(!matches(&doc, t, "*").unwrap());
    assert!(!matches(&doc, c, "*").unwrap());
    assert!(!matches(&doc, Document::ROOT, "*").unwrap());
    assert_eq!(matches(&doc, t, "div >").unwrap_err().kind, ErrorKind::Parse);
}

#[test]
fn comments_in_selectors_and_combinator_boundaries() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p = el(&mut doc, root, "p", &[("class", "ok")]);
    assert_eq!(
        query_all(&doc, Document::ROOT, "/* lead */ div /* desc */ p/*c*/.ok /* end */").unwrap(),
        vec![p]
    );
    assert_eq!(query_all(&doc, Document::ROOT, "div>/*c*/p").unwrap(), vec![p]);
    assert_eq!(query_all(&doc, Document::ROOT, "div /*c*/.ok").unwrap(), vec![p]);
    assert_parse_err(&doc, "div/*no-ws*/p");
}

#[test]
fn detached_subtree_query_all() {
    let mut doc = Document::new();
    let frag = doc.create_element("section");
    let item = el(&mut doc, frag, "p", &[("class", "detached")]);
    assert_eq!(query_all(&doc, frag, ".detached").unwrap(), vec![item]);
    assert_eq!(query_all(&doc, frag, ":scope > p").unwrap(), vec![item]);
}

// =========================================================================
// 2. Combinators
// =========================================================================

#[test]
fn combinator_descendant_basic() {
    let mut doc = Document::new();
    let s = el(&mut doc, Document::ROOT, "section", &[]);
    let d = el(&mut doc, s, "div", &[]);
    let p1 = el(&mut doc, d, "p", &[]);
    let p2 = el(&mut doc, s, "p", &[]);
    assert_eq!(query_all(&doc, Document::ROOT, "section p").unwrap(), vec![p1, p2]);
    assert_eq!(query_all(&doc, Document::ROOT, "section div p").unwrap(), vec![p1]);
}

#[test]
fn combinator_child_basic() {
    let mut doc = Document::new();
    let s = el(&mut doc, Document::ROOT, "section", &[]);
    let d = el(&mut doc, s, "div", &[]);
    let p1 = el(&mut doc, d, "p", &[]);
    let p2 = el(&mut doc, s, "p", &[]);
    assert_eq!(query_all(&doc, Document::ROOT, "section > p").unwrap(), vec![p2]);
    assert_eq!(query_all(&doc, Document::ROOT, "section>div>p").unwrap(), vec![p1]);
}

#[test]
fn combinator_next_sibling_basic() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let a = el(&mut doc, ul, "li", &[("class", "a")]);
    let b = el(&mut doc, ul, "li", &[("class", "b")]);
    let c = el(&mut doc, ul, "li", &[("class", "c")]);
    assert_eq!(query_all(&doc, ul, ".a + li").unwrap(), vec![b]);
    assert_eq!(query_all(&doc, ul, "li + li").unwrap(), vec![b, c]);
    assert!(!matches(&doc, a, "li + li").unwrap());
    assert!(!matches(&doc, c, ".a + .c").unwrap());
}

#[test]
fn combinator_next_sibling_skips_text_and_comments() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let _a = el(&mut doc, ul, "h2", &[]);
    txt(&mut doc, ul, "whitespace");
    cmt(&mut doc, ul, "comment");
    let b = el(&mut doc, ul, "p", &[]);
    assert_eq!(query_all(&doc, ul, "h2 + p").unwrap(), vec![b]);
}

#[test]
fn combinator_subsequent_sibling_basic() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let _h = el(&mut doc, ul, "h2", &[]);
    let p1 = el(&mut doc, ul, "p", &[]);
    let _d = el(&mut doc, ul, "div", &[]);
    let p2 = el(&mut doc, ul, "p", &[]);
    assert_eq!(query_all(&doc, ul, "h2 ~ p").unwrap(), vec![p1, p2]);
    assert_eq!(query_all(&doc, ul, "div ~ p").unwrap(), vec![p2]);
    assert_eq!(query_all(&doc, ul, "p ~ h2").unwrap(), vec![]);
}

#[test]
fn combinator_mixed_chain() {
    let mut doc = Document::new();
    let main = el(&mut doc, Document::ROOT, "main", &[]);
    let _hdr = el(&mut doc, main, "header", &[]);
    let art = el(&mut doc, main, "article", &[]);
    let p1 = el(&mut doc, art, "p", &[]);
    let p2 = el(&mut doc, art, "p", &[("class", "hit")]);
    assert_eq!(
        query_all(&doc, Document::ROOT, "main > header + article p + p.hit").unwrap(),
        vec![p2]
    );
    assert_eq!(
        query_all(&doc, Document::ROOT, "main > header ~ article > p").unwrap(),
        vec![p1, p2]
    );
}

// =========================================================================
// 3. Attribute selectors & flags
// =========================================================================

#[test]
fn attr_presence() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "a", &[("href", "")]);
    let _b = el(&mut doc, root, "a", &[]);
    assert_eq!(query_all(&doc, root, "[href]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[HREF]").unwrap(), vec![a]);
}

#[test]
fn attr_equals_ident_and_strings() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("data-k", "Val")]);
    let b = el(&mut doc, root, "div", &[("data-k", "val")]);
    assert_eq!(query_all(&doc, root, "[data-k=Val]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[data-k='val']").unwrap(), vec![b]);
    assert_eq!(query_all(&doc, root, "[ data-k = \"Val\" ]").unwrap(), vec![a]);
}

#[test]
fn attr_includes_tilde_whitespace_words() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "p", &[("data-tags", "alpha beta\tgamma\ndelta")]);
    let _b = el(&mut doc, root, "p", &[("data-tags", "alphabet")]);
    assert_eq!(query_all(&doc, root, "[data-tags~=beta]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[data-tags~=delta]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[data-tags~=alpha]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[data-tags~=\"\"]").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, "[data-tags~=\"alpha beta\"]").unwrap(), vec![]);
}

#[test]
fn attr_dash_match_pipe() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "p", &[("data-l", "en")]);
    let b = el(&mut doc, root, "p", &[("data-l", "en-US")]);
    let _c = el(&mut doc, root, "p", &[("data-l", "english")]);
    assert_eq!(query_all(&doc, root, "[data-l|=en]").unwrap(), vec![a, b]);
}

#[test]
fn attr_prefix_caret() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "a", &[("href", "https://anvil.dev")]);
    let _b = el(&mut doc, root, "a", &[("href", "http://anvil.dev")]);
    assert_eq!(query_all(&doc, root, "[href^=\"https://\"]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[href^=\"\"]").unwrap(), vec![]);
}

#[test]
fn attr_suffix_dollar() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "a", &[("href", "/doc.pdf")]);
    let _b = el(&mut doc, root, "a", &[("href", "/doc.png")]);
    assert_eq!(query_all(&doc, root, "[href$=\".pdf\"]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[href$=\"\"]").unwrap(), vec![]);
}

#[test]
fn attr_substring_star() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "a", &[("href", "https://example.com/guide/intro")]);
    assert_eq!(query_all(&doc, root, "[href*=\"guide\"]").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, "[href*=\"\"]").unwrap(), vec![]);
}

#[test]
fn attr_case_insensitive_flag_i() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("data-role", "AdminPanel")]);
    assert!(!matches(&doc, a, "[data-role=\"adminpanel\"]").unwrap());
    assert!(matches(&doc, a, "[data-role=\"adminpanel\" i]").unwrap());
    assert!(matches(&doc, a, "[data-role=\"adminpanel\"I]").unwrap()); // no space after quote
    assert!(matches(&doc, a, "[data-role^=\"admin\" i]").unwrap());
    assert!(matches(&doc, a, "[data-role$=\"PANEL\" i]").unwrap());
    assert!(matches(&doc, a, "[data-role*=\"minP\" i]").unwrap());
}

#[test]
fn attr_case_sensitive_flag_s_overrides_html_default_ci() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let inp = el(&mut doc, root, "input", &[("type", "text")]);
    assert!(matches(&doc, inp, "[type=\"TEXT\"]").unwrap());
    assert!(!matches(&doc, inp, "[type=\"TEXT\" s]").unwrap());
    assert!(matches(&doc, inp, "[type=\"text\"S]").unwrap());
}

#[test]
fn attr_namespace_wildcards() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("data-x", "1")]);
    assert!(matches(&doc, a, "[*|data-x=\"1\"]").unwrap());
    assert!(matches(&doc, a, "[|data-x=\"1\"]").unwrap());
}

// =========================================================================
// 4. Escapes
// =========================================================================

#[test]
fn escape_hex_leading_digit_id_and_class() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "123"), ("class", "1st")]);
    assert_eq!(query_all(&doc, root, r"#\31 23").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, r".\31 st").unwrap(), vec![a]);
}

#[test]
fn escape_punctuation_in_class_and_attr() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("class", "hover:bg-red-500 w-1/2"), ("data-a=b", "x\"y")]);
    assert_eq!(query_all(&doc, root, r".hover\:bg-red-500.w-1\/2").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, r#"[data-a\=b="x\"y"]"#).unwrap(), vec![a]);
}

#[test]
fn escape_six_hex_digits_and_unicode_emoji() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "1a"), ("class", "😀")]);
    assert_eq!(query_all(&doc, root, r"#\000031a").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, root, r".\1f600").unwrap(), vec![a]);
}

#[test]
fn escape_in_tag_pseudo_and_string_line_continuation() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("data-s", "ab")]);
    assert!(matches(&doc, a, r"\64 iv").unwrap());
    assert!(matches(&doc, a, "[data-s=\"a\\\nb\"]").unwrap());
    assert!(matches(&doc, a, r":\65 mpty").unwrap());
}

#[test]
fn escape_out_of_range_hex_becomes_replacement_char() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "\u{FFFD}")]);
    assert!(matches(&doc, a, r"#\0").unwrap());
    assert!(matches(&doc, a, r"#\110000").unwrap());
    assert!(matches(&doc, a, r"#\d800").unwrap());
}

// =========================================================================
// 5. :is, :where, :not, :has
// =========================================================================

#[test]
fn pseudo_is_matches_any() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let h1 = el(&mut doc, root, "h1", &[]);
    let h2 = el(&mut doc, root, "h2", &[]);
    let _p = el(&mut doc, root, "p", &[]);
    assert_eq!(query_all(&doc, root, ":is(h1, h2)").unwrap(), vec![h1, h2]);
}

#[test]
fn pseudo_is_forgiving_drops_invalid_branches() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let h1 = el(&mut doc, root, "h1", &[]);
    assert_eq!(query_all(&doc, root, ":is(h1, :bogus, #123, ::before)").unwrap(), vec![h1]);
    assert_eq!(query_all(&doc, root, ":is(:bogus)").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, ":is()").unwrap(), vec![]);
}

#[test]
fn pseudo_where_matches_and_is_forgiving() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p = el(&mut doc, root, "p", &[("class", "lead")]);
    assert_eq!(query_all(&doc, root, ":where(div > p.lead, :unknown)").unwrap(), vec![p]);
    assert_eq!(query_all(&doc, root, ":where()").unwrap(), vec![]);
}

#[test]
fn pseudo_not_accepts_complex_selector_list() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "section", &[]);
    let a = el(&mut doc, root, "p", &[("class", "a")]);
    let b = el(&mut doc, root, "p", &[("class", "b")]);
    let c = el(&mut doc, root, "p", &[("class", "c")]);
    assert_eq!(query_all(&doc, root, "p:not(.a, .b)").unwrap(), vec![c]);
    assert_eq!(query_all(&doc, root, "p:not(section > .c)").unwrap(), vec![a, b]);
}

#[test]
fn pseudo_has_descendant() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "main", &[]);
    let c1 = el(&mut doc, root, "article", &[]);
    let w = el(&mut doc, c1, "div", &[]);
    let _img = el(&mut doc, w, "img", &[]);
    let _c2 = el(&mut doc, root, "article", &[]);
    assert_eq!(query_all(&doc, root, "article:has(img)").unwrap(), vec![c1]);
    assert!(matches(&doc, c1, "article:has(img)").unwrap());
    assert!(!matches(&doc, _c2, "article:has(img)").unwrap());
}

#[test]
fn pseudo_has_direct_child() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "main", &[]);
    let c1 = el(&mut doc, root, "article", &[]);
    let _img1 = el(&mut doc, c1, "img", &[]);
    let c2 = el(&mut doc, root, "article", &[]);
    let w = el(&mut doc, c2, "div", &[]);
    let _img2 = el(&mut doc, w, "img", &[]);
    assert_eq!(query_all(&doc, root, "article:has(> img)").unwrap(), vec![c1]);
    assert!(matches(&doc, c1, "article:has(> img)").unwrap());
    assert!(!matches(&doc, c2, "article:has(> img)").unwrap());
}

#[test]
fn pseudo_has_next_and_subsequent_siblings() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "main", &[]);
    let a1 = el(&mut doc, root, "article", &[]);
    let a2 = el(&mut doc, root, "article", &[]);
    let _footer = el(&mut doc, root, "footer", &[]);
    assert_eq!(query_all(&doc, root, "article:has(+ footer)").unwrap(), vec![a2]);
    assert_eq!(query_all(&doc, root, "article:has(~ footer)").unwrap(), vec![a1, a2]);
    assert!(matches(&doc, a2, "article:has(+ footer)").unwrap());
    assert!(!matches(&doc, a1, "article:has(+ footer)").unwrap());
    assert!(matches(&doc, a1, "article:has(~ footer)").unwrap());
}

#[test]
fn pseudo_has_multi_step_combinators_and_anchor_isolation() {
    let mut doc = Document::new();
    let sec = el(&mut doc, Document::ROOT, "section", &[]);
    let d1 = el(&mut doc, sec, "div", &[]);
    let p1 = el(&mut doc, d1, "p", &[]);
    let _span = el(&mut doc, p1, "span", &[]);
    let d2 = el(&mut doc, sec, "div", &[]);
    let _em = el(&mut doc, d2, "em", &[]);

    // `d1` is inside `sec`, NOT containing `sec`, so `d1` must NOT match `div:has(section p)`!
    assert!(!matches(&doc, d1, "div:has(section p)").unwrap());
    assert_eq!(query_all(&doc, Document::ROOT, "div:has(section p)").unwrap(), vec![]);
    // Sibling then child: `d1` has next sibling `d2` with child `em`
    assert!(matches(&doc, d1, "div:has(+ div > em)").unwrap());
    assert_eq!(query_all(&doc, sec, "div:has(+ div > em)").unwrap(), vec![d1]);
    // Nested child chain inside :has
    assert!(matches(&doc, sec, "section:has(> div > p > span)").unwrap());
    // :has with comma list
    assert_eq!(query_all(&doc, sec, "div:has(span, em)").unwrap(), vec![d1, d2]);
}

#[test]
fn pseudo_has_combined_with_not_and_forgiving_is() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "main", &[]);
    let a1 = el(&mut doc, root, "article", &[]);
    let _img = el(&mut doc, a1, "img", &[]);
    let a2 = el(&mut doc, root, "article", &[]);
    let _p = el(&mut doc, a2, "p", &[]);

    assert_eq!(query_all(&doc, root, "article:not(:has(img))").unwrap(), vec![a2]);
    // Forgiving :is inside :has drops nested :has, keeps valid `img`
    assert_eq!(query_all(&doc, root, "article:has(> :is(:has(span), img))").unwrap(), vec![a1]);
    // Direct nested :has is forbidden
    assert_parse_err(&doc, "article:has(:has(img))");
    assert_parse_err(&doc, "article:has(:not(:has(img)))");
}

// =========================================================================
// 6. Tree-structural pseudo-classes & :nth-* with `of`
// =========================================================================

#[test]
fn pseudo_root_matches_only_document_element() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let detached = doc.create_element("div");
    assert!(matches(&doc, html, ":root").unwrap());
    assert!(!matches(&doc, body, ":root").unwrap());
    assert!(!matches(&doc, detached, ":root").unwrap());
    assert_eq!(query_all(&doc, Document::ROOT, ":root").unwrap(), vec![html]);
}

#[test]
fn pseudo_empty_ignores_comments_and_empty_text_not_whitespace() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let e1 = el(&mut doc, root, "div", &[]);
    let e2 = el(&mut doc, root, "div", &[]);
    cmt(&mut doc, e2, "ok");
    txt(&mut doc, e2, "");
    let e3 = el(&mut doc, root, "div", &[]);
    txt(&mut doc, e3, " ");
    let e4 = el(&mut doc, root, "div", &[]);
    let _span = el(&mut doc, e4, "span", &[]);
    assert_eq!(query_all(&doc, root, "div:empty").unwrap(), vec![e1, e2]);
    assert!(!matches(&doc, e3, ":empty").unwrap());
    assert!(!matches(&doc, e4, ":empty").unwrap());
}

#[test]
fn pseudo_first_last_only_child() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    txt(&mut doc, root, "ignored");
    let a = el(&mut doc, root, "p", &[]);
    let _b = el(&mut doc, root, "span", &[]);
    let c = el(&mut doc, root, "section", &[]);
    let solo = el(&mut doc, c, "em", &[]);
    let detached = doc.create_element("div");

    assert_eq!(query_all(&doc, root, ":first-child").unwrap(), vec![a, solo]);
    assert_eq!(query_all(&doc, root, ":last-child").unwrap(), vec![c, solo]);
    assert_eq!(query_all(&doc, root, ":only-child").unwrap(), vec![solo]);
    assert!(!matches(&doc, detached, ":first-child").unwrap());
    assert!(!matches(&doc, detached, ":last-child").unwrap());
    assert!(!matches(&doc, detached, ":only-child").unwrap());
}

#[test]
fn pseudo_first_last_only_of_type() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p1 = el(&mut doc, root, "p", &[]);
    let s1 = el(&mut doc, root, "span", &[]);
    let p2 = el(&mut doc, root, "p", &[]);
    assert_eq!(query_all(&doc, root, "p:first-of-type").unwrap(), vec![p1]);
    assert_eq!(query_all(&doc, root, "p:last-of-type").unwrap(), vec![p2]);
    assert_eq!(query_all(&doc, root, "span:only-of-type").unwrap(), vec![s1]);
    assert_eq!(query_all(&doc, root, "p:only-of-type").unwrap(), vec![]);
}

#[test]
fn pseudo_nth_child_keywords_and_integers() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let items: Vec<NodeId> = (0..6).map(|_| el(&mut doc, ul, "li", &[])).collect();
    assert_eq!(query_all(&doc, ul, "li:nth-child(odd)").unwrap(), vec![items[0], items[2], items[4]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(EVEN)").unwrap(), vec![items[1], items[3], items[5]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(3)").unwrap(), vec![items[2]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(+3)").unwrap(), vec![items[2]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(0)").unwrap(), vec![]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(-1)").unwrap(), vec![]);
}

#[test]
fn pseudo_nth_child_an_plus_b_spacing_and_signs() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let items: Vec<NodeId> = (0..6).map(|_| el(&mut doc, ul, "li", &[])).collect();
    let odd = vec![items[0], items[2], items[4]];
    for expr in ["2n+1", "2n + 1", "2n+ 1", "2n +1", "2n-1", "2n - 1", "2n- 1", "2n -1", "2N+1"] {
        assert_eq!(query_all(&doc, ul, &format!("li:nth-child({expr})")).unwrap(), odd, "{expr}");
    }
    assert_eq!(query_all(&doc, ul, "li:nth-child(-n+3)").unwrap(), vec![items[0], items[1], items[2]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(-2n + 5)").unwrap(), odd);
    assert_eq!(query_all(&doc, ul, "li:nth-child(3n+2)").unwrap(), vec![items[1], items[4]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(n)").unwrap(), items);
}

#[test]
fn pseudo_nth_last_child() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let items: Vec<NodeId> = (0..5).map(|_| el(&mut doc, ul, "li", &[])).collect();
    assert_eq!(query_all(&doc, ul, "li:nth-last-child(1)").unwrap(), vec![items[4]]);
    assert_eq!(query_all(&doc, ul, "li:nth-last-child(-n+2)").unwrap(), vec![items[3], items[4]]);
    assert_eq!(query_all(&doc, ul, "li:nth-last-child(even)").unwrap(), vec![items[1], items[3]]);
}

#[test]
fn pseudo_nth_child_of_selector() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let a = el(&mut doc, ul, "li", &[("class", "hi")]);
    let b = el(&mut doc, ul, "li", &[]);
    let c = el(&mut doc, ul, "li", &[("class", "hi")]);
    let _d = el(&mut doc, ul, "li", &[]);
    let e = el(&mut doc, ul, "li", &[("class", "hi")]);
    let f = el(&mut doc, ul, "li", &[("class", "hi")]);

    assert_eq!(query_all(&doc, ul, "li:nth-child(2n of .hi)").unwrap(), vec![c, f]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(odd OF .hi)").unwrap(), vec![a, e]);
    assert_eq!(query_all(&doc, ul, r"li:nth-child(1 \6f f .hi)").unwrap(), vec![a]);
    assert_eq!(query_all(&doc, ul, "li:nth-last-child(2 of .hi)").unwrap(), vec![e]);
    assert!(!matches(&doc, b, "li:nth-child(n of .hi)").unwrap());
}

#[test]
fn pseudo_nth_of_type_and_last_of_type() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p1 = el(&mut doc, root, "p", &[]);
    let s1 = el(&mut doc, root, "span", &[]);
    let p2 = el(&mut doc, root, "p", &[]);
    let s2 = el(&mut doc, root, "span", &[]);
    let p3 = el(&mut doc, root, "p", &[]);
    assert_eq!(query_all(&doc, root, "p:nth-of-type(2)").unwrap(), vec![p2]);
    assert_eq!(query_all(&doc, root, "p:nth-last-of-type(2)").unwrap(), vec![p2]);
    assert_eq!(query_all(&doc, root, "span:nth-of-type(even)").unwrap(), vec![s2]);
    assert_eq!(query_all(&doc, root, ":nth-of-type(1)").unwrap(), vec![p1, s1]);
    assert_eq!(query_all(&doc, root, "p:nth-of-type(3)").unwrap(), vec![p3]);
}

// =========================================================================
// 7. Form, link, lang, dir, defined, scope, host, target, pseudo-elements
// =========================================================================

#[test]
fn pseudo_checked_checkbox_radio_option() {
    let mut doc = Document::new();
    let form = el(&mut doc, Document::ROOT, "form", &[]);
    let cb = el(&mut doc, form, "input", &[("type", "checkbox"), ("checked", "")]);
    let rd = el(&mut doc, form, "input", &[("type", "radio"), ("checked", "checked")]);
    let rd_off = el(&mut doc, form, "input", &[("type", "radio")]);
    let text = el(&mut doc, form, "input", &[("type", "text"), ("checked", "")]);
    let sel = el(&mut doc, form, "select", &[]);
    let opt = el(&mut doc, sel, "option", &[("selected", "")]);
    assert_eq!(query_all(&doc, form, ":checked").unwrap(), vec![cb, rd, opt]);
    assert!(!matches(&doc, rd_off, ":checked").unwrap());
    assert!(!matches(&doc, text, ":checked").unwrap());
}

#[test]
fn pseudo_disabled_and_enabled_including_fieldset_legend_and_optgroup() {
    let mut doc = Document::new();
    let form = el(&mut doc, Document::ROOT, "form", &[]);
    let sel = el(&mut doc, form, "select", &[]);
    let og = el(&mut doc, sel, "optgroup", &[("disabled", "")]);
    let opt_dis = el(&mut doc, og, "option", &[]);
    let opt_ok = el(&mut doc, sel, "option", &[]);
    let fs = el(&mut doc, form, "fieldset", &[("disabled", "")]);
    let leg1 = el(&mut doc, fs, "legend", &[]);
    let btn_leg1 = el(&mut doc, leg1, "button", &[]);
    let leg2 = el(&mut doc, fs, "legend", &[]);
    let btn_leg2 = el(&mut doc, leg2, "button", &[]);
    let inp_fs = el(&mut doc, fs, "input", &[]);
    let div = el(&mut doc, form, "div", &[("disabled", "")]);

    assert!(matches(&doc, opt_dis, ":disabled").unwrap());
    assert!(matches(&doc, opt_ok, ":enabled").unwrap());
    assert!(!matches(&doc, btn_leg1, ":disabled").unwrap());
    assert!(matches(&doc, btn_leg1, ":enabled").unwrap());
    assert!(matches(&doc, btn_leg2, ":disabled").unwrap()); // only FIRST legend is exempt!
    assert!(matches(&doc, inp_fs, ":disabled").unwrap());
    assert!(!matches(&doc, div, ":disabled").unwrap());
    assert!(!matches(&doc, div, ":enabled").unwrap());
}

#[test]
fn pseudo_required_and_optional() {
    let mut doc = Document::new();
    let form = el(&mut doc, Document::ROOT, "form", &[]);
    let i_req = el(&mut doc, form, "input", &[("type", "email"), ("required", "")]);
    let i_opt = el(&mut doc, form, "input", &[("type", "text")]);
    let i_hid = el(&mut doc, form, "input", &[("type", "hidden"), ("required", "")]);
    let sel = el(&mut doc, form, "select", &[("required", "")]);
    let ta = el(&mut doc, form, "textarea", &[]);
    let div = el(&mut doc, form, "div", &[("required", "")]);

    assert_eq!(query_all(&doc, form, ":required").unwrap(), vec![i_req, sel]);
    assert!(matches(&doc, i_opt, ":optional").unwrap());
    assert!(matches(&doc, ta, ":optional").unwrap());
    assert!(!matches(&doc, i_hid, ":required").unwrap());
    assert!(!matches(&doc, div, ":required").unwrap());
    assert!(!matches(&doc, div, ":optional").unwrap());
}

#[test]
fn pseudo_read_only_and_read_write_and_contenteditable() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let i_rw = el(&mut doc, root, "input", &[("type", "text")]);
    let i_ro = el(&mut doc, root, "input", &[("type", "text"), ("readonly", "")]);
    let i_dis = el(&mut doc, root, "input", &[("type", "text"), ("disabled", "")]);
    let ce = el(&mut doc, root, "div", &[("contenteditable", "true")]);
    let ce_child = el(&mut doc, ce, "span", &[]);
    let ce_off = el(&mut doc, ce, "span", &[("contenteditable", "false")]);

    assert!(!matches(&doc, i_rw, ":read-only").unwrap());
    assert!(matches(&doc, i_rw, ":read-write").unwrap());
    assert!(matches(&doc, i_ro, ":read-only").unwrap());
    assert!(matches(&doc, i_dis, ":read-only").unwrap());
    assert!(matches(&doc, root, ":read-only").unwrap());
    assert!(!matches(&doc, ce, ":read-only").unwrap());
    assert!(!matches(&doc, ce_child, ":read-only").unwrap());
    assert!(matches(&doc, ce_off, ":read-only").unwrap());
}

#[test]
fn pseudo_placeholder_shown() {
    let mut doc = Document::new();
    let form = el(&mut doc, Document::ROOT, "form", &[]);
    let i_shown = el(&mut doc, form, "input", &[("placeholder", "Search")]);
    let i_filled = el(&mut doc, form, "input", &[("placeholder", "Search"), ("value", "rust")]);
    let i_empty_ph = el(&mut doc, form, "input", &[("placeholder", "")]);
    let i_cb = el(&mut doc, form, "input", &[("type", "checkbox"), ("placeholder", "x")]);
    let ta_shown = el(&mut doc, form, "textarea", &[("placeholder", "Bio")]);
    let ta_filled = el(&mut doc, form, "textarea", &[("placeholder", "Bio")]);
    txt(&mut doc, ta_filled, "hello");

    assert_eq!(query_all(&doc, form, ":placeholder-shown").unwrap(), vec![i_shown, ta_shown]);
    assert!(!matches(&doc, i_filled, ":placeholder-shown").unwrap());
    assert!(!matches(&doc, i_empty_ph, ":placeholder-shown").unwrap());
    assert!(!matches(&doc, i_cb, ":placeholder-shown").unwrap());
    assert!(!matches(&doc, ta_filled, ":placeholder-shown").unwrap());
}

#[test]
fn pseudo_link_and_any_link() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a1 = el(&mut doc, root, "a", &[("href", "/home")]);
    let a2 = el(&mut doc, root, "a", &[]);
    let area = el(&mut doc, root, "area", &[("href", "")]);
    let link = el(&mut doc, root, "link", &[("href", "/x.css")]);
    assert_eq!(query_all(&doc, root, ":link").unwrap(), vec![a1, area]);
    assert_eq!(query_all(&doc, root, ":any-link").unwrap(), vec![a1, area]);
    assert!(!matches(&doc, a2, ":any-link").unwrap());
    assert!(!matches(&doc, link, ":link").unwrap());
}

#[test]
fn pseudo_target_and_defined() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[("id", "sec")]);
    let custom = el(&mut doc, root, "my-card", &[]);
    let svg_hyphen = el_ns(&mut doc, root, "font-face", "svg");
    assert!(!matches(&doc, root, ":target").unwrap());
    assert!(matches(&doc, root, ":defined").unwrap());
    assert!(!matches(&doc, custom, ":defined").unwrap());
    assert!(matches(&doc, svg_hyphen, ":defined").unwrap());
}

#[test]
fn pseudo_lang_inheritance_and_extended_wildcards() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[("lang", "en-US")]);
    let p_en = el(&mut doc, html, "p", &[]);
    let p_de = el(&mut doc, html, "p", &[("lang", "de-Latn-CH")]);
    let p_sing = el(&mut doc, html, "p", &[("lang", "en-x-ch")]);
    let p_clear = el(&mut doc, p_de, "span", &[("lang", "")]);

    assert!(matches(&doc, p_en, ":lang(en)").unwrap());
    assert!(matches(&doc, p_en, ":lang(EN-us)").unwrap());
    assert!(!matches(&doc, p_en, ":lang(en-GB)").unwrap());
    assert!(matches(&doc, p_de, ":lang(\"*-CH\")").unwrap());
    assert!(matches(&doc, p_de, ":lang(fr, de)").unwrap());
    // RFC 4647: wildcard cannot skip singleton `-x-`
    assert!(!matches(&doc, p_sing, ":lang(\"en-CH\")").unwrap());
    assert!(!matches(&doc, p_clear, ":lang(\"*\")").unwrap());
}

#[test]
fn pseudo_dir_explicit_inherited_and_auto() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[("dir", "ltr")]);
    let p_ltr = el(&mut doc, html, "p", &[]);
    let rtl = el(&mut doc, html, "div", &[("dir", "rtl")]);
    let rtl_child = el(&mut doc, rtl, "span", &[]);
    let auto_ar = el(&mut doc, html, "p", &[("dir", "auto")]);
    txt(&mut doc, auto_ar, "42 مرحبا");
    let auto_he = el(&mut doc, html, "p", &[("dir", "auto")]);
    txt(&mut doc, auto_he, "שלום");
    let auto_en = el(&mut doc, html, "p", &[("dir", "auto")]);
    txt(&mut doc, auto_en, "99 hello");
    let bdi_rtl = el(&mut doc, html, "bdi", &[]);
    txt(&mut doc, bdi_rtl, "العربية");

    assert!(matches(&doc, p_ltr, ":dir(ltr)").unwrap());
    assert!(!matches(&doc, p_ltr, ":dir(rtl)").unwrap());
    assert!(matches(&doc, rtl_child, ":dir(rtl)").unwrap());
    assert!(matches(&doc, auto_ar, ":dir(rtl)").unwrap());
    assert!(matches(&doc, auto_he, ":dir(rtl)").unwrap());
    assert!(matches(&doc, auto_en, ":dir(ltr)").unwrap());
    assert!(matches(&doc, bdi_rtl, ":dir(rtl)").unwrap());
    assert!(!matches(&doc, p_ltr, ":dir(other)").unwrap());
}

#[test]
fn pseudo_scope_in_query_all_and_matches() {
    let mut doc = Document::new();
    let html = el(&mut doc, Document::ROOT, "html", &[]);
    let outer = el(&mut doc, html, "div", &[]);
    let p1 = el(&mut doc, outer, "p", &[]);
    let inner = el(&mut doc, outer, "div", &[]);
    let p2 = el(&mut doc, inner, "p", &[]);

    assert_eq!(query_all(&doc, outer, ":scope > p").unwrap(), vec![p1]);
    assert_eq!(query_all(&doc, outer, "p").unwrap(), vec![p1, p2]);
    assert_eq!(query_all(&doc, Document::ROOT, ":scope > div").unwrap(), vec![outer]);
    assert!(matches(&doc, outer, ":scope").unwrap());
    assert!(!matches(&doc, p1, ":scope > p").unwrap());
}

#[test]
fn pseudo_host_and_host_functional() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let host = el(&mut doc, root, "x-box", &[("class", "dark")]);
    let sr = doc.create(NodeData::Fragment);
    doc.element_mut(host).unwrap().shadow_root = Some(sr);
    let plain = el(&mut doc, root, "div", &[("class", "dark")]);

    assert!(matches(&doc, host, ":host").unwrap());
    assert!(matches(&doc, host, ":host(.dark)").unwrap());
    assert!(!matches(&doc, host, ":host(.light)").unwrap());
    assert!(!matches(&doc, plain, ":host").unwrap());
}

#[test]
fn pseudo_elements_valid_syntax_but_match_no_dom_elements() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p = el(&mut doc, root, "p", &[]);
    assert_eq!(query_all(&doc, root, "p::before").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, "p::after").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, "p::marker").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, "p::placeholder").unwrap(), vec![]);
    assert_eq!(query_all(&doc, root, "p:before, p:after").unwrap(), vec![]);
    assert!(!matches(&doc, p, "p::before").unwrap());
    assert_eq!(query_all(&doc, root, "p::before, p").unwrap(), vec![p]);
}

// =========================================================================
// 8. Invalid selectors -> Err(Parse)
// =========================================================================

#[test]
fn invalid_empty_and_dangling_commas() {
    let doc = Document::new();
    for s in ["", "   ", ",", "div,", ",div", "div,,p"] {
        assert_parse_err(&doc, s);
    }
}

#[test]
fn invalid_combinators() {
    let doc = Document::new();
    for s in ["> div", "+ div", "~ div", "div >", "div +", "div ~", "div > > p", "div + ~ p", "col || td"] {
        assert_parse_err(&doc, s);
    }
}

#[test]
fn invalid_ids_classes_and_universal_placement() {
    let doc = Document::new();
    for s in ["#123", "#-1", ".123", ".-1", "123", ".a*", "div*", "foo|div"] {
        assert_parse_err(&doc, s);
    }
}

#[test]
fn invalid_attribute_selectors() {
    let doc = Document::new();
    for s in [
        "[]",
        "[=foo]",
        "[a=123]",
        "[a=\"unclosed]",
        "[a=\"x\" g]",
        "[a i]",
        "[a|=\"x\" s extra]",
        "[a| = \"x\"]",
        "[a=\"line\nbreak\"]",
    ] {
        assert_parse_err(&doc, s);
    }
}

#[test]
fn invalid_pseudos_and_pseudo_elements() {
    let doc = Document::new();
    for s in [
        ":unknown",
        "::unknown",
        ":hover()",
        ":not",
        ":not()",
        ":not(:bogus)",
        ":not(::before)",
        ":has()",
        ":has(div, )",
        ":has(::before)",
        ":is(div",
        ":is([)",
        ":lang()",
        ":lang(\"\")",
        ":dir()",
        ":dir(\"ltr\")",
        ":dir(ltr rtl)",
        ":host()",
        ":host(div p)",
        ":host(.a, .b)",
        "div::before span",
        "div::before.x",
        "div::before::after",
        "div::before:hover",
        "\\",
        "#foo\\",
    ] {
        assert_parse_err(&doc, s);
    }
}

#[test]
fn invalid_nth_expressions() {
    let doc = Document::new();
    for s in [
        ":nth-child()",
        ":nth-child(2 n)",
        ":nth-child(+ 2n)",
        ":nth-child(- n)",
        ":nth-child(2n+)",
        ":nth-child(2n + -1)",
        ":nth-child(2n ++ 1)",
        ":nth-child(1.5n)",
        ":nth-child(2nx)",
        ":nth-child(2n+1of .a)",
        ":nth-child(2n+1 of)",
        ":nth-of-type(2n of .a)",
        ":nth-last-of-type(2n of .a)",
    ] {
        assert_parse_err(&doc, s);
    }
}

// =========================================================================
// 9. Hostile inputs & non-exponential performance guarantees
// =========================================================================

#[test]
fn hostile_deep_nesting_returns_parse_err() {
    let doc = Document::new();
    let deep_is = format!("{}div{}", ":is(".repeat(200), ")".repeat(200));
    let deep_not = format!("{}div{}", ":not(".repeat(200), ")".repeat(200));
    assert_parse_err(&doc, &deep_is);
    assert_parse_err(&doc, &deep_not);
}

#[test]
fn hostile_huge_nth_numbers_no_overflow() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let li = el(&mut doc, ul, "li", &[]);
    assert!(!matches(
        &doc,
        li,
        "li:nth-child(9999999999999999999999999999n+999999999999999999999999999)"
    )
    .unwrap());
    assert!(!matches(
        &doc,
        li,
        "li:nth-child(-9999999999999999999999999999n-999999999999999999999999999)"
    )
    .unwrap());
}

#[test]
fn deep_tree_descendant_backtracking_not_exponential() {
    let mut doc = Document::new();
    let mut cur = Document::ROOT;
    for _ in 0..400 {
        cur = el(&mut doc, cur, "div", &[]);
    }
    let leaf = el(&mut doc, cur, "span", &[]);
    let t0 = Instant::now();
    assert_eq!(
        query_all(
            &doc,
            Document::ROOT,
            ".nope div div div div div div div div div div div div div span"
        )
        .unwrap(),
        vec![]
    );
    assert_eq!(
        query_all(&doc, Document::ROOT, "div div div div div div div div div div span").unwrap(),
        vec![leaf]
    );
    assert!(t0.elapsed().as_secs() < 2, "took {:?}", t0.elapsed());
}

#[test]
fn deep_tree_has_not_exponential() {
    let mut doc = Document::new();
    let mut cur = Document::ROOT;
    let mut divs = Vec::with_capacity(400);
    for _ in 0..400 {
        cur = el(&mut doc, cur, "div", &[]);
        divs.push(cur);
    }
    let _leaf = el(&mut doc, cur, "span", &[]);
    let t0 = Instant::now();
    let matched = query_all(&doc, Document::ROOT, "div:has(div div div div div span)").unwrap();
    assert_eq!(matched.len(), 395);
    assert!(matches(&doc, divs[0], "div:has(div div div div div span)").unwrap());
    assert!(!matches(&doc, divs[399], "div:has(div div div div div span)").unwrap());
    assert_eq!(query_all(&doc, Document::ROOT, "div:has(div div div div em)").unwrap(), vec![]);
    assert!(t0.elapsed().as_secs() < 2, "took {:?}", t0.elapsed());
}

#[test]
fn wide_siblings_combinator_and_has_not_exponential() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    for i in 0..300 {
        let cls = if i % 2 == 0 { "even" } else { "odd" };
        el(&mut doc, ul, "li", &[("class", cls)]);
    }
    let t0 = Instant::now();
    assert_eq!(
        query_all(&doc, ul, ".missing ~ li ~ li ~ li ~ li ~ li ~ li ~ li ~ li").unwrap(),
        vec![]
    );
    assert_eq!(query_all(&doc, ul, "li:nth-of-type(even)").unwrap().len(), 150);
    assert_eq!(query_all(&doc, ul, "li:nth-child(even of .even)").unwrap().len(), 75);
    assert_eq!(query_all(&doc, ul, "li:has(~ li ~ li ~ li)").unwrap().len(), 297);
    assert!(t0.elapsed().as_secs() < 2, "took {:?}", t0.elapsed());
}

// =========================================================================
// 10. computed_value: every ComputedStyle property + shorthands as Chrome prints it
// =========================================================================

#[test]
fn computed_display_all_variants() {
    let cases = [
        (Display::None, "none"),
        (Display::Contents, "contents"),
        (Display::Block, "block"),
        (Display::Inline, "inline"),
        (Display::InlineBlock, "inline-block"),
        (Display::FlowRoot, "flow-root"),
        (Display::Flex, "flex"),
        (Display::InlineFlex, "inline-flex"),
        (Display::Grid, "grid"),
        (Display::InlineGrid, "inline-grid"),
        (Display::ListItem, "list-item"),
        (Display::Table, "table"),
        (Display::InlineTable, "inline-table"),
        (Display::TableRowGroup, "table-row-group"),
        (Display::TableHeaderGroup, "table-header-group"),
        (Display::TableFooterGroup, "table-footer-group"),
        (Display::TableRow, "table-row"),
        (Display::TableCell, "table-cell"),
        (Display::TableCaption, "table-caption"),
        (Display::TableColumn, "table-column"),
        (Display::TableColumnGroup, "table-column-group"),
    ];
    for (v, expected) in cases {
        let mut s = ComputedStyle::default();
        s.display = v;
        assert_eq!(computed_value(&s, "display").as_deref(), Some(expected));
    }
}

#[test]
fn computed_position_float_clear_box_sizing() {
    let mut s = ComputedStyle::default();
    s.position = Position::Sticky;
    s.float = Float::Right;
    s.clear = Clear::Both;
    s.box_sizing = BoxSizing::BorderBox;
    assert_eq!(computed_value(&s, "position").as_deref(), Some("sticky"));
    assert_eq!(computed_value(&s, "float").as_deref(), Some("right"));
    assert_eq!(computed_value(&s, "clear").as_deref(), Some("both"));
    assert_eq!(computed_value(&s, "box-sizing").as_deref(), Some("border-box"));
}

#[test]
fn computed_overflow_visibility_opacity_z_index() {
    let mut s = ComputedStyle::default();
    assert_eq!(computed_value(&s, "overflow").as_deref(), Some("visible"));
    assert_eq!(computed_value(&s, "z-index").as_deref(), Some("auto"));
    s.overflow_x = Overflow::Clip;
    s.overflow_y = Overflow::Scroll;
    s.visibility = Visibility::Collapse;
    s.opacity = 0.25;
    s.z_index = Some(-10);
    assert_eq!(computed_value(&s, "overflow-x").as_deref(), Some("clip"));
    assert_eq!(computed_value(&s, "overflow-y").as_deref(), Some("scroll"));
    assert_eq!(computed_value(&s, "overflow").as_deref(), Some("clip scroll"));
    assert_eq!(computed_value(&s, "visibility").as_deref(), Some("collapse"));
    assert_eq!(computed_value(&s, "opacity").as_deref(), Some("0.25"));
    assert_eq!(computed_value(&s, "z-index").as_deref(), Some("-10"));
}

#[test]
fn computed_sizing_calc_and_aspect_ratio() {
    let mut s = ComputedStyle::default();
    s.width = Length::Calc(12.0, 50.0);
    s.height = Length::Calc(-4.0, 100.0);
    s.min_width = Length::MinContent;
    s.min_height = Length::MaxContent;
    s.max_width = Some(Length::FitContent);
    s.max_height = Some(Length::Px(320.0));
    s.aspect_ratio = Some(2.0);
    assert_eq!(computed_value(&s, "width").as_deref(), Some("calc(50% + 12px)"));
    assert_eq!(computed_value(&s, "height").as_deref(), Some("calc(100% - 4px)"));
    assert_eq!(computed_value(&s, "min-width").as_deref(), Some("min-content"));
    assert_eq!(computed_value(&s, "min-height").as_deref(), Some("max-content"));
    assert_eq!(computed_value(&s, "max-width").as_deref(), Some("fit-content"));
    assert_eq!(computed_value(&s, "max-height").as_deref(), Some("320px"));
    assert_eq!(computed_value(&s, "aspect-ratio").as_deref(), Some("2 / 1"));
}

#[test]
fn computed_inset_margin_padding_shorthands_1_2_3_4_values() {
    let mut s = ComputedStyle::default();
    assert_eq!(computed_value(&s, "margin").as_deref(), Some("0px"));
    assert_eq!(computed_value(&s, "padding").as_deref(), Some("0px"));
    assert_eq!(computed_value(&s, "inset").as_deref(), Some("auto"));

    s.margin = Sides { top: Length::Px(10.0), right: Length::Px(20.0), bottom: Length::Px(10.0), left: Length::Px(20.0) };
    s.padding = Sides { top: Length::Px(1.0), right: Length::Px(2.0), bottom: Length::Px(3.0), left: Length::Px(2.0) };
    s.inset = Sides { top: Length::Px(1.0), right: Length::Px(2.0), bottom: Length::Px(3.0), left: Length::Px(4.0) };
    assert_eq!(computed_value(&s, "margin").as_deref(), Some("10px 20px"));
    assert_eq!(computed_value(&s, "padding").as_deref(), Some("1px 2px 3px"));
    assert_eq!(computed_value(&s, "inset").as_deref(), Some("1px 2px 3px 4px"));
    assert_eq!(computed_value(&s, "top").as_deref(), Some("1px"));
    assert_eq!(computed_value(&s, "right").as_deref(), Some("2px"));
    assert_eq!(computed_value(&s, "bottom").as_deref(), Some("3px"));
    assert_eq!(computed_value(&s, "left").as_deref(), Some("4px"));
}

#[test]
fn computed_logical_box_shorthands_ltr_and_rtl() {
    let mut s = ComputedStyle::default();
    s.margin = Sides { top: Length::Px(4.0), right: Length::Px(12.0), bottom: Length::Px(8.0), left: Length::Px(6.0) };
    assert_eq!(computed_value(&s, "margin-block").as_deref(), Some("4px 8px"));
    assert_eq!(computed_value(&s, "margin-inline").as_deref(), Some("6px 12px"));
    assert_eq!(computed_value(&s, "margin-inline-start").as_deref(), Some("6px"));
    assert_eq!(computed_value(&s, "margin-inline-end").as_deref(), Some("12px"));
    s.rtl = true;
    assert_eq!(computed_value(&s, "margin-inline").as_deref(), Some("12px 6px"));
    assert_eq!(computed_value(&s, "margin-inline-start").as_deref(), Some("12px"));
    assert_eq!(computed_value(&s, "margin-inline-end").as_deref(), Some("6px"));
}

#[test]
fn computed_borders_uniform_and_mismatched() {
    let mut s = ComputedStyle::default();
    let b = Border { width: 2.0, style: BorderStyle::Solid, color: Color { r: 255, g: 0, b: 0, a: 255 } };
    s.border = Sides { top: b, right: b, bottom: b, left: b };
    assert_eq!(computed_value(&s, "border").as_deref(), Some("2px solid rgb(255, 0, 0)"));
    assert_eq!(computed_value(&s, "border-top").as_deref(), Some("2px solid rgb(255, 0, 0)"));
    assert_eq!(computed_value(&s, "border-width").as_deref(), Some("2px"));
    assert_eq!(computed_value(&s, "border-style").as_deref(), Some("solid"));
    assert_eq!(computed_value(&s, "border-color").as_deref(), Some("rgb(255, 0, 0)"));

    s.border.bottom.style = BorderStyle::Dashed;
    assert_eq!(computed_value(&s, "border").as_deref(), Some(""));
    assert_eq!(computed_value(&s, "border-style").as_deref(), Some("solid solid dashed"));
}

#[test]
fn computed_border_radius_longhands_and_shorthand() {
    let mut s = ComputedStyle::default();
    s.radius = [Length::Px(4.0), Length::Px(8.0), Length::Px(4.0), Length::Px(8.0)];
    assert_eq!(computed_value(&s, "border-top-left-radius").as_deref(), Some("4px"));
    assert_eq!(computed_value(&s, "border-top-right-radius").as_deref(), Some("8px"));
    assert_eq!(computed_value(&s, "border-bottom-right-radius").as_deref(), Some("4px"));
    assert_eq!(computed_value(&s, "border-bottom-left-radius").as_deref(), Some("8px"));
    assert_eq!(computed_value(&s, "border-radius").as_deref(), Some("4px 8px"));
}

#[test]
fn computed_color_rgb_and_rgba_alpha_precision() {
    let mut s = ComputedStyle::default();
    s.color = Color { r: 1, g: 2, b: 3, a: 255 };
    assert_eq!(computed_value(&s, "color").as_deref(), Some("rgb(1, 2, 3)"));
    s.color = Color { r: 1, g: 2, b: 3, a: 0 };
    assert_eq!(computed_value(&s, "color").as_deref(), Some("rgba(1, 2, 3, 0)"));
    s.color = Color { r: 1, g: 2, b: 3, a: 128 };
    assert_eq!(computed_value(&s, "color").as_deref(), Some("rgba(1, 2, 3, 0.5)"));
    s.color = Color { r: 1, g: 2, b: 3, a: 64 };
    assert_eq!(computed_value(&s, "color").as_deref(), Some("rgba(1, 2, 3, 0.25)"));
    s.color = Color { r: 1, g: 2, b: 3, a: 204 };
    assert_eq!(computed_value(&s, "color").as_deref(), Some("rgba(1, 2, 3, 0.8)"));
}

#[test]
fn computed_background_layers_gradients_and_shorthand() {
    let mut s = ComputedStyle::default();
    s.background_color = Color::WHITE;
    assert_eq!(
        computed_value(&s, "background").as_deref(),
        Some("rgb(255, 255, 255) none repeat scroll 0% 0% / auto padding-box border-box")
    );
    s.background = vec![
        BackgroundLayer {
            image: BackgroundImage::Url("https://ex.com/a.png".into()),
            size: BgSize::Cover,
            pos: (Length::Percent(50.0), Length::Px(10.0)),
            repeat: (false, false),
            clip: BackgroundBox::BorderBox,
            origin: BackgroundBox::PaddingBox,
            attachment: BackgroundAttachment::Scroll,
        },
        BackgroundLayer {
            image: BackgroundImage::Linear {
                dir: LinearDirection::Angle(90.0),
                stops: vec![
                    ColorStop { color: Color::BLACK, pos: Some(Length::Percent(0.0)) },
                    ColorStop { color: Color::WHITE, pos: Some(Length::Percent(100.0)) },
                ],
                repeating: true,
            },
            size: BgSize::Fixed(Length::Px(100.0), Length::Px(50.0)),
            pos: (Length::Px(0.0), Length::Px(0.0)),
            repeat: (true, false),
            clip: BackgroundBox::BorderBox,
            origin: BackgroundBox::PaddingBox,
            attachment: BackgroundAttachment::Scroll,
        },
        BackgroundLayer {
            image: BackgroundImage::Radial {
                stops: vec![
                    ColorStop { color: Color::BLACK, pos: Some(Length::Percent(0.0)) },
                    ColorStop { color: Color::WHITE, pos: Some(Length::Percent(100.0)) },
                ],
                circle: true,
                size: RadialSize::Extent(RadialExtent::FarthestCorner),
                center: (Length::Percent(50.0), Length::Percent(50.0)),
                repeating: false,
            },
            size: BgSize::Contain,
            pos: (Length::Percent(0.0), Length::Percent(100.0)),
            repeat: (false, true),
            clip: BackgroundBox::BorderBox,
            origin: BackgroundBox::PaddingBox,
            attachment: BackgroundAttachment::Scroll,
        },
    ];
    assert_eq!(
        computed_value(&s, "background-image").as_deref(),
        Some("url(\"https://ex.com/a.png\"), repeating-linear-gradient(90deg, rgb(0, 0, 0) 0%, rgb(255, 255, 255) 100%), radial-gradient(circle, rgb(0, 0, 0) 0%, rgb(255, 255, 255) 100%)")
    );
    assert_eq!(computed_value(&s, "background-size").as_deref(), Some("cover, 100px 50px, contain"));
    assert_eq!(computed_value(&s, "background-position-x").as_deref(), Some("50%, 0px, 0%"));
    assert_eq!(computed_value(&s, "background-position-y").as_deref(), Some("10px, 0px, 100%"));
    assert_eq!(computed_value(&s, "background-repeat").as_deref(), Some("no-repeat, repeat-x, repeat-y"));
}

#[test]
fn computed_box_shadow_and_text_shadow() {
    let mut s = ComputedStyle::default();
    s.shadows = vec![Shadow { dx: 1.0, dy: 2.0, blur: 3.0, spread: 4.0, color: Color::BLACK, inset: true }];
    s.text_shadows = vec![Shadow { dx: 2.0, dy: 2.0, blur: 4.0, spread: 0.0, color: Color::WHITE, inset: false }];
    assert_eq!(computed_value(&s, "box-shadow").as_deref(), Some("rgb(0, 0, 0) 1px 2px 3px 4px inset"));
    assert_eq!(computed_value(&s, "text-shadow").as_deref(), Some("rgb(255, 255, 255) 2px 2px 4px"));
}

#[test]
fn computed_font_and_typography_properties() {
    let mut s = ComputedStyle::default();
    s.font = FontSpec {
        families: vec!["Times New Roman".into(), "3M".into(), "serif".into()],
        size: 18.0,
        weight: 700,
        italic: true,
        letter_spacing: 1.5,
        word_spacing: 3.0,
    };
    s.line_height = Some(27.0);
    s.text_align = TextAlign::Center;
    s.text_indent = Length::Px(24.0);
    s.text_transform = TextTransform::Uppercase;
    s.white_space = WhiteSpace::PreWrap;
    s.vertical_align = VerticalAlign::Px(-2.0);
    s.underline = true;
    s.line_through = true;
    s.text_overflow_ellipsis = true;
    s.overflow_wrap_anywhere = true;
    s.word_break_all = true;
    s.rtl = true;
    s.list_style = "square".into();

    assert_eq!(computed_value(&s, "font-family").as_deref(), Some("\"Times New Roman\", \"3M\", serif"));
    assert_eq!(computed_value(&s, "font-size").as_deref(), Some("18px"));
    assert_eq!(computed_value(&s, "font-weight").as_deref(), Some("700"));
    assert_eq!(computed_value(&s, "font-style").as_deref(), Some("italic"));
    assert_eq!(computed_value(&s, "letter-spacing").as_deref(), Some("1.5px"));
    assert_eq!(computed_value(&s, "word-spacing").as_deref(), Some("3px"));
    assert_eq!(computed_value(&s, "line-height").as_deref(), Some("27px"));
    assert_eq!(computed_value(&s, "font").as_deref(), Some("italic 700 18px / 27px \"Times New Roman\", \"3M\", serif"));
    assert_eq!(computed_value(&s, "text-align").as_deref(), Some("center"));
    assert_eq!(computed_value(&s, "text-indent").as_deref(), Some("24px"));
    assert_eq!(computed_value(&s, "text-transform").as_deref(), Some("uppercase"));
    assert_eq!(computed_value(&s, "white-space").as_deref(), Some("pre-wrap"));
    assert_eq!(computed_value(&s, "vertical-align").as_deref(), Some("-2px"));
    assert_eq!(computed_value(&s, "text-decoration-line").as_deref(), Some("underline line-through"));
    assert_eq!(computed_value(&s, "text-decoration").as_deref(), Some("underline line-through solid rgb(0, 0, 0)"));
    assert_eq!(computed_value(&s, "text-overflow").as_deref(), Some("ellipsis"));
    assert_eq!(computed_value(&s, "overflow-wrap").as_deref(), Some("anywhere"));
    assert_eq!(computed_value(&s, "word-wrap").as_deref(), Some("anywhere"));
    assert_eq!(computed_value(&s, "word-break").as_deref(), Some("break-all"));
    assert_eq!(computed_value(&s, "direction").as_deref(), Some("rtl"));
    assert_eq!(computed_value(&s, "list-style-type").as_deref(), Some("square"));
    assert_eq!(computed_value(&s, "list-style").as_deref(), Some("outside none square"));
}

#[test]
fn computed_flex_and_alignment_shorthands() {
    let mut s = ComputedStyle::default();
    s.flex_direction = FlexDirection::ColumnReverse;
    s.flex_wrap = FlexWrap::Wrap;
    s.flex_grow = 2.0;
    s.flex_shrink = 0.0;
    s.flex_basis = Length::Percent(25.0);
    s.order = -1;
    s.justify_content = Align::SpaceBetween;
    s.align_content = Align::Center;
    s.align_items = Align::FlexEnd;
    s.justify_items = Align::Stretch;
    s.align_self = Align::Baseline;
    s.justify_self = Align::Baseline;
    s.row_gap = Length::Px(8.0);
    s.column_gap = Length::Px(16.0);

    assert_eq!(computed_value(&s, "flex-flow").as_deref(), Some("column-reverse wrap"));
    assert_eq!(computed_value(&s, "flex").as_deref(), Some("2 0 25%"));
    assert_eq!(computed_value(&s, "order").as_deref(), Some("-1"));
    assert_eq!(computed_value(&s, "place-content").as_deref(), Some("center space-between"));
    assert_eq!(computed_value(&s, "place-items").as_deref(), Some("flow-end stretch"));
    assert_eq!(computed_value(&s, "place-self").as_deref(), Some("baseline"));
    assert_eq!(computed_value(&s, "gap").as_deref(), Some("8px 16px"));
    assert_eq!(computed_value(&s, "grid-gap").as_deref(), Some("8px 16px"));
}

#[test]
fn computed_grid_tracks_areas_lines_and_flow() {
    let mut s = ComputedStyle::default();
    s.grid_columns = vec![
        GridTrack::One(Track::Px(100.0)),
        GridTrack::Repeat(2, vec![Track::MinMaxFr(50.0, 1.0)]),
        GridTrack::AutoFill(vec![Track::MinMaxPx(40.0, 80.0)]),
    ];
    s.grid_rows = vec![GridTrack::AutoFit(vec![Track::FitContent(200.0)])];
    s.grid_auto_columns = vec![Track::Fr(1.0), Track::MinContent];
    s.grid_auto_rows = vec![Track::MaxContent, Track::Percent(50.0)];
    s.grid_areas = vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]];
    s.grid_auto_flow_column = true;
    s.grid_auto_flow_dense = true;
    s.grid_row = (GridLine::Line(1), GridLine::Span(2));
    s.grid_column = (GridLine::Named("main".into()), GridLine::Named("main".into()));

    assert_eq!(
        computed_value(&s, "grid-template-columns").as_deref(),
        Some("100px repeat(2, minmax(50px, 1fr)) repeat(auto-fill, minmax(40px, 80px))")
    );
    assert_eq!(
        computed_value(&s, "grid-template-rows").as_deref(),
        Some("repeat(auto-fit, fit-content(200px))")
    );
    assert_eq!(computed_value(&s, "grid-auto-columns").as_deref(), Some("1fr min-content"));
    assert_eq!(computed_value(&s, "grid-auto-rows").as_deref(), Some("max-content 50%"));
    assert_eq!(computed_value(&s, "grid-template-areas").as_deref(), Some("\"a b\" \"c d\""));
    assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("column dense"));
    assert_eq!(computed_value(&s, "grid-row").as_deref(), Some("1 / span 2"));
    assert_eq!(computed_value(&s, "grid-column").as_deref(), Some("main"));
    assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("1 / main / span 2"));
}

#[test]
fn computed_transform_table_misc_and_custom_properties() {
    let mut s = ComputedStyle::default();
    s.object_fit = ObjectFit::ScaleDown;
    s.transform = Some(Transform { m: [1.0, 0.0, 0.0, 1.0, 10.0, 20.0], translate_percent: (0.0, 0.0) });
    s.transform_origin = (Length::Px(0.0), Length::Percent(100.0));
    s.border_collapse = true;
    s.border_spacing = (4.0, 8.0);
    s.pointer_events_none = true;
    s.cursor = "pointer".into();
    s.content = Some("hi \"there\"".into());
    let mut custom = BTreeMap::new();
    custom.insert("--Accent".into(), "teal".into());
    s.custom = Arc::new(custom);

    assert_eq!(computed_value(&s, "object-fit").as_deref(), Some("scale-down"));
    assert_eq!(computed_value(&s, "transform").as_deref(), Some("matrix(1, 0, 0, 1, 10, 20)"));
    assert_eq!(computed_value(&s, "transform-origin").as_deref(), Some("0px 100%"));
    assert_eq!(computed_value(&s, "border-collapse").as_deref(), Some("collapse"));
    assert_eq!(computed_value(&s, "border-spacing").as_deref(), Some("4px 8px"));
    assert_eq!(computed_value(&s, "pointer-events").as_deref(), Some("none"));
    assert_eq!(computed_value(&s, "cursor").as_deref(), Some("pointer"));
    assert_eq!(computed_value(&s, "content").as_deref(), Some("\"hi \\\"there\\\"\""));
    assert_eq!(computed_value(&s, "--Accent").as_deref(), Some("teal"));
    assert_eq!(computed_value(&s, "--accent"), None);
    assert_eq!(computed_value(&s, "DISPLAY").as_deref(), Some("inline"));
    assert_eq!(computed_value(&s, "unknown-prop"), None);

    // Transform with percentage translate
    s.transform = Some(Transform { m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], translate_percent: (-50.0, 25.0) });
    assert_eq!(computed_value(&s, "transform").as_deref(), Some("translate(-50%, 25%)"));
}

// =========================================================================
// 11. Additional Selectors Level 4 edge cases
// =========================================================================

#[test]
fn selector_whitespace_tab_newline_formfeed() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let p = el(&mut doc, root, "p", &[]);
    assert_eq!(query_all(&doc, Document::ROOT, "div\t\n\r\x0Cp").unwrap(), vec![p]);
}

#[test]
fn selector_custom_dash_and_underscore_idents() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "--x1"), ("class", "-a _1 --b")]);
    assert_eq!(query_all(&doc, root, "#--x1.-a._1.--b").unwrap(), vec![a]);
}

#[test]
fn selector_non_ascii_unicode_idents() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "div", &[("id", "café"), ("class", "日本語"), ("data-naïve", "ü")]);
    assert_eq!(query_all(&doc, root, "#café.日本語[data-naïve=\"ü\"]").unwrap(), vec![a]);
}

#[test]
fn selector_multiple_attrs_on_same_element() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "form", &[]);
    let a = el(&mut doc, root, "input", &[("type", "text"), ("name", "q"), ("data-env", "prod-1")]);
    let _b = el(&mut doc, root, "input", &[("type", "text"), ("name", "other")]);
    assert_eq!(query_all(&doc, root, "input[type=text][name=q][data-env^=prod]").unwrap(), vec![a]);
}

#[test]
fn selector_attr_ci_flag_on_dash_and_includes() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "p", &[("data-l", "EN-us"), ("data-t", "Alpha Beta")]);
    assert!(matches(&doc, a, "[data-l|=en i]").unwrap());
    assert!(!matches(&doc, a, "[data-l|=en s]").unwrap());
    assert!(matches(&doc, a, "[data-t~=beta i]").unwrap());
    assert!(!matches(&doc, a, "[data-t~=beta s]").unwrap());
}

#[test]
fn selector_svg_attr_name_case_sensitive() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let svg = el_ns(&mut doc, root, "svg", "svg");
    doc.set_attr(svg, "viewBox", "0 0 10 10");
    assert!(matches(&doc, svg, "[viewBox=\"0 0 10 10\"]").unwrap());
    assert!(!matches(&doc, svg, "[viewbox=\"0 0 10 10\"]").unwrap());
}

#[test]
fn selector_nested_is_and_not_combinations() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let a = el(&mut doc, root, "p", &[("class", "a")]);
    let b = el(&mut doc, root, "p", &[("class", "b")]);
    let c = el(&mut doc, root, "p", &[("class", "c")]);
    assert_eq!(query_all(&doc, root, "p:not(:is(.a, .b))").unwrap(), vec![c]);
    assert_eq!(query_all(&doc, root, "p:is(:not(.b), .a)").unwrap(), vec![a, c]);
    assert!(!matches(&doc, b, "p:not(:is(.a, .b))").unwrap());
}

#[test]
fn selector_has_child_followed_by_sibling() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let d1 = el(&mut doc, root, "section", &[]);
    let _a = el(&mut doc, d1, "h2", &[]);
    let _b = el(&mut doc, d1, "p", &[]);
    let d2 = el(&mut doc, root, "section", &[]);
    let _p = el(&mut doc, d2, "p", &[]);
    let _h = el(&mut doc, d2, "h2", &[]);
    assert_eq!(query_all(&doc, root, "section:has(> h2 + p)").unwrap(), vec![d1]);
    assert!(matches(&doc, d1, "section:has(> h2 + p)").unwrap());
    assert!(!matches(&doc, d2, "section:has(> h2 + p)").unwrap());
}

#[test]
fn selector_has_child_subsequent_sibling() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let s1 = el(&mut doc, root, "section", &[]);
    let _h = el(&mut doc, s1, "h2", &[]);
    let _hr = el(&mut doc, s1, "hr", &[]);
    let _p = el(&mut doc, s1, "p", &[]);
    assert!(matches(&doc, s1, "section:has(> h2 ~ p)").unwrap());
    assert_eq!(query_all(&doc, root, "section:has(> h2 ~ p)").unwrap(), vec![s1]);
}

#[test]
fn selector_has_with_not_inside() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let s1 = el(&mut doc, root, "ul", &[]);
    let _a = el(&mut doc, s1, "li", &[("class", "skip")]);
    let s2 = el(&mut doc, root, "ul", &[]);
    let _b = el(&mut doc, s2, "li", &[("class", "skip")]);
    let _c = el(&mut doc, s2, "li", &[]);
    assert_eq!(query_all(&doc, root, "ul:has(> :not(.skip))").unwrap(), vec![s2]);
}

#[test]
fn selector_nth_child_negative_a_and_zero_a() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let items: Vec<NodeId> = (0..5).map(|_| el(&mut doc, ul, "li", &[])).collect();
    assert_eq!(query_all(&doc, ul, "li:nth-child(-n+1)").unwrap(), vec![items[0]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(-2n+4)").unwrap(), vec![items[1], items[3]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(-n)").unwrap(), vec![]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(0n+3)").unwrap(), vec![items[2]]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(0n+0)").unwrap(), vec![]);
}

#[test]
fn selector_nth_child_of_selector_list() {
    let mut doc = Document::new();
    let ul = el(&mut doc, Document::ROOT, "ul", &[]);
    let a = el(&mut doc, ul, "li", &[("class", "a")]);
    let _x = el(&mut doc, ul, "li", &[]);
    let b = el(&mut doc, ul, "li", &[("class", "b")]);
    let c = el(&mut doc, ul, "li", &[("class", "a")]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(2 of .a, .b)").unwrap(), vec![b]);
    assert_eq!(query_all(&doc, ul, "li:nth-last-child(1 of .a, .b)").unwrap(), vec![c]);
    assert_eq!(query_all(&doc, ul, "li:nth-child(1 of .a, .b)").unwrap(), vec![a]);
}

#[test]
fn selector_read_only_on_checkbox_and_disabled_textarea() {
    let mut doc = Document::new();
    let form = el(&mut doc, Document::ROOT, "form", &[]);
    let cb = el(&mut doc, form, "input", &[("type", "checkbox")]);
    let ta_dis = el(&mut doc, form, "textarea", &[("disabled", "")]);
    let ta_ok = el(&mut doc, form, "textarea", &[]);
    assert!(matches(&doc, cb, ":read-only").unwrap());
    assert!(matches(&doc, ta_dis, ":read-only").unwrap());
    assert!(!matches(&doc, ta_ok, ":read-only").unwrap());
}

#[test]
fn selector_contenteditable_empty_and_plaintext_only() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[]);
    let e1 = el(&mut doc, root, "div", &[("contenteditable", "")]);
    let e2 = el(&mut doc, root, "div", &[("contenteditable", "plaintext-only")]);
    assert!(!matches(&doc, e1, ":read-only").unwrap());
    assert!(!matches(&doc, e2, ":read-only").unwrap());
}

#[test]
fn selector_lang_xml_lang_fallback_and_default_dir_ltr() {
    let mut doc = Document::new();
    let root = el(&mut doc, Document::ROOT, "div", &[("xml:lang", "ja-JP")]);
    let child = el(&mut doc, root, "span", &[]);
    assert!(matches(&doc, child, ":lang(ja)").unwrap());
    assert!(matches(&doc, child, ":dir(ltr)").unwrap());
    assert!(!matches(&doc, child, ":dir(rtl)").unwrap());
}

#[test]
fn selector_unclosed_comment_at_eof_and_invalid_root_id() {
    let mut doc = Document::new();
    let div = el(&mut doc, Document::ROOT, "div", &[]);
    assert_eq!(query_all(&doc, Document::ROOT, "div /* eof").unwrap(), vec![div]);
    // Out-of-bounds root still validates selector syntax
    assert_eq!(query_all(&doc, NodeId(9999), "div").unwrap(), vec![]);
    assert_eq!(query_all(&doc, NodeId(9999), "div >").unwrap_err().kind, ErrorKind::Parse);
}

#[test]
fn outline_levels_open_state_and_language_boundaries() {
    let mut doc=Document::new();
    let root=el(&mut doc, Document::ROOT, "html", &[]);
    let a=el(&mut doc,root,"h1",&[("lang","fr-CA")]);
    let b=el(&mut doc,root,"h3",&[("lang","fr-ninechars")]);
    let _=el(&mut doc,root,"h7",&[("open","")]);
    let _=el_ns(&mut doc,root,"h3","svg");
    let detail=el(&mut doc,root,"details",&[("open","")]);
    assert_eq!(query_all(&doc,root,":heading").unwrap(),vec![a,b]);
    assert_eq!(query_all(&doc,root,":heading(0, 2, 3, 8)").unwrap(),vec![b]);
    assert!(query_all(&doc,root,":heading(n)").is_err());
    assert_eq!(query_all(&doc,root,":open").unwrap(),vec![detail]);
    doc.remove_attr(detail,"open");
    assert!(query_all(&doc,root,":open").unwrap().is_empty());
    assert_eq!(query_all(&doc,root,":lang(fr)").unwrap(),vec![a]);
}
