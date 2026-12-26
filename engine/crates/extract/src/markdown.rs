//! Markdown extraction: headings, nested lists, absolute links, images, fenced code blocks
//! with language, tables with colspan/rowspan, blockquotes, proper escaping, and visibility filtering.
use crate::main_content::{find_main_scope, is_boilerplate_element};
use crate::tables::parse_table_with_vis;
use crate::util::{
    attr_ci, collapse_ws, find_body, is_dangerous_scheme, is_non_content_tag, resolve_url,
    sanitize_unicode, MAX_DEPTH,
};
use crate::visibility::VisState;
use crate::Options;
use anvil_dom::{Document, NodeData};
use anvil_types::{NodeId, StyleMap};

pub(crate) fn extract_markdown(doc: &Document, styles: &StyleMap, opts: &Options) -> String {
    let mut ctx = MdCtx {
        doc,
        styles,
        opts,
        skip_boilerplate: false,
        inside_main_or_article: false,
    };

    let root = if opts.main_only {
        let scope = find_main_scope(doc, styles, opts.visible_only);
        ctx.skip_boilerplate = scope.skip_boilerplate;
        ctx.inside_main_or_article = scope.inside_main_or_article;
        scope.root
    } else {
        find_body(doc)
    };

    let vis = compute_initial_vis(doc, styles, root, opts.visible_only);
    if opts.visible_only && vis.hard_hidden {
        return String::new();
    }
    let out = ctx.render_blocks(root, vis, 0);
    normalize_blank_lines(&out)
}

fn compute_initial_vis(doc: &Document, styles: &StyleMap, root: NodeId, visible_only: bool) -> VisState {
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

struct MdCtx<'a> {
    doc: &'a Document,
    styles: &'a StyleMap,
    opts: &'a Options,
    skip_boilerplate: bool,
    inside_main_or_article: bool,
}

impl<'a> MdCtx<'a> {
    fn child_vis(&self, parent: VisState, id: NodeId) -> VisState {
        if self.opts.visible_only {
            parent.child_for(self.doc, id, self.styles)
        } else {
            parent
        }
    }

    fn clean_text(&self, s: &str) -> String {
        if self.opts.visible_only {
            sanitize_unicode(s)
        } else {
            s.to_string()
        }
    }

    fn render_blocks(&self, id: NodeId, vis: VisState, depth: usize) -> String {
        if depth > MAX_DEPTH {
            return String::new();
        }
        let Some(node) = self.doc.get(id) else {
            return String::new();
        };

        let mut blocks: Vec<String> = Vec::new();
        let mut inline_buf = String::new();

        let flush_inline = |inline_buf: &mut String, blocks: &mut Vec<String>| {
            let trimmed = trim_inline_lines(inline_buf);
            if !trimmed.is_empty() {
                blocks.push(trimmed);
            }
            inline_buf.clear();
        };

        let children = &node.children;
        for &child in children {
            let Some(cnode) = self.doc.get(child) else {
                continue;
            };
            match &cnode.data {
                NodeData::Comment(_) | NodeData::Doctype { .. } => {}
                NodeData::Text(t) => {
                    if self.opts.visible_only && vis.is_text_hidden() {
                        continue;
                    }
                    let cleaned = self.clean_text(t);
                    let collapsed = collapse_ws(&cleaned);
                    if !collapsed.is_empty() {
                        if collapsed == " "
                            && (inline_buf.is_empty() || inline_buf.ends_with([' ', '\n']))
                        {
                            continue;
                        }
                        if collapsed.starts_with(' ') && inline_buf.ends_with([' ', '\n']) {
                            let s = collapsed.trim_start_matches(' ');
                            inline_buf.push_str(&escape_md_text(s, inline_buf_at_line_start(&inline_buf)));
                        } else {
                            inline_buf.push_str(&escape_md_text(
                                &collapsed,
                                inline_buf_at_line_start(&inline_buf),
                            ));
                        }
                    }
                }
                NodeData::Document | NodeData::Fragment => {
                    flush_inline(&mut inline_buf, &mut blocks);
                    let sub = self.render_blocks(child, vis, depth + 1);
                    if !sub.is_empty() {
                        blocks.push(sub);
                    }
                }
                NodeData::Element(e) => {
                    let tag = e.tag.as_str();
                    if is_non_content_tag(tag) {
                        continue;
                    }
                    let cvis = self.child_vis(vis, child);
                    if self.opts.visible_only && cvis.hard_hidden {
                        continue;
                    }
                    if self.skip_boilerplate
                        && is_boilerplate_element(self.doc, child, self.inside_main_or_article)
                    {
                        continue;
                    }
                    if is_md_block_tag(tag) {
                        flush_inline(&mut inline_buf, &mut blocks);
                        let rendered = if matches!(tag, "article" | "main") && !self.inside_main_or_article {
                            let inner_ctx = MdCtx {
                                doc: self.doc,
                                styles: self.styles,
                                opts: self.opts,
                                skip_boilerplate: self.skip_boilerplate,
                                inside_main_or_article: true,
                            };
                            inner_ctx.render_block_element(child, tag, cvis, depth + 1)
                        } else {
                            self.render_block_element(child, tag, cvis, depth + 1)
                        };
                        if !rendered.is_empty() {
                            blocks.push(rendered);
                        }
                    } else {
                        let part = self.render_inline_element(
                            child,
                            tag,
                            cvis,
                            depth + 1,
                            inline_buf_at_line_start(&inline_buf),
                        );
                        if !part.is_empty() {
                            if part == " "
                                && (inline_buf.is_empty() || inline_buf.ends_with([' ', '\n']))
                            {
                                continue;
                            }
                            inline_buf.push_str(&part);
                        }
                    }
                }
            }
        }
        flush_inline(&mut inline_buf, &mut blocks);
        blocks.join("\n\n")
    }

    fn render_block_element(&self, id: NodeId, tag: &str, vis: VisState, depth: usize) -> String {
        if depth > MAX_DEPTH {
            return String::new();
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.as_bytes()[1].saturating_sub(b'0').clamp(1, 6) as usize;
                let inner = self.render_inline_children(id, vis, depth + 1, false);
                let flat = collapse_ws(&inner).trim().to_string();
                if flat.is_empty() {
                    String::new()
                } else {
                    format!("{} {}", "#".repeat(level), flat)
                }
            }
            "hr" => "---".to_string(),
            "p" => {
                let inner = self.render_inline_children(id, vis, depth + 1, true);
                trim_inline_lines(&inner)
            }
            "pre" => self.render_pre(id, vis, depth + 1),
            "blockquote" => {
                let inner = self.render_blocks(id, vis, depth + 1);
                if inner.is_empty() {
                    String::new()
                } else {
                    inner
                        .lines()
                        .map(|line| {
                            if line.is_empty() {
                                ">".to_string()
                            } else {
                                format!("> {}", line)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            "ul" => self.render_list(id, vis, depth + 1, false),
            "ol" => self.render_list(id, vis, depth + 1, true),
            "table" => self.render_table(id, vis),
            "li" => self.render_blocks(id, vis, depth + 1),
            "figure" => self.render_blocks(id, vis, depth + 1),
            "figcaption" => self.render_inline_children(id, vis, depth + 1, false),
            "dt" => {
                let inner = self.render_inline_children(id, vis, depth + 1, false);
                let t = inner.trim();
                if t.is_empty() { String::new() } else { format!("**{}**", t) }
            }
            "dd" => {
                let inner = self.render_blocks(id, vis, depth + 1);
                if inner.is_empty() { String::new() } else { format!(": {}", inner) }
            }
            _ => self.render_blocks(id, vis, depth + 1),
        }
    }

    fn render_pre(&self, id: NodeId, vis: VisState, depth: usize) -> String {
        let mut lang = detect_code_lang(self.doc, id);
        let mut code_node = None;
        for &c in self.doc.children(id) {
            if self.doc.tag(c) == "code" {
                code_node = Some(c);
                if lang.is_empty() {
                    lang = detect_code_lang(self.doc, c);
                }
                break;
            }
        }
        let target = code_node.unwrap_or(id);
        let target_vis = if let Some(cn) = code_node {
            self.child_vis(vis, cn)
        } else {
            vis
        };
        if self.opts.visible_only && target_vis.hard_hidden {
            return String::new();
        }
        let mut raw = String::new();
        self.collect_raw_text(target, target_vis, depth + 1, &mut raw);
        let trimmed = raw.trim_matches('\n');
        if trimmed.is_empty() && raw.trim().is_empty() {
            return String::new();
        }
        let fence_len = longest_run(trimmed, '`').max(2) + 1;
        let fence = "`".repeat(fence_len);
        let safe_lang: String = lang
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '#'))
            .collect();
        format!("{}{}\n{}\n{}", fence, safe_lang, trimmed, fence)
    }

    fn collect_raw_text(&self, id: NodeId, vis: VisState, depth: usize, out: &mut String) {
        if depth > MAX_DEPTH {
            return;
        }
        let Some(node) = self.doc.get(id) else {
            return;
        };
        for &c in &node.children {
            let Some(cn) = self.doc.get(c) else {
                continue;
            };
            match &cn.data {
                NodeData::Text(t) => {
                    if self.opts.visible_only && vis.is_text_hidden() {
                        continue;
                    }
                    out.push_str(&self.clean_text(t));
                }
                NodeData::Element(e) => {
                    if is_non_content_tag(&e.tag) {
                        continue;
                    }
                    let cvis = self.child_vis(vis, c);
                    if self.opts.visible_only && cvis.hard_hidden {
                        continue;
                    }
                    if e.tag == "br" {
                        out.push('\n');
                    } else {
                        self.collect_raw_text(c, cvis, depth + 1, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn render_list(&self, id: NodeId, vis: VisState, depth: usize, ordered: bool) -> String {
        let mut next_num: i64 = if ordered {
            attr_ci(self.doc, id, "start")
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(1)
        } else {
            1
        };
        let mut items = Vec::new();
        for &child in self.doc.children(id) {
            let tag = self.doc.tag(child);
            if is_non_content_tag(tag) {
                continue;
            }
            let cvis = self.child_vis(vis, child);
            if self.opts.visible_only && cvis.hard_hidden {
                continue;
            }
            if tag == "li" {
                if ordered {
                    if let Some(val) = attr_ci(self.doc, child, "value")
                        .and_then(|v| v.trim().parse::<i64>().ok())
                    {
                        next_num = val;
                    }
                }
                let marker = if ordered {
                    let m = format!("{}. ", next_num);
                    next_num = next_num.saturating_add(1);
                    m
                } else {
                    "- ".to_string()
                };
                let indent = " ".repeat(marker.len().clamp(2, 4));
                let body = self.render_li_body(child, cvis, depth + 1);
                if body.is_empty() {
                    continue;
                }
                let mut lines = body.lines();
                let first = lines.next().unwrap_or("");
                let mut item = format!("{}{}", marker, first);
                for line in lines {
                    if line.is_empty() {
                        item.push('\n');
                    } else {
                        item.push('\n');
                        item.push_str(&indent);
                        item.push_str(line);
                    }
                }
                items.push(item);
            } else if matches!(tag, "ul" | "ol") {
                let nested = self.render_list(child, cvis, depth + 1, tag == "ol");
                if !nested.is_empty() {
                    let indented = nested
                        .lines()
                        .map(|l| if l.is_empty() { String::new() } else { format!("  {}", l) })
                        .collect::<Vec<_>>()
                        .join("\n");
                    items.push(indented);
                }
            }
        }
        items.join("\n")
    }

    fn render_li_body(&self, li_id: NodeId, vis: VisState, depth: usize) -> String {
        if depth > MAX_DEPTH {
            return String::new();
        }
        let Some(node) = self.doc.get(li_id) else {
            return String::new();
        };
        let mut parts: Vec<(bool, String)> = Vec::new();
        let mut inline_buf = String::new();
        let flush = |buf: &mut String, parts: &mut Vec<(bool, String)>| {
            let t = trim_inline_lines(buf);
            if !t.is_empty() {
                parts.push((false, t));
            }
            buf.clear();
        };
        for &child in &node.children {
            let Some(cn) = self.doc.get(child) else {
                continue;
            };
            match &cn.data {
                NodeData::Comment(_) | NodeData::Doctype { .. } => {}
                NodeData::Text(t) => {
                    if self.opts.visible_only && vis.is_text_hidden() {
                        continue;
                    }
                    let cleaned = self.clean_text(t);
                    let collapsed = collapse_ws(&cleaned);
                    if !collapsed.is_empty() {
                        if collapsed == " "
                            && (inline_buf.is_empty() || inline_buf.ends_with([' ', '\n']))
                        {
                            continue;
                        }
                        if collapsed.starts_with(' ') && inline_buf.ends_with([' ', '\n']) {
                            let s = collapsed.trim_start_matches(' ');
                            inline_buf.push_str(&escape_md_text(
                                s,
                                inline_buf_at_line_start(&inline_buf),
                            ));
                        } else {
                            inline_buf.push_str(&escape_md_text(
                                &collapsed,
                                inline_buf_at_line_start(&inline_buf),
                            ));
                        }
                    }
                }
                NodeData::Element(e) => {
                    let tag = e.tag.as_str();
                    if is_non_content_tag(tag) {
                        continue;
                    }
                    let cvis = self.child_vis(vis, child);
                    if self.opts.visible_only && cvis.hard_hidden {
                        continue;
                    }
                    if is_md_block_tag(tag) {
                        flush(&mut inline_buf, &mut parts);
                        let is_list = matches!(tag, "ul" | "ol");
                        let rendered = self.render_block_element(child, tag, cvis, depth + 1);
                        if !rendered.is_empty() {
                            parts.push((is_list, rendered));
                        }
                    } else {
                        let part = self.render_inline_element(
                            child,
                            tag,
                            cvis,
                            depth + 1,
                            inline_buf_at_line_start(&inline_buf),
                        );
                        if part == " "
                            && (inline_buf.is_empty() || inline_buf.ends_with([' ', '\n']))
                        {
                            continue;
                        }
                        inline_buf.push_str(&part);
                    }
                }
                _ => {}
            }
        }
        flush(&mut inline_buf, &mut parts);
        let mut out = String::new();
        for (i, (is_list, text)) in parts.into_iter().enumerate() {
            if i > 0 {
                if is_list {
                    out.push('\n');
                } else {
                    out.push_str("\n\n");
                }
            }
            out.push_str(&text);
        }
        out
    }

    fn render_table(&self, id: NodeId, vis: VisState) -> String {
        let grid = parse_table_with_vis(
            self.doc,
            id,
            if self.opts.visible_only { Some(self.styles) } else { None },
            self.opts.visible_only,
            vis,
        );
        if grid.all_rows.is_empty() {
            return String::new();
        }
        let ncols = grid.all_rows.iter().map(|r| r.len()).max().unwrap_or(0);
        if ncols == 0 {
            return String::new();
        }
        let mut lines = Vec::new();
        if let Some(cap) = &grid.caption {
            if !cap.is_empty() {
                lines.push(format!("*{}*", escape_md_cell(cap)));
                lines.push(String::new());
            }
        }
        let (header, body): (Vec<String>, &[Vec<String>]) = if !grid.headers.is_empty() {
            (grid.headers.clone(), &grid.body_rows)
        } else {
            (grid.all_rows[0].clone(), &grid.all_rows[1..])
        };
        lines.push(format_md_row(&header, ncols));
        let sep = std::iter::repeat_n("---", ncols)
            .collect::<Vec<_>>()
            .join(" | ");
        lines.push(format!("| {} |", sep));
        for row in body {
            lines.push(format_md_row(row, ncols));
        }
        lines.join("\n")
    }

    fn render_inline_children(
        &self,
        id: NodeId,
        vis: VisState,
        depth: usize,
        allow_line_start_escape: bool,
    ) -> String {
        if depth > MAX_DEPTH {
            return String::new();
        }
        let Some(node) = self.doc.get(id) else {
            return String::new();
        };
        let mut out = String::new();
        for &child in &node.children {
            let Some(cnode) = self.doc.get(child) else {
                continue;
            };
            match &cnode.data {
                NodeData::Comment(_) | NodeData::Doctype { .. } => {}
                NodeData::Text(t) => {
                    if self.opts.visible_only && vis.is_text_hidden() {
                        continue;
                    }
                    let cleaned = self.clean_text(t);
                    let collapsed = collapse_ws(&cleaned);
                    if collapsed.is_empty() {
                        continue;
                    }
                    let at_start = allow_line_start_escape && inline_buf_at_line_start(&out);
                    if collapsed == " " && (out.is_empty() || out.ends_with([' ', '\n'])) {
                        continue;
                    }
                    if collapsed.starts_with(' ') && out.ends_with([' ', '\n']) {
                        out.push_str(&escape_md_text(collapsed.trim_start_matches(' '), at_start));
                    } else {
                        out.push_str(&escape_md_text(&collapsed, at_start));
                    }
                }
                NodeData::Element(e) => {
                    let tag = e.tag.as_str();
                    if is_non_content_tag(tag) {
                        continue;
                    }
                    let cvis = self.child_vis(vis, child);
                    if self.opts.visible_only && cvis.hard_hidden {
                        continue;
                    }
                    if self.skip_boilerplate
                        && is_boilerplate_element(self.doc, child, self.inside_main_or_article)
                    {
                        continue;
                    }
                    let at_start = allow_line_start_escape && inline_buf_at_line_start(&out);
                    let part = self.render_inline_element(child, tag, cvis, depth + 1, at_start);
                    if part == " " && (out.is_empty() || out.ends_with([' ', '\n'])) {
                        continue;
                    }
                    out.push_str(&part);
                }
                _ => {}
            }
        }
        out
    }

    fn render_inline_element(
        &self,
        id: NodeId,
        tag: &str,
        vis: VisState,
        depth: usize,
        at_line_start: bool,
    ) -> String {
        if depth > MAX_DEPTH {
            return String::new();
        }
        match tag {
            "br" => "\n".to_string(),
            "img" => {
                if self.opts.visible_only && vis.is_element_hidden() {
                    return String::new();
                }
                let Some(raw_src) = attr_ci(self.doc, id, "src") else {
                    return String::new();
                };
                let Some(src) = resolve_url(&self.opts.base_url, raw_src) else {
                    return String::new();
                };
                if is_dangerous_scheme(&src) {
                    return String::new();
                }
                let alt_raw = attr_ci(self.doc, id, "alt").unwrap_or("");
                let alt = escape_md_bracket_text(collapse_ws(&self.clean_text(alt_raw)).trim());
                format!("![{}]({})", alt, escape_md_url(&src))
            }
            "a" => {
                let inner = self.render_inline_children(id, vis, depth + 1, false);
                let trimmed = inner.trim();
                let Some(raw_href) = attr_ci(self.doc, id, "href") else {
                    return inner;
                };
                let Some(href) = resolve_url(&self.opts.base_url, raw_href) else {
                    return inner;
                };
                if is_dangerous_scheme(&href) || trimmed.is_empty() {
                    return trimmed.to_string();
                }
                let title_part = attr_ci(self.doc, id, "title")
                    .map(|t| collapse_ws(&self.clean_text(t)).trim().to_string())
                    .filter(|t| !t.is_empty())
                    .map(|t| format!(" \"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")))
                    .unwrap_or_default();
                format!("[{}]({}{})", trimmed, escape_md_url(&href), title_part)
            }
            "code" | "kbd" | "samp" => {
                let mut raw = String::new();
                self.collect_raw_text(id, vis, depth + 1, &mut raw);
                let flat = raw.replace('\n', " ");
                if flat.is_empty() {
                    return String::new();
                }
                wrap_inline_code(&flat)
            }
            "strong" | "b" => wrap_emphasis(&self.render_inline_children(id, vis, depth + 1, false), "**"),
            "em" | "i" => wrap_emphasis(&self.render_inline_children(id, vis, depth + 1, false), "*"),
            "del" | "s" | "strike" => {
                wrap_emphasis(&self.render_inline_children(id, vis, depth + 1, false), "~~")
            }
            _ => self.render_inline_children(id, vis, depth + 1, at_line_start),
        }
    }
}

fn is_md_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "search"
            | "section"
            | "table"
            | "ul"
    )
}

fn inline_buf_at_line_start(buf: &str) -> bool {
    buf.is_empty() || buf.ends_with('\n')
}

fn trim_inline_lines(s: &str) -> String {
    s.lines()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn normalize_blank_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    for line in s.lines() {
        let is_blank = line.trim().is_empty();
        if is_blank {
            if !out.is_empty() && blank_run == 0 {
                out.push('\n');
                blank_run = 1;
            }
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line.trim_end());
            blank_run = 0;
        }
    }
    out.trim().to_string()
}

fn escape_md_text(s: &str, at_line_start: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut line_start = at_line_start;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push('\n');
            line_start = true;
            i += 1;
            continue;
        }
        if line_start {
            match c {
                '#' | '>' => {
                    out.push('\\');
                    out.push(c);
                    line_start = false;
                    i += 1;
                    continue;
                }
                '-' | '+' | '=' => {
                    if chars.get(i + 1).is_none_or(|n| *n == ' ' || *n == '-' || *n == '=') {
                        out.push('\\');
                    }
                    out.push(c);
                    line_start = false;
                    i += 1;
                    continue;
                }
                '0'..='9' => {
                    let mut j = i;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j < chars.len()
                        && matches!(chars[j], '.' | ')')
                        && chars.get(j + 1).is_some_and(|n| *n == ' ')
                    {
                        for &d in &chars[i..j] {
                            out.push(d);
                        }
                        out.push('\\');
                        out.push(chars[j]);
                        i = j + 1;
                        line_start = false;
                        continue;
                    }
                }
                _ => {}
            }
            if c != ' ' {
                line_start = false;
            }
        }
        match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '~' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

fn escape_md_bracket_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn escape_md_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        match c {
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            ' ' => out.push_str("%20"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_md_cell(s: &str) -> String {
    let flat = collapse_ws(s);
    let trimmed = flat.trim();
    let mut out = String::with_capacity(trimmed.len());
    for c in trimmed.chars() {
        match c {
            '|' => out.push_str("\\|"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

fn format_md_row(row: &[String], ncols: usize) -> String {
    let cells: Vec<String> = (0..ncols)
        .map(|i| row.get(i).map(|s| escape_md_cell(s)).unwrap_or_default())
        .collect();
    format!("| {} |", cells.join(" | "))
}

fn wrap_emphasis(inner: &str, marker: &str) -> String {
    let lead_len = inner.len() - inner.trim_start().len();
    let trail_len = inner.len() - inner.trim_end().len();
    let lead = &inner[..lead_len];
    let core = inner.trim();
    let trail = if trail_len > 0 && core.len() + lead_len < inner.len() {
        &inner[inner.len() - trail_len..]
    } else {
        ""
    };
    if core.is_empty() {
        inner.to_string()
    } else {
        format!("{}{}{}{}{}", lead, marker, core, marker, trail)
    }
}

fn wrap_inline_code(code: &str) -> String {
    let run = longest_run(code, '`');
    let ticks = "`".repeat(run + 1);
    let needs_pad = code.starts_with('`')
        || code.ends_with('`')
        || (code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty());
    if needs_pad {
        format!("{} {} {}", ticks, code, ticks)
    } else {
        format!("{}{}{}", ticks, code, ticks)
    }
}

fn longest_run(s: &str, target: char) -> usize {
    let mut best = 0usize;
    let mut cur = 0usize;
    for c in s.chars() {
        if c == target {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}

fn detect_code_lang(doc: &Document, id: NodeId) -> String {
    for attr in ["data-language", "data-lang"] {
        if let Some(v) = attr_ci(doc, id, attr) {
            let t = v.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    if let Some(class) = attr_ci(doc, id, "class") {
        for tok in class.split_whitespace() {
            let lower = tok.to_ascii_lowercase();
            for prefix in ["language-", "lang-", "highlight-"] {
                if let Some(lang) = lower.strip_prefix(prefix) {
                    if !lang.is_empty() && lang != "source" {
                        return lang.to_string();
                    }
                }
            }
        }
    }
    String::new()
}
