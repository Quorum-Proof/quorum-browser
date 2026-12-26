//! CSS stylesheet parser built on `cssparser` with error recovery, at-rules, and CSS Nesting.

use crate::property::Declaration;
use crate::selector_bridge::{parse_selector_list, CompiledSelector};
use crate::values::{
    parse_declaration_into, resolve_url, supports_declaration,
};
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use std::collections::HashMap;

const MAX_NESTING_DEPTH: usize = 48;
const MAX_SELECTOR_EXPANSION: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LayerId(pub(crate) u32);

/// Tree of declared `@layer`s preserving CSS Cascade Level 5 ordering.
#[derive(Debug, Clone, Default)]
pub(crate) struct LayerTree {
    nodes: Vec<LayerNode>,
    root_children: Vec<LayerId>,
    anon_counter: u32,
}

#[derive(Debug, Clone)]
struct LayerNode {
    name: String,
    children: Vec<LayerId>,
}

impl LayerTree {
    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.root_children.clear();
        self.anon_counter = 0;
    }

    pub(crate) fn intern_path(&mut self, prefix: Option<LayerId>, path: &[&str]) -> Option<LayerId> {
        let mut cur = prefix;
        for &seg in path {
            if seg.is_empty() {
                continue;
            }
            cur = Some(self.intern_child(cur, seg));
        }
        cur
    }

    pub(crate) fn create_anonymous(&mut self, prefix: Option<LayerId>) -> LayerId {
        self.anon_counter += 1;
        let name = format!("__anon_{}", self.anon_counter);
        self.intern_child(prefix, &name)
    }

    fn intern_child(&mut self, parent: Option<LayerId>, name: &str) -> LayerId {
        let existing = match parent {
            None => self
                .root_children
                .iter()
                .copied()
                .find(|id| self.nodes[id.0 as usize].name == name),
            Some(pid) => self.nodes[pid.0 as usize]
                .children
                .iter()
                .copied()
                .find(|id| self.nodes[id.0 as usize].name == name),
        };
        if let Some(id) = existing {
            return id;
        }
        let id = LayerId(self.nodes.len() as u32);
        self.nodes.push(LayerNode {
            name: name.to_string(),
            children: Vec::new(),
        });
        match parent {
            None => self.root_children.push(id),
            Some(pid) => self.nodes[pid.0 as usize].children.push(id),
        }
        id
    }

    /// Assigns linear cascade ranks via DFS post-order:
    /// nested sublayers `a.b` rank strictly BEFORE their parent `a` (CSS Cascade 5 §6.4.2).
    pub(crate) fn compute_ranks(&self) -> Vec<u32> {
        let mut ranks = vec![0u32; self.nodes.len()];
        let mut next_rank = 0u32;
        fn dfs(nodes: &[LayerNode], id: LayerId, ranks: &mut [u32], next_rank: &mut u32) {
            let idx = id.0 as usize;
            for &child in &nodes[idx].children {
                dfs(nodes, child, ranks, next_rank);
            }
            ranks[idx] = *next_rank;
            *next_rank += 1;
        }
        for &root in &self.root_children {
            dfs(&self.nodes, root, &mut ranks, &mut next_rank);
        }
        ranks
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContainerCondition {
    pub(crate) name: Option<String>,
    pub(crate) query: ContainerQuery,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ContainerQuery {
    Size(SizeFeature),
    Style { prop: String, value: Option<String> },
    Not(Box<ContainerQuery>),
    And(Vec<ContainerQuery>),
    Or(Vec<ContainerQuery>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SizeFeature {
    WidthCmp(CmpOp, f32),
    HeightCmp(CmpOp, f32),
    AspectRatioCmp(CmpOp, f32),
    OrientationLandscape,
    OrientationPortrait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CmpOp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedStyleRule {
    pub(crate) selectors: Vec<CompiledSelector>,
    pub(crate) declarations: Vec<Declaration>,
    pub(crate) layer: Option<LayerId>,
    pub(crate) media_queries: Vec<String>,
    pub(crate) containers: Vec<ContainerCondition>,
    pub(crate) order: u32,
}

#[derive(Debug, Default)]
pub(crate) struct ParsedSheet {
    pub(crate) rules: Vec<ParsedStyleRule>,
    pub(crate) imports: Vec<String>,
    pub(crate) font_faces: Vec<(String, String, u16, bool)>,
}

pub(crate) fn parse_stylesheet(
    css: &str,
    base_url: &str,
    sheet_media: Option<&str>,
    layers: &mut LayerTree,
    next_order: &mut u32,
) -> ParsedSheet {
    let mut out = ParsedSheet::default();
    let mut media_stack = Vec::new();
    if let Some(m) = sheet_media {
        let trimmed = m.trim();
        if !trimmed.is_empty() {
            media_stack.push(trimmed.to_string());
        }
    }
    let mut ctx = ParseCtx {
        base_url,
        layers,
        next_order,
        out: &mut out,
        media_stack,
        container_stack: Vec::new(),
        layer_stack: Vec::new(),
        parent_selectors: Vec::new(),
        allow_imports: true,
        depth: 0,
    };

    let mut parser = Parser::new(css);
    let mut top = TopLevelParser { ctx: &mut ctx };
    for _ in StyleSheetParser::new(&mut parser, &mut top) {}
    out
}

struct ParseCtx<'a> {
    base_url: &'a str,
    layers: &'a mut LayerTree,
    next_order: &'a mut u32,
    out: &'a mut ParsedSheet,
    media_stack: Vec<String>,
    container_stack: Vec<ContainerCondition>,
    layer_stack: Vec<LayerId>,
    parent_selectors: Vec<String>,
    allow_imports: bool,
    depth: usize,
}

impl<'a> ParseCtx<'a> {
    fn current_layer(&self) -> Option<LayerId> {
        self.layer_stack.last().copied()
    }

    fn alloc_order(&mut self) -> u32 {
        let o = *self.next_order;
        *self.next_order = self.next_order.saturating_add(1);
        o
    }

    fn emit_rule(&mut self, raw_selectors: &[String], declarations: Vec<Declaration>) {
        if declarations.is_empty() || raw_selectors.is_empty() {
            return;
        }
        let mut compiled = Vec::new();
        for sel_str in raw_selectors {
            if let Ok(list) = parse_selector_list(sel_str) {
                compiled.extend(list);
            }
        }
        if compiled.is_empty() {
            return;
        }
        let order = self.alloc_order();
        self.out.rules.push(ParsedStyleRule {
            selectors: compiled,
            declarations,
            layer: self.current_layer(),
            media_queries: self.media_stack.clone(),
            containers: self.container_stack.clone(),
            order,
        });
    }
}

enum AtPrelude {
    Charset,
    Import {
        url: String,
        layer: Option<Option<Vec<String>>>,
        supported: bool,
    },
    Layer(Vec<Vec<String>>),
    Media(String),
    Supports(bool),
    FontFace,
    Container(ContainerCondition),
    Ignored,
}

struct TopLevelParser<'a, 'b> {
    ctx: &'b mut ParseCtx<'a>,
}

impl<'i, 'a, 'b> AtRuleParser<'i> for TopLevelParser<'a, 'b> {
    type Prelude = AtPrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        parse_at_prelude(&name, input, self.ctx.base_url, self.ctx.allow_imports)
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        handle_statement_at_rule(prelude, self.ctx)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<Self::Error>> {
        self.ctx.allow_imports = false;
        handle_block_at_rule(prelude, input, self.ctx, false)
    }
}

impl<'i, 'a, 'b> QualifiedRuleParser<'i> for TopLevelParser<'a, 'b> {
    type Prelude = Vec<String>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start).trim();
        if raw.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        let parts = split_selector_list(raw);
        if parts.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        // Validate at least one selector parses cleanly
        if !parts.iter().any(|s| parse_selector_list(s).is_ok()) {
            return Err(ParseError::unexpected_token());
        }
        Ok(parts)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        self.ctx.allow_imports = false;
        parse_style_block(prelude, input, self.ctx);
        Ok(())
    }
}

fn parse_at_prelude<'i>(
    name: &str,
    input: &mut Parser<'i>,
    base_url: &str,
    allow_imports: bool,
) -> Result<AtPrelude, ParseError<()>> {
    let lname = name.to_ascii_lowercase();
    match lname.as_str() {
        "charset" => {
            while input.next().is_ok() {}
            Ok(AtPrelude::Charset)
        }
        "import" => {
            if !allow_imports {
                while input.next().is_ok() {}
                return Ok(AtPrelude::Ignored);
            }
            let raw_url = input
                .expect_url_or_string()
                .map_err(|_| ParseError::unexpected_token())?
                .to_string();
            let resolved = resolve_url(base_url, &raw_url);
            let mut layer: Option<Option<Vec<String>>> = None;
            let mut supported = true;

            if input.try_parse(|p| p.expect_ident_matching("layer")).is_ok() {
                layer = Some(None);
            } else if input
                .try_parse(|p| p.expect_function_matching("layer"))
                .is_ok()
            {
                let path = input
                    .parse_nested_block(|p| -> Result<Vec<String>, ParseError<()>> {
                        parse_layer_name(p).map_err(|_| ParseError::unexpected_token())
                    })
                    .map_err(|_| ParseError::unexpected_token())?;
                layer = Some(Some(path));
            }
            if input
                .try_parse(|p| p.expect_function_matching("supports"))
                .is_ok()
            {
                let ok = input
                    .parse_nested_block(|p| -> Result<bool, ParseError<()>> {
                        let start = p.position();
                        while p.next().is_ok() {}
                        let s = p.slice_from(start).trim();
                        Ok(eval_supports_import_arg(s))
                    })
                    .unwrap_or(false);
                supported = ok;
            }
            // Consume any trailing media query tokens
            while input.next().is_ok() {}
            Ok(AtPrelude::Import {
                url: resolved,
                layer,
                supported,
            })
        }
        "layer" => {
            let mut names = Vec::new();
            if !input.is_exhausted() {
                loop {
                    let path =
                        parse_layer_name(input).map_err(|_| ParseError::unexpected_token())?;
                    names.push(path);
                    if input.try_parse(|p| p.expect_comma()).is_err() {
                        break;
                    }
                }
            }
            Ok(AtPrelude::Layer(names))
        }
        "media" => {
            let start = input.position();
            while input.next().is_ok() {}
            let q = input.slice_from(start).trim().to_string();
            Ok(AtPrelude::Media(q))
        }
        "supports" => {
            let start = input.position();
            while input.next().is_ok() {}
            let cond = input.slice_from(start).trim();
            Ok(AtPrelude::Supports(eval_supports_condition(cond)))
        }
        "font-face" => {
            while input.next().is_ok() {}
            Ok(AtPrelude::FontFace)
        }
        "container" => {
            let start = input.position();
            while input.next().is_ok() {}
            let raw = input.slice_from(start).trim();
            let cond = parse_container_prelude(raw);
            Ok(AtPrelude::Container(cond))
        }
        _ => {
            while input.next().is_ok() {}
            Ok(AtPrelude::Ignored)
        }
    }
}

fn handle_statement_at_rule(prelude: AtPrelude, ctx: &mut ParseCtx<'_>) -> Result<(), ()> {
    match prelude {
        AtPrelude::Charset => Ok(()),
        AtPrelude::Import {
            url,
            layer,
            supported,
        } => {
            if let Some(layer_opt) = layer {
                let prefix = ctx.current_layer();
                match layer_opt {
                    Some(path) => {
                        let refs: Vec<&str> = path.iter().map(|s| s.as_str()).collect();
                        ctx.layers.intern_path(prefix, &refs);
                    }
                    None => {
                        ctx.layers.create_anonymous(prefix);
                    }
                }
            }
            if supported && !url.is_empty() {
                ctx.out.imports.push(url);
            }
            Ok(())
        }
        AtPrelude::Layer(names) => {
            let prefix = ctx.current_layer();
            for path in names {
                let refs: Vec<&str> = path.iter().map(|s| s.as_str()).collect();
                ctx.layers.intern_path(prefix, &refs);
            }
            Ok(())
        }
        AtPrelude::Ignored => Ok(()),
        _ => Err(()),
    }
}

fn handle_block_at_rule<'i>(
    prelude: AtPrelude,
    input: &mut Parser<'i>,
    ctx: &mut ParseCtx<'_>,
    inside_style_rule: bool,
) -> Result<(), ParseError<()>> {
    if ctx.depth >= MAX_NESTING_DEPTH {
        while input.next().is_ok() {}
        return Ok(());
    }
    match prelude {
        AtPrelude::Media(query) => {
            ctx.media_stack.push(query);
            ctx.depth += 1;
            parse_nested_rule_list(input, ctx, inside_style_rule);
            ctx.depth -= 1;
            ctx.media_stack.pop();
            Ok(())
        }
        AtPrelude::Supports(matched) => {
            if matched {
                ctx.depth += 1;
                parse_nested_rule_list(input, ctx, inside_style_rule);
                ctx.depth -= 1;
            } else {
                while input.next().is_ok() {}
            }
            Ok(())
        }
        AtPrelude::Layer(names) => {
            if names.len() > 1 {
                while input.next().is_ok() {}
                return Err(ParseError::unexpected_token());
            }
            let prefix = ctx.current_layer();
            let layer_id = if let Some(path) = names.first() {
                let refs: Vec<&str> = path.iter().map(|s| s.as_str()).collect();
                ctx.layers
                    .intern_path(prefix, &refs)
                    .unwrap_or_else(|| ctx.layers.create_anonymous(prefix))
            } else {
                ctx.layers.create_anonymous(prefix)
            };
            ctx.layer_stack.push(layer_id);
            ctx.depth += 1;
            parse_nested_rule_list(input, ctx, inside_style_rule);
            ctx.depth -= 1;
            ctx.layer_stack.pop();
            Ok(())
        }
        AtPrelude::Container(cond) => {
            ctx.container_stack.push(cond);
            ctx.depth += 1;
            parse_nested_rule_list(input, ctx, inside_style_rule);
            ctx.depth -= 1;
            ctx.container_stack.pop();
            Ok(())
        }
        AtPrelude::FontFace => {
            parse_font_face_block(input, ctx.base_url, &mut ctx.out.font_faces);
            Ok(())
        }
        AtPrelude::Ignored | AtPrelude::Charset | AtPrelude::Import { .. } => {
            while input.next().is_ok() {}
            Ok(())
        }
    }
}

fn parse_nested_rule_list<'i>(
    input: &mut Parser<'i>,
    ctx: &mut ParseCtx<'_>,
    inside_style_rule: bool,
) {
    if inside_style_rule {
        let parent = ctx.parent_selectors.clone();
        parse_style_block(parent, input, ctx);
    } else {
        let mut inner = TopLevelParser { ctx };
        for _ in StyleSheetParser::new(input, &mut inner) {}
    }
}

fn parse_style_block<'i>(
    selectors: Vec<String>,
    input: &mut Parser<'i>,
    ctx: &mut ParseCtx<'_>,
) {
    if ctx.depth >= MAX_NESTING_DEPTH {
        while input.next().is_ok() {}
        return;
    }
    let prev_parents = std::mem::replace(&mut ctx.parent_selectors, selectors.clone());
    ctx.depth += 1;

    let mut body = StyleBodyParser {
        ctx,
        current_selectors: selectors,
        pending_decls: Vec::new(),
    };

    for _ in RuleBodyParser::new(input, &mut body) {}
    body.flush_pending();

    body.ctx.depth -= 1;
    body.ctx.parent_selectors = prev_parents;
}

struct StyleBodyParser<'a, 'b> {
    ctx: &'b mut ParseCtx<'a>,
    current_selectors: Vec<String>,
    pending_decls: Vec<Declaration>,
}

impl<'a, 'b> StyleBodyParser<'a, 'b> {
    fn flush_pending(&mut self) {
        if !self.pending_decls.is_empty() {
            let decls = std::mem::take(&mut self.pending_decls);
            self.ctx.emit_rule(&self.current_selectors, decls);
        }
    }
}

impl<'i, 'a, 'b> DeclarationParser<'i> for StyleBodyParser<'a, 'b> {
    type Declaration = ();
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<Self::Error>> {
        parse_declaration_into(&name, input, self.ctx.base_url, &mut self.pending_decls)
            .map_err(|_| ParseError::unexpected_token())
    }
}

impl<'i, 'a, 'b> QualifiedRuleParser<'i> for StyleBodyParser<'a, 'b> {
    type Prelude = Vec<String>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start).trim();
        if raw.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        let expanded = expand_nested_selectors(&self.current_selectors, raw);
        if expanded.is_empty() {
            return Err(ParseError::unexpected_token());
        }
        if !expanded.iter().any(|s| parse_selector_list(s).is_ok()) {
            return Err(ParseError::unexpected_token());
        }
        Ok(expanded)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        self.flush_pending();
        parse_style_block(prelude, input, self.ctx);
        Ok(())
    }
}

impl<'i, 'a, 'b> AtRuleParser<'i> for StyleBodyParser<'a, 'b> {
    type Prelude = AtPrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        parse_at_prelude(&name, input, self.ctx.base_url, false)
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        handle_statement_at_rule(prelude, self.ctx)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<Self::Error>> {
        self.flush_pending();
        handle_block_at_rule(prelude, input, self.ctx, true)
    }
}

impl<'i, 'a, 'b> RuleBodyItemParser<'i, (), ()> for StyleBodyParser<'a, 'b> {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------
// Helpers: Selector splitting & CSS Nesting expansion
// ---------------------------------------------------------------------------

fn split_selector_list(raw: &str) -> Vec<String> {
    let mut res = Vec::new();
    let mut depth_paren = 0u32;
    let mut depth_brack = 0u32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;

    for (i, ch) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '[' => depth_brack += 1,
            ']' => depth_brack = depth_brack.saturating_sub(1),
            ',' if depth_paren == 0 && depth_brack == 0 => {
                let s = raw[start..i].trim();
                if !s.is_empty() {
                    res.push(s.to_string());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        res.push(tail.to_string());
    }
    res
}

fn expand_nested_selectors(parents: &[String], child_raw: &str) -> Vec<String> {
    let children = split_selector_list(child_raw);
    let mut out = Vec::new();
    for c in &children {
        let has_amp = contains_nesting_amp(c);
        for p in parents {
            if out.len() >= MAX_SELECTOR_EXPANSION {
                return out;
            }
            let expanded = if has_amp {
                replace_nesting_amp(c, p)
            } else {
                format!("{p} {c}")
            };
            out.push(expanded);
        }
    }
    out
}

fn contains_nesting_amp(s: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut bracket = 0u32;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '&' if bracket == 0 => return true,
            _ => {}
        }
    }
    false
}

fn replace_nesting_amp(s: &str, parent: &str) -> String {
    let mut out = String::with_capacity(s.len() + parent.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut bracket = 0u32;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            out.push(ch);
            continue;
        }
        if ch == '\\' {
            escaped = true;
            out.push(ch);
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            out.push(ch);
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            '[' => {
                bracket += 1;
                out.push(ch);
            }
            ']' => {
                bracket = bracket.saturating_sub(1);
                out.push(ch);
            }
            '&' if bracket == 0 => out.push_str(parent),
            _ => out.push(ch),
        }
    }
    out
}

fn parse_layer_name(input: &mut Parser<'_>) -> Result<Vec<String>, ()> {
    let mut segs = vec![input.expect_ident().map_err(|_| ())?.to_string()];
    loop {
        let st = input.state();
        match input.next_including_whitespace() {
            Ok(Token::Delim('.')) => {
                let id = input
                    .next_including_whitespace()
                    .ok()
                    .and_then(|t| match t {
                        Token::Ident(s) => Some(s.to_string()),
                        _ => None,
                    })
                    .ok_or(())?;
                segs.push(id);
            }
            _ => {
                input.reset(&st);
                break;
            }
        }
    }
    Ok(segs)
}

// ---------------------------------------------------------------------------
// `@supports` evaluator
// ---------------------------------------------------------------------------

fn eval_supports_import_arg(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    // `@import ... supports(display: flex)` allows bare declaration without outer parens
    if !trimmed.starts_with('(')
        && !trimmed.to_ascii_lowercase().starts_with("not ")
        && !trimmed.to_ascii_lowercase().starts_with("selector(")
    {
        if let Some((k, v)) = trimmed.split_once(':') {
            return supports_declaration(k, v);
        }
    }
    eval_supports_condition(trimmed)
}

pub(crate) fn eval_supports_condition(raw: &str) -> bool {
    let mut p = Parser::new(raw);
    parse_supports_cond(&mut p, 0).unwrap_or(false) && p.is_exhausted()
}

fn parse_supports_cond(input: &mut Parser<'_>, depth: usize) -> Result<bool, ()> {
    if depth > 32 {
        return Err(());
    }
    if input.try_parse(|p| p.expect_ident_matching("not")).is_ok() {
        return Ok(!parse_supports_in_parens(input, depth + 1)?);
    }
    let mut acc = parse_supports_in_parens(input, depth + 1)?;
    let mut mode: Option<bool> = None; // Some(true) = and, Some(false) = or
    loop {
        if input.try_parse(|p| p.expect_ident_matching("and")).is_ok() {
            if mode == Some(false) {
                return Err(());
            }
            mode = Some(true);
            let rhs = parse_supports_in_parens(input, depth + 1)?;
            acc = acc && rhs;
        } else if input.try_parse(|p| p.expect_ident_matching("or")).is_ok() {
            if mode == Some(true) {
                return Err(());
            }
            mode = Some(false);
            let rhs = parse_supports_in_parens(input, depth + 1)?;
            acc = acc || rhs;
        } else {
            break;
        }
    }
    Ok(acc)
}

fn parse_supports_in_parens(input: &mut Parser<'_>, depth: usize) -> Result<bool, ()> {
    if depth > 32 {
        return Err(());
    }
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::ParenthesisBlock => input
            .parse_nested_block(|p| -> Result<bool, ParseError<()>> {
                let st = p.state();
                // Try nested condition first if it starts with `not`, `(`, or `selector(`
                let starts_cond = matches!(
                    p.next(),
                    Ok(Token::ParenthesisBlock)
                        | Ok(Token::Function(_))
                ) || {
                    p.reset(&st);
                    p.try_parse(|p| p.expect_ident_matching("not")).is_ok()
                };
                p.reset(&st);
                if starts_cond {
                    if let Ok(b) = parse_supports_cond(p, depth + 1) {
                        if p.is_exhausted() {
                            return Ok(b);
                        }
                    }
                    p.reset(&st);
                }
                // Otherwise treat as `<declaration>`
                let prop = match p.expect_ident() {
                    Ok(id) => id.to_string(),
                    Err(_) => {
                        while p.next().is_ok() {}
                        return Ok(false);
                    }
                };
                if p.expect_colon().is_err() {
                    while p.next().is_ok() {}
                    return Ok(false);
                }
                let val_start = p.position();
                while p.next().is_ok() {}
                let val_raw = p.slice_from(val_start).trim();
                let val_clean = val_raw
                    .strip_suffix("!important")
                    .or_else(|| {
                        if val_raw.len() >= 10
                            && val_raw[val_raw.len() - 10..].eq_ignore_ascii_case("!important")
                        {
                            Some(&val_raw[..val_raw.len() - 10])
                        } else {
                            None
                        }
                    })
                    .unwrap_or(val_raw)
                    .trim();
                Ok(supports_declaration(&prop, val_clean))
            })
            .map_err(|_| ()),
        Token::Function(ref name) => {
            let is_sel = name.eq_ignore_ascii_case("selector");
            input
                .parse_nested_block(|p| -> Result<bool, ParseError<()>> {
                    let start = p.position();
                    while p.next().is_ok() {}
                    if is_sel {
                        let sel = p.slice_from(start).trim();
                        Ok(parse_selector_list(sel).is_ok())
                    } else {
                        Ok(false)
                    }
                })
                .map_err(|_| ())
        }
        _ => Err(()),
    }
}

// ---------------------------------------------------------------------------
// `@font-face` parser
// ---------------------------------------------------------------------------

fn parse_font_face_block<'i>(
    input: &mut Parser<'i>,
    base_url: &str,
    out: &mut Vec<(String, String, u16, bool)>,
) {
    struct FaceParser {
        decls: HashMap<String, String>,
    }
    impl<'i> DeclarationParser<'i> for FaceParser {
        type Declaration = ();
        type Error = ();
        fn parse_value(
            &mut self,
            name: CowRcStr<'i>,
            input: &mut Parser<'i>,
            _start: &ParserState,
        ) -> Result<Self::Declaration, ParseError<Self::Error>> {
            let start = input.position();
            while input.next().is_ok() {}
            let raw = input.slice_from(start).trim().to_string();
            self.decls.insert(name.to_ascii_lowercase(), raw);
            Ok(())
        }
    }
    impl<'i> AtRuleParser<'i> for FaceParser {
        type Prelude = ();
        type AtRule = ();
        type Error = ();
    }
    impl<'i> QualifiedRuleParser<'i> for FaceParser {
        type Prelude = ();
        type QualifiedRule = ();
        type Error = ();
    }
    impl<'i> RuleBodyItemParser<'i, (), ()> for FaceParser {
        fn parse_declarations(&self) -> bool {
            true
        }
        fn parse_qualified(&self) -> bool {
            false
        }
    }

    let mut fp = FaceParser {
        decls: HashMap::new(),
    };
    for _ in RuleBodyParser::new(input, &mut fp) {}

    let Some(raw_family) = fp.decls.get("font-family") else {
        return;
    };
    let family = {
        let mut p = Parser::new(raw_family);
        if let Ok(s) = p.try_parse(|p| p.expect_string().map(|s| s.to_string())) {
            s
        } else {
            let mut parts = Vec::new();
            while let Ok(id) = p.try_parse(|p| p.expect_ident().map(|i| i.to_string())) {
                parts.push(id);
            }
            if parts.is_empty() {
                raw_family.trim_matches('"').trim_matches('\'').trim().to_string()
            } else {
                parts.join(" ")
            }
        }
    };
    if family.is_empty() {
        return;
    }

    let Some(raw_src) = fp.decls.get("src") else {
        return;
    };
    let Some(font_url) = extract_font_face_url(raw_src, base_url) else {
        return;
    };

    let weight = fp
        .decls
        .get("font-weight")
        .and_then(|s| parse_font_face_weight(s))
        .unwrap_or(400);

    let italic = fp
        .decls
        .get("font-style")
        .map(|s| {
            let l = s.trim().to_ascii_lowercase();
            l.starts_with("italic") || l.starts_with("oblique")
        })
        .unwrap_or(false);

    out.push((family, font_url, weight, italic));
}

fn extract_font_face_url(raw_src: &str, base_url: &str) -> Option<String> {
    let mut p = Parser::new(raw_src);
    let mut first_url: Option<String> = None;
    let mut preferred_url: Option<String> = None;

    while !p.is_exhausted() {
        let mut candidate: Option<String> = None;
        if let Ok(u) = p.try_parse(|p| p.expect_url().map(|u| u.to_string())) {
            candidate = Some(resolve_url(base_url, &u));
        } else if let Ok(fn_name) = p.try_parse(|p| p.expect_function().map(|f| f.to_ascii_lowercase()))
        {
            if fn_name == "url" {
                let u = p
                    .parse_nested_block(|p| -> Result<String, ParseError<()>> {
                        let s = p
                            .expect_string()
                            .map_err(|_| ParseError::unexpected_token())?
                            .to_string();
                        Ok(s)
                    })
                    .ok();
                if let Some(u) = u {
                    candidate = Some(resolve_url(base_url, &u));
                }
            } else {
                let _ = p.parse_nested_block(|p| -> Result<(), ParseError<()>> {
                    while p.next().is_ok() {}
                    Ok(())
                });
            }
        } else {
            let _ = p.next();
            continue;
        }

        if let Some(u) = candidate {
            let mut is_legacy = u.ends_with(".eot") || u.contains(".eot?");
            // Check optional `format(...)`
            if p.try_parse(|p| p.expect_function_matching("format")).is_ok() {
                let fmt = p
                    .parse_nested_block(|p| -> Result<String, ParseError<()>> {
                        if let Ok(s) = p.try_parse(|p| p.expect_string().map(|s| s.to_ascii_lowercase())) {
                            Ok(s)
                        } else if let Ok(i) = p.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
                            Ok(i)
                        } else {
                            Ok(String::new())
                        }
                    })
                    .unwrap_or_default();
                if fmt == "embedded-opentype" || fmt == "svg" {
                    is_legacy = true;
                }
            }
            if first_url.is_none() {
                first_url = Some(u.clone());
            }
            if !is_legacy && preferred_url.is_none() {
                preferred_url = Some(u);
            }
        }
    }
    preferred_url.or(first_url)
}

fn parse_font_face_weight(raw: &str) -> Option<u16> {
    let mut p = Parser::new(raw);
    if let Ok(kw) = p.try_parse(|p| p.expect_ident().map(|i| i.to_ascii_lowercase())) {
        return match kw.as_str() {
            "normal" => Some(400),
            "bold" => Some(700),
            _ => None,
        };
    }
    let n = p.expect_number().ok()?;
    if (1.0..=1000.0).contains(&n) {
        Some(n.round() as u16)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// `@container` prelude parser (size + style queries)
// ---------------------------------------------------------------------------

fn parse_container_prelude(raw: &str) -> ContainerCondition {
    let mut p = Parser::new(raw);
    let mut name: Option<String> = None;
    let st = p.state();
    if let Ok(id) = p.try_parse(|p| p.expect_ident().map(|i| i.to_string())) {
        if !id.eq_ignore_ascii_case("not")
            && !id.eq_ignore_ascii_case("and")
            && !id.eq_ignore_ascii_case("or")
        {
            name = Some(id);
        } else {
            p.reset(&st);
        }
    }
    let query = parse_container_query(&mut p, 0).unwrap_or(ContainerQuery::Unknown);
    ContainerCondition { name, query }
}

fn parse_container_query(input: &mut Parser<'_>, depth: usize) -> Result<ContainerQuery, ()> {
    if depth > 16 {
        return Err(());
    }
    if input.try_parse(|p| p.expect_ident_matching("not")).is_ok() {
        return Ok(ContainerQuery::Not(Box::new(parse_container_atom(
            input,
            depth + 1,
        )?)));
    }
    let first = parse_container_atom(input, depth + 1)?;
    let mut items = vec![first];
    let mut is_or = None;
    loop {
        if input.try_parse(|p| p.expect_ident_matching("and")).is_ok() {
            if is_or == Some(true) {
                return Err(());
            }
            is_or = Some(false);
            items.push(parse_container_atom(input, depth + 1)?);
        } else if input.try_parse(|p| p.expect_ident_matching("or")).is_ok() {
            if is_or == Some(false) {
                return Err(());
            }
            is_or = Some(true);
            items.push(parse_container_atom(input, depth + 1)?);
        } else {
            break;
        }
    }
    Ok(if items.len() == 1 {
        items.pop().unwrap()
    } else if is_or == Some(true) {
        ContainerQuery::Or(items)
    } else {
        ContainerQuery::And(items)
    })
}

fn parse_container_atom(input: &mut Parser<'_>, depth: usize) -> Result<ContainerQuery, ()> {
    let tok = input.next().map_err(|_| ())?.clone();
    match tok {
        Token::Function(ref name) if name.eq_ignore_ascii_case("style") => input
            .parse_nested_block(|p| -> Result<ContainerQuery, ParseError<()>> {
                let start = p.position();
                while p.next().is_ok() {}
                let inner = p.slice_from(start).trim();
                if let Some((k, v)) = inner.split_once(':') {
                    Ok(ContainerQuery::Style {
                        prop: k.trim().to_string(),
                        value: Some(v.trim().to_string()),
                    })
                } else {
                    Ok(ContainerQuery::Style {
                        prop: inner.to_string(),
                        value: None,
                    })
                }
            })
            .map_err(|_| ()),
        Token::ParenthesisBlock => input
            .parse_nested_block(|p| -> Result<ContainerQuery, ParseError<()>> {
                let st = p.state();
                if let Ok(q) = parse_container_query(p, depth + 1) {
                    if p.is_exhausted() && !matches!(q, ContainerQuery::Unknown) {
                        return Ok(q);
                    }
                }
                p.reset(&st);
                let start = p.position();
                while p.next().is_ok() {}
                let feat = p.slice_from(start).trim();
                Ok(parse_size_feature(feat)
                    .map(ContainerQuery::Size)
                    .unwrap_or(ContainerQuery::Unknown))
            })
            .map_err(|_| ()),
        _ => Err(()),
    }
}

fn parse_size_feature(feat: &str) -> Option<SizeFeature> {
    let s = feat.trim();
    // Colon syntax: `min-width: 600px`, `max-inline-size: 40rem`, `orientation: landscape`
    if let Some((k, v)) = s.split_once(':') {
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        return match k.as_str() {
            "min-width" | "min-inline-size" => parse_query_px(v).map(|n| SizeFeature::WidthCmp(CmpOp::Ge, n)),
            "max-width" | "max-inline-size" => parse_query_px(v).map(|n| SizeFeature::WidthCmp(CmpOp::Le, n)),
            "width" | "inline-size" => parse_query_px(v).map(|n| SizeFeature::WidthCmp(CmpOp::Eq, n)),
            "min-height" | "min-block-size" => parse_query_px(v).map(|n| SizeFeature::HeightCmp(CmpOp::Ge, n)),
            "max-height" | "max-block-size" => parse_query_px(v).map(|n| SizeFeature::HeightCmp(CmpOp::Le, n)),
            "height" | "block-size" => parse_query_px(v).map(|n| SizeFeature::HeightCmp(CmpOp::Eq, n)),
            "min-aspect-ratio" => parse_ratio(v).map(|r| SizeFeature::AspectRatioCmp(CmpOp::Ge, r)),
            "max-aspect-ratio" => parse_ratio(v).map(|r| SizeFeature::AspectRatioCmp(CmpOp::Le, r)),
            "orientation" => match v.to_ascii_lowercase().as_str() {
                "landscape" => Some(SizeFeature::OrientationLandscape),
                "portrait" => Some(SizeFeature::OrientationPortrait),
                _ => None,
            },
            _ => None,
        };
    }
    // Range syntax: `width >= 600px`, `inline-size < 400px`
    for (op_str, op) in [
        (">=", CmpOp::Ge),
        ("<=", CmpOp::Le),
        (">", CmpOp::Gt),
        ("<", CmpOp::Lt),
        ("=", CmpOp::Eq),
    ] {
        if let Some((lhs, rhs)) = s.split_once(op_str) {
            let l = lhs.trim().to_ascii_lowercase();
            let r = rhs.trim();
            match l.as_str() {
                "width" | "inline-size" => {
                    return parse_query_px(r).map(|n| SizeFeature::WidthCmp(op, n));
                }
                "height" | "block-size" => {
                    return parse_query_px(r).map(|n| SizeFeature::HeightCmp(op, n));
                }
                "aspect-ratio" => {
                    return parse_ratio(r).map(|n| SizeFeature::AspectRatioCmp(op, n));
                }
                _ => {}
            }
        }
    }
    None
}

fn parse_query_px(v: &str) -> Option<f32> {
    let s = v.trim().to_ascii_lowercase();
    if let Some(n) = s.strip_suffix("px") {
        n.trim().parse::<f32>().ok()
    } else if let Some(n) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
        n.trim().parse::<f32>().ok().map(|x| x * 16.0)
    } else if let Some(n) = s.strip_suffix("pt") {
        n.trim().parse::<f32>().ok().map(|x| x * (96.0 / 72.0))
    } else if s == "0" {
        Some(0.0)
    } else {
        None
    }
}

fn parse_ratio(v: &str) -> Option<f32> {
    if let Some((a, b)) = v.split_once('/') {
        let x = a.trim().parse::<f32>().ok()?;
        let y = b.trim().parse::<f32>().ok()?;
        (y > 0.0).then_some(x / y)
    } else {
        v.trim().parse::<f32>().ok()
    }
}
