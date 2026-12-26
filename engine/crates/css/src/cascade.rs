//! Rule indexing, CSS Cascade Level 5 resolution, inheritance, and computed style generation.

use crate::calc::{sanitize_f32, LengthExpr, ResolveCtx, Unit};
use crate::parser::{
    CmpOp, ContainerCondition, ContainerQuery, LayerId, LayerTree, ParsedStyleRule, SizeFeature,
};
use crate::pres_hints::collect_presentational_hints;
use crate::property::*;
use crate::select::Key;
use crate::selector_bridge::{eval_media, CompiledSelector};
use crate::values::{
    parse_declaration_list, parse_expanded_shorthand, parse_substituted_longhand,
};
use crate::vars::{resolve_custom_map, substitute_vars};
use crate::InteractionState;
use anvil_dom::Document;
use anvil_types::{
    BackgroundAttachment, BackgroundBox, BackgroundImage, BackgroundLayer, BgSize, BlendMode,
    Border, BorderStyle, ClipPath, Color, ColorStop, ComputedStyle, Display, FilterOp, GridTrack,
    Length, NodeId, Outline, Pseudo, RadialSize, Shadow, ShapeRadius, StyleMap,
    TextDecorationStyle, Track, Transform, Viewport,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Ua,
    PresHint,
    Author,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CascadeKey {
    pub(crate) band: u8,
    pub(crate) layer_key: u32,
    pub(crate) specificity: u32,
    pub(crate) order: u32,
}

impl CascadeKey {
    #[inline]
    fn new(
        origin: Origin,
        important: bool,
        layer: Option<LayerId>,
        layer_ranks: &[u32],
        specificity: u32,
        order: u32,
    ) -> Self {
        let rank = layer
            .and_then(|id| layer_ranks.get(id.0 as usize).copied())
            .unwrap_or(0);
        let (band, layer_key) = match (origin, important, layer.is_some()) {
            (Origin::Ua, false, _) => (0, 0),
            (Origin::PresHint, _, _) => (1, 0),
            (Origin::Author, false, true) => (2, rank),
            (Origin::Author, false, false) => (3, 0),
            (Origin::Inline, false, _) => (4, 0),
            (Origin::Author, true, false) => (5, 0),
            (Origin::Author, true, true) => (6, u32::MAX - rank),
            (Origin::Inline, true, _) => (7, 0),
            (Origin::Ua, true, _) => (8, 0),
        };
        Self {
            band,
            layer_key,
            specificity,
            order,
        }
    }

    fn is_ua(self) -> bool {
        self.band == 0 || self.band == 8
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RuleRef {
    pub(crate) selector: CompiledSelector,
    pub(crate) decls: Arc<Vec<Declaration>>,
    pub(crate) origin: Origin,
    pub(crate) layer: Option<LayerId>,
    pub(crate) media_ids: Box<[u32]>,
    pub(crate) containers: Box<[ContainerCondition]>,
    pub(crate) order: u32,
}

#[derive(Debug, Default)]
pub(crate) struct SelectorBuckets {
    pub(crate) by_id: HashMap<String, Vec<RuleRef>>,
    pub(crate) by_class: HashMap<String, Vec<RuleRef>>,
    pub(crate) by_tag: HashMap<String, Vec<RuleRef>>,
    /// By lowercase attribute name, for rules whose subject is only known by an attribute.
    pub(crate) by_attr: HashMap<String, Vec<RuleRef>>,
    /// `:root` rules, tried on the root element alone.
    pub(crate) root: Vec<RuleRef>,
    /// Lowercase id or class to every spelling used as a key: quirks mode ignores case.
    pub(crate) ids_ci: HashMap<String, Vec<String>>,
    pub(crate) classes_ci: HashMap<String, Vec<String>>,
    pub(crate) universal: Vec<RuleRef>,
    pub(crate) count: usize,
}

impl SelectorBuckets {
    fn clear(&mut self) {
        self.by_id.clear();
        self.by_class.clear();
        self.by_tag.clear();
        self.by_attr.clear();
        self.root.clear();
        self.ids_ci.clear();
        self.classes_ci.clear();
        self.universal.clear();
        self.count = 0;
    }

    fn push(&mut self, entry: RuleRef) {
        self.count += 1;
        match entry.selector.key() {
            Key::Id(id) => {
                let spellings = self.ids_ci.entry(id.to_ascii_lowercase()).or_default();
                if !spellings.contains(id) {
                    spellings.push(id.clone());
                }
                self.by_id.entry(id.clone()).or_default().push(entry)
            }
            Key::Class(cls) => {
                let spellings = self.classes_ci.entry(cls.to_ascii_lowercase()).or_default();
                if !spellings.contains(cls) {
                    spellings.push(cls.clone());
                }
                self.by_class.entry(cls.clone()).or_default().push(entry)
            }
            Key::Tag(tag) => self
                .by_tag
                .entry(tag.to_ascii_lowercase())
                .or_default()
                .push(entry),
            Key::Attr(name) => self.by_attr.entry(name.clone()).or_default().push(entry),
            Key::Root => self.root.push(entry),
            Key::Any => self.universal.push(entry),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct RuleIndex {
    /// 0 = normal element, 1 = Before, 2 = After, 3 = Marker, 4 = Placeholder
    pub(crate) buckets: [SelectorBuckets; 5],
    pub(crate) media_queries: Vec<String>,
    media_intern: HashMap<String, u32>,
}

impl RuleIndex {
    pub(crate) fn clear(&mut self) {
        for b in &mut self.buckets {
            b.clear();
        }
        self.media_queries.clear();
        self.media_intern.clear();
    }

    fn intern_media(&mut self, q: &str) -> u32 {
        if let Some(&id) = self.media_intern.get(q) {
            return id;
        }
        let id = self.media_queries.len() as u32;
        self.media_queries.push(q.to_string());
        self.media_intern.insert(q.to_string(), id);
        id
    }

    pub(crate) fn add_rules(&mut self, rules: Vec<ParsedStyleRule>, origin: Origin) {
        for rule in rules {
            if rule.declarations.is_empty() || rule.selectors.is_empty() {
                continue;
            }
            let decls = Arc::new(rule.declarations);
            let media_ids: Box<[u32]> = if rule.media_queries.is_empty() {
                Box::new([])
            } else {
                rule.media_queries
                    .iter()
                    .map(|q| self.intern_media(q))
                    .collect::<Vec<_>>()
                    .into_boxed_slice()
            };
            let containers: Box<[ContainerCondition]> = if rule.containers.is_empty() {
                Box::new([])
            } else {
                rule.containers.into_boxed_slice()
            };

            for selector in rule.selectors {
                let slot = pseudo_slot(selector.pseudo());
                let entry = RuleRef {
                    selector,
                    decls: Arc::clone(&decls),
                    origin,
                    layer: rule.layer,
                    media_ids: media_ids.clone(),
                    containers: containers.clone(),
                    order: rule.order,
                };
                self.buckets[slot].push(entry);
            }
        }
    }
}

#[inline]
fn pseudo_slot(p: Option<Pseudo>) -> usize {
    match p {
        None => 0,
        Some(Pseudo::Before) => 1,
        Some(Pseudo::After) => 2,
        Some(Pseudo::Marker) => 3,
        Some(Pseudo::Placeholder) => 4,
    }
}

#[derive(Debug, Clone, Copy)]
enum LineHeightInherited {
    Normal,
    Number(f32),
    Px(f32),
}

#[derive(Debug, Clone)]
struct ContainerFrame {
    names: Vec<String>,
    width: Option<f32>,
    height: Option<f32>,
    custom: Arc<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy)]
enum DeclSource {
    Rule(u32, u32),
    PresHint(u32),
    Inline(u32),
    ExpandedVar(u32),
}

#[derive(Debug, Clone, Copy)]
struct WinnerSlot {
    gen: u32,
    key: CascadeKey,
    src: DeclSource,
}

impl Default for WinnerSlot {
    fn default() -> Self {
        Self {
            gen: 0,
            key: CascadeKey {
                band: 0,
                layer_key: 0,
                specificity: 0,
                order: 0,
            },
            src: DeclSource::Rule(0, 0),
        }
    }
}

struct CascadeScratch<'a> {
    winners: [WinnerSlot; NUM_PROPS],
    gen: u32,
    touched: Vec<PropertyId>,
    matched: Vec<&'a RuleRef>,
    pres_hints: Vec<Declaration>,
    inline_decls: Vec<Declaration>,
    expanded_vars: Vec<Declaration>,
    var_shorthands: Vec<(CascadeKey, DeclSource)>,
    custom_winners: HashMap<String, (CascadeKey, CustomValue)>,
    /// ANVIL_PROFILE=2: time spent matching selectors, and rules tested.
    prof_match_ns: u64,
    prof_custom_ns: u64,
    prof_custom_n: u64,
    resolved_longhands: HashMap<PropertyId, LonghandValue>,
}

impl<'a> CascadeScratch<'a> {
    fn new() -> Self {
        Self {
            winners: [WinnerSlot::default(); NUM_PROPS],
            gen: 0,
            touched: Vec::with_capacity(32),
            matched: Vec::with_capacity(64),
            pres_hints: Vec::new(),
            inline_decls: Vec::new(),
            expanded_vars: Vec::new(),
            var_shorthands: Vec::new(),
            custom_winners: HashMap::new(),
            prof_match_ns: 0,
            prof_custom_ns: 0,
            prof_custom_n: 0,
            resolved_longhands: HashMap::new(),
        }
    }

    fn reset_for_element(&mut self) {
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            for w in &mut self.winners {
                w.gen = 0;
            }
            self.gen = 1;
        }
        self.touched.clear();
        self.matched.clear();
        self.pres_hints.clear();
        self.inline_decls.clear();
        self.expanded_vars.clear();
        self.var_shorthands.clear();
        self.custom_winners.clear();
        self.resolved_longhands.clear();
    }

    #[inline]
    fn record_longhand(&mut self, prop: PropertyId, key: CascadeKey, src: DeclSource) {
        let slot = &mut self.winners[prop.idx()];
        if slot.gen != self.gen {
            slot.gen = self.gen;
            slot.key = key;
            slot.src = src;
            self.touched.push(prop);
        } else if key >= slot.key {
            slot.key = key;
            slot.src = src;
        }
    }

    #[inline]
    fn get_winner(&self, prop: PropertyId) -> Option<(CascadeKey, DeclSource)> {
        let slot = &self.winners[prop.idx()];
        if slot.gen == self.gen {
            Some((slot.key, slot.src))
        } else {
            None
        }
    }

    fn get_decl(&self, src: DeclSource) -> &Declaration {
        match src {
            DeclSource::Rule(ri, di) => &self.matched[ri as usize].decls[di as usize],
            DeclSource::PresHint(di) => &self.pres_hints[di as usize],
            DeclSource::Inline(di) => &self.inline_decls[di as usize],
            DeclSource::ExpandedVar(di) => &self.expanded_vars[di as usize],
        }
    }

    #[inline]
    fn winner_value(&self, prop: PropertyId) -> Option<&LonghandValue> {
        if !self.resolved_longhands.is_empty() {
            if let Some(v) = self.resolved_longhands.get(&prop) {
                return Some(v);
            }
        }
        let (_, src) = self.get_winner(prop)?;
        match self.get_decl(src) {
            Declaration::Longhand { value, .. } => Some(value),
            _ => None,
        }
    }
}

pub(crate) fn compute_styles(
    ua: &RuleIndex,
    author: &RuleIndex,
    layers: &LayerTree,
    default_base_url: &str,
    doc: &Document,
    view: Viewport,
    state: &InteractionState,
    // Only these elements, which must hold the parents of each: for one getComputedStyle call.
    only: Option<&HashSet<NodeId>>,
    // With `only`: the styles before the change. Pseudo-elements are then computed too, and the
    // children of any element whose style differs from `prev` are restyled as well.
    prev: Option<&StyleMap>,
) -> StyleMap {
    let layer_ranks = layers.compute_ranks();
    let ua_media_active: Vec<bool> = ua
        .media_queries
        .iter()
        .map(|q| eval_media(q, view))
        .collect();
    let author_media_active: Vec<bool> = author
        .media_queries
        .iter()
        .map(|q| eval_media(q, view))
        .collect();

    // Check `<base href="...">` in document if present
    let doc_base = find_base_href(doc).unwrap_or(default_base_url);

    let default_style = Arc::new(ComputedStyle::default());
    let mut style_map = StyleMap {
        nodes: HashMap::with_capacity(only.map_or(doc.len(), |o| o.len())),
        pseudo: HashMap::new(),
    };
    let mut lh_inherited: Vec<LineHeightInherited> = vec![LineHeightInherited::Normal; doc.len()];
    let mut scratch = CascadeScratch::new();
    let mut container_stack: Vec<ContainerFrame> = Vec::new();
    let mut root_font_size = 16.0f32;
    let mut root_line_height = 19.2f32;
    let mut seen_root_element = false;
    // One match cache for the whole pass. ANVIL_STYLE_PASS=0 goes back to one cache per
    // rule and element, for comparing styles.
    let pass_t0 = (cascade_profile() && only.is_none()).then(std::time::Instant::now);
    let _pass = style_pass_enabled().then(|| crate::select::PassGuard::begin(doc, state, only.is_none()));

    enum WalkEvent {
        Enter(NodeId),
        LeaveContainer,
        LeaveElement,
    }
    let mut stack: Vec<WalkEvent> = Vec::with_capacity(64);
    stack.push(WalkEvent::Enter(Document::ROOT));
    // Elements whose style differs from `prev`: their children are restyled too.
    let mut changed: HashSet<NodeId> = HashSet::new();

    while let Some(ev) = stack.pop() {
        match ev {
            WalkEvent::LeaveContainer => {
                container_stack.pop();
            }
            WalkEvent::LeaveElement => crate::select::pass_leave(),
            WalkEvent::Enter(node) => {
                if doc.element(node).is_some() {
                    let parent_el = find_parent_element(doc, node);
                    let parent_style: &ComputedStyle = parent_el
                        .and_then(|p| style_map.nodes.get(&p))
                        .map(|a| &**a)
                        .unwrap_or(&default_style);
                    let parent_lh = parent_el
                        .and_then(|p| lh_inherited.get(p.0 as usize).copied())
                        .unwrap_or(LineHeightInherited::Normal);

                    let (computed, this_lh, container_info) = compute_one_element(
                        ua,
                        author,
                        &ua_media_active,
                        &author_media_active,
                        &layer_ranks,
                        doc_base,
                        doc,
                        node,
                        None,
                        view,
                        state,
                        parent_style,
                        parent_lh,
                        root_font_size,
                        root_line_height,
                        &container_stack,
                        &mut scratch,
                    );

                    if !seen_root_element && doc.parent(node) == Some(Document::ROOT) {
                        seen_root_element = true;
                        root_font_size = computed.font.size;
                        root_line_height = computed.line_height.unwrap_or(computed.font.size * 1.2);
                    }

                    let arc_style = Arc::new(computed);

                    // Compute pseudo-elements (`::before`, `::after`, `::marker`, `::placeholder`)
                    for pseudo in [
                        Pseudo::Before,
                        Pseudo::After,
                        Pseudo::Marker,
                        Pseudo::Placeholder,
                    ] {
                        if only.is_some() && prev.is_none() {
                            break;
                        }
                        let slot = pseudo_slot(Some(pseudo));
                        if ua.buckets[slot].count == 0 && author.buckets[slot].count == 0 {
                            continue;
                        }
                        if pseudo == Pseudo::Placeholder {
                            let tag = doc.tag(node);
                            let has_author = author.buckets[slot].count > 0;
                            if !has_author && !matches!(tag, "input" | "textarea") {
                                continue;
                            }
                        }
                        if let Some(pstyle) = compute_pseudo_element(
                            ua,
                            author,
                            &ua_media_active,
                            &author_media_active,
                            &layer_ranks,
                            doc_base,
                            doc,
                            node,
                            pseudo,
                            view,
                            state,
                            &arc_style,
                            this_lh,
                            root_font_size,
                            root_line_height,
                            &container_stack,
                            &mut scratch,
                        ) {
                            style_map.pseudo.insert((node, pseudo), Arc::new(pstyle));
                        }
                    }

                    if let Some(p) = prev {
                        // A child's style depends only on its own rules and its parent's style.
                        if p.nodes.get(&node).is_none_or(|old| **old != *arc_style) {
                            changed.insert(node);
                        }
                    }
                    style_map.nodes.insert(node, Arc::clone(&arc_style));
                    if let Some(slot) = lh_inherited.get_mut(node.0 as usize) {
                        *slot = this_lh;
                    }

                    if let Some(frame) = container_info {
                        container_stack.push(frame);
                        stack.push(WalkEvent::LeaveContainer);
                    }
                    if _pass.is_some() {
                        crate::select::pass_enter(doc, node);
                        stack.push(WalkEvent::LeaveElement);
                    }
                }

                let forced = changed.contains(&node);
                for &child in doc.children(node).iter().rev() {
                    if forced || only.is_none_or(|o| o.contains(&child)) {
                        stack.push(WalkEvent::Enter(child));
                    }
                }
            }
        }
    }

    if let Some(t) = pass_t0 {
        eprintln!(
            "[anvil-profile] style pass: {} elements, {:.1}ms, matching {:.1}ms, custom properties {:.1}ms on {} elements",
            style_map.nodes.len(),
            t.elapsed().as_secs_f64() * 1e3,
            scratch.prof_match_ns as f64 / 1e6,
            scratch.prof_custom_ns as f64 / 1e6,
            scratch.prof_custom_n
        );
    }
    style_map
}

/// Same answer as `resolve_custom_map(parent, declared)`, without rebuilding and
/// re-resolving every inherited property (GitHub's root carries over a thousand). Inherited
/// values are already resolved and hold no `var()`, so only the declared names can change:
/// resolve those against just the inherited names they mention, then lay them over a copy
/// of the parent's map.
fn resolve_declared_customs(
    parent: &Arc<BTreeMap<String, String>>,
    declared: &HashMap<String, CustomValue>,
) -> Arc<BTreeMap<String, String>> {
    if declared.is_empty() {
        return Arc::clone(parent);
    }
    let escaped = declared.values().any(|v| matches!(v, CustomValue::Raw(s) if s.contains('\\')));
    if parent.len() < 32 || escaped {
        return resolve_custom_map(parent, declared);
    }
    let mut mentioned: BTreeMap<String, String> = BTreeMap::new();
    let take = |name: &str, mentioned: &mut BTreeMap<String, String>| {
        if let Some(v) = parent.get(name) {
            mentioned.entry(name.to_string()).or_insert_with(|| v.clone());
        }
    };
    for (name, val) in declared {
        take(name, &mut mentioned);
        if let CustomValue::Raw(raw) = val {
            for tok in custom_names_in(raw) {
                take(tok, &mut mentioned);
            }
        }
    }
    let small = resolve_custom_map(&Arc::new(mentioned), declared);
    // Re-declaring what is inherited is common (theme classes on nested elements): share.
    if declared.keys().all(|name| small.get(name) == parent.get(name)) {
        return Arc::clone(parent);
    }
    let mut out: BTreeMap<String, String> = (**parent).clone();
    for name in declared.keys() {
        match small.get(name) {
            Some(v) => {
                out.insert(name.clone(), v.clone());
            }
            None => {
                out.remove(name);
            }
        }
    }
    Arc::new(out)
}

/// Every `--name` token in a value: a superset of the names its `var()`s refer to.
fn custom_names_in(raw: &str) -> impl Iterator<Item = &str> {
    let b = raw.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80;
    let mut i = 0;
    std::iter::from_fn(move || {
        while i + 1 < b.len() {
            if b[i] == b'-' && b[i + 1] == b'-' && (i == 0 || !ident(b[i - 1])) {
                let start = i;
                while i < b.len() && ident(b[i]) {
                    i += 1;
                }
                return raw.get(start..i);
            }
            i += 1;
        }
        None
    })
}

fn cascade_profile() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("ANVIL_PROFILE").is_ok_and(|v| v == "2" || v == "verbose"))
}

fn style_pass_enabled() -> bool {
    std::env::var_os("ANVIL_STYLE_PASS").is_none_or(|v| v != "0")
}

fn find_base_href(doc: &Document) -> Option<&str> {
    let base_node = doc.find_tag("base")?;
    doc.attr(base_node, "href").filter(|s| !s.trim().is_empty())
}

fn find_parent_element(doc: &Document, node: NodeId) -> Option<NodeId> {
    let mut cur = doc.parent(node);
    while let Some(p) = cur {
        if doc.element(p).is_some() {
            return Some(p);
        }
        cur = doc.parent(p);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn compute_pseudo_element<'a>(
    ua: &'a RuleIndex,
    author: &'a RuleIndex,
    ua_media_active: &[bool],
    author_media_active: &[bool],
    layer_ranks: &[u32],
    doc_base: &str,
    doc: &Document,
    node: NodeId,
    pseudo: Pseudo,
    view: Viewport,
    state: &InteractionState,
    originating_style: &ComputedStyle,
    originating_lh: LineHeightInherited,
    root_font_size: f32,
    root_line_height: f32,
    container_stack: &[ContainerFrame],
    scratch: &mut CascadeScratch<'a>,
) -> Option<ComputedStyle> {
    scratch.reset_for_element();
    let slot = pseudo_slot(Some(pseudo));
    collect_matching_rules(
        &ua.buckets[slot],
        ua_media_active,
        container_stack,
        doc,
        node,
        view,
        state,
        &mut scratch.matched,
    );
    collect_matching_rules(
        &author.buckets[slot],
        author_media_active,
        container_stack,
        doc,
        node,
        view,
        state,
        &mut scratch.matched,
    );
    if scratch.matched.is_empty() {
        return None;
    }
    let (style, _, _) = finish_cascade(
        layer_ranks,
        doc,
        node,
        Some(pseudo),
        view,
        originating_style,
        originating_lh,
        root_font_size,
        root_line_height,
        container_stack,
        doc_base,
        scratch,
    );
    match pseudo {
        Pseudo::Before | Pseudo::After => {
            // `::before` and `::after` only generate boxes when `content` is not `none`/`normal`
            style.content.as_ref()?;
            Some(style)
        }
        Pseudo::Marker => {
            if originating_style.display == Display::ListItem || style.content.is_some() {
                Some(style)
            } else {
                None
            }
        }
        Pseudo::Placeholder => Some(style),
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_one_element<'a>(
    ua: &'a RuleIndex,
    author: &'a RuleIndex,
    ua_media_active: &[bool],
    author_media_active: &[bool],
    layer_ranks: &[u32],
    doc_base: &str,
    doc: &Document,
    node: NodeId,
    pseudo: Option<Pseudo>,
    view: Viewport,
    state: &InteractionState,
    parent_style: &ComputedStyle,
    parent_lh: LineHeightInherited,
    root_font_size: f32,
    root_line_height: f32,
    container_stack: &[ContainerFrame],
    scratch: &mut CascadeScratch<'a>,
) -> (ComputedStyle, LineHeightInherited, Option<ContainerFrame>) {
    scratch.reset_for_element();
    let slot = pseudo_slot(pseudo);
    let t0 = cascade_profile().then(std::time::Instant::now);

    collect_matching_rules(
        &ua.buckets[slot],
        ua_media_active,
        container_stack,
        doc,
        node,
        view,
        state,
        &mut scratch.matched,
    );
    collect_matching_rules(
        &author.buckets[slot],
        author_media_active,
        container_stack,
        doc,
        node,
        view,
        state,
        &mut scratch.matched,
    );
    if let Some(t0) = t0 {
        scratch.prof_match_ns += t0.elapsed().as_nanos() as u64;
    }

    if pseudo.is_none() {
        if let Some(el) = doc.element(node) {
            let mut style_attr: Option<&str> = None;
            let mut has_other_attr = matches!(el.tag.as_str(), "td" | "th") || (doc.quirks && el.tag == "table");
            for (k, v) in &el.attrs {
                if k == "style" {
                    style_attr = Some(v.as_str());
                } else if k != "id" && k != "class" && !k.starts_with("data-") {
                    has_other_attr = true;
                }
            }
            if has_other_attr {
                collect_presentational_hints(doc, node, doc_base, &mut scratch.pres_hints);
            }
            if let Some(inline_css) = style_attr {
                if !inline_css.trim().is_empty() {
                    scratch.inline_decls = parse_declaration_list(inline_css, doc_base);
                }
            }
        }
    }

    finish_cascade(
        layer_ranks,
        doc,
        node,
        pseudo,
        view,
        parent_style,
        parent_lh,
        root_font_size,
        root_line_height,
        container_stack,
        doc_base,
        scratch,
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_matching_rules<'a>(
    buckets: &'a SelectorBuckets,
    media_active: &[bool],
    container_stack: &[ContainerFrame],
    doc: &Document,
    node: NodeId,
    view: Viewport,
    state: &InteractionState,
    out: &mut Vec<&'a RuleRef>,
) {
    if buckets.count == 0 {
        return;
    }
    let Some(el) = doc.element(node) else {
        return;
    };

    let mut id_val: Option<&str> = None;
    let mut class_val: Option<&str> = None;
    for (k, v) in &el.attrs {
        if k == "id" && id_val.is_none() {
            id_val = Some(v.as_str());
        } else if k == "class" && class_val.is_none() {
            class_val = Some(v.as_str());
        }
    }

    let check_slice = |slice: &'a [RuleRef], out: &mut Vec<&'a RuleRef>| {
        for r in slice {
            if !r.media_ids.is_empty()
                && !r.media_ids.iter().all(|&mid| media_active[mid as usize])
            {
                continue;
            }
            if !r.containers.is_empty()
                && !r
                    .containers
                    .iter()
                    .all(|c| eval_container_condition(c, container_stack, view))
            {
                continue;
            }
            if r.selector.matches(doc, node, state) {
                out.push(r);
            }
        }
    };

    if let Some(id) = id_val {
        if !buckets.by_id.is_empty() {
            if doc.quirks {
                for k in buckets.ids_ci.get(&id.to_ascii_lowercase()).into_iter().flatten() {
                    check_slice(&buckets.by_id[k], out);
                }
            } else if let Some(list) = buckets.by_id.get(id) {
                check_slice(list, out);
            }
        }
    }

    if let Some(cls_str) = class_val {
        if !buckets.by_class.is_empty() {
            for cls in cls_str.split_ascii_whitespace() {
                if doc.quirks {
                    for k in buckets.classes_ci.get(&cls.to_ascii_lowercase()).into_iter().flatten() {
                        check_slice(&buckets.by_class[k], out);
                    }
                } else if let Some(list) = buckets.by_class.get(cls) {
                    check_slice(list, out);
                }
            }
        }
    }

    if !buckets.by_tag.is_empty() {
        if let Some(list) = buckets.by_tag.get(el.tag.as_str()) {
            check_slice(list, out);
        }
    }

    if !buckets.root.is_empty()
        && doc.parent(node).is_some_and(|p| matches!(doc.node(p).data, anvil_dom::NodeData::Document))
    {
        check_slice(&buckets.root, out);
    }

    if !buckets.by_attr.is_empty() {
        for (k, _) in &el.attrs {
            let list = if k.bytes().any(|b| b.is_ascii_uppercase()) {
                buckets.by_attr.get(&k.to_ascii_lowercase())
            } else {
                buckets.by_attr.get(k.as_str())
            };
            if let Some(list) = list {
                check_slice(list, out);
            }
        }
    }

    if !buckets.universal.is_empty() {
        check_slice(&buckets.universal, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_cascade<'a>(
    layer_ranks: &[u32],
    doc: &Document,
    node: NodeId,
    pseudo: Option<Pseudo>,
    view: Viewport,
    parent_style: &ComputedStyle,
    parent_lh: LineHeightInherited,
    root_font_size: f32,
    root_line_height: f32,
    container_stack: &[ContainerFrame],
    _doc_base: &str,
    scratch: &mut CascadeScratch<'a>,
) -> (ComputedStyle, LineHeightInherited, Option<ContainerFrame>) {
    // 1. Feed all declarations into winner table (zero cloning of SpecifiedValue!).
    let matched_len = scratch.matched.len();
    for ri in 0..matched_len {
        let rule = scratch.matched[ri];
        let spec = rule.selector.specificity();
        let origin = rule.origin;
        let layer = rule.layer;
        let order = rule.order;
        let decl_len = rule.decls.len();
        for di in 0..decl_len {
            let decl = &rule.decls[di];
            feed_decl(
                scratch,
                decl,
                origin,
                layer,
                layer_ranks,
                spec,
                order,
                DeclSource::Rule(ri as u32, di as u32),
            );
        }
    }
    let pres_len = scratch.pres_hints.len();
    for di in 0..pres_len {
        let key = CascadeKey::new(Origin::PresHint, false, None, layer_ranks, 0, di as u32);
        if let Declaration::Longhand { prop, .. } = &scratch.pres_hints[di] {
            scratch.record_longhand(*prop, key, DeclSource::PresHint(di as u32));
        }
    }
    let inline_len = scratch.inline_decls.len();
    for di in 0..inline_len {
        let (kind, important) = match &scratch.inline_decls[di] {
            Declaration::Longhand { prop, important, .. } => (0u8, (*prop as u8, *important)),
            Declaration::Custom { important, .. } => (1u8, (0, *important)),
            Declaration::VarShorthand { important, .. } => (2u8, (0, *important)),
        };
        let key = CascadeKey::new(Origin::Inline, important.1, None, layer_ranks, 0, di as u32);
        let src = DeclSource::Inline(di as u32);
        match kind {
            0 => {
                let prop = match &scratch.inline_decls[di] {
                    Declaration::Longhand { prop, .. } => *prop,
                    _ => unreachable!(),
                };
                scratch.record_longhand(prop, key, src);
            }
            1 => {
                let (name, val) = match &scratch.inline_decls[di] {
                    Declaration::Custom { name, value, .. } => (name.clone(), value.clone()),
                    _ => unreachable!(),
                };
                record_custom(&mut scratch.custom_winners, name, key, val);
            }
            _ => {
                scratch.var_shorthands.push((key, src));
            }
        }
    }

    // 2. Resolve custom properties (`--*`) first (handling revert on custom props too).
    let tc = (cascade_profile() && !scratch.custom_winners.is_empty()).then(std::time::Instant::now);
    let custom_map = if scratch.custom_winners.is_empty() {
        Arc::clone(&parent_style.custom)
    } else {
        let mut declared = HashMap::with_capacity(scratch.custom_winners.len());
        let names: Vec<(String, CascadeKey, CustomValue)> = scratch
            .custom_winners
            .iter()
            .map(|(k, (ck, v))| (k.clone(), *ck, v.clone()))
            .collect();
        for (name, key, val) in names {
            let resolved_val = match val {
                CustomValue::Wide(CssWide::Revert | CssWide::RevertLayer) => {
                    resolve_reverted_custom(scratch, &name, key, val, layer_ranks)
                }
                other => other,
            };
            declared.insert(name, resolved_val);
        }
        resolve_declared_customs(&parent_style.custom, &declared)
    };
    if let Some(tc) = tc {
        scratch.prof_custom_ns += tc.elapsed().as_nanos() as u64;
        scratch.prof_custom_n += 1;
    }

    // 3. Expand any shorthands containing `var(...)`.
    if !scratch.var_shorthands.is_empty() {
        let pending = std::mem::take(&mut scratch.var_shorthands);
        for (key, src) in pending {
            let (sh, raw, base_url, important) = match scratch.get_decl(src) {
                Declaration::VarShorthand {
                    shorthand,
                    raw,
                    base_url,
                    important,
                } => (*shorthand, raw.clone(), base_url.clone(), *important),
                _ => continue,
            };
            let expanded = substitute_vars(&raw, &custom_map)
                .and_then(|s| parse_expanded_shorthand(sh, &s, &base_url, important).ok());
            match expanded {
                Some(decls) => {
                    for d in decls {
                        if let Declaration::Longhand { prop, .. } = &d {
                            let prop = *prop;
                            let idx = scratch.expanded_vars.len() as u32;
                            scratch.expanded_vars.push(d);
                            scratch.record_longhand(prop, key, DeclSource::ExpandedVar(idx));
                        }
                    }
                }
                None => {
                    // IACVT: all longhands of the shorthand fall back to `unset`
                    for &prop in sh.longhands() {
                        let idx = scratch.expanded_vars.len() as u32;
                        scratch.expanded_vars.push(Declaration::Longhand {
                            prop,
                            value: LonghandValue::Wide(CssWide::Unset),
                            important,
                        });
                        scratch.record_longhand(prop, key, DeclSource::ExpandedVar(idx));
                    }
                }
            }
        }
    }

    // 4. Resolve `RawVar` and `Revert`/`RevertLayer` ONLY for properties that need it.
    let touched_len = scratch.touched.len();
    for i in 0..touched_len {
        let prop = scratch.touched[i];
        let Some((win_key, win_src)) = scratch.get_winner(prop) else {
            continue;
        };
        let needs_resolution = matches!(
            scratch.get_decl(win_src),
            Declaration::Longhand {
                value: LonghandValue::RawVar { .. }
                    | LonghandValue::Wide(CssWide::Revert | CssWide::RevertLayer),
                ..
            }
        );
        if !needs_resolution {
            continue;
        }
        let win_val = match scratch.get_decl(win_src) {
            Declaration::Longhand { value, .. } => value.clone(),
            _ => continue,
        };
        let final_val = resolve_var_and_revert(
            scratch,
            prop,
            win_key,
            win_val,
            &custom_map,
            layer_ranks,
        );
        if let Some(v) = final_val {
            scratch.resolved_longhands.insert(prop, v);
        }
    }

    // 5. Build ComputedStyle inheriting parent's inherited fields.
    let mut style = inherit_from_parent(parent_style, custom_map);

    // 5a. Compute `direction` first (needed for logical inline-start/end resolution).
    if let Some(v) = scratch.winner_value(PropertyId::Direction) {
        apply_direction(&mut style, v, parent_style);
    }

    let (cw, ch) = nearest_container_size(container_stack, view);

    // 5b. Compute `font-size` using parent's font-size for `em`/`%`.
    let parent_lh_px = match parent_lh {
        LineHeightInherited::Normal => parent_style.font.size * 1.2,
        LineHeightInherited::Number(n) => parent_style.font.size * n,
        LineHeightInherited::Px(px) => px,
    };
    let font_size_ctx = ResolveCtx {
        font_size: parent_style.font.size,
        root_font_size,
        line_height: parent_lh_px,
        root_line_height,
        view,
        container_w: cw,
        container_h: ch,
    };
    if let Some(v) = scratch.winner_value(PropertyId::FontSize) {
        apply_font_size(&mut style, v, parent_style, &font_size_ctx);
    }

    // 5b2. Compute `color-scheme` before colors so `light-dark()` uses the resolved scheme.
    if let Some(v) = scratch.winner_value(PropertyId::ColorScheme) {
        apply_color_scheme(&mut style, v, parent_style);
    }

    // 5c. Compute `color` (so `currentColor` uses this element's computed color).
    if let Some(v) = scratch.winner_value(PropertyId::Color) {
        apply_color_prop(&mut style, v, parent_style);
    }

    // 5d. Compute `line-height` (preserving unitless number inheritance!).
    let mut this_lh = parent_lh;
    let lh_ctx = ResolveCtx {
        font_size: style.font.size,
        root_font_size,
        line_height: parent_lh_px,
        root_line_height,
        view,
        container_w: cw,
        container_h: ch,
    };
    if let Some(v) = scratch.winner_value(PropertyId::LineHeight) {
        this_lh = apply_line_height(&mut style, v, parent_lh, &lh_ctx);
    } else if let LineHeightInherited::Number(n) = parent_lh {
        // Re-scale inherited unitless line-height against this element's font-size!
        style.line_height = Some(sanitize_f32((n * style.font.size).max(0.0)));
    }
    let this_lh_px = style.line_height.unwrap_or(style.font.size * 1.2);

    let ctx = ResolveCtx {
        font_size: style.font.size,
        root_font_size,
        line_height: this_lh_px,
        root_line_height,
        view,
        container_w: cw,
        container_h: ch,
    };

    // 5e. Resolve logical inline-start/end vs physical left/right pairs by CascadeKey.
    resolve_logical_overrides(scratch, style.rtl);

    // 5f. Apply all remaining touched properties.
    let mut border_width_touched = [false; 4];
    let mut border_color_touched = [false; 4];
    let mut outline_width_touched = false;
    let mut outline_color_touched = false;
    let mut bg_layers_touched = false;
    let mut container_type = ContainerTypeSpec::Normal;
    let mut container_names: Vec<String> = Vec::new();

    for &prop in &scratch.touched {
        use PropertyId::*;
        if matches!(
            prop,
            Direction
                | FontSize
                | ColorScheme
                | Color
                | LineHeight
                | InsetInlineStart
                | InsetInlineEnd
                | MarginInlineStart
                | MarginInlineEnd
                | PaddingInlineStart
                | PaddingInlineEnd
                | BorderInlineStartWidth
                | BorderInlineEndWidth
                | BorderInlineStartStyle
                | BorderInlineEndStyle
                | BorderInlineStartColor
                | BorderInlineEndColor
        ) {
            continue;
        }
        let Some(val) = scratch.winner_value(prop) else {
            continue;
        };
        let is_initial_reset = matches!(
            val,
            LonghandValue::Wide(CssWide::Initial | CssWide::Unset)
        );
        match prop {
            BorderTopWidth => border_width_touched[0] = !is_initial_reset,
            BorderRightWidth => border_width_touched[1] = !is_initial_reset,
            BorderBottomWidth => border_width_touched[2] = !is_initial_reset,
            BorderLeftWidth => border_width_touched[3] = !is_initial_reset,
            BorderTopColor => border_color_touched[0] = !is_initial_reset,
            BorderRightColor => border_color_touched[1] = !is_initial_reset,
            BorderBottomColor => border_color_touched[2] = !is_initial_reset,
            BorderLeftColor => border_color_touched[3] = !is_initial_reset,
            OutlineWidth => outline_width_touched = !is_initial_reset,
            OutlineColor => outline_color_touched = !is_initial_reset,
            BackgroundImage | BackgroundSize | BackgroundPositionX | BackgroundPositionY
            | BackgroundRepeat | BackgroundClip | BackgroundOrigin | BackgroundAttachment => {
                bg_layers_touched = true;
                continue;
            }
            ContainerType => {
                if let LonghandValue::Specified(SpecifiedValue::ContainerType(ct)) = val {
                    container_type = *ct;
                }
                continue;
            }
            ContainerName => {
                if let LonghandValue::Specified(SpecifiedValue::ContainerName(ns)) = val {
                    container_names = ns.clone();
                }
                continue;
            }
            _ => {}
        }
        apply_property(&mut style, prop, val, parent_style, &ctx, doc, node);
    }

    // 5g. Finalize borders (zero width when style is None/Hidden; medium=3px & currentColor when visible).
    let sides = [
        &mut style.border.top,
        &mut style.border.right,
        &mut style.border.bottom,
        &mut style.border.left,
    ];
    for (idx, side) in sides.into_iter().enumerate() {
        if matches!(side.style, BorderStyle::None | BorderStyle::Hidden) {
            side.width = 0.0;
        } else {
            if !border_width_touched[idx] {
                side.width = 3.0;
            }
            if !border_color_touched[idx] {
                side.color = style.color;
            }
        }
    }

    // 5g2. Finalize outline (zero width when style is None and not auto; medium=3px & currentColor when visible).
    if style.outline.style == BorderStyle::None && !style.outline.auto {
        style.outline.width = 0.0;
    } else {
        if !outline_width_touched {
            style.outline.width = 3.0;
        }
        if !outline_color_touched {
            style.outline.color = style.color;
        }
    }

    // 5h. Finalize background layers & background box/attachment defaults if any background-* longhand was touched.
    if bg_layers_touched {
        let (layers, clip, origin, attachment) = build_background_layers(
            scratch,
            parent_style,
            &ctx,
            style.color,
            style.color_scheme_dark,
        );
        style.background = layers;
        style.background_clip = clip;
        style.background_origin = origin;
        style.background_attachment = attachment;
    }

    let container_frame = if pseudo.is_none() && container_type != ContainerTypeSpec::Normal {
        let w = match style.width {
            Length::Px(px) if px >= 0.0 => Some(px),
            _ => None,
        };
        let h = if container_type == ContainerTypeSpec::Size {
            match style.height {
                Length::Px(px) if px >= 0.0 => Some(px),
                _ => None,
            }
        } else {
            None
        };
        Some(ContainerFrame {
            names: container_names,
            width: w,
            height: h,
            custom: Arc::clone(&style.custom),
        })
    } else {
        None
    };

    (style, this_lh, container_frame)
}

#[allow(clippy::too_many_arguments)]
fn feed_decl(
    scratch: &mut CascadeScratch<'_>,
    decl: &Declaration,
    origin: Origin,
    layer: Option<LayerId>,
    layer_ranks: &[u32],
    spec: u32,
    order: u32,
    src: DeclSource,
) {
    match decl {
        Declaration::Longhand {
            prop, important, ..
        } => {
            let key = CascadeKey::new(origin, *important, layer, layer_ranks, spec, order);
            scratch.record_longhand(*prop, key, src);
        }
        Declaration::Custom {
            name,
            value,
            important,
        } => {
            let key = CascadeKey::new(origin, *important, layer, layer_ranks, spec, order);
            record_custom(&mut scratch.custom_winners, name.clone(), key, value.clone());
        }
        Declaration::VarShorthand { important, .. } => {
            let key = CascadeKey::new(origin, *important, layer, layer_ranks, spec, order);
            scratch.var_shorthands.push((key, src));
        }
    }
}

fn record_custom(
    map: &mut HashMap<String, (CascadeKey, CustomValue)>,
    name: String,
    key: CascadeKey,
    val: CustomValue,
) {
    match map.get_mut(&name) {
        Some((prev_key, prev_val)) => {
            if key >= *prev_key {
                *prev_key = key;
                *prev_val = val;
            }
        }
        None => {
            map.insert(name, (key, val));
        }
    }
}

fn resolve_var_and_revert(
    scratch: &CascadeScratch<'_>,
    prop: PropertyId,
    mut cur_key: CascadeKey,
    mut cur_val: LonghandValue,
    custom_map: &BTreeMap<String, String>,
    layer_ranks: &[u32],
) -> Option<LonghandValue> {
    for _ in 0..16 {
        match cur_val {
            LonghandValue::RawVar { raw, base_url } => {
                cur_val = match substitute_vars(&raw, custom_map)
                    .and_then(|s| parse_substituted_longhand(prop, &s, &base_url).ok())
                {
                    Some(v) => v,
                    None => LonghandValue::Wide(CssWide::Unset),
                };
            }
            LonghandValue::Wide(CssWide::Revert) => {
                if cur_key.is_ua() {
                    return Some(LonghandValue::Wide(CssWide::Unset));
                }
                // Roll back to UA origin (bands 0 and 8)
                match find_fallback_decl(scratch, prop, layer_ranks, |k| k.is_ua()) {
                    Some((k, v)) => {
                        cur_key = k;
                        cur_val = v;
                    }
                    None => return Some(LonghandValue::Wide(CssWide::Unset)),
                }
            }
            LonghandValue::Wide(CssWide::RevertLayer) => {
                let bound = (cur_key.band, cur_key.layer_key);
                match find_fallback_decl(scratch, prop, layer_ranks, |k| {
                    (k.band, k.layer_key) < bound
                }) {
                    Some((k, v)) => {
                        cur_key = k;
                        cur_val = v;
                    }
                    None => return Some(LonghandValue::Wide(CssWide::Unset)),
                }
            }
            other => return Some(other),
        }
    }
    Some(LonghandValue::Wide(CssWide::Unset))
}

fn find_fallback_decl(
    scratch: &CascadeScratch<'_>,
    target: PropertyId,
    layer_ranks: &[u32],
    allow: impl Fn(CascadeKey) -> bool,
) -> Option<(CascadeKey, LonghandValue)> {
    let mut best: Option<(CascadeKey, LonghandValue)> = None;
    let mut consider = |key: CascadeKey, val: &LonghandValue| {
        if !allow(key) {
            return;
        }
        if best.as_ref().is_none_or(|(bk, _)| key >= *bk) {
            best = Some((key, val.clone()));
        }
    };
    for rule in &scratch.matched {
        let spec = rule.selector.specificity();
        for d in rule.decls.iter() {
            if let Declaration::Longhand {
                prop,
                value,
                important,
            } = d
            {
                if *prop == target {
                    let k = CascadeKey::new(
                        rule.origin,
                        *important,
                        rule.layer,
                        layer_ranks,
                        spec,
                        rule.order,
                    );
                    consider(k, value);
                }
            }
        }
    }
    for (di, d) in scratch.pres_hints.iter().enumerate() {
        if let Declaration::Longhand { prop, value, .. } = d {
            if *prop == target {
                let k = CascadeKey::new(Origin::PresHint, false, None, layer_ranks, 0, di as u32);
                consider(k, value);
            }
        }
    }
    for (di, d) in scratch.inline_decls.iter().enumerate() {
        if let Declaration::Longhand {
            prop,
            value,
            important,
        } = d
        {
            if *prop == target {
                let k =
                    CascadeKey::new(Origin::Inline, *important, None, layer_ranks, 0, di as u32);
                consider(k, value);
            }
        }
    }
    best
}

fn resolve_reverted_custom(
    scratch: &CascadeScratch<'_>,
    name: &str,
    mut cur_key: CascadeKey,
    mut cur_val: CustomValue,
    layer_ranks: &[u32],
) -> CustomValue {
    for _ in 0..8 {
        let filter_ua_only = matches!(cur_val, CustomValue::Wide(CssWide::Revert));
        if filter_ua_only && cur_key.is_ua() {
            return CustomValue::Wide(CssWide::Unset);
        }
        let bound = (cur_key.band, cur_key.layer_key);
        let mut best: Option<(CascadeKey, CustomValue)> = None;
        for rule in &scratch.matched {
            let spec = rule.selector.specificity();
            for d in rule.decls.iter() {
                if let Declaration::Custom {
                    name: n,
                    value,
                    important,
                } = d
                {
                    if n == name {
                        let k = CascadeKey::new(
                            rule.origin,
                            *important,
                            rule.layer,
                            layer_ranks,
                            spec,
                            rule.order,
                        );
                        let ok = if filter_ua_only {
                            k.is_ua()
                        } else {
                            (k.band, k.layer_key) < bound
                        };
                        if ok && best.as_ref().is_none_or(|(bk, _)| k >= *bk) {
                            best = Some((k, value.clone()));
                        }
                    }
                }
            }
        }
        match best {
            Some((k, v @ CustomValue::Wide(CssWide::Revert | CssWide::RevertLayer))) => {
                cur_key = k;
                cur_val = v;
            }
            Some((_, v)) => return v,
            None => return CustomValue::Wide(CssWide::Unset),
        }
    }
    CustomValue::Wide(CssWide::Unset)
}

fn resolve_logical_overrides(scratch: &mut CascadeScratch<'_>, rtl: bool) {
    use PropertyId::*;
    let pairs: [(PropertyId, PropertyId, PropertyId); 6] = [
        (InsetInlineStart, Left, Right),
        (InsetInlineEnd, Right, Left),
        (MarginInlineStart, MarginLeft, MarginRight),
        (MarginInlineEnd, MarginRight, MarginLeft),
        (PaddingInlineStart, PaddingLeft, PaddingRight),
        (PaddingInlineEnd, PaddingRight, PaddingLeft),
    ];
    let border_pairs: [(PropertyId, PropertyId, PropertyId); 6] = [
        (BorderInlineStartWidth, BorderLeftWidth, BorderRightWidth),
        (BorderInlineEndWidth, BorderRightWidth, BorderLeftWidth),
        (BorderInlineStartStyle, BorderLeftStyle, BorderRightStyle),
        (BorderInlineEndStyle, BorderRightStyle, BorderLeftStyle),
        (BorderInlineStartColor, BorderLeftColor, BorderRightColor),
        (BorderInlineEndColor, BorderRightColor, BorderLeftColor),
    ];
    for (logical, ltr_phys, rtl_phys) in pairs.into_iter().chain(border_pairs) {
        let Some((lkey, lsrc)) = scratch.get_winner(logical) else {
            continue;
        };
        let phys = if rtl { rtl_phys } else { ltr_phys };
        let wins = match scratch.get_winner(phys) {
            Some((pkey, _)) => lkey >= pkey,
            None => true,
        };
        if wins {
            if let Some(v) = scratch.resolved_longhands.get(&logical).cloned() {
                scratch.resolved_longhands.insert(phys, v);
            } else {
                scratch.resolved_longhands.remove(&phys);
            }
            scratch.record_longhand(phys, lkey, lsrc);
        }
    }
}

fn inherit_from_parent(
    parent: &ComputedStyle,
    custom: Arc<BTreeMap<String, String>>,
) -> ComputedStyle {
    let zero = anvil_types::Sides {
        top: Length::Px(0.0),
        right: Length::Px(0.0),
        bottom: Length::Px(0.0),
        left: Length::Px(0.0),
    };
    ComputedStyle {
        display: Display::Inline,
        position: anvil_types::Position::Static,
        float: anvil_types::Float::None,
        clear: anvil_types::Clear::None,
        box_sizing: anvil_types::BoxSizing::ContentBox,
        overflow_x: anvil_types::Overflow::Visible,
        overflow_y: anvil_types::Overflow::Visible,
        visibility: parent.visibility,
        opacity: 1.0,
        z_index: None,
        width: Length::Auto,
        height: Length::Auto,
        min_width: Length::Auto,
        min_height: Length::Auto,
        max_width: None,
        max_height: None,
        aspect_ratio: None,
        inset: anvil_types::Sides::default(),
        margin: zero,
        padding: zero,
        border: anvil_types::Sides::default(),
        radius: [Length::Px(0.0); 4],
        color: parent.color,
        background_color: Color::TRANSPARENT,
        background: Vec::new(),
        background_clip: BackgroundBox::BorderBox,
        background_origin: BackgroundBox::PaddingBox,
        background_attachment: BackgroundAttachment::Scroll,
        shadows: Vec::new(),
        text_shadows: parent.text_shadows.clone(),
        outline: Outline::default(),
        clip_path: None,
        filter: Vec::new(),
        mix_blend_mode: BlendMode::Normal,
        isolate: false,
        will_change_stacks: false,
        contain_stacks: false,
        font: parent.font.clone(),
        line_height: parent.line_height,
        text_align: parent.text_align,
        text_indent: parent.text_indent,
        text_transform: parent.text_transform,
        white_space: parent.white_space,
        vertical_align: anvil_types::VerticalAlign::Baseline,
        underline: false,
        line_through: false,
        overline: false,
        text_decoration_color: None,
        text_decoration_style: TextDecorationStyle::Solid,
        text_underline_offset: parent.text_underline_offset,
        text_decoration_thickness: None,
        text_fill_color: parent.text_fill_color,
        color_scheme_dark: parent.color_scheme_dark,
        text_overflow_ellipsis: false,
        overflow_wrap_anywhere: parent.overflow_wrap_anywhere,
        word_break_all: parent.word_break_all,
        rtl: parent.rtl,
        list_style: parent.list_style.clone(),
        flex_direction: anvil_types::FlexDirection::Row,
        flex_wrap: anvil_types::FlexWrap::NoWrap,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: Length::Auto, flex_basis_kind: anvil_types::FlexBasisKind::Normal,
        order: 0,
        justify_content: anvil_types::Align::Normal,
        align_items: anvil_types::Align::Normal,
        align_self: anvil_types::Align::Auto,
        align_content: anvil_types::Align::Normal,
        justify_items: anvil_types::Align::Normal,
        justify_self: anvil_types::Align::Auto,
        row_gap: Length::Px(0.0),
        column_gap: Length::Px(0.0),
        grid_columns: Vec::new(),
        grid_rows: Vec::new(),
        grid_column_lines: Vec::new(),
        grid_row_lines: Vec::new(),
        table_fixed: false,
        grid_auto_columns: Vec::new(),
        grid_auto_rows: Vec::new(),
        grid_areas: Vec::new(),
        grid_auto_flow_column: false,
        grid_auto_flow_dense: false,
        grid_row: Default::default(),
        grid_column: Default::default(),
        object_fit: anvil_types::ObjectFit::Fill,
        object_position: (Length::Percent(50.0), Length::Percent(50.0)),
        transform: None,
        transform_origin: (Length::Percent(50.0), Length::Percent(50.0)),
        border_collapse: parent.border_collapse,
        caption_bottom: parent.caption_bottom,
        border_spacing: parent.border_spacing,
        pointer_events_none: parent.pointer_events_none,
        cursor: parent.cursor.clone(),
        content: None,
        custom,
    }
}

fn apply_direction(style: &mut ComputedStyle, val: &LonghandValue, parent: &ComputedStyle) {
    match val {
        LonghandValue::Wide(CssWide::Initial) => style.rtl = false,
        LonghandValue::Wide(CssWide::Inherit | CssWide::Unset) => style.rtl = parent.rtl,
        LonghandValue::Specified(SpecifiedValue::Bool(b)) => style.rtl = *b,
        _ => {}
    }
}

fn apply_font_size(
    style: &mut ComputedStyle,
    val: &LonghandValue,
    parent: &ComputedStyle,
    ctx: &ResolveCtx,
) {
    match val {
        LonghandValue::Wide(CssWide::Initial) => style.font.size = 16.0,
        LonghandValue::Wide(CssWide::Inherit | CssWide::Unset) => {
            style.font.size = parent.font.size
        }
        LonghandValue::Specified(SpecifiedValue::FontSize(fs)) => {
            let px = match fs {
                FontSizeSpec::AbsPx(p) => *p,
                FontSizeSpec::Smaller => parent.font.size / 1.2,
                FontSizeSpec::Larger => parent.font.size * 1.2,
                FontSizeSpec::Len(len) => len.resolve_px(ctx, parent.font.size),
            };
            style.font.size = sanitize_f32(px.max(0.0));
        }
        _ => {}
    }
}

fn apply_color_scheme(style: &mut ComputedStyle, val: &LonghandValue, parent: &ComputedStyle) {
    match val {
        LonghandValue::Wide(CssWide::Initial) => style.color_scheme_dark = false,
        LonghandValue::Wide(CssWide::Inherit | CssWide::Unset) => {
            style.color_scheme_dark = parent.color_scheme_dark
        }
        LonghandValue::Specified(SpecifiedValue::Bool(b)) => style.color_scheme_dark = *b,
        _ => {}
    }
}

fn apply_color_prop(style: &mut ComputedStyle, val: &LonghandValue, parent: &ComputedStyle) {
    match val {
        LonghandValue::Wide(CssWide::Initial) => style.color = Color::BLACK,
        LonghandValue::Wide(CssWide::Inherit | CssWide::Unset) => style.color = parent.color,
        LonghandValue::Specified(SpecifiedValue::Color(c)) => {
            // `color: currentColor` behaves as `inherit`
            style.color = c.resolve_with_scheme(parent.color, style.color_scheme_dark);
        }
        _ => {}
    }
}

fn apply_line_height(
    style: &mut ComputedStyle,
    val: &LonghandValue,
    parent_lh: LineHeightInherited,
    ctx: &ResolveCtx,
) -> LineHeightInherited {
    match val {
        LonghandValue::Wide(CssWide::Initial) => {
            style.line_height = None;
            LineHeightInherited::Normal
        }
        LonghandValue::Wide(CssWide::Inherit | CssWide::Unset) => {
            match parent_lh {
                LineHeightInherited::Normal => style.line_height = None,
                LineHeightInherited::Number(n) => {
                    style.line_height = Some(sanitize_f32((n * style.font.size).max(0.0)))
                }
                LineHeightInherited::Px(px) => style.line_height = Some(px),
            }
            parent_lh
        }
        LonghandValue::Specified(SpecifiedValue::LineHeight(lh)) => match lh {
            LineHeightSpec::Normal => {
                style.line_height = None;
                LineHeightInherited::Normal
            }
            LineHeightSpec::Number(n) => {
                let n = sanitize_f32(n.max(0.0));
                style.line_height = Some(sanitize_f32(n * style.font.size));
                LineHeightInherited::Number(n)
            }
            LineHeightSpec::Len(expr) => {
                let px = sanitize_f32(expr.resolve_px(ctx, style.font.size).max(0.0));
                style.line_height = Some(px);
                LineHeightInherited::Px(px)
            }
        },
        _ => parent_lh,
    }
}

fn resolve_size(spec: &SizeSpec, ctx: &ResolveCtx) -> Length {
    match spec {
        SizeSpec::Auto | SizeSpec::Content => Length::Auto,
        SizeSpec::Fit(l) | SizeSpec::Stretch(l) => clamp_non_neg_length(l.resolve(ctx)),
        SizeSpec::MinContent => Length::MinContent,
        SizeSpec::MaxContent => Length::MaxContent,
        SizeSpec::FitContent => Length::FitContent,
        SizeSpec::Len(l) => clamp_non_neg_length(l.resolve(ctx)),
    }
}

fn resolve_max_size(spec: &MaxSizeSpec, ctx: &ResolveCtx) -> Option<Length> {
    match spec {
        MaxSizeSpec::None => None,
        MaxSizeSpec::MinContent => Some(Length::MinContent),
        MaxSizeSpec::MaxContent => Some(Length::MaxContent),
        MaxSizeSpec::FitContent => Some(Length::FitContent),
        MaxSizeSpec::Len(l) => Some(clamp_non_neg_length(l.resolve(ctx))),
    }
}

fn clamp_non_neg_length(l: Length) -> Length {
    match l {
        Length::Px(p) => Length::Px(p.max(0.0)),
        Length::Percent(p) => Length::Percent(p.max(0.0)),
        other => other,
    }
}

fn resolve_len_or_auto(opt: &Option<LengthExpr>, ctx: &ResolveCtx) -> Length {
    match opt {
        None => Length::Auto,
        Some(l) => l.resolve(ctx),
    }
}

fn compute_bolder(parent: u16) -> u16 {
    if parent < 350 {
        400
    } else if parent < 550 {
        700
    } else {
        900
    }
}

fn compute_lighter(parent: u16) -> u16 {
    if parent < 550 {
        100
    } else if parent < 750 {
        400
    } else {
        700
    }
}

fn apply_property(
    style: &mut ComputedStyle,
    prop: PropertyId,
    val: &LonghandValue,
    parent: &ComputedStyle,
    ctx: &ResolveCtx,
    doc: &Document,
    node: NodeId,
) {
    use PropertyId::*;

    // Handle CSS-wide keywords uniformly
    if let LonghandValue::Wide(w) = val {
        let use_inherit = match w {
            CssWide::Inherit => true,
            CssWide::Initial => false,
            CssWide::Unset => prop.is_inherited(),
            CssWide::Revert | CssWide::RevertLayer => prop.is_inherited(),
        };
        let src = if use_inherit {
            parent
        } else {
            &ComputedStyle::default()
        };
        copy_one_property(style, src, prop);
        return;
    }

    let LonghandValue::Specified(spec) = val else {
        return;
    };

    match (prop, spec) {
        (Display, SpecifiedValue::Display(v)) => style.display = *v,
        (Position, SpecifiedValue::Position(v)) => style.position = *v,
        (Float, SpecifiedValue::Float(v)) => style.float = *v,
        (Clear, SpecifiedValue::Clear(v)) => style.clear = *v,
        (BoxSizing, SpecifiedValue::BoxSizing(v)) => style.box_sizing = *v,
        (OverflowX, SpecifiedValue::Overflow(v)) => style.overflow_x = *v,
        (OverflowY, SpecifiedValue::Overflow(v)) => style.overflow_y = *v,
        (Visibility, SpecifiedValue::Visibility(v)) => style.visibility = *v,
        (Opacity, SpecifiedValue::Number(v)) => style.opacity = v.clamp(0.0, 1.0),
        (ZIndex, SpecifiedValue::ZIndex(v)) => style.z_index = *v,
        (Width, SpecifiedValue::Size(s)) => style.width = resolve_size(s, ctx),
        (Height, SpecifiedValue::Size(s)) => style.height = resolve_size(s, ctx),
        (MinWidth, SpecifiedValue::Size(s)) => style.min_width = resolve_size(s, ctx),
        (MinHeight, SpecifiedValue::Size(s)) => style.min_height = resolve_size(s, ctx),
        (MaxWidth, SpecifiedValue::MaxSize(s)) => style.max_width = resolve_max_size(s, ctx),
        (MaxHeight, SpecifiedValue::MaxSize(s)) => style.max_height = resolve_max_size(s, ctx),
        (AspectRatio, SpecifiedValue::AspectRatio(v)) => style.aspect_ratio = *v,
        (Top, SpecifiedValue::LengthOrAuto(v)) => style.inset.top = resolve_len_or_auto(v, ctx),
        (Right, SpecifiedValue::LengthOrAuto(v)) => style.inset.right = resolve_len_or_auto(v, ctx),
        (Bottom, SpecifiedValue::LengthOrAuto(v)) => {
            style.inset.bottom = resolve_len_or_auto(v, ctx)
        }
        (Left, SpecifiedValue::LengthOrAuto(v)) => style.inset.left = resolve_len_or_auto(v, ctx),
        (MarginTop, SpecifiedValue::LengthOrAuto(v)) => {
            style.margin.top = resolve_len_or_auto(v, ctx)
        }
        (MarginRight, SpecifiedValue::LengthOrAuto(v)) => {
            style.margin.right = resolve_len_or_auto(v, ctx)
        }
        (MarginBottom, SpecifiedValue::LengthOrAuto(v)) => {
            style.margin.bottom = resolve_len_or_auto(v, ctx)
        }
        (MarginLeft, SpecifiedValue::LengthOrAuto(v)) => {
            style.margin.left = resolve_len_or_auto(v, ctx)
        }
        (PaddingTop, SpecifiedValue::Length(v)) => {
            style.padding.top = clamp_non_neg_length(v.resolve(ctx))
        }
        (PaddingRight, SpecifiedValue::Length(v)) => {
            style.padding.right = clamp_non_neg_length(v.resolve(ctx))
        }
        (PaddingBottom, SpecifiedValue::Length(v)) => {
            style.padding.bottom = clamp_non_neg_length(v.resolve(ctx))
        }
        (PaddingLeft, SpecifiedValue::Length(v)) => {
            style.padding.left = clamp_non_neg_length(v.resolve(ctx))
        }
        (BorderTopWidth, SpecifiedValue::Length(v)) => {
            style.border.top.width = v.resolve_px(ctx, 0.0).max(0.0)
        }
        (BorderRightWidth, SpecifiedValue::Length(v)) => {
            style.border.right.width = v.resolve_px(ctx, 0.0).max(0.0)
        }
        (BorderBottomWidth, SpecifiedValue::Length(v)) => {
            style.border.bottom.width = v.resolve_px(ctx, 0.0).max(0.0)
        }
        (BorderLeftWidth, SpecifiedValue::Length(v)) => {
            style.border.left.width = v.resolve_px(ctx, 0.0).max(0.0)
        }
        (BorderTopStyle, SpecifiedValue::BorderStyle(v)) => style.border.top.style = *v,
        (BorderRightStyle, SpecifiedValue::BorderStyle(v)) => style.border.right.style = *v,
        (BorderBottomStyle, SpecifiedValue::BorderStyle(v)) => style.border.bottom.style = *v,
        (BorderLeftStyle, SpecifiedValue::BorderStyle(v)) => style.border.left.style = *v,
        (BorderTopColor, SpecifiedValue::Color(c)) => {
            style.border.top.color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (BorderRightColor, SpecifiedValue::Color(c)) => {
            style.border.right.color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (BorderBottomColor, SpecifiedValue::Color(c)) => {
            style.border.bottom.color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (BorderLeftColor, SpecifiedValue::Color(c)) => {
            style.border.left.color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (BorderTopLeftRadius, SpecifiedValue::Length(v)) => {
            style.radius[0] = clamp_non_neg_length(v.resolve(ctx))
        }
        (BorderTopRightRadius, SpecifiedValue::Length(v)) => {
            style.radius[1] = clamp_non_neg_length(v.resolve(ctx))
        }
        (BorderBottomRightRadius, SpecifiedValue::Length(v)) => {
            style.radius[2] = clamp_non_neg_length(v.resolve(ctx))
        }
        (BorderBottomLeftRadius, SpecifiedValue::Length(v)) => {
            style.radius[3] = clamp_non_neg_length(v.resolve(ctx))
        }
        (BackgroundColor, SpecifiedValue::Color(c)) => {
            style.background_color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (BoxShadow, SpecifiedValue::Shadows(sh)) => {
            style.shadows = sh
                .iter()
                .map(|s| Shadow {
                    dx: s.dx.resolve_px(ctx, 0.0),
                    dy: s.dy.resolve_px(ctx, 0.0),
                    blur: s.blur.resolve_px(ctx, 0.0).max(0.0),
                    spread: s.spread.resolve_px(ctx, 0.0),
                    color: s.color.resolve_with_scheme(style.color, style.color_scheme_dark),
                    inset: s.inset,
                })
                .collect();
        }
        (TextShadow, SpecifiedValue::Shadows(sh)) => {
            style.text_shadows = sh
                .iter()
                .map(|s| Shadow {
                    dx: s.dx.resolve_px(ctx, 0.0),
                    dy: s.dy.resolve_px(ctx, 0.0),
                    blur: s.blur.resolve_px(ctx, 0.0).max(0.0),
                    spread: 0.0,
                    color: s.color.resolve_with_scheme(style.color, style.color_scheme_dark),
                    inset: false,
                })
                .collect();
        }
        (ClipPath, SpecifiedValue::ClipPath(cp)) => {
            style.clip_path = cp.as_ref().map(|spec| resolve_clip_path(spec, ctx));
        }
        (Filter, SpecifiedValue::Filters(fs)) => {
            style.filter = fs
                .iter()
                .map(|f| resolve_filter_op(f, ctx, style.color, style.color_scheme_dark))
                .collect();
        }
        (MixBlendMode, SpecifiedValue::BlendMode(bm)) => style.mix_blend_mode = *bm,
        (Isolation, SpecifiedValue::Bool(b)) => style.isolate = *b,
        (WillChange, SpecifiedValue::Bool(b)) => style.will_change_stacks = *b,
        (Contain, SpecifiedValue::Bool(b)) => style.contain_stacks = *b,
        (OutlineWidth, SpecifiedValue::Length(v)) => {
            style.outline.width = v.resolve_px(ctx, 0.0).max(0.0)
        }
        (OutlineStyle, SpecifiedValue::OutlineStyle(os)) => match os {
            OutlineStyleSpec::Auto => {
                style.outline.auto = true;
                style.outline.style = BorderStyle::Solid;
            }
            OutlineStyleSpec::Style(bs) => {
                style.outline.auto = false;
                style.outline.style = *bs;
            }
        },
        (OutlineColor, SpecifiedValue::Color(c)) => {
            style.outline.color = c.resolve_with_scheme(style.color, style.color_scheme_dark)
        }
        (OutlineOffset, SpecifiedValue::Length(v)) => {
            style.outline.offset = v.resolve_px(ctx, 0.0)
        }
        (FontFamily, SpecifiedValue::FontFamilies(f)) => style.font.families = f.clone(),
        (FontWeight, SpecifiedValue::FontWeight(w)) => {
            style.font.weight = match w {
                FontWeightSpec::Num(n) => *n,
                FontWeightSpec::Bolder => compute_bolder(parent.font.weight),
                FontWeightSpec::Lighter => compute_lighter(parent.font.weight),
            };
        }
        (FontStyle, SpecifiedValue::Bool(b)) => style.font.italic = *b,
        (LetterSpacing, SpecifiedValue::Length(v)) => {
            style.font.letter_spacing = v.resolve_px(ctx, 0.0)
        }
        (WordSpacing, SpecifiedValue::Length(v)) => {
            style.font.word_spacing = v.resolve_px(ctx, 0.0)
        }
        (TextAlign, SpecifiedValue::TextAlign(v)) => style.text_align = *v,
        (TextIndent, SpecifiedValue::Length(v)) => style.text_indent = v.resolve(ctx),
        (TextTransform, SpecifiedValue::TextTransform(v)) => style.text_transform = *v,
        (WhiteSpace, SpecifiedValue::WhiteSpace(v)) => style.white_space = *v,
        (VerticalAlign, SpecifiedValue::VerticalAlign(va)) => {
            style.vertical_align = match va {
                VerticalAlignSpec::Baseline => anvil_types::VerticalAlign::Baseline,
                VerticalAlignSpec::Sub => anvil_types::VerticalAlign::Sub,
                VerticalAlignSpec::Super => anvil_types::VerticalAlign::Super,
                VerticalAlignSpec::Top => anvil_types::VerticalAlign::Top,
                VerticalAlignSpec::TextTop => anvil_types::VerticalAlign::TextTop,
                VerticalAlignSpec::Middle => anvil_types::VerticalAlign::Middle,
                VerticalAlignSpec::Bottom => anvil_types::VerticalAlign::Bottom,
                VerticalAlignSpec::TextBottom => anvil_types::VerticalAlign::TextBottom,
                VerticalAlignSpec::Len(l) => {
                    anvil_types::VerticalAlign::Px(l.resolve_px(ctx, ctx.line_height))
                }
            };
        }
        (
            TextDecorationLine,
            SpecifiedValue::TextDecoration {
                underline,
                line_through,
                overline,
            },
        ) => {
            style.underline = *underline;
            style.line_through = *line_through;
            style.overline = *overline;
        }
        (TextDecorationColor, SpecifiedValue::OptColor(c)) => {
            style.text_decoration_color = c
                .as_ref()
                .map(|col| col.resolve_with_scheme(style.color, style.color_scheme_dark));
        }
        (TextDecorationStyle, SpecifiedValue::TextDecorationStyle(s)) => {
            style.text_decoration_style = *s;
        }
        (TextUnderlineOffset, SpecifiedValue::LengthOrAuto(v)) => {
            style.text_underline_offset = v.as_ref().map(|l| l.resolve(ctx));
        }
        (TextDecorationThickness, SpecifiedValue::LengthOrAuto(v)) => {
            style.text_decoration_thickness = v.as_ref().map(|l| clamp_non_neg_length(l.resolve(ctx)));
        }
        (WebkitTextFillColor, SpecifiedValue::OptColor(c)) => {
            style.text_fill_color = c
                .as_ref()
                .map(|col| col.resolve_with_scheme(style.color, style.color_scheme_dark));
        }
        (TextOverflow, SpecifiedValue::Bool(b)) => style.text_overflow_ellipsis = *b,
        (OverflowWrap, SpecifiedValue::Bool(b)) => style.overflow_wrap_anywhere = *b,
        (WordBreak, SpecifiedValue::Bool(b)) => style.word_break_all = *b,
        (ListStyleType, SpecifiedValue::StringVal(s)) => style.list_style = s.clone(),
        (FlexDirection, SpecifiedValue::FlexDirection(v)) => style.flex_direction = *v,
        (FlexWrap, SpecifiedValue::FlexWrap(v)) => style.flex_wrap = *v,
        (FlexGrow, SpecifiedValue::Number(v)) => style.flex_grow = v.max(0.0),
        (FlexShrink, SpecifiedValue::Number(v)) => style.flex_shrink = v.max(0.0),
        (FlexBasis, SpecifiedValue::Size(s)) => {
            use anvil_types::FlexBasisKind as Kind;
            style.flex_basis = resolve_size(s, ctx);
            style.flex_basis_kind = match s {
                SizeSpec::Content => Kind::Content,
                SizeSpec::Fit(_) => Kind::Fit,
                SizeSpec::Stretch(_) => Kind::Stretch,
                SizeSpec::Len(crate::calc::LengthExpr::Calc(expr)) if matches!(style.flex_basis, Length::Px(_)) && expr.contains_percent() => Kind::MixedZeroPercent,
                _ => Kind::Normal,
            };
        }
        (Order, SpecifiedValue::Int(v)) => style.order = *v,
        (JustifyContent, SpecifiedValue::Align(v)) => style.justify_content = *v,
        (AlignItems, SpecifiedValue::Align(v)) => style.align_items = *v,
        (AlignSelf, SpecifiedValue::Align(v)) => style.align_self = *v,
        (AlignContent, SpecifiedValue::Align(v)) => style.align_content = *v,
        (JustifyItems, SpecifiedValue::Align(v)) => style.justify_items = *v,
        (JustifySelf, SpecifiedValue::Align(v)) => style.justify_self = *v,
        (RowGap, SpecifiedValue::Length(v)) => style.row_gap = clamp_non_neg_length(v.resolve(ctx)),
        (ColumnGap, SpecifiedValue::Length(v)) => {
            style.column_gap = clamp_non_neg_length(v.resolve(ctx))
        }
        (GridTemplateColumns, SpecifiedValue::GridTracks(ts)) => {
            style.grid_columns = ts.iter().filter_map(|t| resolve_grid_track(t, ctx)).collect();
            style.grid_column_lines = grid_line_names(ts, &mut style.grid_columns);
        }
        (GridTemplateRows, SpecifiedValue::GridTracks(ts)) => {
            style.grid_rows = ts.iter().filter_map(|t| resolve_grid_track(t, ctx)).collect();
            style.grid_row_lines = grid_line_names(ts, &mut style.grid_rows);
        }
        (GridAutoColumns, SpecifiedValue::Tracks(ts)) => {
            style.grid_auto_columns = ts.iter().map(|t| resolve_track(t, ctx)).collect();
        }
        (GridAutoRows, SpecifiedValue::Tracks(ts)) => {
            style.grid_auto_rows = ts.iter().map(|t| resolve_track(t, ctx)).collect();
        }
        (GridTemplateAreas, SpecifiedValue::GridAreas(a)) => style.grid_areas = a.clone(),
        (GridAutoFlow, SpecifiedValue::GridAutoFlow { column, dense }) => {
            style.grid_auto_flow_column = *column;
            style.grid_auto_flow_dense = *dense;
        }
        (GridRowStart, SpecifiedValue::GridLine(l)) => style.grid_row.0 = l.clone(),
        (GridRowEnd, SpecifiedValue::GridLine(l)) => style.grid_row.1 = l.clone(),
        (GridColumnStart, SpecifiedValue::GridLine(l)) => style.grid_column.0 = l.clone(),
        (GridColumnEnd, SpecifiedValue::GridLine(l)) => style.grid_column.1 = l.clone(),
        (ObjectFit, SpecifiedValue::ObjectFit(v)) => style.object_fit = *v,
        (ObjectPosition, SpecifiedValue::PosPair(x, y)) => {
            style.object_position = (x.resolve(ctx), y.resolve(ctx));
        }
        (Transform, SpecifiedValue::Transform(ops)) => {
            style.transform = ops.as_ref().map(|list| resolve_transform(list, ctx));
        }
        (TransformOrigin, SpecifiedValue::TransformOrigin(x, y)) => {
            style.transform_origin = (x.resolve(ctx), y.resolve(ctx));
        }
        (BorderCollapse, SpecifiedValue::Bool(b)) => style.border_collapse = *b,
        (TableLayout, SpecifiedValue::Bool(b)) => style.table_fixed = *b,
        (CaptionSide, SpecifiedValue::Bool(b)) => style.caption_bottom = *b,
        (BorderSpacing, SpecifiedValue::BorderSpacing(h, v)) => {
            style.border_spacing = (
                h.resolve_px(ctx, 0.0).max(0.0),
                v.resolve_px(ctx, 0.0).max(0.0),
            );
        }
        (PointerEvents, SpecifiedValue::Bool(b)) => style.pointer_events_none = *b,
        (Cursor, SpecifiedValue::StringVal(s)) => style.cursor = s.clone(),
        (Content, SpecifiedValue::Content(cs)) => {
            style.content = match cs {
                ContentSpec::None => None,
                ContentSpec::Parts(parts) => {
                    let mut s = String::new();
                    for part in parts {
                        match part {
                            ContentPart::Str(lit) => s.push_str(lit),
                            ContentPart::Attr(attr_name) => {
                                if let Some(av) = doc.attr(node, attr_name) {
                                    s.push_str(av);
                                }
                            }
                        }
                    }
                    Some(s)
                }
            };
        }
        _ => {}
    }
}

fn copy_one_property(dst: &mut ComputedStyle, src: &ComputedStyle, prop: PropertyId) {
    use PropertyId::*;
    match prop {
        Display => dst.display = src.display,
        Position => dst.position = src.position,
        Float => dst.float = src.float,
        Clear => dst.clear = src.clear,
        BoxSizing => dst.box_sizing = src.box_sizing,
        OverflowX => dst.overflow_x = src.overflow_x,
        OverflowY => dst.overflow_y = src.overflow_y,
        Visibility => dst.visibility = src.visibility,
        Opacity => dst.opacity = src.opacity,
        ZIndex => dst.z_index = src.z_index,
        Width => dst.width = src.width,
        Height => dst.height = src.height,
        MinWidth => dst.min_width = src.min_width,
        MinHeight => dst.min_height = src.min_height,
        MaxWidth => dst.max_width = src.max_width,
        MaxHeight => dst.max_height = src.max_height,
        AspectRatio => dst.aspect_ratio = src.aspect_ratio,
        Top => dst.inset.top = src.inset.top,
        Right => dst.inset.right = src.inset.right,
        Bottom => dst.inset.bottom = src.inset.bottom,
        Left => dst.inset.left = src.inset.left,
        MarginTop => dst.margin.top = src.margin.top,
        MarginRight => dst.margin.right = src.margin.right,
        MarginBottom => dst.margin.bottom = src.margin.bottom,
        MarginLeft => dst.margin.left = src.margin.left,
        PaddingTop => dst.padding.top = src.padding.top,
        PaddingRight => dst.padding.right = src.padding.right,
        PaddingBottom => dst.padding.bottom = src.padding.bottom,
        PaddingLeft => dst.padding.left = src.padding.left,
        BorderTopWidth => dst.border.top.width = src.border.top.width,
        BorderRightWidth => dst.border.right.width = src.border.right.width,
        BorderBottomWidth => dst.border.bottom.width = src.border.bottom.width,
        BorderLeftWidth => dst.border.left.width = src.border.left.width,
        BorderTopStyle => dst.border.top.style = src.border.top.style,
        BorderRightStyle => dst.border.right.style = src.border.right.style,
        BorderBottomStyle => dst.border.bottom.style = src.border.bottom.style,
        BorderLeftStyle => dst.border.left.style = src.border.left.style,
        BorderTopColor => dst.border.top.color = src.border.top.color,
        BorderRightColor => dst.border.right.color = src.border.right.color,
        BorderBottomColor => dst.border.bottom.color = src.border.bottom.color,
        BorderLeftColor => dst.border.left.color = src.border.left.color,
        BorderTopLeftRadius => dst.radius[0] = src.radius[0],
        BorderTopRightRadius => dst.radius[1] = src.radius[1],
        BorderBottomRightRadius => dst.radius[2] = src.radius[2],
        BorderBottomLeftRadius => dst.radius[3] = src.radius[3],
        Color => dst.color = src.color,
        BackgroundColor => dst.background_color = src.background_color,
        BackgroundClip => dst.background_clip = src.background_clip,
        BackgroundOrigin => dst.background_origin = src.background_origin,
        BackgroundAttachment => dst.background_attachment = src.background_attachment,
        BoxShadow => dst.shadows = src.shadows.clone(),
        TextShadow => dst.text_shadows = src.text_shadows.clone(),
        ClipPath => dst.clip_path = src.clip_path.clone(),
        Filter => dst.filter = src.filter.clone(),
        MixBlendMode => dst.mix_blend_mode = src.mix_blend_mode,
        Isolation => dst.isolate = src.isolate,
        WillChange => dst.will_change_stacks = src.will_change_stacks,
        Contain => dst.contain_stacks = src.contain_stacks,
        OutlineWidth => dst.outline.width = src.outline.width,
        OutlineStyle => {
            dst.outline.style = src.outline.style;
            dst.outline.auto = src.outline.auto;
        }
        OutlineColor => dst.outline.color = src.outline.color,
        OutlineOffset => dst.outline.offset = src.outline.offset,
        FontFamily => dst.font.families = src.font.families.clone(),
        FontSize => dst.font.size = src.font.size,
        FontWeight => dst.font.weight = src.font.weight,
        FontStyle => dst.font.italic = src.font.italic,
        LetterSpacing => dst.font.letter_spacing = src.font.letter_spacing,
        WordSpacing => dst.font.word_spacing = src.font.word_spacing,
        LineHeight => dst.line_height = src.line_height,
        TextAlign => dst.text_align = src.text_align,
        TextIndent => dst.text_indent = src.text_indent,
        TextTransform => dst.text_transform = src.text_transform,
        WhiteSpace => dst.white_space = src.white_space,
        VerticalAlign => dst.vertical_align = src.vertical_align,
        TextDecorationLine => {
            dst.underline = src.underline;
            dst.line_through = src.line_through;
            dst.overline = src.overline;
        }
        TextDecorationColor => dst.text_decoration_color = src.text_decoration_color,
        TextDecorationStyle => dst.text_decoration_style = src.text_decoration_style,
        TextUnderlineOffset => dst.text_underline_offset = src.text_underline_offset,
        TextDecorationThickness => dst.text_decoration_thickness = src.text_decoration_thickness,
        WebkitTextFillColor => dst.text_fill_color = src.text_fill_color,
        ColorScheme => dst.color_scheme_dark = src.color_scheme_dark,
        TextOverflow => dst.text_overflow_ellipsis = src.text_overflow_ellipsis,
        OverflowWrap => dst.overflow_wrap_anywhere = src.overflow_wrap_anywhere,
        WordBreak => dst.word_break_all = src.word_break_all,
        Direction => dst.rtl = src.rtl,
        ListStyleType => dst.list_style = src.list_style.clone(),
        FlexDirection => dst.flex_direction = src.flex_direction,
        FlexWrap => dst.flex_wrap = src.flex_wrap,
        FlexGrow => dst.flex_grow = src.flex_grow,
        FlexShrink => dst.flex_shrink = src.flex_shrink,
        FlexBasis => { dst.flex_basis = src.flex_basis; dst.flex_basis_kind = src.flex_basis_kind; }
        Order => dst.order = src.order,
        JustifyContent => dst.justify_content = src.justify_content,
        AlignItems => dst.align_items = src.align_items,
        AlignSelf => dst.align_self = src.align_self,
        AlignContent => dst.align_content = src.align_content,
        JustifyItems => dst.justify_items = src.justify_items,
        JustifySelf => dst.justify_self = src.justify_self,
        RowGap => dst.row_gap = src.row_gap,
        ColumnGap => dst.column_gap = src.column_gap,
        GridTemplateColumns => {
            dst.grid_columns = src.grid_columns.clone();
            dst.grid_column_lines = src.grid_column_lines.clone();
        }
        GridTemplateRows => {
            dst.grid_rows = src.grid_rows.clone();
            dst.grid_row_lines = src.grid_row_lines.clone();
        }
        GridAutoColumns => dst.grid_auto_columns = src.grid_auto_columns.clone(),
        GridAutoRows => dst.grid_auto_rows = src.grid_auto_rows.clone(),
        GridTemplateAreas => dst.grid_areas = src.grid_areas.clone(),
        GridAutoFlow => {
            dst.grid_auto_flow_column = src.grid_auto_flow_column;
            dst.grid_auto_flow_dense = src.grid_auto_flow_dense;
        }
        GridRowStart => dst.grid_row.0 = src.grid_row.0.clone(),
        GridRowEnd => dst.grid_row.1 = src.grid_row.1.clone(),
        GridColumnStart => dst.grid_column.0 = src.grid_column.0.clone(),
        GridColumnEnd => dst.grid_column.1 = src.grid_column.1.clone(),
        ObjectFit => dst.object_fit = src.object_fit,
        ObjectPosition => dst.object_position = src.object_position,
        Transform => dst.transform = src.transform,
        TransformOrigin => dst.transform_origin = src.transform_origin,
        BorderCollapse => dst.border_collapse = src.border_collapse,
        TableLayout => dst.table_fixed = src.table_fixed,
        CaptionSide => dst.caption_bottom = src.caption_bottom,
        BorderSpacing => dst.border_spacing = src.border_spacing,
        PointerEvents => dst.pointer_events_none = src.pointer_events_none,
        Cursor => dst.cursor = src.cursor.clone(),
        Content => dst.content = src.content.clone(),
        _ => {}
    }
}

fn resolve_shape_radius(r: &ShapeRadiusSpec, ctx: &ResolveCtx) -> ShapeRadius {
    match r {
        ShapeRadiusSpec::ClosestSide => ShapeRadius::ClosestSide,
        ShapeRadiusSpec::FarthestSide => ShapeRadius::FarthestSide,
        ShapeRadiusSpec::Length(l) => ShapeRadius::Length(clamp_non_neg_length(l.resolve(ctx))),
    }
}

fn resolve_clip_path(spec: &ClipPathSpec, ctx: &ResolveCtx) -> ClipPath {
    match spec {
        ClipPathSpec::Inset {
            top,
            right,
            bottom,
            left,
            radius,
            box_,
        } => ClipPath::Inset {
            top: top.resolve(ctx),
            right: right.resolve(ctx),
            bottom: bottom.resolve(ctx),
            left: left.resolve(ctx),
            radius: [
                clamp_non_neg_length(radius[0].resolve(ctx)),
                clamp_non_neg_length(radius[1].resolve(ctx)),
                clamp_non_neg_length(radius[2].resolve(ctx)),
                clamp_non_neg_length(radius[3].resolve(ctx)),
            ],
            box_: *box_,
        },
        ClipPathSpec::Circle {
            radius,
            center,
            box_,
        } => ClipPath::Circle {
            radius: resolve_shape_radius(radius, ctx),
            center: (center.0.resolve(ctx), center.1.resolve(ctx)),
            box_: *box_,
        },
        ClipPathSpec::Ellipse {
            rx,
            ry,
            center,
            box_,
        } => ClipPath::Ellipse {
            rx: resolve_shape_radius(rx, ctx),
            ry: resolve_shape_radius(ry, ctx),
            center: (center.0.resolve(ctx), center.1.resolve(ctx)),
            box_: *box_,
        },
        ClipPathSpec::Polygon {
            fill_rule,
            points,
            box_,
        } => ClipPath::Polygon {
            fill_rule: *fill_rule,
            points: points
                .iter()
                .map(|(x, y)| (x.resolve(ctx), y.resolve(ctx)))
                .collect(),
            box_: *box_,
        },
        ClipPathSpec::BoxOnly(gb) => ClipPath::BoxOnly(*gb),
    }
}

fn resolve_filter_op(
    spec: &FilterOpSpec,
    ctx: &ResolveCtx,
    current_color: Color,
    dark: bool,
) -> FilterOp {
    match spec {
        FilterOpSpec::Blur(l) => FilterOp::Blur(l.resolve_px(ctx, 0.0).max(0.0)),
        FilterOpSpec::Brightness(v) => FilterOp::Brightness(sanitize_f32(v.max(0.0))),
        FilterOpSpec::Contrast(v) => FilterOp::Contrast(sanitize_f32(v.max(0.0))),
        FilterOpSpec::Grayscale(v) => FilterOp::Grayscale(v.clamp(0.0, 1.0)),
        FilterOpSpec::Sepia(v) => FilterOp::Sepia(v.clamp(0.0, 1.0)),
        FilterOpSpec::Saturate(v) => FilterOp::Saturate(sanitize_f32(v.max(0.0))),
        FilterOpSpec::HueRotate(d) => FilterOp::HueRotate(sanitize_f32(*d)),
        FilterOpSpec::Invert(v) => FilterOp::Invert(v.clamp(0.0, 1.0)),
        FilterOpSpec::Opacity(v) => FilterOp::Opacity(v.clamp(0.0, 1.0)),
        FilterOpSpec::DropShadow {
            dx,
            dy,
            blur,
            color,
        } => FilterOp::DropShadow {
            dx: dx.resolve_px(ctx, 0.0),
            dy: dy.resolve_px(ctx, 0.0),
            blur: blur.resolve_px(ctx, 0.0).max(0.0),
            color: color.resolve_with_scheme(current_color, dark),
        },
    }
}

fn build_background_layers(
    scratch: &CascadeScratch<'_>,
    parent_style: &ComputedStyle,
    ctx: &ResolveCtx,
    current_color: Color,
    dark: bool,
) -> (
    Vec<BackgroundLayer>,
    BackgroundBox,
    BackgroundBox,
    BackgroundAttachment,
) {
    let clips_vec: Vec<BackgroundBox> = match scratch.winner_value(PropertyId::BackgroundClip) {
        Some(LonghandValue::Specified(SpecifiedValue::BgBoxes(v))) => v.clone(),
        Some(LonghandValue::Wide(CssWide::Inherit)) => {
            if parent_style.background.is_empty() {
                vec![parent_style.background_clip]
            } else {
                parent_style.background.iter().map(|l| l.clip).collect()
            }
        }
        _ => vec![BackgroundBox::BorderBox],
    };
    let origins_vec: Vec<BackgroundBox> = match scratch.winner_value(PropertyId::BackgroundOrigin) {
        Some(LonghandValue::Specified(SpecifiedValue::BgBoxes(v))) => v.clone(),
        Some(LonghandValue::Wide(CssWide::Inherit)) => {
            if parent_style.background.is_empty() {
                vec![parent_style.background_origin]
            } else {
                parent_style.background.iter().map(|l| l.origin).collect()
            }
        }
        _ => vec![BackgroundBox::PaddingBox],
    };
    let attachments_vec: Vec<BackgroundAttachment> =
        match scratch.winner_value(PropertyId::BackgroundAttachment) {
            Some(LonghandValue::Specified(SpecifiedValue::BgAttachments(v))) => v.clone(),
            Some(LonghandValue::Wide(CssWide::Inherit)) => {
                if parent_style.background.is_empty() {
                    vec![parent_style.background_attachment]
                } else {
                    parent_style.background.iter().map(|l| l.attachment).collect()
                }
            }
            _ => vec![BackgroundAttachment::Scroll],
        };

    let bg_clip_final = clips_vec.last().copied().unwrap_or(BackgroundBox::BorderBox);
    let bg_origin_final = origins_vec.first().copied().unwrap_or(BackgroundBox::PaddingBox);
    let bg_attach_final = attachments_vec
        .first()
        .copied()
        .unwrap_or(BackgroundAttachment::Scroll);

    let images = match scratch.winner_value(PropertyId::BackgroundImage) {
        Some(LonghandValue::Specified(SpecifiedValue::BgImages(v))) => v.as_slice(),
        Some(LonghandValue::Wide(CssWide::Inherit)) => {
            return (
                parent_style.background.clone(),
                bg_clip_final,
                bg_origin_final,
                bg_attach_final,
            )
        }
        _ => {
            return (
                Vec::new(),
                bg_clip_final,
                bg_origin_final,
                bg_attach_final,
            )
        }
    };
    let sizes = match scratch.winner_value(PropertyId::BackgroundSize) {
        Some(LonghandValue::Specified(SpecifiedValue::BgSizes(v))) => v.as_slice(),
        _ => &[],
    };
    let pos_x = match scratch.winner_value(PropertyId::BackgroundPositionX) {
        Some(LonghandValue::Specified(SpecifiedValue::BgPosList(v))) => v.as_slice(),
        _ => &[],
    };
    let pos_y = match scratch.winner_value(PropertyId::BackgroundPositionY) {
        Some(LonghandValue::Specified(SpecifiedValue::BgPosList(v))) => v.as_slice(),
        _ => &[],
    };
    let repeats = match scratch.winner_value(PropertyId::BackgroundRepeat) {
        Some(LonghandValue::Specified(SpecifiedValue::BgRepeats(v))) => v.as_slice(),
        _ => &[],
    };

    let mut out = Vec::new();
    for (i, img_spec) in images.iter().enumerate() {
        let image = match img_spec {
            BgImageSpec::None => continue,
            BgImageSpec::Url(u) => BackgroundImage::Url(u.clone()),
            BgImageSpec::Linear {
                dir,
                stops,
                repeating,
            } => BackgroundImage::Linear {
                dir: *dir,
                stops: resolve_gradient_stops(stops, ctx, current_color, dark),
                repeating: *repeating,
            },
            BgImageSpec::Radial {
                stops,
                circle,
                size,
                center,
                repeating,
            } => {
                let resolved_size = match size {
                    RadialSizeSpec::Extent(e) => RadialSize::Extent(*e),
                    RadialSizeSpec::CircleRadius(r) => {
                        RadialSize::CircleRadius(clamp_non_neg_length(r.resolve(ctx)))
                    }
                    RadialSizeSpec::EllipseRadii(rx, ry) => RadialSize::EllipseRadii(
                        clamp_non_neg_length(rx.resolve(ctx)),
                        clamp_non_neg_length(ry.resolve(ctx)),
                    ),
                };
                BackgroundImage::Radial {
                    stops: resolve_gradient_stops(stops, ctx, current_color, dark),
                    circle: *circle,
                    size: resolved_size,
                    center: (center.0.resolve(ctx), center.1.resolve(ctx)),
                    repeating: *repeating,
                }
            }
            BgImageSpec::Conic {
                from_angle,
                center,
                stops,
                repeating,
            } => BackgroundImage::Conic {
                from_angle: sanitize_f32(*from_angle),
                center: (center.0.resolve(ctx), center.1.resolve(ctx)),
                stops: resolve_gradient_stops(stops, ctx, current_color, dark),
                repeating: *repeating,
            },
        };
        let size = if sizes.is_empty() {
            BgSize::Auto
        } else {
            match &sizes[i % sizes.len()] {
                BgSizeSpec::Auto => BgSize::Auto,
                BgSizeSpec::Cover => BgSize::Cover,
                BgSizeSpec::Contain => BgSize::Contain,
                BgSizeSpec::Fixed(w, h) => BgSize::Fixed(
                    w.as_ref().map(|l| l.resolve(ctx)).unwrap_or(Length::Auto),
                    h.as_ref().map(|l| l.resolve(ctx)).unwrap_or(Length::Auto),
                ),
            }
        };
        let px = if pos_x.is_empty() {
            Length::Percent(0.0)
        } else {
            pos_x[i % pos_x.len()].resolve(ctx)
        };
        let py = if pos_y.is_empty() {
            Length::Percent(0.0)
        } else {
            pos_y[i % pos_y.len()].resolve(ctx)
        };
        let repeat = if repeats.is_empty() {
            (true, true)
        } else {
            repeats[i % repeats.len()]
        };
        let clip = clips_vec[i % clips_vec.len()];
        let origin = origins_vec[i % origins_vec.len()];
        let attachment = attachments_vec[i % attachments_vec.len()];
        out.push(BackgroundLayer {
            image,
            size,
            pos: (px, py),
            repeat,
            clip,
            origin,
            attachment,
        });
    }
    // CSS Backgrounds 3: background-color is clipped by the bottom-most layer's clip box.
    let final_color_clip = if !images.is_empty() {
        clips_vec[(images.len() - 1) % clips_vec.len()]
    } else {
        bg_clip_final
    };
    (out, final_color_clip, bg_origin_final, bg_attach_final)
}

fn resolve_gradient_stops(
    stops: &[ColorStopSpec],
    ctx: &ResolveCtx,
    current_color: Color,
    dark: bool,
) -> Vec<ColorStop> {
    stops
        .iter()
        .map(|s| ColorStop {
            color: s.color.resolve_with_scheme(current_color, dark),
            pos: s.pos.as_ref().map(|l| l.resolve(ctx)),
        })
        .collect()
}

fn resolve_track(t: &TrackSpec, ctx: &ResolveCtx) -> Track {
    match t {
        TrackSpec::Len(l) => match l.resolve(ctx) {
            Length::Px(p) => Track::Px(p.max(0.0)),
            Length::Percent(p) => Track::Percent(p.max(0.0)),
            Length::Calc(px, pct) => Track::Calc(px, pct),
            _ => Track::Auto,
        },
        TrackSpec::Fr(f) => Track::Fr(f.max(0.0)),
        TrackSpec::Auto => Track::Auto,
        TrackSpec::MinContent => Track::MinContent,
        TrackSpec::MaxContent => Track::MaxContent,
        TrackSpec::MinMaxFr(min, fr) => match resolve_size(min, ctx) {
            Length::Px(px) => Track::MinMaxFr(px, fr.max(0.0)),
            other => Track::MinMaxFlex(other, fr.max(0.0)),
        },
        TrackSpec::MinMaxLen(min, max) => match (resolve_size(min, ctx), resolve_size(max, ctx)) {
            (Length::Px(a), Length::Px(b)) => Track::MinMaxPx(a, b),
            (lo, hi) => Track::MinMax(lo, hi),
        },
        TrackSpec::FitContent(l) => match clamp_non_neg_length(l.resolve(ctx)) {
            Length::Px(px) => Track::FitContent(px),
            limit => Track::FitContentLimit(limit),
        },
    }
}

/// Names before a named or automatic repeat have absolute line numbers. Keep later
/// names relative to its end until layout has expanded the pattern.
fn grid_line_names(specs: &[GridTrackSpec], resolved: &mut [GridTrack]) -> Vec<(u16, String)> {
    let (mut line, mut out) = (1usize, Vec::new());
    let mut following = None;
    let mut tracks = resolved.iter_mut();
    for spec in specs {
        match spec {
            GridTrackSpec::Names(names) => {
                let target = following.as_deref_mut().unwrap_or(&mut out);
                target.extend(names.iter().map(|n| (line.min(u16::MAX as usize) as u16, n.clone())));
            }
            GridTrackSpec::One(_) => { tracks.next(); line += 1; }
            GridTrackSpec::Repeat(n, pattern) => { tracks.next(); line += *n as usize * pattern.len(); }
            GridTrackSpec::Pattern { .. } => {
                if let Some(GridTrack::Pattern(rep)) = tracks.next() {
                    following = Some(&mut rep.following);
                    line = 0;
                }
            }
        }
    }
    out
}

fn resolve_grid_track(gt: &GridTrackSpec, ctx: &ResolveCtx) -> Option<GridTrack> {
    Some(match gt {
        GridTrackSpec::Names(_) => return None,
        GridTrackSpec::One(t) => GridTrack::One(resolve_track(t, ctx)),
        GridTrackSpec::Repeat(n, ts) => {
            GridTrack::Repeat(*n, ts.iter().map(|t| resolve_track(t, ctx)).collect())
        }
        GridTrackSpec::Pattern { count, tracks, lines } => {
            GridTrack::Pattern(Box::new(anvil_types::GridRepeat {
                count: *count,
                tracks: tracks.iter().map(|t| resolve_track(t, ctx)).collect(),
                lines: lines.clone(),
                following: Vec::new(),
            }))
        }
    })
}

fn resolve_transform(ops: &[TransformOp], ctx: &ResolveCtx) -> Transform {
    let mut m = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut pct_x = 0.0f32;
    let mut pct_y = 0.0f32;

    for op in ops {
        let next = match op {
            TransformOp::Translate(tx, ty) => {
                let (dx_px, dx_pct) = split_px_pct(tx, ctx);
                let (dy_px, dy_pct) = split_px_pct(ty, ctx);
                pct_x += dx_pct;
                pct_y += dy_pct;
                [1.0, 0.0, 0.0, 1.0, dx_px, dy_px]
            }
            TransformOp::Scale(sx, sy) => [*sx, 0.0, 0.0, *sy, 0.0, 0.0],
            TransformOp::Rotate(deg) => {
                let r = deg.to_radians();
                let (s, c) = r.sin_cos();
                [c, s, -s, c, 0.0, 0.0]
            }
            TransformOp::Skew(ax, ay) => {
                [1.0, ay.to_radians().tan(), ax.to_radians().tan(), 1.0, 0.0, 0.0]
            }
            TransformOp::Matrix(mat) => *mat,
        };
        m = mul_affine(m, next);
    }

    Transform {
        m,
        translate_percent: (sanitize_f32(pct_x), sanitize_f32(pct_y)),
    }
}

fn split_px_pct(len: &LengthExpr, ctx: &ResolveCtx) -> (f32, f32) {
    match len.resolve(ctx) {
        Length::Px(p) => (p, 0.0),
        Length::Percent(p) => (0.0, p),
        Length::Calc(p, c) => (p, c),
        _ => (0.0, 0.0),
    }
}

fn mul_affine(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        sanitize_f32(a[0] * b[0] + a[2] * b[1]),
        sanitize_f32(a[1] * b[0] + a[3] * b[1]),
        sanitize_f32(a[0] * b[2] + a[2] * b[3]),
        sanitize_f32(a[1] * b[2] + a[3] * b[3]),
        sanitize_f32(a[0] * b[4] + a[2] * b[5] + a[4]),
        sanitize_f32(a[1] * b[4] + a[3] * b[5] + a[5]),
    ]
}

fn nearest_container_size(stack: &[ContainerFrame], view: Viewport) -> (f32, f32) {
    let mut w = view.width;
    let mut h = view.height;
    for frame in stack.iter().rev() {
        if let Some(fw) = frame.width {
            w = fw;
            if let Some(fh) = frame.height {
                h = fh;
            }
            break;
        }
    }
    (w, h)
}

fn eval_container_condition(
    cond: &ContainerCondition,
    stack: &[ContainerFrame],
    view: Viewport,
) -> bool {
    let frame = if let Some(target) = &cond.name {
        stack
            .iter()
            .rev()
            .find(|f| f.names.iter().any(|n| n == target))
    } else {
        stack.last()
    };
    let (w, h, custom) = match frame {
        Some(f) => (
            f.width.unwrap_or(view.width),
            f.height.unwrap_or(view.height),
            Some(&f.custom),
        ),
        None => {
            if cond.name.is_some() {
                return false;
            }
            // Sensible pre-layout fallback: evaluate unnamed size queries against viewport
            (view.width, view.height, None)
        }
    };
    eval_container_query(&cond.query, w, h, custom)
}

fn eval_container_query(
    q: &ContainerQuery,
    w: f32,
    h: f32,
    custom: Option<&Arc<BTreeMap<String, String>>>,
) -> bool {
    match q {
        ContainerQuery::Size(feat) => match feat {
            SizeFeature::WidthCmp(op, v) => cmp_f32(w, *op, *v),
            SizeFeature::HeightCmp(op, v) => cmp_f32(h, *op, *v),
            SizeFeature::AspectRatioCmp(op, r) => {
                let ratio = if h > 0.0 { w / h } else { 0.0 };
                cmp_f32(ratio, *op, *r)
            }
            SizeFeature::OrientationLandscape => w >= h,
            SizeFeature::OrientationPortrait => h > w,
        },
        ContainerQuery::Style { prop, value } => {
            let Some(map) = custom else {
                return false;
            };
            match (map.get(prop), value) {
                (Some(actual), Some(expected)) => actual.trim() == expected.trim(),
                (Some(_), None) => true,
                (None, _) => false,
            }
        }
        ContainerQuery::Not(inner) => !eval_container_query(inner, w, h, custom),
        ContainerQuery::And(list) => list.iter().all(|x| eval_container_query(x, w, h, custom)),
        ContainerQuery::Or(list) => list.iter().any(|x| eval_container_query(x, w, h, custom)),
        ContainerQuery::Unknown => false,
    }
}

fn cmp_f32(lhs: f32, op: CmpOp, rhs: f32) -> bool {
    match op {
        CmpOp::Lt => lhs < rhs,
        CmpOp::Le => lhs <= rhs,
        CmpOp::Eq => (lhs - rhs).abs() < 0.5,
        CmpOp::Ge => lhs >= rhs,
        CmpOp::Gt => lhs > rhs,
    }
}

/// Kept to prevent unused import warnings in case Border/Unit aren't referenced directly everywhere.
const _: Option<(Border, Unit)> = None;

#[cfg(test)]
mod pass_tests {
    use crate::{HasLog, InteractionState, StyleEngine};
    use std::collections::HashSet;
    use anvil_dom::Document;
    use anvil_types::{NodeId, Pseudo, Viewport};

    /// Every rule writes its own custom property, so any match that differs shows up.
    const RULES: &[&str] = &[
        ".a .b", ".a > .b", ".a .b .c", "div .c > span", "#n7 .a", "#n7 > *", ".b + .c", ".a ~ p",
        ".a .b + .c", "ul li:first-child", "li:nth-child(2n+1) .a", ".c:not(.a .b)", ":is(.a, .d) .e",
        ":where(section) .b", "section:has(> .c)", ":has(.e) > .a", "div:has(+ p)", ".A .B", "#N7 span",
        "section .a > .b ~ .c", "* .d", "p span", "div div div div", ":not(div) > .e", ".d .d .d",
        ".e:has(~ .a)", "li .a:first-of-type", "section > div > .b", "[data-k]", "[data-k=v] .a", "[DATA-K=w]",
        ":root", ":root .b", "html:root", "[class~=a]", "[id^=n]", "ul [data-k] > *", ":root > body > .c",
        ".a .b::before", "#n7 .c::after",
    ];

    fn sheet() -> String {
        RULES
            .iter()
            .enumerate()
            .map(|(i, sel)| {
                let extra = if sel.contains("::") { "content: 'x';" } else { "" };
                format!("{sel} {{ --r{i}: 1; {extra} }}\n")
            })
            .collect()
    }

    fn tree(seed: u64, quirks: bool) -> Document {
        let mut d = Document::new();
        d.quirks = quirks;
        let html = d.create_element("html");
        d.append(Document::ROOT, html);
        let body = d.create_element("body");
        d.append(html, body);
        let mut open = vec![body];
        let mut x = seed;
        let mut next = move || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) as usize
        };
        let tags = ["div", "span", "p", "ul", "li", "section", "a"];
        let classes = ["a", "b", "c", "d", "e", "A", "B"];
        for i in 0..600 {
            let parent = open[next() % open.len()];
            let el = d.create_element(tags[next() % tags.len()]);
            let mut cls = Vec::new();
            for c in classes {
                if next() % 4 == 0 {
                    cls.push(c);
                }
            }
            if !cls.is_empty() {
                d.set_attr(el, "class", &cls.join(" "));
            }
            if next() % 50 == 0 {
                d.set_attr(el, "id", &format!("n{}", i % 9));
            }
            match next() % 8 {
                0 => d.set_attr(el, "data-k", "v"),
                1 => d.set_attr(el, "data-k", "w"),
                _ => {}
            }
            d.append(parent, el);
            if next() % 3 == 0 {
                let t = d.create_text("t");
                d.append(el, t);
            }
            open.push(el);
            if open.len() > 40 {
                open.remove(1 + next() % 39);
            }
        }
        d
    }

    fn styles(doc: &Document, pass: bool) -> anvil_types::StyleMap {
        let mut e = StyleEngine::new();
        e.add_sheet(&sheet(), "https://x.test/", None);
        let prev = std::env::var_os("ANVIL_STYLE_PASS");
        if !pass {
            std::env::set_var("ANVIL_STYLE_PASS", "0");
        }
        let state = InteractionState { hovered: Some(NodeId(40)), focused: None, active: None };
        let out = e.compute(doc, Viewport::default(), &state);
        match prev {
            Some(v) => std::env::set_var("ANVIL_STYLE_PASS", v),
            None => std::env::remove_var("ANVIL_STYLE_PASS"),
        }
        out
    }

    #[test]
    fn shared_cache_and_ancestor_filter_keep_every_style() {
        for (seed, quirks) in [(1, false), (2, false), (3, true), (4, false), (5, true)] {
            let doc = tree(seed, quirks);
            let (old, new) = (styles(&doc, false), styles(&doc, true));
            assert_eq!(old.nodes.len(), new.nodes.len());
            let mut matched = 0;
            for (n, s) in &old.nodes {
                assert_eq!(Some(s), new.nodes.get(n), "seed {seed}: element {n:?} differs");
                matched += s.custom.len();
            }
            assert_eq!(old.pseudo, new.pseudo, "seed {seed}: pseudo-elements differ");
            assert!(matched > 300, "seed {seed}: the rules must actually match ({matched})");
        }
    }

    #[test]
    fn every_rule_applies_exactly_where_its_selector_matches() {
        for (seed, quirks) in [(11, false), (12, true)] {
            let doc = tree(seed, quirks);
            let mut e = StyleEngine::new();
            e.add_sheet(&sheet(), "https://x.test/", None);
            let styles = e.compute(&doc, Viewport::default(), &InteractionState::default());
            let mut hits = 0;
            for (i, sel) in RULES.iter().enumerate().filter(|(_, s)| !s.contains("::")) {
                let prop = format!("--r{i}");
                for (n, st) in &styles.nodes {
                    let own = crate::select::matches(&doc, *n, sel).unwrap();
                    // Custom properties inherit.
                    let inherited = super::find_parent_element(&doc, *n)
                        .and_then(|p| styles.nodes.get(&p))
                        .is_some_and(|p| p.custom.contains_key(&prop));
                    assert_eq!(st.custom.contains_key(&prop), own || inherited, "seed {seed}: {sel} on {n:?}");
                    hits += own as usize;
                }
            }
            assert!(hits > 500, "{hits}");
        }
    }

    #[test]
    fn compute_one_agrees_with_the_full_pass() {
        let doc = tree(9, false);
        let mut e = StyleEngine::new();
        e.add_sheet(&sheet(), "https://x.test/", None);
        let state = InteractionState::default();
        let full = e.compute(&doc, Viewport::default(), &state);
        for (i, (n, s)) in full.nodes.iter().enumerate() {
            if i % 7 == 0 {
                assert_eq!(e.compute_one(&doc, Viewport::default(), &state, *n).as_ref(), Some(s));
            }
        }
    }

    fn subtree_into(doc: &Document, root: NodeId, out: &mut Vec<NodeId>) {
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if doc.element(n).is_some() { out.push(n) }
            stack.extend(doc.children(n).iter().copied());
        }
    }

    fn with_followers(doc: &Document, n: NodeId, out: &mut Vec<NodeId>) {
        subtree_into(doc, n, out);
        if let Some(p) = doc.parent(n) {
            let kids = doc.children(p);
            let pos = kids.iter().position(|&c| c == n).unwrap();
            for &k in &kids[pos + 1..] { subtree_into(doc, k, out) }
        }
    }

    #[test]
    fn compute_some_after_random_edits_matches_the_full_pass() {
        let classes = ["a", "b", "c", "d", "e", "A", "B", ""];
        let state = InteractionState::default();
        let view = Viewport::default();
        let mut flips_seen = 0;
        for seed in 1..=6u64 {
            let mut doc = tree(seed, seed % 3 == 0);
            let mut e = StyleEngine::new();
            e.add_sheet(&sheet(), "https://x.test/", None);
            let mut log = HasLog::default();
            let mut styles = e.compute_logged(&doc, view, &state, &mut log);
            let mut x = seed * 7919;
            let mut next = move || {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as usize
            };
            for round in 0..250 {
                let els: Vec<NodeId> = doc.walk(Document::ROOT).into_iter().filter(|&n| doc.element(n).is_some()).skip(2).collect();
                let n = els[next() % els.len()];
                let mut dirty = Vec::new();
                let mut near = HashSet::new();
                match next() % 5 {
                    0 | 1 => {
                        doc.set_attr(n, "class", classes[next() % classes.len()]);
                        with_followers(&doc, n, &mut dirty);
                        StyleEngine::has_scope(&doc, n, &mut near);
                    }
                    2 => {
                        if next() % 2 == 0 { doc.set_attr(n, "data-k", "v") } else { doc.remove_attr(n, "data-k") }
                        with_followers(&doc, n, &mut dirty);
                        StyleEngine::has_scope(&doc, n, &mut near);
                    }
                    3 => {
                        let c = doc.create_element(["p", "span", "div"][next() % 3]);
                        doc.set_attr(c, "class", classes[next() % classes.len()]);
                        doc.append(n, c);
                        subtree_into(&doc, n, &mut dirty);
                        StyleEngine::has_scope(&doc, c, &mut near);
                    }
                    _ => {
                        let p = doc.parent(n).unwrap();
                        doc.detach(n);
                        subtree_into(&doc, p, &mut dirty);
                        StyleEngine::has_scope(&doc, p, &mut near);
                        near.extend(doc.children(p).iter().copied());
                    }
                }
                let flips = e.has_flips(&doc, &state, &log, &near).expect("log is current");
                flips_seen += flips.len();
                for a in flips { with_followers(&doc, a, &mut dirty) }
                let out = e.compute_some(&doc, view, &state, &styles, &dirty, &mut log);
                styles.nodes.retain(|k, _| doc.is_connected(*k));
                styles.pseudo.retain(|k, _| doc.is_connected(k.0));
                for (k, st) in out.nodes {
                    for p in [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::Placeholder] { styles.pseudo.remove(&(k, p)); }
                    styles.nodes.insert(k, st);
                }
                styles.pseudo.extend(out.pseudo);
                let full = e.compute(&doc, view, &state);
                assert_eq!(styles.nodes.len(), full.nodes.len(), "seed {seed} round {round}");
                for (k, w) in &full.nodes {
                    assert_eq!(styles.nodes.get(k), Some(w), "seed {seed} round {round} node {k:?}");
                }
                assert_eq!(styles.pseudo.len(), full.pseudo.len(), "seed {seed} round {round} pseudo");
            }
        }
        assert!(flips_seen > 20, "{flips_seen}");
    }

    #[test]
    fn has_log_is_dropped_when_the_rules_change() {
        let doc = tree(3, false);
        let mut e = StyleEngine::new();
        e.add_sheet(&sheet(), "https://x.test/", None);
        let mut log = HasLog::default();
        e.compute_logged(&doc, Viewport::default(), &InteractionState::default(), &mut log);
        assert!(!log.is_empty());
        e.add_sheet("p { color: red }", "https://x.test/", None);
        assert!(e.has_flips(&doc, &InteractionState::default(), &log, &HashSet::new()).is_none());
    }

    #[test]
    fn declared_customs_resolve_like_the_full_map() {
        use crate::property::{CssWide, CustomValue};
        use std::collections::{BTreeMap, HashMap};
        use std::sync::Arc;
        let mut parent = BTreeMap::new();
        for i in 0..200 {
            parent.insert(format!("--p{i}"), format!("{i}px"));
        }
        parent.insert("--color".into(), "red".into());
        let parent = Arc::new(parent);
        let raw = |s: &str| CustomValue::Raw(s.to_string());
        let cases: Vec<Vec<(&str, CustomValue)>> = vec![
            vec![("--a", raw("var(--p3)"))],
            vec![("--a", raw("var(--b) var(--p1)")), ("--b", raw("calc(var(--p2) * 2)"))],
            vec![("--a", raw("var(--b)")), ("--b", raw("var(--a)"))],
            vec![("--a", raw("var(--missing, var(--p9, 1px))")), ("--p4", raw("var(--p4)"))],
            vec![("--p5", CustomValue::Wide(CssWide::Initial)), ("--p6", CustomValue::Wide(CssWide::Inherit))],
            vec![("--color", raw("var(--color)")), ("--x", raw("blue"))],
            vec![("--a", raw("var(  --p7  )")), ("--b", raw("var(--p8,)")), ("--c", raw("\"var(--p1)\""))],
            vec![("--a", raw("var(--b)")), ("--b", raw("var(--c)")), ("--c", raw("var(--p0) var(--p0)"))],
            vec![("--p1", raw("1px")), ("--color", raw("red")), ("--p2", CustomValue::Wide(CssWide::Inherit))],
            vec![("--p1", raw("1px")), ("--p3", CustomValue::Wide(CssWide::Initial))],
        ];
        for case in cases {
            let declared: HashMap<String, CustomValue> = case.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            let full = crate::vars::resolve_custom_map(&parent, &declared);
            let fast = super::resolve_declared_customs(&parent, &declared);
            assert_eq!(full, fast, "{declared:?}");
        }
    }

    #[test]
    fn ancestor_hashes_cover_only_ancestors() {
        let list = crate::select::parse("#x .a > b.c + .d ~ .e").unwrap();
        // #x and .a are ancestors; b.c and .d are siblings of the subject.
        assert_eq!(list.items[0].anc.len(), 2);
        assert!(crate::select::parse(".a + .b").unwrap().items[0].anc.is_empty());
    }
}
