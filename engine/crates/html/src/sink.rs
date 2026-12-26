use anvil_dom::{Document, Element, NodeData};
use anvil_types::NodeId;
use html5ever::buffer_queue::BufferQueue;
use html5ever::driver::ParseOpts;
use html5ever::interface::tree_builder::{
    create_element, ElemName, ElementFlags, NodeOrText, QuirksMode, Tracer, TreeSink,
};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{local_name, ns, Attribute, LocalName, Namespace, QualName, TokenizerResult};
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;

/// Browser-standard HTML parser open-element nesting cap (matches Blink/WebKit's 512 limit).
/// Prevents O(N^2) `in_scope` stalls inside html5ever and keeps DOM depth bounded on hostile input
/// (e.g. 100,000 nested `<div>`s) while leaving all normal markup and html5lib-tests untouched.
const MAX_OPEN_DEPTH: usize = 512;

pub(crate) fn parse_document_with_opts(html: &str, scripting_enabled: bool) -> Document {
    let mut doc = Document::new();
    doc.scripting = scripting_enabled;
    doc.quirks = parse_into(&mut doc, Document::ROOT, html, scripting_enabled);
    doc
}

pub(crate) fn parse_into(doc: &mut Document, root: NodeId, html: &str, scripting_enabled: bool) -> bool {
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled,
            ..Default::default()
        },
        ..Default::default()
    };
    let tb = TreeBuilder::new(AnvilSink::new(), opts.tree_builder);
    let sink = run_tokenizer(tb, opts.tokenizer, html);
    materialize_children(&sink, 0, doc, root);
    sink.quirks.get() == QuirksMode::Quirks
}

pub(crate) fn parse_fragment_with_opts(
    doc: &mut Document,
    html: &str,
    context: NodeId,
    scripting_enabled: bool,
) -> NodeId {
    let (context_name, context_attrs, has_form_ancestor) = context_descriptor(doc, context);
    let sink = AnvilSink::new();
    let context_elem = create_element(&sink, context_name, context_attrs);
    let form_elem = if has_form_ancestor {
        if sink.elem_name(&context_elem).expanded() == html5ever::expanded_name!(html "form") {
            Some(context_elem)
        } else {
            Some(create_element(
                &sink,
                QualName::new(None, ns!(html), local_name!("form")),
                Vec::new(),
            ))
        }
    } else {
        None
    };

    let tb_opts = TreeBuilderOpts {
        scripting_enabled,
        quirks_mode: if doc.quirks {
            QuirksMode::Quirks
        } else {
            QuirksMode::NoQuirks
        },
        ..Default::default()
    };

    let tb = TreeBuilder::new_for_fragment(sink, context_elem, form_elem, tb_opts);
    let tok_opts = TokenizerOpts {
        initial_state: Some(tb.tokenizer_state_for_context_elem(scripting_enabled)),
        ..Default::default()
    };
    let sink = run_tokenizer(tb, tok_opts, html);

    let frag = doc.create(NodeData::Fragment);
    // html5ever attaches the synthetic root `<html>` element as the first child of Document (0).
    let root_html = sink.nodes.borrow()[0].first_child;
    if let Some(root_html) = root_html {
        materialize_children(&sink, root_html, doc, frag);
    }
    frag
}

fn run_tokenizer(tb: TreeBuilder<usize, AnvilSink>, opts: TokenizerOpts, html: &str) -> AnvilSink {
    let guard = DepthGuard::new(tb);
    let tokenizer = Tokenizer::new(guard, opts);
    let input = BufferQueue::default();
    if !html.is_empty() {
        input.push_back(StrTendril::from(html));
    }
    loop {
        if matches!(tokenizer.feed(&input), TokenizerResult::Done) {
            break;
        }
    }
    debug_assert!(input.is_empty());
    tokenizer.sink.ending.set(true);
    tokenizer.end();
    tokenizer.sink.tb.sink.finish()
}

/// TokenSink wrapper around `TreeBuilder` that caps open-element nesting depth at `MAX_OPEN_DEPTH`.
/// At depth >= `MAX_OPEN_DEPTH`, closes the current deepest element before opening the next one
/// (flattening siblings onto the parent at depth `MAX_OPEN_DEPTH - 1`) and absorbs matching excess
/// closing tags on unwind.
struct DepthGuard {
    tb: TreeBuilder<usize, AnvilSink>,
    ending: Cell<bool>,
    /// Fast upper bound on current open-element depth; avoids scanning open elements on shallow HTML.
    approx_depth: Cell<usize>,
    /// Known top tag when sitting right at `MAX_OPEN_DEPTH`, avoiding repeated `trace_handles` scans.
    cached_top: RefCell<Option<LocalName>>,
    /// Stack of tag names synthetically closed when flattening past `MAX_OPEN_DEPTH`.
    flattened: RefCell<Vec<LocalName>>,
}

impl DepthGuard {
    fn new(tb: TreeBuilder<usize, AnvilSink>) -> Self {
        Self {
            tb,
            ending: Cell::new(false),
            approx_depth: Cell::new(0),
            cached_top: RefCell::new(None),
            flattened: RefCell::new(Vec::new()),
        }
    }

    /// Queries the exact open-element stack depth and top element tag in O(depth) via `trace_handles`.
    fn inspect_open_stack(&self) -> (usize, Option<LocalName>) {
        struct Collector<'a> {
            sink: &'a AnvilSink,
            seen: RefCell<HashSet<usize>>,
            tpl_frags: RefCell<HashSet<usize>>,
            last: Cell<Option<usize>>,
            depth: Cell<usize>,
            stopped: Cell<bool>,
        }
        impl Tracer for Collector<'_> {
            type Handle = usize;
            fn trace_handle(&self, handle: &usize) {
                if self.stopped.get() || *handle == 0 {
                    return;
                }
                let nodes = self.sink.nodes.borrow();
                let h = *handle;
                if nodes[h].popped {
                    self.stopped.set(true);
                    return;
                }
                let mut seen = self.seen.borrow_mut();
                if seen.contains(&h) {
                    self.stopped.set(true);
                    return;
                }
                if self.depth.get() > 0 {
                    let valid_parent = match nodes[h].parent {
                        Some(0) => true,
                        Some(p) => seen.contains(&p) || self.tpl_frags.borrow().contains(&p),
                        None => false,
                    };
                    if !valid_parent {
                        self.stopped.set(true);
                        return;
                    }
                }
                seen.insert(h);
                if let SinkNodeData::Element {
                    template_contents: Some(tpl),
                    ..
                } = nodes[h].data
                {
                    self.tpl_frags.borrow_mut().insert(tpl);
                }
                self.last.set(Some(h));
                self.depth.set(self.depth.get() + 1);
            }
        }

        let collector = Collector {
            sink: &self.tb.sink,
            seen: RefCell::new(HashSet::with_capacity(MAX_OPEN_DEPTH + 16)),
            tpl_frags: RefCell::new(HashSet::new()),
            last: Cell::new(None),
            depth: Cell::new(0),
            stopped: Cell::new(false),
        };
        self.tb.trace_handles(&collector);
        let depth = collector.depth.get();
        let top = collector.last.get().and_then(|h| {
            let names = self.tb.sink.names.borrow();
            let q = names[h].as_ref()?;
            if q.ns == ns!(html)
                && matches!(
                    q.local,
                    local_name!("html") | local_name!("body") | local_name!("head")
                )
            {
                return None;
            }
            Some(LocalName::from(q.local.to_ascii_lowercase()))
        });
        (depth, top)
    }
}

// HTML treats a restricted subset of XML target names as instructions.
// The tokenizer already normalized CR/LF and replaced NUL in the data.
fn instruction_parts(comment: &str) -> Option<(&str, &str)> {
    let body = comment.strip_prefix('?')?;
    let end = body.find([' ', '\t', '\n', '\x0c', '?']).unwrap_or(body.len());
    let target = &body[..end];
    let first = target.as_bytes().first()?;
    if !(first.is_ascii_alphabetic() || *first == b'_')
        || !target.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        || target.eq_ignore_ascii_case("xml") || target.eq_ignore_ascii_case("xml-stylesheet")
    {
        return None;
    }
    let data = body[end..].trim_start_matches([' ', '\t', '\n', '\x0c']);
    Some((target, data.strip_suffix('?').unwrap_or(data)))
}

impl TokenSink for DepthGuard {
    type Handle = usize;

    fn process_token(&self, mut token: Token, line_number: u64) -> TokenSinkResult<usize> {
        // html5ever 0.40 reports the tag-open transition before delivering
        // <?...> as a bogus comment. A real <!--?...--> never takes it.
        // Use the tree builder's comment insertion point for both node kinds.
        if let Token::ParseError(e) = &token {
            if e.as_ref() == "Saw ? in state TagOpen" {
                self.tb.sink.instruction_open.set(true);
            }
        } else if let Token::CommentToken(text) = &token {
            if self.tb.sink.instruction_open.get() {
                if self.ending.get() && (text.as_ref() == "?" || instruction_parts(text).is_some()) {
                    self.tb.sink.instruction_open.set(false);
                    return TokenSinkResult::Continue;
                }
                let result = self.tb.process_token(token, line_number);
                self.tb.sink.instruction_open.set(false);
                return result;
            }
        }
        // An explicitly empty system identifier and an omitted identifier
        // have the same quirks-mode effect. Both serialize as the empty string.
        if let Token::DoctypeToken(dt) = &mut token {
            if dt.system_id.as_ref().is_some_and(|id| id.is_empty()) {
                dt.system_id = None;
            }
        }
        match &token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => {
                if !tag.self_closing && !is_void_start_tag(&tag.name) {
                    let cur = self.approx_depth.get();
                    if cur >= MAX_OPEN_DEPTH {
                        let cached = self.cached_top.borrow().clone();
                        let close_name = if let Some(name) = cached {
                            Some(name)
                        } else {
                            let (exact_depth, top) = self.inspect_open_stack();
                            self.approx_depth.set(exact_depth);
                            if exact_depth >= MAX_OPEN_DEPTH {
                                top
                            } else {
                                None
                            }
                        };

                        if let Some(close_name) = close_name {
                            let next_name = tag.name.clone();
                            let synth_end = Token::TagToken(Tag {
                                kind: TagKind::EndTag,
                                name: close_name.clone(),
                                self_closing: false,
                                attrs: Vec::new(),
                                had_duplicate_attributes: false,
                            });
                            let _ = self.tb.process_token(synth_end, line_number);
                            self.flattened.borrow_mut().push(close_name.clone());

                            let res = self.tb.process_token(token, line_number);
                            // Keep O(1) cache when flattening identical plain elements (e.g. 100k <div> or <b>);
                            // re-sync via inspect_open_stack when tags mix or touch special insertion modes.
                            if next_name == close_name && !is_special_state_tag(&next_name) {
                                *self.cached_top.borrow_mut() = Some(next_name);
                            } else {
                                *self.cached_top.borrow_mut() = None;
                            }
                            self.approx_depth.set(MAX_OPEN_DEPTH);
                            return res;
                        }
                    }
                    self.approx_depth.set(self.approx_depth.get() + 1);
                }
            }
            Token::TagToken(tag) if tag.kind == TagKind::EndTag => {
                *self.cached_top.borrow_mut() = None;
                let mut flattened = self.flattened.borrow_mut();
                if flattened.last() == Some(&tag.name) {
                    flattened.pop();
                    return TokenSinkResult::Continue;
                }
                drop(flattened);
                self.approx_depth
                    .set(self.approx_depth.get().saturating_sub(1));
            }
            _ => {}
        }

        self.tb.process_token(token, line_number)
    }

    fn end(&self) {
        self.tb.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.tb
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

fn is_void_start_tag(name: &LocalName) -> bool {
    matches!(
        *name,
        local_name!("area")
            | local_name!("base")
            | local_name!("basefont")
            | local_name!("bgsound")
            | local_name!("br")
            | local_name!("col")
            | local_name!("embed")
            | local_name!("frame")
            | local_name!("hr")
            | local_name!("img")
            | local_name!("input")
            | local_name!("keygen")
            | local_name!("link")
            | local_name!("meta")
            | local_name!("param")
            | local_name!("source")
            | local_name!("track")
            | local_name!("wbr")
    )
}

fn is_special_state_tag(name: &LocalName) -> bool {
    matches!(
        *name,
        local_name!("script")
            | local_name!("style")
            | local_name!("textarea")
            | local_name!("title")
            | local_name!("xmp")
            | local_name!("iframe")
            | local_name!("noembed")
            | local_name!("noframes")
            | local_name!("noscript")
            | local_name!("plaintext")
            | local_name!("template")
            | local_name!("table")
            | local_name!("tbody")
            | local_name!("thead")
            | local_name!("tfoot")
            | local_name!("tr")
            | local_name!("td")
            | local_name!("th")
            | local_name!("select")
            | local_name!("svg")
            | local_name!("math")
            | local_name!("html")
            | local_name!("head")
            | local_name!("body")
    )
}

fn context_descriptor(doc: &Document, context: NodeId) -> (QualName, Vec<Attribute>, bool) {
    let Some(elem) = doc.get(context).and_then(|n| match &n.data {
        NodeData::Element(e) => Some(e),
        _ => None,
    }) else {
        return (
            QualName::new(None, ns!(html), local_name!("body")),
            Vec::new(),
            false,
        );
    };

    let ns = match elem.ns {
        "svg" => ns!(svg),
        "mathml" => ns!(mathml),
        _ => ns!(html),
    };
    let name = QualName::new(None, ns, LocalName::from(elem.tag.as_str()));
    let attrs = elem
        .attrs
        .iter()
        .map(|(k, v)| Attribute {
            name: QualName::new(None, ns!(), LocalName::from(k.as_str())),
            value: StrTendril::from(v.as_str()),
        })
        .collect();

    // WHATWG §13.4 step 11: form pointer is nearest HTML <form> ancestor (including context),
    // stopping before any <template> or tree root boundary.
    let mut has_form = false;
    let mut cur = Some(context);
    while let Some(id) = cur {
        if let Some(e) = doc.element(id) {
            if e.ns == "html" && e.tag == "template" {
                break;
            }
            if e.ns == "html" && e.tag == "form" {
                has_form = true;
                break;
            }
        }
        cur = doc.parent(id);
    }

    (name, attrs, has_form)
}

#[derive(Debug)]
struct SinkElemName<'a>(Ref<'a, QualName>);

impl ElemName for SinkElemName<'_> {
    #[inline]
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }

    #[inline]
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

enum SinkNodeData {
    Document,
    Fragment,
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element {
        attrs: Vec<Attribute>,
        template_contents: Option<usize>,
        mathml_integration_point: bool,
    },
    Text(String),
    Comment(String),
    Instruction(String, String),
}

struct SinkNode {
    parent: Option<usize>,
    first_child: Option<usize>,
    last_child: Option<usize>,
    prev_sibling: Option<usize>,
    next_sibling: Option<usize>,
    popped: bool,
    data: SinkNodeData,
}

impl SinkNode {
    fn new(data: SinkNodeData) -> Self {
        Self {
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
            popped: false,
            data,
        }
    }
}

/// Arena-backed TreeSink with O(1) doubly-linked tree ops, materialized bottom-up into Document.
struct AnvilSink {
    nodes: RefCell<Vec<SinkNode>>,
    /// Stored separately from `nodes` so borrowing a `QualName` never conflicts with tree mutations.
    names: RefCell<Vec<Option<QualName>>>,
    quirks: Cell<QuirksMode>,
    form_owners: RefCell<Vec<(usize, usize)>>,
    instruction_open: Cell<bool>,
}

impl AnvilSink {
    fn new() -> Self {
        Self {
            nodes: RefCell::new(vec![SinkNode::new(SinkNodeData::Document)]),
            names: RefCell::new(vec![None]),
            quirks: Cell::new(QuirksMode::NoQuirks),
            form_owners: RefCell::default(),
            instruction_open: Cell::new(false),
        }
    }

    fn alloc(&self, data: SinkNodeData, name: Option<QualName>) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        let id = nodes.len();
        nodes.push(SinkNode::new(data));
        self.names.borrow_mut().push(name);
        id
    }
}

fn detach(nodes: &mut [SinkNode], id: usize) {
    let parent = nodes[id].parent.take();
    let prev = nodes[id].prev_sibling.take();
    let next = nodes[id].next_sibling.take();

    if let Some(p) = prev {
        nodes[p].next_sibling = next;
    } else if let Some(par) = parent {
        nodes[par].first_child = next;
    }

    if let Some(n) = next {
        nodes[n].prev_sibling = prev;
    } else if let Some(par) = parent {
        nodes[par].last_child = prev;
    }
}

fn append_child(nodes: &mut [SinkNode], parent: usize, child: usize) {
    detach(nodes, child);
    nodes[child].parent = Some(parent);
    if let Some(last) = nodes[parent].last_child {
        nodes[last].next_sibling = Some(child);
        nodes[child].prev_sibling = Some(last);
    } else {
        nodes[parent].first_child = Some(child);
    }
    nodes[parent].last_child = Some(child);
}

fn insert_before(nodes: &mut [SinkNode], sibling: usize, child: usize) {
    if sibling == child {
        return;
    }
    detach(nodes, child);
    let Some(parent) = nodes[sibling].parent else {
        return;
    };
    let prev = nodes[sibling].prev_sibling;
    nodes[child].parent = Some(parent);
    nodes[child].prev_sibling = prev;
    nodes[child].next_sibling = Some(sibling);
    nodes[sibling].prev_sibling = Some(child);
    if let Some(p) = prev {
        nodes[p].next_sibling = Some(child);
    } else {
        nodes[parent].first_child = Some(child);
    }
}

impl TreeSink for AnvilSink {
    type Handle = usize;
    type Output = Self;
    type ElemName<'a> = SinkElemName<'a>;

    fn finish(self) -> Self {
        self
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> usize {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> Self::ElemName<'a> {
        SinkElemName(Ref::map(self.names.borrow(), |names| {
            names[*target].as_ref().expect("elem_name on non-element")
        }))
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        flags: ElementFlags,
    ) -> usize {
        let template_contents = if flags.template {
            Some(self.alloc(SinkNodeData::Fragment, None))
        } else {
            None
        };
        self.alloc(
            SinkNodeData::Element {
                attrs,
                template_contents,
                mathml_integration_point: flags.mathml_annotation_xml_integration_point,
            },
            Some(name),
        )
    }

    fn create_comment(&self, text: StrTendril) -> usize {
        if self.instruction_open.get() {
            if let Some((target, data)) = instruction_parts(&text) {
                return self.create_pi(target.into(), data.into());
            }
        }
        self.alloc(SinkNodeData::Comment(text.to_string()), None)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> usize {
        self.alloc(
            SinkNodeData::Instruction(target.to_string(), data.to_string()),
            None,
        )
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        match child {
            NodeOrText::AppendText(text) => {
                {
                    let mut nodes = self.nodes.borrow_mut();
                    if let Some(last) = nodes[*parent].last_child {
                        if let SinkNodeData::Text(ref mut existing) = nodes[last].data {
                            existing.push_str(&text);
                            return;
                        }
                    }
                }
                let id = self.alloc(SinkNodeData::Text(text.to_string()), None);
                append_child(&mut self.nodes.borrow_mut(), *parent, id);
            }
            NodeOrText::AppendNode(node) => {
                append_child(&mut self.nodes.borrow_mut(), *parent, node);
            }
        }
    }

    fn append_before_sibling(&self, sibling: &usize, new_node: NodeOrText<usize>) {
        match new_node {
            NodeOrText::AppendText(text) => {
                {
                    let mut nodes = self.nodes.borrow_mut();
                    if let Some(prev) = nodes[*sibling].prev_sibling {
                        if let SinkNodeData::Text(ref mut existing) = nodes[prev].data {
                            existing.push_str(&text);
                            return;
                        }
                    }
                }
                let id = self.alloc(SinkNodeData::Text(text.to_string()), None);
                insert_before(&mut self.nodes.borrow_mut(), *sibling, id);
            }
            NodeOrText::AppendNode(node) => {
                insert_before(&mut self.nodes.borrow_mut(), *sibling, node);
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &usize,
        prev_element: &usize,
        child: NodeOrText<usize>,
    ) {
        let has_parent = self.nodes.borrow()[*element].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        let id = self.alloc(
            SinkNodeData::Doctype {
                name: name.to_string(),
                public_id: public_id.to_string(),
                system_id: system_id.to_string(),
            },
            None,
        );
        append_child(&mut self.nodes.borrow_mut(), 0, id);
    }

    fn pop(&self, node: &usize) {
        self.nodes.borrow_mut()[*node].popped = true;
    }

    fn associate_with_form(&self, target: &usize, form: &usize, _: (&usize, Option<&usize>)) {
        self.form_owners.borrow_mut().push((*target, *form));
    }

    fn get_template_contents(&self, target: &usize) -> usize {
        match self.nodes.borrow()[*target].data {
            SinkNodeData::Element {
                template_contents: Some(contents),
                ..
            } => contents,
            _ => panic!("get_template_contents on non-template element"),
        }
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        *x == *y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks.set(mode);
    }

    fn add_attrs_if_missing(&self, target: &usize, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        let SinkNodeData::Element {
            attrs: ref mut existing,
            ..
        } = nodes[*target].data
        else {
            panic!("add_attrs_if_missing on non-element");
        };
        for attr in attrs {
            if !existing.iter().any(|e| e.name == attr.name) {
                existing.push(attr);
            }
        }
    }

    fn remove_from_parent(&self, target: &usize) {
        detach(&mut self.nodes.borrow_mut(), *target);
    }

    fn reparent_children(&self, node: &usize, new_parent: &usize) {
        let mut nodes = self.nodes.borrow_mut();
        let mut cur = nodes[*node].first_child;
        while let Some(child) = cur {
            cur = nodes[child].next_sibling;
            append_child(&mut nodes, *new_parent, child);
        }
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &usize) -> bool {
        match self.nodes.borrow()[*handle].data {
            SinkNodeData::Element {
                mathml_integration_point,
                ..
            } => mathml_integration_point,
            _ => false,
        }
    }

    fn allow_declarative_shadow_roots(&self, _intended_parent: &usize) -> bool {
        false
    }
}

fn ns_to_str(ns: &Namespace) -> &'static str {
    match *ns {
        ns!(html) => "html",
        ns!(svg) => "svg",
        ns!(mathml) => "mathml",
        _ => "html",
    }
}

fn attr_qual_name(name: &QualName) -> String {
    match name.ns {
        ns!() => name.local.to_string(),
        ns!(xml) => format!("xml:{}", name.local),
        ns!(xlink) => format!("xlink:{}", name.local),
        ns!(xmlns) => {
            if name.local == local_name!("xmlns") {
                "xmlns".to_string()
            } else {
                format!("xmlns:{}", name.local)
            }
        }
        _ => match &name.prefix {
            Some(p) if !p.is_empty() => format!("{}:{}", p, name.local),
            _ => name.local.to_string(),
        },
    }
}

/// Copies the sink subtree rooted at `src_root` into `doc` under `dst_root` iteratively and
/// attaches children bottom-up so `Document::insert`'s ancestor check runs in O(1) per node.
fn materialize_children(sink: &AnvilSink, src_root: usize, doc: &mut Document, dst_root: NodeId) {
    let nodes = sink.nodes.borrow();
    let names = sink.names.borrow();
    let mut map: Vec<Option<NodeId>> = vec![None; nodes.len()];
    map[src_root] = Some(dst_root);

    let mut stack = vec![src_root];
    let mut order = Vec::new();
    let mut children_buf = Vec::new();

    while let Some(u) = stack.pop() {
        order.push(u);
        children_buf.clear();
        let mut c = nodes[u].first_child;
        while let Some(cid) = c {
            let (dom_id, tpl_sink_id) = match &nodes[cid].data {
                SinkNodeData::Doctype {
                    name,
                    public_id,
                    system_id,
                } => (
                    doc.create(NodeData::Doctype {
                        name: name.clone(),
                        public_id: public_id.clone(),
                        system_id: system_id.clone(),
                    }),
                    None,
                ),
                SinkNodeData::Element {
                    attrs,
                    template_contents,
                    ..
                } => {
                    let qname = names[cid].as_ref().expect("element missing QualName");
                    let tpl_dom = template_contents.map(|_| doc.create(NodeData::Fragment));
                    if let (Some(tpl_src), Some(tpl_id)) = (*template_contents, tpl_dom) {
                        map[tpl_src] = Some(tpl_id);
                    }
                    let elem = Element {
                        tag: qname.local.to_string(),
                        ns: ns_to_str(&qname.ns),
                        attrs: attrs
                            .iter()
                            .map(|a| (attr_qual_name(&a.name), a.value.to_string()))
                            .collect(),
                        template: tpl_dom,
                        checked: None,
                        script_started: false,
                        shadow_root: None,
                    };
                    let id = doc.create(NodeData::Element(elem));
                    if qname.ns != ns!(html) {
                        for attr in attrs {
                            if attr.name.ns != ns!() {
                                doc.set_attr_namespace(id, &attr_qual_name(&attr.name), &attr.name.ns);
                            }
                        }
                    }
                    (id, *template_contents)
                }
                SinkNodeData::Text(t) => (doc.create(NodeData::Text(t.clone())), None),
                SinkNodeData::Comment(s) => (doc.create(NodeData::Comment(s.clone())), None),
                SinkNodeData::Instruction(target, data) => (doc.create_instruction(target, data), None),
                SinkNodeData::Fragment => (doc.create(NodeData::Fragment), None),
                SinkNodeData::Document => (doc.create(NodeData::Document), None),
            };
            map[cid] = Some(dom_id);
            children_buf.push((cid, tpl_sink_id));
            c = nodes[cid].next_sibling;
        }
        // Push in reverse so stack traversal visits children in document order.
        for &(cid, tpl) in children_buf.iter().rev() {
            if let Some(tpl_src) = tpl {
                stack.push(tpl_src);
            }
            stack.push(cid);
        }
    }

    // Attach children in reverse pre-order (bottom-up): every parent still has `parent == None`.
    for u in order.into_iter().rev() {
        let Some(parent_dom) = map[u] else { continue };
        let mut c = nodes[u].first_child;
        while let Some(cid) = c {
            if let Some(child_dom) = map[cid] {
                doc.append(parent_dom, child_dom);
            }
            c = nodes[cid].next_sibling;
        }
    }
    // Only whole-document parses have a live form element pointer. In the
    // fragment algorithm src_root is the synthetic html element, never 0.
    if src_root == 0 {
        for &(control, form) in sink.form_owners.borrow().iter() {
            if let (Some(id), Some(owner)) = (map[control], map[form]) {
                doc.set_parser_form_owner(id, owner);
            }
        }
    }
}
