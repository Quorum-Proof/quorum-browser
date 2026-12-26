//! Plain text extraction laid out like `innerText`.
use crate::main_content::{find_main_scope, is_boilerplate_element};
use crate::util::{
    find_body, is_block_tag, is_css_ws, is_non_content_tag, is_paragraph_tag, sanitize_unicode,
    MAX_DEPTH,
};
use crate::visibility::{apply_text_transform, VisState};
use crate::Options;
use anvil_dom::{Document, NodeData};
use anvil_types::{Display, NodeId, StyleMap, WhiteSpace};

pub(crate) fn extract_text(doc: &Document, styles: &StyleMap, opts: &Options) -> String {
    extract_scope(doc, styles, opts, None)
}

pub(crate) fn extract_scope(doc: &Document, styles: &StyleMap, opts: &Options, node: Option<NodeId>) -> String {
    let mut ctx = TextCtx {
        doc,
        styles,
        opts,
        skip_boilerplate: false,
        inside_main_or_article: false,
        out: String::new(),
        pending_newlines: 0,
        pending_space: false,
        in_table_cell: false,
        cell_has_content: false,
    };

    let root = if let Some(root) = node { root } else if opts.main_only {
        let scope = find_main_scope(doc, styles, opts.visible_only);
        ctx.skip_boilerplate = scope.skip_boilerplate;
        ctx.inside_main_or_article = scope.inside_main_or_article;
        scope.root
    } else {
        find_body(doc)
    };

    let vis = initial_vis(doc, styles, root, opts.visible_only);
    if opts.visible_only && vis.hard_hidden {
        return String::new();
    }
    ctx.walk(root, vis, 0, true, matches!(doc.tag(root), "pre"));
    finalize(&ctx.out)
}

fn initial_vis(doc: &Document, styles: &StyleMap, root: NodeId, visible_only: bool) -> VisState {
    if !visible_only {
        return VisState::default();
    }
    let mut chain = Vec::new();
    let mut cur = Some(root);
    let mut guard = 0usize;
    while let Some(id) = cur {
        guard += 1;
        if guard > MAX_DEPTH {
            break;
        }
        chain.push(id);
        cur = doc.parent(id);
    }
    let mut vis = VisState::default();
    for id in chain.into_iter().rev() {
        vis = vis.child_for(doc, id, styles);
        if vis.hard_hidden {
            break;
        }
    }
    vis
}

struct TextCtx<'a> {
    doc: &'a Document,
    styles: &'a StyleMap,
    opts: &'a Options,
    skip_boilerplate: bool,
    inside_main_or_article: bool,
    out: String,
    pending_newlines: usize,
    pending_space: bool,
    in_table_cell: bool,
    cell_has_content: bool,
}

impl<'a> TextCtx<'a> {
    fn walk(&mut self, id: NodeId, vis: VisState, depth: usize, skip_self_check: bool, in_pre_tag: bool) {
        if depth > MAX_DEPTH {
            return;
        }
        let Some(node) = self.doc.get(id) else {
            return;
        };
        match &node.data {
            NodeData::Comment(_) | NodeData::Doctype { .. } => {}
            NodeData::Document | NodeData::Fragment => {
                for &c in &node.children {
                    self.walk(c, vis, depth + 1, false, in_pre_tag);
                }
            }
            NodeData::Text(t) => {
                if self.opts.visible_only && vis.is_text_hidden() {
                    return;
                }
                let cleaned = if self.opts.visible_only {
                    sanitize_unicode(t)
                } else {
                    t.clone()
                };
                let transformed = apply_text_transform(&cleaned, vis.text_transform);
                let ws = if in_pre_tag && vis.white_space == WhiteSpace::Normal {
                    WhiteSpace::Pre
                } else {
                    vis.white_space
                };
                self.push_text(&transformed, ws);
            }
            NodeData::Element(e) => {
                let tag = e.tag.as_str();
                if is_non_content_tag(tag) {
                    return;
                }
                let next_vis = if skip_self_check {
                    vis
                } else if self.opts.visible_only {
                    vis.child_for(self.doc, id, self.styles)
                } else {
                    let mut v = vis;
                    if let Some(s) = self.styles.get(id) {
                        v.text_transform = s.text_transform;
                        v.white_space = s.white_space;
                        v.display_override = Some(s.display);
                    }
                    v
                };
                if self.opts.visible_only && next_vis.hard_hidden {
                    return;
                }
                if self.skip_boilerplate
                    && !skip_self_check
                    && is_boilerplate_element(self.doc, id, self.inside_main_or_article)
                {
                    return;
                }
                if tag == "br" {
                    self.emit_break(1, true);
                    return;
                }
                if tag == "hr" {
                    self.emit_break(2, false);
                    return;
                }
                if matches!(tag, "td" | "th") {
                    if self.cell_has_content && self.pending_newlines == 0 {
                        self.pending_space = false;
                        self.out.push('\t');
                    }
                    let prev_in = self.in_table_cell;
                    self.in_table_cell = true;
                    for &c in &node.children {
                        self.walk(c, next_vis, depth + 1, false, false);
                    }
                    self.in_table_cell = prev_in;
                    self.cell_has_content = true;
                    return;
                }
                if tag == "tr" {
                    self.emit_break(1, false);
                    let prev_cell = self.cell_has_content;
                    self.cell_has_content = false;
                    for &c in &node.children {
                        self.walk(c, next_vis, depth + 1, false, false);
                    }
                    self.cell_has_content = prev_cell;
                    self.emit_break(1, false);
                    return;
                }

                let is_block = match next_vis.display_override {
                    Some(Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::Contents) => false,
                    Some(Display::Block | Display::FlowRoot | Display::Flex | Display::Grid | Display::ListItem | Display::Table | Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup | Display::TableCaption) => true,
                    _ => is_block_tag(tag),
                };
                let break_count = if is_paragraph_tag(tag) { 2 } else if is_block { 1 } else { 0 };
                if break_count > 0 {
                    self.emit_break(break_count, false);
                }
                let prev_in_main = self.inside_main_or_article;
                if matches!(tag, "article" | "main") {
                    self.inside_main_or_article = true;
                }
                let next_pre = in_pre_tag || tag == "pre";
                for &c in &node.children {
                    self.walk(c, next_vis, depth + 1, false, next_pre);
                }
                self.inside_main_or_article = prev_in_main;
                if break_count > 0 {
                    self.emit_break(break_count, false);
                }
            }
        }
    }

    fn emit_break(&mut self, count: usize, force: bool) {
        self.pending_space = false;
        if force {
            self.flush_newlines();
            self.out.push('\n');
            self.pending_newlines = 0;
        } else if !self.out.is_empty() {
            self.pending_newlines = self.pending_newlines.max(count);
        }
    }

    fn flush_newlines(&mut self) {
        if self.pending_newlines > 0 {
            while self.out.ends_with(' ') || self.out.ends_with('\t') {
                self.out.pop();
            }
            for _ in 0..self.pending_newlines {
                self.out.push('\n');
            }
            self.pending_newlines = 0;
        }
    }

    fn push_text(&mut self, s: &str, ws: WhiteSpace) {
        match ws {
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::BreakSpaces => {
                if !s.is_empty() {
                    self.flush_newlines();
                    self.pending_space = false;
                    self.out.push_str(s);
                }
            }
            WhiteSpace::PreLine => {
                for ch in s.chars() {
                    if ch == '\n' {
                        self.pending_space = false;
                        self.flush_newlines();
                        while self.out.ends_with(' ') {
                            self.out.pop();
                        }
                        self.out.push('\n');
                    } else if is_css_ws(ch) {
                        if !self.out.is_empty() && !self.out.ends_with('\n') && self.pending_newlines == 0 {
                            self.pending_space = true;
                        }
                    } else {
                        self.flush_newlines();
                        if self.pending_space {
                            self.out.push(' ');
                            self.pending_space = false;
                        }
                        self.out.push(ch);
                    }
                }
            }
            WhiteSpace::Normal | WhiteSpace::NoWrap => {
                for ch in s.chars() {
                    if is_css_ws(ch) {
                        if !self.out.is_empty() && !self.out.ends_with('\n') && self.pending_newlines == 0 {
                            self.pending_space = true;
                        }
                    } else {
                        self.flush_newlines();
                        if self.pending_space && !self.out.ends_with([' ', '\n', '\t']) {
                            self.out.push(' ');
                        }
                        self.pending_space = false;
                        self.out.push(ch);
                    }
                }
            }
        }
    }
}

fn finalize(s: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let mut blank = 0usize;
    for raw in s.lines() {
        let trimmed_end = raw.trim_end_matches(' ');
        if trimmed_end.trim_matches('\t').trim_matches(' ').is_empty() {
            if !lines.is_empty() && blank == 0 {
                lines.push("");
                blank = 1;
            }
        } else {
            lines.push(trimmed_end);
            blank = 0;
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}
