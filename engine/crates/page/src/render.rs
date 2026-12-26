//! Style and layout, kept up to date lazily: recomputed only when the document version,
//! viewport, focus, hover, images, fonts, sheets or form values changed.
use crate::urls;
use anvil_css::{HasLog, InteractionState, StyleEngine};
use anvil_dom::{Document, StyleChange};
use anvil_image::Bitmap;
use anvil_layout::{LayoutInput, LayoutTree};
use anvil_text::Fonts;
use anvil_types::*;
use anvil_webapi::{Geometry, Host};
use std::cell::RefCell;
use std::collections::{hash_map::DefaultHasher, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// A partial restyle costs about what a full pass costs per element it touches, plus the
/// ancestors it walks through; past this share of the page a full pass is no slower.
const INCR_STYLE_SHARE: usize = 3;
const MIN_INCR_STYLE_NODES: usize = 64;

#[derive(Default)]
struct SheetInfo {
    /// Every lowercase attribute name appearing in `[attr...]` or `attr(...)` across author sheets.
    referenced_attrs: HashSet<String>,
    /// Lowercase identifiers (tags, classes, ids, attrs) inside any `:has(...)` selector.
    has_tokens: HashSet<String>,
    has_any_elem: bool,
    /// Lowercase identifiers appearing in selectors targeting `::before`/`::after` that declare `content:`.
    pseudo_tokens: HashSet<String>,
    pseudo_any_elem: bool,
    /// Custom property names (`--foo`) referenced via `var(--foo)` inside any `::before`/`::after` rule body.
    pseudo_used_vars: HashSet<String>,
    /// Custom property names (`--foo`) referenced via `var(--foo)` anywhere in author sheets.
    all_used_vars: HashSet<String>,
    /// CSS property names explicitly assigned `inherit` anywhere in author sheets.
    explicit_inherit_props: HashSet<String>,
    /// Lowercase identifiers appearing before a `+` or `~` combinator.
    sibling_tokens: HashSet<String>,
    has_structural_pseudo: bool,
}

fn is_css_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

fn collect_idents(s: &str, out: &mut HashSet<String>) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if is_css_ident_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_css_ident_byte(bytes[i]) { i += 1; }
            if let Ok(tok) = std::str::from_utf8(&bytes[start..i]) {
                out.insert(tok.to_ascii_lowercase());
            }
        } else {
            i += 1;
        }
    }
}

fn collect_var_refs(s: &str, out: &mut HashSet<String>) {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i + 6 <= len {
        if (bytes[i] == b'v' || bytes[i] == b'V')
            && bytes[i..i + 4].eq_ignore_ascii_case(b"var(")
        {
            let mut j = i + 4;
            while j < len && bytes[j].is_ascii_whitespace() { j += 1; }
            if j + 2 <= len && bytes[j] == b'-' && bytes[j + 1] == b'-' {
                let start = j;
                while j < len && is_css_ident_byte(bytes[j]) { j += 1; }
                if let Ok(name) = std::str::from_utf8(&bytes[start..j]) {
                    out.insert(name.to_string());
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
}

fn scan_decl_block(body: &str, is_pseudo: bool, info: &mut SheetInfo) -> bool {
    collect_var_refs(body, &mut info.all_used_vars);
    if is_pseudo {
        collect_var_refs(body, &mut info.pseudo_used_vars);
    }
    let mut has_content = false;
    for decl in body.split(';') {
        let Some((raw_prop, raw_val)) = decl.split_once(':') else { continue };
        let prop = raw_prop.trim();
        if prop.is_empty() || prop.starts_with("--") { continue; }
        let prop_lc = prop.to_ascii_lowercase();
        if is_pseudo && prop_lc == "content" {
            has_content = true;
        }
        let val = raw_val.trim();
        let val_no_imp = val.split('!').next().unwrap_or(val).trim();
        if val_no_imp.eq_ignore_ascii_case("inherit") {
            info.explicit_inherit_props.insert(prop_lc);
        }
    }
    has_content
}

fn parse_inline_decls(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for part in raw.split(';') {
        let Some((k, v)) = part.split_once(':') else { continue };
        let k = k.trim();
        if k.is_empty() { continue; }
        let key = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
        map.insert(key, v.trim().to_string());
    }
    map
}

fn is_inherited_css_prop(prop: &str) -> bool {
    matches!(
        prop,
        "all" | "color" | "cursor" | "direction" | "empty-cells" | "font" | "font-family"
            | "font-feature-settings" | "font-kerning" | "font-optical-sizing" | "font-size"
            | "font-stretch" | "font-style" | "font-variant" | "font-variation-settings"
            | "font-weight" | "hyphens" | "letter-spacing" | "line-break" | "line-height"
            | "list-style" | "list-style-image" | "list-style-position" | "list-style-type"
            | "orphans" | "overflow-wrap" | "pointer-events" | "quotes" | "tab-size"
            | "text-align" | "text-align-last" | "text-indent" | "text-justify"
            | "text-orientation" | "text-rendering" | "text-shadow" | "text-transform"
            | "text-underline-offset" | "user-select" | "visibility" | "white-space"
            | "widows" | "word-break" | "word-spacing" | "word-wrap" | "writing-mode"
            | "border-collapse" | "border-spacing" | "caption-side" | "fill" | "fill-opacity"
            | "fill-rule" | "stroke" | "stroke-dasharray" | "stroke-dashoffset"
            | "stroke-linecap" | "stroke-linejoin" | "stroke-miterlimit" | "stroke-opacity"
            | "stroke-width" | "clip-rule"
            // ua.css sets `vertical-align: inherit` on tr/td/th.
            | "vertical-align"
    )
}

impl SheetInfo {
    fn scan(&mut self, css: &str) {
        let bytes = css.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let mut sel_start = 0usize;
        // Stack of (is_at_rule, is_pseudo_selector, sel_start_pos, sel_end_pos, body_start_pos)
        let mut stack: Vec<(bool, bool, usize, usize, usize)> = Vec::new();
        while i < len {
            let b = bytes[i];
            // Skip comments
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') { i += 1; }
                i = (i + 2).min(len);
                continue;
            }
            // Skip strings
            if b == b'"' || b == b'\'' {
                let q = b;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' { i += 2; continue; }
                    if bytes[i] == q { i += 1; break; }
                    i += 1;
                }
                continue;
            }
            // attr(foo) inside declarations
            if (b == b'a' || b == b'A')
                && i + 5 <= len
                && bytes[i..i + 5].eq_ignore_ascii_case(b"attr(")
            {
                let mut j = i + 5;
                while j < len && bytes[j].is_ascii_whitespace() { j += 1; }
                let s = j;
                while j < len && is_css_ident_byte(bytes[j]) { j += 1; }
                if j > s {
                    if let Ok(name) = std::str::from_utf8(&bytes[s..j]) {
                        self.referenced_attrs.insert(name.to_ascii_lowercase());
                    }
                }
                i = j;
                continue;
            }
            // [attr...] attribute selectors
            if b == b'[' {
                let mut j = i + 1;
                while j < len && bytes[j].is_ascii_whitespace() { j += 1; }
                let mut s = j;
                while j < len && (is_css_ident_byte(bytes[j]) || bytes[j] == b'*') { j += 1; }
                if j < len && bytes[j] == b'|' && (j + 1 >= len || bytes[j + 1] != b'=') {
                    j += 1;
                    s = j;
                    while j < len && is_css_ident_byte(bytes[j]) { j += 1; }
                }
                if j > s {
                    if let Ok(name) = std::str::from_utf8(&bytes[s..j]) {
                        self.referenced_attrs.insert(name.to_ascii_lowercase());
                    }
                }
                i += 1;
                continue;
            }
            // :has(...)
            if b == b':' && i + 5 <= len && bytes[i..i + 5].eq_ignore_ascii_case(b":has(") {
                let start = i + 5;
                let mut j = start;
                let mut pdepth = 1usize;
                while j < len && pdepth > 0 {
                    match bytes[j] {
                        b'(' => pdepth += 1,
                        b')' => pdepth -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                if let Ok(inner) = std::str::from_utf8(&bytes[start..j.saturating_sub(1)]) {
                    collect_idents(inner, &mut self.has_tokens);
                    let inner_lc = inner.to_ascii_lowercase();
                    if inner_lc.contains(":checked") {
                        self.has_tokens.insert("checked".into());
                        self.has_tokens.insert("selected".into());
                    }
                    if inner_lc.contains(":disabled") || inner_lc.contains(":enabled") {
                        self.has_tokens.insert("disabled".into());
                    }
                    if inner_lc.contains(":required") || inner_lc.contains(":optional") {
                        self.has_tokens.insert("required".into());
                    }
                    if inner_lc.contains(":read-only") || inner_lc.contains(":read-write") {
                        self.has_tokens.insert("readonly".into());
                        self.has_tokens.insert("contenteditable".into());
                    }
                    if inner_lc.contains(":placeholder-shown") {
                        self.has_tokens.insert("placeholder".into());
                        self.has_tokens.insert("value".into());
                    }
                    if inner_lc.contains(":link") || inner_lc.contains(":any-link") {
                        self.has_tokens.insert("href".into());
                    }
                    if inner_lc.contains(":lang(") {
                        self.has_tokens.insert("lang".into());
                        self.has_tokens.insert("xml:lang".into());
                    }
                    if inner_lc.contains(":dir(") {
                        self.has_tokens.insert("dir".into());
                    }
                    if inner.contains('*')
                        || inner_lc.contains(":empty")
                        || inner_lc.contains(":nth-")
                        || inner_lc.contains(":first-")
                        || inner_lc.contains(":last-")
                        || inner_lc.contains(":only-")
                    {
                        self.has_any_elem = true;
                    }
                }
                i += 5;
                continue;
            }
            if b == b'{' {
                let sel_trim = std::str::from_utf8(&bytes[sel_start..i]).unwrap_or("").trim();
                let is_at = sel_trim.starts_with('@');
                let mut is_pseudo = false;
                if !is_at {
                    let lower = sel_trim.to_ascii_lowercase();
                    is_pseudo = lower.contains(":before") || lower.contains(":after");
                    if lower.contains('+') || lower.contains('~') {
                        collect_idents(&lower, &mut self.sibling_tokens);
                    }
                    if lower.contains(":nth-")
                        || lower.contains(":first-")
                        || lower.contains(":last-")
                        || lower.contains(":only-")
                        || lower.contains(":empty")
                    {
                        self.has_structural_pseudo = true;
                    }
                }
                stack.push((is_at, is_pseudo, sel_start, i, i + 1));
                sel_start = i + 1;
            } else if b == b'}' {
                if let Some((is_at, is_pseudo, ss, se, bs)) = stack.pop() {
                    if !is_at {
                        if let Ok(body) = std::str::from_utf8(&bytes[bs..i]) {
                            let has_content = scan_decl_block(body, is_pseudo, self);
                            if is_pseudo && has_content {
                                if let Ok(sel) = std::str::from_utf8(&bytes[ss..se]) {
                                    let lower = sel.to_ascii_lowercase();
                                    collect_idents(&lower, &mut self.pseudo_tokens);
                                    if lower.contains('*') {
                                        self.pseudo_any_elem = true;
                                    }
                                }
                            }
                        }
                    }
                }
                sel_start = i + 1;
            } else if b == b';' {
                // Only advance sel_start when inside an at-rule or at top-level (not inside a style decl block).
                if stack.last().is_none_or(|(is_at, _, _, _, _)| *is_at) {
                    sel_start = i + 1;
                }
            }
            i += 1;
        }
    }
}

fn node_matches_token_set(doc: &Document, node: NodeId, set: &HashSet<String>) -> bool {
    if set.is_empty() { return false; }
    let Some(el) = doc.element(node) else { return false; };
    if set.contains(el.tag.as_str()) { return true; }
    for (k, v) in &el.attrs {
        let kl = k.to_ascii_lowercase();
        if set.contains(&kl) { return true; }
        if kl == "class" {
            for tok in v.split_ascii_whitespace() {
                if set.contains(&tok.to_ascii_lowercase()) { return true; }
            }
        } else if kl == "id" && !v.is_empty() && set.contains(&v.to_ascii_lowercase()) {
            return true;
        }
    }
    false
}

fn subtree_matches_token_set(doc: &Document, root: NodeId, set: &HashSet<String>) -> bool {
    if set.is_empty() { return false; }
    let mut stack = vec![root];
    let mut visited = 0usize;
    while let Some(n) = stack.pop() {
        visited += 1;
        if visited > 128 { return true; }
        if node_matches_token_set(doc, n, set) { return true; }
        stack.extend(doc.children(n).iter().copied());
    }
    false
}

fn subtree_uses_inline_var(doc: &Document, root: NodeId, vars: &[String]) -> bool {
    if vars.is_empty() { return false; }
    let mut stack: Vec<NodeId> = doc.children(root).to_vec();
    let mut visited = 0usize;
    while let Some(n) = stack.pop() {
        visited += 1;
        if visited > 128 { return true; }
        if let Some(st) = doc.attr(n, "style") {
            if st.contains("var(") && vars.iter().any(|v| st.contains(v.as_str())) {
                return true;
            }
        }
        stack.extend(doc.children(n).iter().copied());
    }
    false
}

fn is_builtin_style_attr(attr: &str) -> bool {
    matches!(
        attr,
        "id" | "class" | "style" | "hidden" | "dir" | "lang" | "xml:lang" | "title" | "href"
            | "align" | "valign" | "type" | "open" | "disabled" | "checked" | "selected"
            | "readonly" | "required" | "placeholder" | "value" | "contenteditable" | "width"
            | "height" | "bgcolor" | "text" | "color" | "face" | "size" | "border"
            | "cellpadding" | "cellspacing" | "hspace" | "vspace" | "marginwidth"
            | "marginheight" | "leftmargin" | "rightmargin" | "topmargin" | "bottommargin"
            | "background" | "nowrap" | "slot"
    )
}

/// Attributes `anvil-layout` reads from the document itself, beside the styles.
fn layout_reads_attr(attr: &str) -> bool {
    matches!(
        attr,
        "width" | "height" | "size" | "cols" | "rows" | "span" | "colspan" | "rowspan" | "start" | "reversed"
            | "type" | "value" | "open" | "hidden" | "dir" | "align" | "alt" | "src" | "srcset" | "viewbox"
            | "multiple" | "placeholder" | "label" | "selected" | "checked"
    )
}
fn is_builtin_layout_attr(attr: &str) -> bool {
    is_builtin_style_attr(attr)
        || matches!(
            attr,
            "viewbox" | "reversed" | "start" | "span" | "colspan" | "rowspan" | "cols" | "rows"
                | "multiple" | "alt" | "src"
        )
}

fn tokens_hit(set: &HashSet<String>, attr: &str, old_val: Option<&str>, new_val: Option<&str>) -> bool {
    if set.is_empty() { return false; }
    if attr == "class" {
        if set.contains("class") { return true; }
        let old_set: HashSet<String> = old_val
            .unwrap_or("")
            .split_ascii_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        let new_set: HashSet<String> = new_val
            .unwrap_or("")
            .split_ascii_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        // Only check classes actually added or removed; unchanged classes cannot change matches.
        for tok in old_set.symmetric_difference(&new_set) {
            if set.contains(tok) { return true; }
        }
        return false;
    }
    if set.contains(attr) { return true; }
    if attr == "id" {
        for v in old_val.into_iter().chain(new_val) {
            if !v.is_empty() && set.contains(&v.to_ascii_lowercase()) { return true; }
        }
    }
    false
}

#[inline]
fn profile_level() -> u8 {
    static LVL: OnceLock<u8> = OnceLock::new();
    *LVL.get_or_init(|| match std::env::var("ANVIL_PROFILE").ok().as_deref() {
        Some("2") | Some("verbose") => 2,
        Some(v) if !v.is_empty() && v != "0" => 1,
        _ => 0,
    })
}

#[inline]
fn profile_on() -> bool { profile_level() > 0 }

/// Something style work found that the page must fetch.
#[derive(Debug, Clone, PartialEq)]
pub enum Want { Import(String), Font { url: String, family: String, weight: u16, italic: bool }, Background(String) }

const MAX_IMPORT_DEPTH: usize = 8;

#[derive(Clone, PartialEq)]
struct StyleKey { doc: u64, view: (u32, u32, u32), focus: Option<NodeId>, hovered: Option<NodeId>, active: Option<NodeId>, sheets: u64 }

#[derive(Clone, PartialEq)]
struct Key { style: StyleKey, doc_layout: u64, images: u64, fonts: u64, forms: u64 }

pub struct Render {
    pub engine: StyleEngine, pub fonts: Arc<Fonts>,
    pub styles: StyleMap, pub layout: LayoutTree,
    bounds_cache: HashMap<NodeId, Rect>,
    first_box: HashMap<NodeId, usize>,
    edited_sheets: HashMap<NodeId, (u64, String)>,
    sticky_origin: Option<LayoutTree>, sticky_scroll: Point,
    /// Fetched sheet text by requested URL: (text, final URL used as base).
    pub sheet_bodies: HashMap<String, (String, String)>, bodies_version: u64,
    imports_of: HashMap<u64, Vec<String>>, sheets_sig: u64, sheets_version: u64, sheets_doc_version: Option<(u64, u64)>, quick_sig: Option<u64>, singles: (Option<StyleKey>, HashMap<NodeId, Arc<ComputedStyle>>),
    sheet_info: SheetInfo,
    /// `:has()` answers behind `styles`, so a DOM change can find which flipped.
    has_log: HasLog,
    /// Styles changed since the last layout without one following (`read_styles`).
    styles_unlaid: bool,
    pub images: HashMap<String, Arc<Bitmap>>, pub node_images: HashMap<NodeId, String>, pub image_sizes: HashMap<NodeId, Size>, pub images_version: u64,
    pub fonts_version: u64, pub hovered: Option<NodeId>, pub active: Option<NodeId>,
    style_key: Option<StyleKey>,
    key: Option<Key>, pub computes: u64, pub sheet_builds: u64,
    /// Set after each layout; the page then dispatches `layout()` for observers.
    pub laid_out: bool,
    pub wants: Vec<Want>, wanted: HashSet<String>,
    /// Counts style rule edits made through the CSSOM, which leave the document as it was.
    pub(crate) style_edits: u64,
    /// Repeating timers by id: how many times in a row each fired without changing anything.
    pub(crate) idle_timers: HashMap<u32, u8>,
    prof_style_ns: u64, prof_layout_ns: u64, prof_sheets_ns: u64, prof_single_calls: u64, prof_single_ns: u64, prof_incr_computes: u64, prof_skip_style: u64, prof_incr_nodes: u64,
}

thread_local! {
    /// (checks run, differences found) by the ANVIL_CHECK_* checkers on this thread.
    pub(crate) static CHECKS: RefCell<(u64, u64)> = const { RefCell::new((0, 0)) };
}

/// The checkers that redo work in full after each shortcut and compare: slow, for testing only.
pub(crate) fn check_on(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Every element and pseudo-element whose style differs between two maps.
pub(crate) fn style_differences(have: &StyleMap, want: &StyleMap) -> Vec<String> {
    let mut out = Vec::new();
    for (n, w) in &want.nodes {
        match have.nodes.get(n) {
            None => out.push(format!("node {} missing", n.0)),
            Some(h) if **h != **w => out.push(format!("node {} differs{}", n.0, first_field_diff(h, w))),
            _ => {}
        }
    }
    for n in have.nodes.keys() {
        if !want.nodes.contains_key(n) { out.push(format!("node {} extra", n.0)) }
    }
    for (k, w) in &want.pseudo {
        match have.pseudo.get(k) {
            None => out.push(format!("pseudo {}:{:?} missing", k.0 .0, k.1)),
            Some(h) if **h != **w => out.push(format!("pseudo {}:{:?} differs", k.0 .0, k.1)),
            _ => {}
        }
    }
    for k in have.pseudo.keys() {
        if !want.pseudo.contains_key(k) { out.push(format!("pseudo {}:{:?} extra", k.0 .0, k.1)) }
    }
    out.sort();
    out
}

/// True when `new` differs from `old` only in what layout never reads (see `anvil-layout`):
/// painting, stacking, transforms that stay on or off, visibility other than `collapse`, and
/// custom properties other than the two multi-column hints.
pub(crate) fn layout_neutral(old: &ComputedStyle, new: &ComputedStyle) -> bool {
    if old.transform.is_some() != new.transform.is_some() { return false }
    if (old.visibility == Visibility::Collapse) != (new.visibility == Visibility::Collapse) { return false }
    for k in ["--column-count", "--column-width"] {
        if old.custom.get(k) != new.custom.get(k) { return false }
    }
    let mut a = old.clone();
    a.visibility = new.visibility; a.opacity = new.opacity; a.z_index = new.z_index;
    a.radius = new.radius.clone(); a.color = new.color; a.background_color = new.background_color; a.background = new.background.clone();
    a.background_clip = new.background_clip.clone(); a.background_origin = new.background_origin.clone(); a.background_attachment = new.background_attachment.clone();
    a.shadows = new.shadows.clone(); a.text_shadows = new.text_shadows.clone(); a.outline = new.outline.clone(); a.clip_path = new.clip_path.clone();
    a.filter = new.filter.clone(); a.mix_blend_mode = new.mix_blend_mode; a.isolate = new.isolate; a.will_change_stacks = new.will_change_stacks; a.contain_stacks = new.contain_stacks;
    a.underline = new.underline; a.line_through = new.line_through; a.overline = new.overline; a.text_decoration_color = new.text_decoration_color;
    a.text_decoration_style = new.text_decoration_style; a.text_underline_offset = new.text_underline_offset; a.text_decoration_thickness = new.text_decoration_thickness;
    a.text_fill_color = new.text_fill_color; a.color_scheme_dark = new.color_scheme_dark; a.object_fit = new.object_fit; a.object_position = new.object_position;
    a.transform = new.transform; a.transform_origin = new.transform_origin; a.pointer_events_none = new.pointer_events_none; a.cursor = new.cursor.clone();
    a.custom = new.custom.clone();
    a == *new
}

fn first_field_diff(a: &ComputedStyle, b: &ComputedStyle) -> String {
    let (x, y) = (format!("{a:?}"), format!("{b:?}"));
    let i = x.bytes().zip(y.bytes()).take_while(|(p, q)| p == q).count();
    let start = x[..i].rfind(", ").map_or(0, |p| p + 2);
    format!(" at `{}`", x.get(start..(i + 40).min(x.len())).unwrap_or(""))
}

fn hash_of<T: Hash>(t: &T) -> u64 { let mut h = DefaultHasher::new(); t.hash(&mut h); h.finish() }

impl Render {
    pub fn new(fonts: Arc<Fonts>) -> Self {
        Self {
            edited_sheets: HashMap::new(),
            sticky_origin: None, sticky_scroll: Point::default(),
            engine: StyleEngine::new(), fonts, styles: StyleMap::default(), layout: LayoutTree::default(),
            bounds_cache: HashMap::new(), first_box: HashMap::new(),
            sheet_bodies: HashMap::new(), bodies_version: 0, imports_of: HashMap::new(), sheets_sig: 0, sheets_version: 0, sheets_doc_version: None, quick_sig: None, singles: (None, HashMap::new()),
            sheet_info: SheetInfo::default(), has_log: HasLog::default(), styles_unlaid: false,
            images: HashMap::new(), node_images: HashMap::new(), image_sizes: HashMap::new(), images_version: 0, fonts_version: 0,
            hovered: None, active: None, style_key: None, key: None, computes: 0, sheet_builds: 0, laid_out: false, wants: vec![], wanted: HashSet::new(),
            style_edits: 0, idle_timers: HashMap::new(),
            prof_style_ns: 0, prof_layout_ns: 0, prof_sheets_ns: 0, prof_single_calls: 0, prof_single_ns: 0, prof_incr_computes: 0, prof_skip_style: 0, prof_incr_nodes: 0,
        }
    }
    pub fn add_sheet_body(&mut self, url: &str, text: String, final_url: String) {
        self.sheet_bodies.insert(url.into(), (text, final_url));
        self.bodies_version += 1;
    }
    fn want(&mut self, w: Want) {
        let k = match &w { Want::Import(u) | Want::Background(u) => u.clone(), Want::Font { url, family, weight, italic } => format!("{url} {family} {weight} {italic}") };
        if self.wanted.insert(k) { self.wants.push(w) }
    }

    /// Author sheets in document order: `<style>` text and loaded `<link rel=stylesheet>`.
    fn collect_sheets(edits: &mut HashMap<NodeId, (u64, String)>, doc: &Document, base: &str, bodies: &HashMap<String, (String, String)>) -> Vec<(String, String, Option<String>)> {
        let mut out = vec![];
        for n in doc.walk(Document::ROOT) {
            match doc.tag(n) {
                "style" => {
                    if doc.attr(n, "type").is_some_and(|t| !t.trim().is_empty() && !t.trim().eq_ignore_ascii_case("text/css")) { continue }
                    let mut text = doc.text_content(n);
                    if let Some((original, css)) = edits.get(&n) {
                        if *original == hash_of(&text) { text.clone_from(css); } else { edits.remove(&n); }
                    }
                    out.push((text, base.to_string(), doc.attr(n, "media").map(String::from)));
                }
                "link" if is_stylesheet_link(doc, n) => {
                    let Some(url) = doc.attr(n, "href").and_then(|h| urls::resolve(base, h)) else { continue };
                    if let Some((text, final_url)) = bodies.get(&url) { out.push((text.clone(), final_url.clone(), doc.attr(n, "media").map(String::from))) }
                }
                _ => {}
            }
        }
        out
    }
    fn add_with_imports(&mut self, text: &str, base: &str, media: Option<&str>, depth: usize, seen: &mut HashSet<String>, fresh: &mut bool) {
        let key = hash_of(&(text, base));
        if let Some(imports) = self.imports_of.get(&key).cloned() {
            for u in imports {
                if depth >= MAX_IMPORT_DEPTH || !seen.insert(u.clone()) { continue }
                if let Some((t, b)) = self.sheet_bodies.get(&u).cloned() { self.add_with_imports(&t, &b, media, depth + 1, seen, fresh) }
            }
            self.sheet_info.scan(text);
            self.engine.add_sheet(text, base, media);
        } else {
            self.sheet_info.scan(text);
            let imports = self.engine.add_sheet(text, base, media);
            for u in &imports {
                if self.sheet_bodies.contains_key(u) { *fresh = true } else if depth < MAX_IMPORT_DEPTH { self.want(Want::Import(u.clone())) }
            }
            self.imports_of.insert(key, imports);
        }
    }
    /// Rebuilds the engine when the set of sheets changed. Imported sheets go before the sheet that imports them.
    fn refresh_sheets(&mut self, doc: &Document, doc_url: &str) {
        let base = urls::base_url(doc, doc_url);
        let list = Self::collect_sheets(&mut self.edited_sheets, doc, &base, &self.sheet_bodies);
        for _ in 0..3 {
            let sig = hash_of(&(&list, self.bodies_version, self.imports_of.len()));
            if sig == self.sheets_sig && self.sheets_version > 0 { break }
            self.engine.clear();
            // The engine resolves `url()` in style attributes against the base of the first
            // sheet it is given: make that the document's, not a CDN's or nothing.
            self.engine.add_sheet("", &base, None);
            self.sheet_info = SheetInfo::default();
            let (mut seen, mut fresh) = (HashSet::new(), false);
            for (text, b, media) in &list { self.add_with_imports(text, b, media.as_deref(), 0, &mut seen, &mut fresh) }
            self.sheets_sig = hash_of(&(&list, self.bodies_version, self.imports_of.len()));
            self.sheets_version += 1;
            self.sheet_builds += 1;
            if !fresh { break }
            self.sheets_sig = 0;
        }
        for (family, url, weight, italic) in self.engine.font_faces() { self.want(Want::Font { url, family, weight, italic }) }
    }

    /// Rebuilds the sheets if a `<style>` or stylesheet link changed. Most changes to a page touch neither.
    pub(crate) fn ensure_sheets(&mut self, doc: &Document, host: &Host) {
        let seen = Some((doc.sheet_version(), self.bodies_version));
        if self.sheets_doc_version == seen { return }
        let t0 = profile_on().then(Instant::now);
        let mut h = DefaultHasher::new();
        self.bodies_version.hash(&mut h);
        for n in doc.walk(Document::ROOT) {
            match doc.tag(n) {
                "style" => {
                    ("style", doc.attr(n, "type"), doc.attr(n, "media")).hash(&mut h);
                    for c in doc.children(n) { if let anvil_dom::NodeData::Text(t) = &doc.node(*c).data { t.hash(&mut h) } }
                }
                "link" if is_stylesheet_link(doc, n) => ("link", doc.attr(n, "rel"), doc.attr(n, "href"), doc.attr(n, "media")).hash(&mut h),
                "base" => ("base", doc.attr(n, "href")).hash(&mut h),
                _ => {}
            }
        }
        let sig = Some(h.finish());
        if self.quick_sig != sig || self.sheets_sig == 0 {
            let url = host.url.borrow().clone();
            self.refresh_sheets(doc, &url);
            self.quick_sig = sig;
        }
        self.sheets_doc_version = seen;
        if let Some(t0) = t0 { self.prof_sheets_ns += t0.elapsed().as_nanos() as u64; }
    }
    fn style_key_now(&self, doc: &Document, host: &Host) -> StyleKey {
        let v = host.view.get();
        StyleKey {
            doc: doc.style_version(),
            view: (v.width.to_bits(), v.height.to_bits(), v.scale.to_bits()),
            focus: host.focused.get(),
            hovered: self.hovered,
            active: self.active,
            sheets: self.sheets_version,
        }
    }
    fn key(&self, doc: &Document, host: &Host) -> Result<Key> {
        let forms = host.form_values.try_borrow().map_err(|_| Error::new(ErrorKind::Other, "form values are being changed"))?;
        let forms_hash = if forms.is_empty() {
            0
        } else {
            let mut fv: Vec<_> = forms.iter().collect();
            fv.sort_by_key(|(k, _)| **k);
            hash_of(&fv)
        };
        Ok(Key {
            style: self.style_key_now(doc, host),
            doc_layout: doc.render_version(),
            images: self.images_version,
            fonts: self.fonts_version,
            forms: forms_hash,
        })
    }
    /// One element's style. Scripts ask right after each change they make, so the whole page isn't restyled for it.
    fn style_of(&mut self, host: &Host, n: NodeId) -> Option<Arc<ComputedStyle>> {
        let doc = host.doc.try_borrow().ok()?;
        if !doc.is_connected(n) { return None }
        self.ensure_sheets(&doc, host);
        let skey = self.style_key_now(&doc, host);
        if self.style_key.as_ref() == Some(&skey) { return self.styles.nodes.get(&n).cloned() }
        if self.singles.0.as_ref() != Some(&skey) { self.singles = (Some(skey), HashMap::new()) }
        if let Some(s) = self.singles.1.get(&n) { return Some(s.clone()) }
        let state = InteractionState { hovered: self.hovered, focused: host.focused.get(), active: self.active };
        let t0 = profile_on().then(Instant::now);
        let s = self.engine.compute_one(&doc, host.view.get(), &state, n)?;
        if let Some(t0) = t0 {
            self.prof_single_calls += 1;
            self.prof_single_ns += t0.elapsed().as_nanos() as u64;
        }
        self.singles.1.insert(n, s.clone());
        Some(s)
    }

    fn rebuild_box_index(&mut self) {
        self.bounds_cache.clear();
        self.first_box.clear();
        let mut union: HashMap<NodeId, (f32, f32, f32, f32)> = HashMap::with_capacity(self.layout.boxes.len());
        for (i, b) in self.layout.boxes.iter().enumerate() {
            let (Some(node), None) = (b.node, b.pseudo) else { continue };
            self.first_box.entry(node).or_insert(i);
            let r = b.rect;
            union
                .entry(node)
                .and_modify(|u| {
                    u.0 = u.0.min(r.x);
                    u.1 = u.1.min(r.y);
                    u.2 = u.2.max(r.x + r.w);
                    u.3 = u.3.max(r.y + r.h);
                })
                .or_insert((r.x, r.y, r.x + r.w, r.y + r.h));
        }
        self.bounds_cache.reserve(union.len());
        for (n, (a, b, c, d)) in union {
            self.bounds_cache.insert(n, Rect::new(a, b, c - a, d - b));
        }
    }

    /// Determines whether the DOM style changes since `prev_style_doc` can be handled
    /// incrementally (`Ok((dirty_nodes, any_layout_change))`) or require a full `StyleEngine::compute` (`Err(reason)`).
    fn plan_incremental_style(
        &self,
        doc: &Document,
        prev_style_doc: u64,
        state: &InteractionState,
    ) -> std::result::Result<(Vec<NodeId>, bool, bool), &'static str> {
        let Some(changes) = doc.style_changes_since(prev_style_doc) else {
            return Err("log-overflow");
        };
        let mut dirty: Vec<NodeId> = Vec::new();
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut any_layout = false;
        // Some change may move boxes whatever the styles: an insert, a removal, or an attribute
        // layout reads itself.
        let mut beyond_style = false;
        // Elements whose `:has()` answers could see one of the changes.
        let mut has_near: HashSet<NodeId> = HashSet::new();
        let max_nodes = (self.styles.nodes.len() / INCR_STYLE_SHARE).max(MIN_INCR_STYLE_NODES);

        let push_subtree = |doc: &Document,
                            root: NodeId,
                            seen: &mut HashSet<NodeId>,
                            dirty: &mut Vec<NodeId>|
         -> bool {
            let mut stack = vec![root];
            while let Some(n) = stack.pop() {
                if doc.element(n).is_some() {
                    if seen.insert(n) {
                        dirty.push(n);
                        if dirty.len() > max_nodes {
                            return false;
                        }
                    }
                }
                stack.extend(doc.children(n).iter().copied());
            }
            true
        };

        for (_, ch) in changes {
            match ch {
                StyleChange::Full => return Err("full-flag"),
                StyleChange::Attr { node, attr, old_val, new_val } => {
                    if !doc.is_connected(*node) { continue; }
                    let attr_s = attr.as_str();
                    let style_relevant = is_builtin_style_attr(attr_s)
                        || self.sheet_info.referenced_attrs.contains(attr_s);
                    let layout_relevant = style_relevant || is_builtin_layout_attr(attr_s);
                    if !layout_relevant { continue; }
                    any_layout = true;
                    if !style_relevant || layout_reads_attr(attr_s) { beyond_style = true; }
                    if !style_relevant { continue; }

                    if doc.tag(*node) == "html" {
                        return Err("html-attr");
                    }
                    if attr_s == "style" {
                        if self.sheet_info.referenced_attrs.contains("style") {
                            return Err("style-attr-selector");
                        }
                        let old_map = parse_inline_decls(old_val.as_deref().unwrap_or(""));
                        let new_map = parse_inline_decls(new_val.as_deref().unwrap_or(""));
                        let mut changed_vars: Vec<String> = Vec::new();
                        let mut affects_descendants = false;
                        for (k, v) in &new_map {
                            if old_map.get(k) != Some(v) {
                                if k.starts_with("--") {
                                    changed_vars.push(k.clone());
                                } else if is_inherited_css_prop(k)
                                    || self.sheet_info.explicit_inherit_props.contains(k)
                                {
                                    affects_descendants = true;
                                }
                            }
                        }
                        for k in old_map.keys() {
                            if !new_map.contains_key(k) {
                                if k.starts_with("--") {
                                    changed_vars.push(k.clone());
                                } else if is_inherited_css_prop(k)
                                    || self.sheet_info.explicit_inherit_props.contains(k)
                                {
                                    affects_descendants = true;
                                }
                            }
                        }
                        let var_used_in_sheet = changed_vars.iter().any(|v| self.sheet_info.all_used_vars.contains(v));
                        if var_used_in_sheet || subtree_uses_inline_var(doc, *node, &changed_vars) {
                            affects_descendants = true;
                        }
                        if !affects_descendants {
                            // Only non-inherited properties (or unreferenced custom properties) changed:
                            // only `*node` itself can change ComputedStyle.
                            if doc.element(*node).is_some() && seen.insert(*node) {
                                dirty.push(*node);
                                if dirty.len() > max_nodes {
                                    return Err("style-nodes-too-many");
                                }
                            }
                        } else if !push_subtree(doc, *node, &mut seen, &mut dirty) {
                            return Err("style-subtree-too-big");
                        }
                        continue;
                    }

                    // Check whether `:has(...)` could affect ancestors (structural `has_any_elem` like
                    // `:has(> *)` or `:has(:empty)` only responds to tree inserts/removals, not attrs).
                    if tokens_hit(&self.sheet_info.has_tokens, attr_s, old_val.as_deref(), new_val.as_deref()) {
                        StyleEngine::has_scope(doc, *node, &mut has_near);
                    }
                    // Pseudo-elements of every restyled element are worked out again.
                    if !push_subtree(doc, *node, &mut seen, &mut dirty) {
                        return Err("attr-subtree-too-big");
                    }
                    // Following siblings could change if a `+` / `~` selector mentions this attr/class/id.
                    if tokens_hit(&self.sheet_info.sibling_tokens, attr_s, old_val.as_deref(), new_val.as_deref()) {
                        if let Some(p) = doc.parent(*node) {
                            let kids = doc.children(p);
                            if let Some(pos) = kids.iter().position(|&c| c == *node) {
                                for &sib in &kids[pos + 1..] {
                                    if !push_subtree(doc, sib, &mut seen, &mut dirty) {
                                        return Err("sibling-subtree-too-big");
                                    }
                                }
                            }
                        }
                    }
                }
                StyleChange::Insert { parent, child, at_end } => {
                    if !doc.is_connected(*parent) { continue; }
                    // Fast path: non-rendered metadata tags (<script>, <meta>, <link>, <title>, <base>)
                    // inside <head> (display:none) when no `:has()` mentions them.
                    let ctag = doc.tag(*child);
                    if doc.tag(*parent) == "head"
                        && matches!(ctag, "script" | "meta" | "link" | "title" | "base" | "noscript")
                        && !self.sheet_info.has_any_elem
                        && !self.sheet_info.has_tokens.contains(ctag)
                        && !self.sheet_info.has_tokens.contains("head")
                    {
                        if !push_subtree(doc, *child, &mut seen, &mut dirty) {
                            return Err("head-insert-big");
                        }
                        continue;
                    }
                    any_layout = true;
                    beyond_style = true;
                    // Inserting a Text node into a non-empty parent changes layout only, never CSS styles.
                    if matches!(doc.node(*child).data, anvil_dom::NodeData::Text(_)) {
                        let non_comment_kids = doc
                            .children(*parent)
                            .iter()
                            .filter(|&&k| !matches!(doc.node(k).data, anvil_dom::NodeData::Comment(_)))
                            .count();
                        if non_comment_kids > 1 {
                            continue;
                        }
                    }
                    if self.sheet_info.has_any_elem || subtree_matches_token_set(doc, *child, &self.sheet_info.has_tokens) {
                        if doc.is_connected(*child) {
                            StyleEngine::has_scope(doc, *child, &mut has_near);
                        }
                        StyleEngine::has_scope(doc, *parent, &mut has_near);
                        has_near.extend(doc.children(*parent).iter().copied().filter(|&k| doc.element(k).is_some()));
                    }
                    let root = if *at_end && !self.sheet_info.has_structural_pseudo && self.sheet_info.sibling_tokens.is_empty() {
                        *child
                    } else {
                        *parent
                    };
                    if !push_subtree(doc, root, &mut seen, &mut dirty) {
                        return Err("insert-subtree-too-big");
                    }
                }
                StyleChange::Subtree { parent } => {
                    any_layout = true;
                    beyond_style = true;
                    if !doc.is_connected(*parent) { continue; }
                    // What was removed is gone, so any `:has()` token may have left: ask around.
                    StyleEngine::has_scope(doc, *parent, &mut has_near);
                    has_near.extend(doc.children(*parent).iter().copied().filter(|&k| doc.element(k).is_some()));
                    if !push_subtree(doc, *parent, &mut seen, &mut dirty) {
                        return Err("subtree-too-big");
                    }
                }
            }
        }
        if !has_near.is_empty() && !self.has_log.is_empty() {
            let flips = self.engine.has_flips(doc, state, &self.has_log, &has_near).ok_or("has-log-stale")?;
            for a in flips {
                // The anchor's answer feeds selectors of itself, its descendants, and what follows it.
                if !push_subtree(doc, a, &mut seen, &mut dirty) {
                    return Err("has-subtree-too-big");
                }
                if let Some(p) = doc.parent(a) {
                    let kids = doc.children(p);
                    if let Some(pos) = kids.iter().position(|&c| c == a) {
                        for &sib in &kids[pos + 1..] {
                            if !push_subtree(doc, sib, &mut seen, &mut dirty) {
                                return Err("has-subtree-too-big");
                            }
                        }
                    }
                }
            }
        }
        Ok((dirty, any_layout, beyond_style))
    }

    /// Visible text and accessibility need the live cascade, but no line
    /// breaking, text shaping or box placement. Never mark stale geometry fresh.
    pub(crate) fn read_styles(&mut self, doc: &Document, host: &Host) -> Result<&StyleMap> {
        self.ensure_sheets(doc, host);
        let key = self.key(doc, host)?;
        if self.style_key.as_ref() != Some(&key.style) {
            let state = InteractionState { hovered: self.hovered, focused: host.focused.get(), active: self.active };
            self.styles = self.engine.compute_logged(doc, host.view.get(), &state, &mut self.has_log);
            self.want_backgrounds();
            self.style_key = Some(key.style);
            self.styles_unlaid = true;
        }
        Ok(&self.styles)
    }

    /// Restyles `dirty` in one walk and lays the result over the current styles.
    /// Returns true when no restyled element changed in a way layout can see.
    fn apply_some(&mut self, doc: &Document, v: Viewport, state: &InteractionState, dirty: &[NodeId]) -> bool {
        let out = self.engine.compute_some(doc, v, state, &self.styles, dirty, &mut self.has_log);
        let mut neutral = true;
        for (n, st) in &out.nodes {
            if !self.styles.nodes.get(n).is_some_and(|old| layout_neutral(old, st)) { neutral = false; break }
        }
        if neutral {
            for n in out.nodes.keys() {
                for p in [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::Placeholder] {
                    let same = match (self.styles.pseudo.get(&(*n, p)), out.pseudo.get(&(*n, p))) {
                        (None, None) => true,
                        (Some(a), Some(b)) => layout_neutral(a, b),
                        _ => false,
                    };
                    if !same { neutral = false }
                }
            }
        }
        self.prof_incr_nodes += out.nodes.len() as u64;
        let mut bgs = Vec::new();
        if profile_level() >= 2 {
            let mut seen = HashMap::<String, usize>::new();
            for (n, st) in &out.nodes {
                if let Some(old) = self.styles.nodes.get(n) {
                    if **old != **st { *seen.entry(first_field_diff(old, st).split(':').next().unwrap_or("").to_string()).or_default() += 1 }
                } else { *seen.entry("new".into()).or_default() += 1 }
            }
            eprintln!("[anvil-profile] restyle changed: {seen:?}");
        }
        for (n, st) in out.nodes {
            for p in [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::Placeholder] {
                self.styles.pseudo.remove(&(n, p));
            }
            for l in &st.background {
                if let BackgroundImage::Url(u) = &l.image { bgs.push(u.clone()); }
            }
            self.styles.nodes.insert(n, st);
        }
        self.styles.pseudo.extend(out.pseudo);
        for u in bgs { self.want(Want::Background(u)); }
        if check_on("ANVIL_CHECK_STYLE") {
            let mut fresh = HasLog::default();
            let full = self.engine.compute_logged(doc, v, state, &mut fresh);
            let mut live = self.styles.clone();
            live.nodes.retain(|n, _| doc.is_connected(*n));
            live.pseudo.retain(|k, _| doc.is_connected(k.0));
            let bad = style_differences(&live, &full);
            CHECKS.with(|c| { let mut c = c.borrow_mut(); c.0 += 1; c.1 += bad.len() as u64; });
            eprintln!("[anvil-check] style: {} restyled of {}, {} differ{}", dirty.len(), full.nodes.len(), bad.len(),
                bad.iter().take(3).map(|d| format!("; {d}")).collect::<String>());
        }
        neutral
    }

    fn want_backgrounds(&mut self) {
        let urls: Vec<String> = self.styles.nodes.values().flat_map(|s| s.background.iter()).filter_map(|l| match &l.image { BackgroundImage::Url(u) => Some(u.clone()), _ => None }).collect();
        for u in urls { self.want(Want::Background(u)) }
    }
    /// Moves sticky boxes after a scroll, without a new layout.
    fn follow_scroll(&mut self, host: &Host) {
        if self.sticky_scroll == host.scroll.get() { return }
        self.sticky_scroll = host.scroll.get();
        if let Some(origin) = &self.sticky_origin {
            self.layout = origin.with_sticky_scroll(&self.styles, host.view.get(), self.sticky_scroll);
            self.rebuild_box_index();
        }
    }

    /// Brings style and layout up to date. Ok(true) if they were recomputed.
    pub fn ensure(&mut self, host: &Host) -> Result<bool> {
        let doc = host.doc.try_borrow().map_err(|_| Error::new(ErrorKind::Other, "document is being changed"))?;
        self.ensure_sheets(&doc, host);
        let key = self.key(&doc, host)?;
        if self.key.as_ref() == Some(&key) {
            self.follow_scroll(host);
            return Ok(false)
        }
        let forms = host.form_values.try_borrow().map_err(|_| Error::new(ErrorKind::Other, "form values are being changed"))?;
        let v = host.view.get();
        let need_style = self.style_key.as_ref() != Some(&key.style);
        let t0 = profile_on().then(Instant::now);
        let mut style_mode = "cached";
        let mut skip_layout_too = false;

        if need_style {
            let state = InteractionState { hovered: self.hovered, focused: host.focused.get(), active: self.active };
            let can_try_incr = self.style_key.as_ref().is_some_and(|prev| {
                prev.view == key.style.view
                    && prev.focus == key.style.focus
                    && prev.hovered == key.style.hovered
                    && prev.active == key.style.active
                    && prev.sheets == key.style.sheets
                    && prev.doc != key.style.doc
            });
            let mut did_incr = false;
            let mut full_reason = "cold";
            if can_try_incr {
                let prev_doc = self.style_key.as_ref().unwrap().doc;
                match self.plan_incremental_style(&doc, prev_doc, &state) {
                    Ok((dirty, any_layout, beyond_style)) => {
                        let non_doc_layout_changed = self.styles_unlaid || self.key.as_ref().is_none_or(|prev| {
                            prev.images != key.images || prev.fonts != key.fonts || prev.forms != key.forms
                        });
                        if dirty.is_empty() {
                            style_mode = "skip-style";
                            self.prof_skip_style += 1;
                            if !any_layout && !non_doc_layout_changed {
                                // Only style/layout-irrelevant attributes changed (e.g. unreferenced data-* / aria-*).
                                // Skip layout too unless doc_layout changed for non-attr reasons (e.g. non-empty text).
                                let prev_style_delta = key.style.doc.saturating_sub(prev_doc);
                                let prev_layout_delta = self.key.as_ref().map(|p| key.doc_layout.saturating_sub(p.doc_layout)).unwrap_or(u64::MAX);
                                if prev_style_delta == prev_layout_delta {
                                    skip_layout_too = true;
                                }
                            }
                        } else {
                            let neutral = self.apply_some(&doc, v, &state, &dirty);
                            style_mode = "incr";
                            self.prof_incr_computes += 1;
                            if (!any_layout || (neutral && !beyond_style)) && !non_doc_layout_changed {
                                let prev_style_delta = key.style.doc.saturating_sub(prev_doc);
                                let prev_layout_delta = self.key.as_ref().map(|p| key.doc_layout.saturating_sub(p.doc_layout)).unwrap_or(u64::MAX);
                                if prev_style_delta == prev_layout_delta {
                                    skip_layout_too = true;
                                }
                            }
                        }
                        self.style_key = Some(key.style.clone());
                        did_incr = true;
                    }
                    Err(reason) => {
                        full_reason = reason;
                    }
                }
            }
            if !did_incr {
                self.styles = self.engine.compute_logged(&doc, v, &state, &mut self.has_log);
                self.want_backgrounds();
                self.style_key = Some(key.style.clone());
                style_mode = full_reason;
            }
        }
        if skip_layout_too {
            if check_on("ANVIL_CHECK_LAYOUT") {
                let kept = self.sticky_origin.as_ref().unwrap_or(&self.layout);
                if let Some(want) = anvil_layout::layout_reference(LayoutInput { doc: &doc, styles: &self.styles, fonts: &self.fonts, image_sizes: &self.image_sizes, form_values: &forms, view: v }) {
                    let bad = anvil_layout::tree_differences(kept, &want);
                    CHECKS.with(|c| { let mut c = c.borrow_mut(); c.0 += 1; c.1 += bad.len() as u64; });
                    eprintln!("[anvil-check] layout kept ({style_mode}): {} boxes, {} differ{}", want.boxes.len(), bad.len(), bad.iter().take(3).map(|d| format!("; {d}")).collect::<String>());
                }
            }
            self.key = Some(key);
            self.follow_scroll(host);
            if profile_level() >= 2 {
                eprintln!("[anvil-profile] ensure SKIP ({style_mode}) doc={}", doc.style_version());
            }
            return Ok(false);
        }
        let t1 = profile_on().then(Instant::now);
        self.layout = anvil_layout::layout(LayoutInput { doc: &doc, styles: &self.styles, fonts: &self.fonts, image_sizes: &self.image_sizes, form_values: &forms, view: v });
        if check_on("ANVIL_CHECK_LAYOUT") {
            if let Some(want) = anvil_layout::layout_reference(LayoutInput { doc: &doc, styles: &self.styles, fonts: &self.fonts, image_sizes: &self.image_sizes, form_values: &forms, view: v }) {
                let bad = anvil_layout::tree_differences(&self.layout, &want);
                CHECKS.with(|c| { let mut c = c.borrow_mut(); c.0 += 1; c.1 += bad.len() as u64; });
                eprintln!("[anvil-check] layout: {} boxes, {} differ{}", want.boxes.len(), bad.len(), bad.iter().take(3).map(|d| format!("; {d}")).collect::<String>());
            }
        }
        self.sticky_scroll = host.scroll.get();
        self.sticky_origin = if self.styles.nodes.values().any(|s| s.position == Position::Sticky) {
            let adjusted = self.layout.with_sticky_scroll(&self.styles, v, self.sticky_scroll);
            Some(std::mem::replace(&mut self.layout, adjusted))
        } else { None };
        self.rebuild_box_index();
        if let (Some(t0), Some(t1)) = (t0, t1) {
            let s_ns = if need_style { t1.duration_since(t0).as_nanos() as u64 } else { 0 };
            let l_ns = t1.elapsed().as_nanos() as u64;
            self.prof_style_ns += s_ns;
            self.prof_layout_ns += l_ns;
            if profile_level() >= 2 {
                eprintln!(
                    "[anvil-profile] ensure #{} mode={} doc={} sheets={} imgs={} fonts={} style={:.1}ms layout={:.1}ms nodes={}",
                    self.computes + 1, style_mode, key.style.doc, key.style.sheets, key.images, key.fonts,
                    s_ns as f64 / 1e6, l_ns as f64 / 1e6, doc.len()
                );
            }
        }
        self.key = Some(key);
        self.styles_unlaid = false;
        self.computes += 1;
        self.laid_out = true;
        Ok(true)
    }
    pub fn page_size(&self, view: Viewport) -> Size {
        Size { w: self.layout.page.w.max(view.width), h: self.layout.page.h.max(view.height) }
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        let (runs, bad) = CHECKS.with(|c| *c.borrow());
        if runs > 0 { eprintln!("[anvil-check] totals: {runs} checks, {bad} differences") }
        if profile_on() && (self.computes > 0 || self.sheet_builds > 0 || self.prof_single_calls > 0) {
            eprintln!(
                "[anvil-profile] render drop: computes={} (incr={} on {} elements, skip={}) sheet_builds={} sheets={:.1}ms style={:.1}ms layout={:.1}ms compute_one={} ({:.1}ms)",
                self.computes,
                self.prof_incr_computes,
                self.prof_incr_nodes,
                self.prof_skip_style,
                self.sheet_builds,
                self.prof_sheets_ns as f64 / 1e6,
                self.prof_style_ns as f64 / 1e6,
                self.prof_layout_ns as f64 / 1e6,
                self.prof_single_calls,
                self.prof_single_ns as f64 / 1e6
            );
        }
    }
}

pub fn is_stylesheet_link(doc: &Document, n: NodeId) -> bool {
    let rel = doc.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
    let has = |w: &str| rel.split_ascii_whitespace().any(|t| t == w);
    has("stylesheet") && !has("alternate")
}

fn is_replaced_tag(tag: &str) -> bool {
    matches!(tag, "img" | "input" | "button" | "textarea" | "select" | "svg" | "canvas" | "video" | "iframe" | "embed" | "object" | "audio" | "hr")
}

/// What scripts ask through `__anvil.rect` and friends. Coordinates: `bounds` is page
/// coordinates (as WEBAPI.md says for `rect`); `element_from_point` takes viewport coordinates,
/// as `document.elementFromPoint` does, and adds the scroll offset itself.
pub struct Geo { pub host: Weak<Host>, pub render: Rc<RefCell<Render>> }
impl Geo {
    fn with<T>(&self, f: impl FnOnce(&Render, &Host) -> Option<T>) -> Option<T> {
        let host = self.host.upgrade()?;
        let mut r = self.render.try_borrow_mut().ok()?;
        r.ensure(&host).ok()?;
        f(&r, &host)
    }
}
impl Geometry for Geo {
    fn set_style_rules(&self, node: NodeId, css: String) -> bool {
        let Some(host) = self.host.upgrade() else { return false };
        let Ok(mut r) = self.render.try_borrow_mut() else { return false };
        let doc = host.doc.borrow();
        let bytes: usize = r.edited_sheets.iter().filter(|(id, _)| **id != node).map(|(_, (_, s))| s.len()).sum();
        if bytes + css.len() > 8 * 1024 * 1024 || (r.edited_sheets.len() >= 1024 && !r.edited_sheets.contains_key(&node)) { return false; }
        r.edited_sheets.insert(node, (hash_of(&doc.text_content(node)), css));
        r.style_edits += 1;
        r.sheets_doc_version = None;
        r.quick_sig = None;
        true
    }
    fn bounds(&self, n: NodeId) -> Option<Rect> {
        let host = self.host.upgrade()?;
        {
            let doc = host.doc.try_borrow().ok()?;
            if !doc.is_connected(n) { return None }
        }
        let mut r = self.render.try_borrow_mut().ok()?;
        r.ensure(&host).ok()?;
        r.bounds_cache.get(&n).copied()
    }
    fn computed(&self, n: NodeId, prop: &str) -> Option<String> {
        let host = self.host.upgrade()?;
        let tag_replaced = {
            let doc = host.doc.try_borrow().ok()?;
            if !doc.is_connected(n) { return None }
            is_replaced_tag(doc.tag(n))
        };
        // Resolve just the track-bearing properties on actual grid containers.
        // Querying a placement, a gap, or a non-grid element stays style-only.
        if matches!(prop, "grid-template-columns" | "grid-template-rows" | "grid-template" | "grid") {
            let mut r = self.render.try_borrow_mut().ok()?;
            let style = r.style_of(&host, n)?;
            if matches!(style.display, Display::Grid | Display::InlineGrid) && r.ensure(&host).is_ok() {
                if let Some(used) = r.layout.grid_tracks.get(&n) {
                    let apply = |axis: &anvil_layout::GridAxis, tracks: &mut Vec<GridTrack>, names: &mut Vec<(u16, String)>| {
                        let explicit = axis.sizes.len().saturating_sub(axis.implicit_before + axis.implicit_after);
                        GridTrack::visit_repeat_lines(tracks, explicit, |line, name| names.push((line, name.to_owned())));
                        for (line, _) in names {
                            *line = line.saturating_add(axis.implicit_before as u16);
                        }
                        // Match the precision used by width and height below.
                        *tracks = axis.sizes.iter().map(|&px| {
                            GridTrack::One(Track::Px((px * 1000.0).round() / 1000.0))
                        }).collect();
                    };
                    let mut resolved = r.styles.get(n).unwrap_or(&style).clone();
                    if prop != "grid-template-rows" {
                        apply(&used.columns, &mut resolved.grid_columns, &mut resolved.grid_column_lines);
                    }
                    if prop != "grid-template-columns" {
                        apply(&used.rows, &mut resolved.grid_rows, &mut resolved.grid_row_lines);
                    }
                    return anvil_css::computed_value(&resolved, prop);
                }
            }
            return anvil_css::computed_value(&style, prop);
        }
        // For these the answer is the size on screen, not what the sheet says.
        if matches!(prop, "width" | "height") {
            let mut r = self.render.try_borrow_mut().ok()?;
            // If layout is stale, check cheap single-element style first to skip full layout on display:none / non-replaced inline.
            let already_fresh = {
                let doc = host.doc.try_borrow().ok()?;
                r.ensure_sheets(&doc, &host);
                r.key(&doc, &host).ok().is_some_and(|k| r.key.as_ref() == Some(&k))
            };
            if !already_fresh {
                let style = r.style_of(&host, n)?;
                if style.display == Display::None || (style.display == Display::Inline && !tag_replaced) {
                    return anvil_css::computed_value(&style, prop);
                }
            }
            if r.ensure(&host).is_ok() {
                if let Some(&idx) = r.first_box.get(&n) {
                    let b = &r.layout.boxes[idx];
                    if let Some(s) = r.styles.get(n) {
                        if !(s.display == Display::Inline && !matches!(b.kind, anvil_layout::BoxKind::Replaced)) {
                            let rect = if s.box_sizing == BoxSizing::BorderBox { b.rect } else { b.content };
                            let px = if prop == "width" { rect.w } else { rect.h };
                            return Some(format!("{}px", (px * 1000.0).round() / 1000.0));
                        }
                    }
                }
            }
            let style = r.style_of(&host, n)?;
            return anvil_css::computed_value(&style, prop);
        }
        let style = self.render.try_borrow_mut().ok()?.style_of(&host, n)?;
        anvil_css::computed_value(&style, prop)
    }
    fn page_size(&self) -> Size { self.with(|r, h| Some(r.page_size(h.view.get()))).unwrap_or_default() }
    fn element_from_point(&self, p: Point) -> Option<NodeId> {
        self.with(|r, h| { let s = h.scroll.get(); r.layout.hit_test(&r.styles, Point { x: p.x + s.x, y: p.y + s.y }) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct DummyFetcher;
    impl Fetcher for DummyFetcher {
        fn fetch(&self, _req: Request, done: FetchCallback) {
            done(Err(Error::new(ErrorKind::Other, "dummy")));
        }
    }

    pub(super) fn make_host(html: &str) -> Rc<Host> {
        let doc = anvil_html::parse_document(html);
        Host::new(doc, "https://example.test/", Viewport::default(), Arc::new(DummyFetcher))
    }

    #[test]
    fn incremental_style_matches_full_recompute() {
        let host = make_host(
            "<html><head><style>\
             .box { color: rgb(10, 20, 30); width: 100px; }\
             [data-open='1'] { color: rgb(200, 10, 10); }\
             .parent:has(.trigger) { width: 250px; }\
             </style></head><body>\
             <div class='parent'><div id='a' class='box'>hello</div><span id='b'>x</span></div>\
             </body></html>",
        );
        let mut r = Render::new(Fonts::new());
        assert!(r.ensure(&host).unwrap());
        let c0 = r.computes;

        let (a, b) = {
            let doc = host.doc.borrow();
            (doc.find_by_id(Document::ROOT, "a").unwrap(), doc.find_by_id(Document::ROOT, "b").unwrap())
        };

        // 1. Unreferenced attribute skips both style and layout.
        host.doc.borrow_mut().set_attr(a, "data-track", "42");
        assert!(!r.ensure(&host).unwrap());
        assert_eq!(r.computes, c0);

        // 2. Inline style edit updates incrementally and matches full compute.
        host.doc.borrow_mut().set_attr(a, "style", "width: 320px");
        assert!(r.ensure(&host).unwrap());
        assert_eq!(r.prof_incr_computes, 1);
        {
            let doc = host.doc.borrow();
            let full = r.engine.compute(&doc, host.view.get(), &InteractionState::default());
            assert_eq!(r.styles.get(a).unwrap().width, full.get(a).unwrap().width);
        }

        // 3. Referenced attribute (`[data-open]`) restyles incrementally and matches full compute.
        // Its rule changes only the color, which layout never reads: the boxes are kept.
        let kept = r.layout.boxes.len();
        host.doc.borrow_mut().set_attr(a, "data-open", "1");
        assert!(!r.ensure(&host).unwrap(), "a color change keeps the layout");
        assert_eq!(r.prof_incr_computes, 2);
        assert_eq!(r.layout.boxes.len(), kept);
        {
            let doc = host.doc.borrow();
            let full = r.engine.compute(&doc, host.view.get(), &InteractionState::default());
            assert_eq!(r.styles.get(a).unwrap().color, full.get(a).unwrap().color);
        }

        // 4. Non-empty text edit skips style recomputation (layout only).
        let text_id = host.doc.borrow().children(a)[0];
        let incr_before = r.prof_incr_computes;
        host.doc.borrow_mut().set_text(text_id, "world");
        assert!(r.ensure(&host).unwrap());
        assert_eq!(r.prof_incr_computes, incr_before);

        // 5. `:has(.trigger)` flips on `.parent`: restyled in the partial pass, which finds the flip in its log.
        let parent_id = host.doc.borrow().parent(b).unwrap();
        let incr_before = r.prof_incr_computes;
        host.doc.borrow_mut().set_attr(b, "class", "trigger");
        assert!(r.ensure(&host).unwrap());
        assert_eq!(r.prof_incr_computes, incr_before + 1, "a `:has()` flip stays incremental");
        assert_eq!(r.styles.get(parent_id).unwrap().width, Length::Px(250.0));
        {
            let doc = host.doc.borrow();
            let full = r.engine.compute(&doc, host.view.get(), &InteractionState::default());
            assert_eq!(r.styles.get(parent_id).unwrap().width, full.get(parent_id).unwrap().width);
        }

        // 6. Non-inherited inline style on a large container restyles only that node (1 node, not descendants).
        let big = make_host(&format!(
            "<html><head><style>*, ::before, ::after {{ box-sizing: border-box; }} .p::before {{ content: 'x'; color: var(--used); }}</style></head>\
             <body><div id='wrap' class='p'>{}</div></body></html>",
            "<span>item</span>".repeat(60)
        ));
        let mut r2 = Render::new(Fonts::new());
        assert!(r2.ensure(&big).unwrap());
        let wrap = big.doc.borrow().find_by_id(Document::ROOT, "wrap").unwrap();
        // Non-inherited `height` + unreferenced `--x` does NOT fall back despite 60 children + `::before`.
        big.doc.borrow_mut().set_attr(wrap, "style", "height: 200px; --unused: 42px");
        assert!(r2.ensure(&big).unwrap());
        assert_eq!(r2.prof_incr_computes, 1, "non-inherited style + unused var should use incremental path");
        {
            let doc = big.doc.borrow();
            let full = r2.engine.compute(&doc, big.view.get(), &InteractionState::default());
            assert_eq!(r2.styles.get(wrap).unwrap().height, full.get(wrap).unwrap().height);
        }

        // 7. Structural `:has(> *)` does not block unrelated attr/class edits, and unchanged classes
        //    on an element do not falsely trigger `:has(.kept)`.
        let h3 = make_host(
            "<html><head><style>\
             .box:has(> *) { padding: 4px; }\
             .box:has(.kept) { border-width: 2px; }\
             .added { opacity: 0.5; }\
             </style></head><body>\
             <div class='box'><span id='s' class='kept'>hi</span></div>\
             </body></html>",
        );
        let mut r3 = Render::new(Fonts::new());
        assert!(r3.ensure(&h3).unwrap());
        let s = h3.doc.borrow().find_by_id(Document::ROOT, "s").unwrap();
        h3.doc.borrow_mut().set_attr(s, "class", "kept added");
        assert!(!r3.ensure(&h3).unwrap(), "only opacity changed: the layout is kept");
        assert_eq!(r3.prof_incr_computes, 1, "adding unrelated class while keeping `.kept` stays incremental");
        {
            let doc = h3.doc.borrow();
            let full = r3.engine.compute(&doc, h3.view.get(), &InteractionState::default());
            assert_eq!(r3.styles.get(s).unwrap().opacity, full.get(s).unwrap().opacity);
        }
    }
}

#[cfg(test)]
mod random_edit_tests {
    use super::*;

    const SHEET: &str = "body { margin: 8px; font: 16px sans-serif }\
        .a { color: rgb(200, 0, 0) } .b { padding: 3px 5px } .c { display: inline-block; width: 40px }\
        .d { display: flex; gap: 4px } .e { font-size: 20px } .f { opacity: .5; transform: translateX(4px) }\
        .g { aspect-ratio: 2; width: 30% } .h { position: absolute; left: 10px; top: 5px; width: 60px }\
        .i { float: left; width: 50px; height: 20px } .j { display: grid; grid-template-columns: 1fr 2fr }\
        .k { visibility: hidden } .l { display: none } .m { --w: 70px; width: var(--w) } .n .a { font-weight: bold }\
        .a + .b { margin-top: 6px } .c ~ .e { line-height: 2 } section:has(> .a) { border: 2px solid red }\
        div:has(.l) { background: rgb(0, 0, 200) } .b:has(+ .c) { margin-left: 9px } :is(.d, .j) > .e { flex: 1 }\
        .a::before { content: '>' } .h::after { content: attr(data-x) } [data-x=v] { text-transform: uppercase }\
        li:nth-child(2n) { color: green } p:empty { height: 7px } .o { white-space: nowrap; overflow: hidden; width: 80px }";

    fn page(seed: u64) -> String {
        let mut x = seed;
        let mut next = move || { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 33) as usize };
        let tags = ["div", "span", "p", "section", "ul", "li", "b"];
        let mut out = String::new();
        let mut depth = 0;
        for i in 0..220 {
            if depth > 0 && next() % 3 == 0 { out.push_str("</div>"); depth -= 1 }
            let cls: Vec<&str> = (0..next() % 3).map(|_| ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "m", "n", "o"][next() % 14]).collect();
            let t = tags[next() % tags.len()];
            out.push_str(&format!("<{t} class='{}'>w{i} word {}</{t}>", cls.join(" "), "x ".repeat(next() % 6)));
            if next() % 4 == 0 { out.push_str(&format!("<div class='{}'>", cls.join(" "))); depth += 1 }
        }
        for _ in 0..depth { out.push_str("</div>") }
        format!("<html><head><style>{SHEET}</style></head><body>{out}</body></html>")
    }

    /// Thousands of random edits, each followed by the cheap path and a check against doing it all again.
    #[test]
    fn random_edits_keep_styles_and_boxes_exact() {
        let classes = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", ""];
        let (mut kept, mut incr, mut rounds) = (0, 0, 0);
        for seed in 1..=8u64 {
            let host = super::tests::make_host(&page(seed));
            let mut r = Render::new(Fonts::new());
            r.ensure(&host).unwrap();
            let mut x = seed ^ 0x9e37;
            let mut next = move || { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 33) as usize };
            for round in 0..260 {
                rounds += 1;
                {
                    let mut doc = host.doc.borrow_mut();
                    let els: Vec<NodeId> = doc.walk(Document::ROOT).into_iter().filter(|&n| doc.element(n).is_some() && !matches!(doc.tag(n), "html" | "head" | "body" | "style")).collect();
                    if els.is_empty() { break }
                    let n = els[next() % els.len()];
                    match next() % 9 {
                        0..=2 => { let c = format!("{} {}", classes[next() % 16], classes[next() % 16]); doc.set_attr(n, "class", c.trim()) }
                        3 => { let st = ["", "width: 33px", "color: blue", "font-size: 9px", "opacity: .2", "transform: rotate(3deg)", "aspect-ratio: 3", "--w: 12px"][next() % 8]; doc.set_attr(n, "style", st) }
                        4 => if next() % 2 == 0 { doc.set_attr(n, "data-x", "v") } else { doc.remove_attr(n, "data-x") },
                        5 => { let c = doc.create_element(["p", "span", "div", "li"][next() % 4]); doc.set_attr(c, "class", classes[next() % 16]); let t = doc.create_text("new words here"); doc.append(c, t); doc.append(n, c); }
                        6 => { doc.detach(n); }
                        7 => { if let Some(&t) = doc.children(n).iter().find(|&&k| doc.element(k).is_none()) { doc.set_text(t, ["", "short", "a much longer run of words that wraps"][next() % 3]) } }
                        _ => { let t = doc.create_text("tail"); doc.append(n, t); }
                    }
                }
                let incr0 = r.prof_incr_computes;
                let laid = r.ensure(&host).unwrap();
                if !laid { kept += 1 }
                if r.prof_incr_computes > incr0 { incr += 1 }
                let doc = host.doc.borrow();
                let full = r.engine.compute(&doc, host.view.get(), &InteractionState::default());
                let mut live = r.styles.clone();
                live.nodes.retain(|k, _| doc.is_connected(*k));
                live.pseudo.retain(|k, _| doc.is_connected(k.0));
                let bad = style_differences(&live, &full);
                assert!(bad.is_empty(), "seed {seed} round {round}: {bad:?}");
                let forms = HashMap::new();
                let want = anvil_layout::layout_reference(LayoutInput { doc: &doc, styles: &full, fonts: &r.fonts, image_sizes: &r.image_sizes, form_values: &forms, view: host.view.get() }).unwrap();
                let have = r.sticky_origin.as_ref().unwrap_or(&r.layout);
                let bad = anvil_layout::tree_differences(have, &want);
                assert!(bad.is_empty(), "seed {seed} round {round} (laid out: {laid}): {bad:?}");
            }
        }
        assert!(rounds > 2000 && kept > 50 && incr > 500, "rounds {rounds}, kept {kept}, incremental {incr}");
    }
}

#[cfg(test)]
mod lab_style_tests {
    use anvil_css::{InteractionState, StyleEngine};
    use anvil_dom::Document;
    use anvil_types::{NodeId, Viewport};

    fn styles(doc: &Document, sheets: &[String], pass: bool, state: &InteractionState) -> anvil_types::StyleMap {
        let mut e = StyleEngine::new();
        for css in sheets { e.add_sheet(css, "https://lab.test/", None); }
        let prev = std::env::var_os("ANVIL_STYLE_PASS");
        if !pass { std::env::set_var("ANVIL_STYLE_PASS", "0"); }
        let out = e.compute(doc, Viewport::default(), state);
        match prev { Some(v) => std::env::set_var("ANVIL_STYLE_PASS", v), None => std::env::remove_var("ANVIL_STYLE_PASS") }
        out
    }

    /// The style pass (one shared match cache, an ancestor filter) must not change a single
    /// computed value on any lab page, with and without a hovered element.
    #[test]
    fn style_pass_keeps_every_lab_page_style() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../lab/pages");
        let mut pages = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|x| x != "html") { continue }
            let doc = anvil_html::parse_document(&std::fs::read_to_string(&path).unwrap());
            let mut sheets = vec![];
            for n in doc.walk(Document::ROOT) {
                match doc.tag(n) {
                    "style" => sheets.push(doc.text_content(n)),
                    "link" if super::is_stylesheet_link(&doc, n) => {
                        if let Some(css) = doc.attr(n, "href").and_then(|h| std::fs::read_to_string(dir.join(h)).ok()) { sheets.push(css) }
                    }
                    _ => {}
                }
            }
            let elems: Vec<NodeId> = doc.walk(Document::ROOT).into_iter().filter(|&n| doc.element(n).is_some()).collect();
            for hovered in [None, elems.get(elems.len() / 2).copied()] {
                let state = InteractionState { hovered, focused: None, active: None };
                let (old, new) = (styles(&doc, &sheets, false, &state), styles(&doc, &sheets, true, &state));
                assert_eq!(old.nodes.len(), new.nodes.len(), "{path:?}");
                for (n, s) in &old.nodes {
                    assert_eq!(Some(s), new.nodes.get(n), "{path:?}: element {n:?} <{}> differs", doc.tag(*n));
                }
                assert_eq!(old.pseudo, new.pseudo, "{path:?}: pseudo-elements differ");
            }
            pages += 1;
        }
        assert!(pages >= 40, "only {pages} lab pages found");
    }
}
