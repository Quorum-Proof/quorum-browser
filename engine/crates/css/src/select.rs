#[path = "select_ast.rs"]
mod ast;
#[path = "select_match.rs"]
mod matcher;
#[path = "select_parse.rs"]
mod parse;

use anvil_dom::Document;
use anvil_types::*;

pub fn query_all(doc: &Document, root: NodeId, selector: &str) -> Result<Vec<NodeId>> {
    matcher::query_all_impl(doc, root, selector)
}

pub fn matches(doc: &Document, node: NodeId, selector: &str) -> Result<bool> {
    matcher::matches_str_impl(doc, node, selector)
}

/// A parsed selector list, kept by the cascade so it parses once.
#[derive(Debug, Clone, Default)]
pub struct SelectorList {
    pub items: Vec<Selector>,
}

/// One complex selector. `key` lets the cascade index rules by the rightmost part.
#[derive(Debug, Clone, Default)]
pub struct Selector {
    pub specificity: u32,
    pub pseudo: Option<Pseudo>,
    pub key: Key,
    pub(crate) complex: ast::ComplexSelector,
    /// Hashes of tags, ids and classes the subject's ancestors must carry (see `ancestor_hashes`).
    pub(crate) anc: Box<[u32]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Key {
    Id(String),
    Class(String),
    Tag(String),
    /// Matches only the document's root element (`:root`).
    Root,
    /// Lowercase name of an attribute the element must carry (`[data-x=...]`).
    Attr(String),
    #[default]
    Any,
}

pub fn parse(selector: &str) -> Result<SelectorList> {
    parse::parse_selector_list(selector)
}

impl Selector {
    pub fn matches(&self, doc: &Document, node: NodeId, state: &crate::InteractionState) -> bool {
        matcher::matches_selector_impl(&self.complex, &self.anc, doc, node, state)
    }
}

/// Style passes: one match cache for every rule and element of a pass, plus an ancestor
/// filter the walk keeps current with `pass_enter` and `pass_leave`.
pub(crate) use matcher::{pass_enter, pass_leave, PassGuard};
pub(crate) use matcher::{has_flipped, has_record_begin, has_record_end, HasRecord};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InteractionState;

    fn spec(s: &str) -> u32 {
        parse(s).unwrap().items[0].specificity
    }

    fn state_fixture() -> (Document, NodeId, NodeId, NodeId, NodeId) {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        let body = doc.create_element("body");
        let form = doc.create_element("form");
        let btn = doc.create_element("button");
        let other = doc.create_element("div");
        doc.append(Document::ROOT, html);
        doc.append(html, body);
        doc.append(body, form);
        doc.append(form, btn);
        doc.append(body, other);
        (doc, body, form, btn, other)
    }

    #[test]
    fn spec_universal_and_types() {
        assert_eq!(spec("*"), 0x00_00_00);
        assert_eq!(spec("div"), 0x00_00_01);
        assert_eq!(spec("div p"), 0x00_00_02);
        assert_eq!(spec("div > ul > li"), 0x00_00_03);
    }

    #[test]
    fn spec_classes_attrs_pseudos_and_ids() {
        assert_eq!(spec(".a"), 0x00_01_00);
        assert_eq!(spec("[href]"), 0x00_01_00);
        assert_eq!(spec(":hover"), 0x00_01_00);
        assert_eq!(spec("#main"), 0x01_00_00);
        assert_eq!(spec("#main .a.b div::after"), 0x01_02_02);
    }

    #[test]
    fn spec_where_is_zero() {
        assert_eq!(spec(":where(#main, .a, div)"), 0x00_00_00);
        assert_eq!(spec("div:where(#main)"), 0x00_00_01);
    }

    #[test]
    fn spec_is_not_has_take_max() {
        assert_eq!(spec(":is(div, #main, .a.b)"), 0x01_00_00);
        assert_eq!(spec(":is(.a.b, .c)"), 0x00_02_00);
        assert_eq!(spec(":is()"), 0x00_00_00);
        assert_eq!(spec(":not(#x, .a)"), 0x01_00_00);
        assert_eq!(spec("div:has(> #child, .c)"), 0x01_00_01);
    }

    #[test]
    fn spec_nth_child_of_and_host() {
        assert_eq!(spec(":nth-child(2n+1)"), 0x00_01_00);
        assert_eq!(spec(":nth-child(2n+1 of #a, .b.c)"), 0x01_01_00);
        assert_eq!(spec(":nth-last-child(odd of li.active)"), 0x00_02_01);
        assert_eq!(spec(":host"), 0x00_01_00);
        assert_eq!(spec(":host(.dark#x)"), 0x01_02_00);
    }

    #[test]
    fn spec_id_beats_overflowing_class_count() {
        let many_classes = ".a".repeat(300);
        assert!(spec("#id") > spec(&many_classes));
    }

    #[test]
    fn key_extraction_priority_id_class_tag_any() {
        assert_eq!(parse("ul > li.item#first").unwrap().items[0].key, Key::Id("first".into()));
        assert_eq!(parse("div .card").unwrap().items[0].key, Key::Class("card".into()));
        assert_eq!(parse("SECTION > H1").unwrap().items[0].key, Key::Tag("h1".into()));
        assert_eq!(parse("div > [data-x]").unwrap().items[0].key, Key::Attr("data-x".into()));
        assert_eq!(parse("[Data-Mode=dark]:hover").unwrap().items[0].key, Key::Attr("data-mode".into()));
        assert_eq!(parse(":root[data-x]").unwrap().items[0].key, Key::Root);
        assert_eq!(parse("p:not([x])").unwrap().items[0].key, Key::Tag("p".into()));
        assert_eq!(parse(":is(.a, [x])").unwrap().items[0].key, Key::Any);
        assert_eq!(parse("*").unwrap().items[0].key, Key::Any);
    }

    #[test]
    fn pseudo_element_parsing_all_variants() {
        assert_eq!(parse("p::before").unwrap().items[0].pseudo, Some(Pseudo::Before));
        assert_eq!(parse("p::after").unwrap().items[0].pseudo, Some(Pseudo::After));
        assert_eq!(parse("li::marker").unwrap().items[0].pseudo, Some(Pseudo::Marker));
        assert_eq!(parse("input::placeholder").unwrap().items[0].pseudo, Some(Pseudo::Placeholder));
        assert_eq!(parse("p:before").unwrap().items[0].pseudo, Some(Pseudo::Before));
        assert_eq!(parse("p:after").unwrap().items[0].pseudo, Some(Pseudo::After));
        assert!(parse("li:marker").is_err());
        assert!(parse("input:placeholder").is_err());
    }

    #[test]
    fn state_hover_bubbles_to_ancestors() {
        let (doc, body, form, btn, other) = state_fixture();
        let state = InteractionState { hovered: Some(btn), ..Default::default() };
        let sel = &parse(":hover").unwrap().items[0];
        assert!(sel.matches(&doc, btn, &state));
        assert!(sel.matches(&doc, form, &state));
        assert!(sel.matches(&doc, body, &state));
        assert!(!sel.matches(&doc, other, &state));
    }

    #[test]
    fn state_active_bubbles_to_ancestors() {
        let (doc, _body, form, btn, other) = state_fixture();
        let state = InteractionState { active: Some(btn), ..Default::default() };
        let sel = &parse(":active").unwrap().items[0];
        assert!(sel.matches(&doc, btn, &state));
        assert!(sel.matches(&doc, form, &state));
        assert!(!sel.matches(&doc, other, &state));
    }

    #[test]
    fn state_focus_and_focus_visible_target_only_focused() {
        let (doc, _body, form, btn, other) = state_fixture();
        let state = InteractionState { focused: Some(btn), ..Default::default() };
        let focus = &parse(":focus").unwrap().items[0];
        let focus_vis = &parse(":focus-visible").unwrap().items[0];
        assert!(focus.matches(&doc, btn, &state));
        assert!(!focus.matches(&doc, form, &state));
        assert!(!focus.matches(&doc, other, &state));
        assert!(focus_vis.matches(&doc, btn, &state));
        assert!(!focus_vis.matches(&doc, form, &state));
    }

    #[test]
    fn state_focus_within_bubbles_to_ancestors() {
        let (doc, body, form, btn, other) = state_fixture();
        let state = InteractionState { focused: Some(btn), ..Default::default() };
        let sel = &parse(":focus-within").unwrap().items[0];
        assert!(sel.matches(&doc, btn, &state));
        assert!(sel.matches(&doc, form, &state));
        assert!(sel.matches(&doc, body, &state));
        assert!(!sel.matches(&doc, other, &state));
    }

    #[test]
    fn selector_matches_originating_element_for_pseudo_element() {
        let (doc, _body, _form, btn, other) = state_fixture();
        let state = InteractionState { hovered: Some(btn), ..Default::default() };
        let before = &parse("button:hover::before").unwrap().items[0];
        assert_eq!(before.pseudo, Some(Pseudo::Before));
        assert!(before.matches(&doc, btn, &state));
        assert!(!before.matches(&doc, other, &state));
    }

    #[test]
    fn selector_default_scope_matches_document_element() {
        let (doc, body, _form, _btn, _other) = state_fixture();
        let html = doc.children(Document::ROOT)[0];
        let sel = &parse(":scope").unwrap().items[0];
        let state = InteractionState::default();
        assert!(sel.matches(&doc, html, &state));
        assert!(!sel.matches(&doc, body, &state));
    }
}
