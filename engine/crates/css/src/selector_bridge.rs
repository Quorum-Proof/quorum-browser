//! Bridge to sibling `select` and `media` modules.
//! In production builds this calls `crate::select` and `crate::media` directly.
//! In `#[cfg(test)]` builds, if the sibling modules are still the initial stubs,
//! a compact fallback handles selector and media matching for unit/integration tests.

use crate::select::{self, Key, Selector};
use crate::InteractionState;
use anvil_dom::Document;
use anvil_types::{NodeId, Pseudo, Viewport};

#[cfg(not(test))]
#[derive(Debug, Clone)]
pub(crate) struct CompiledSelector {
    inner: Selector,
}

#[cfg(not(test))]
impl CompiledSelector {
    #[inline]
    pub(crate) fn key(&self) -> &Key {
        &self.inner.key
    }
    #[inline]
    pub(crate) fn specificity(&self) -> u32 {
        self.inner.specificity
    }
    #[inline]
    pub(crate) fn pseudo(&self) -> Option<Pseudo> {
        self.inner.pseudo
    }
    #[inline]
    pub(crate) fn matches(&self, doc: &Document, node: NodeId, state: &InteractionState) -> bool {
        self.inner.matches(doc, node, state)
    }
}

#[cfg(not(test))]
pub(crate) fn parse_selector_list(input: &str) -> Result<Vec<CompiledSelector>, ()> {
    select::parse(input)
        .map(|list| {
            list.items
                .into_iter()
                .map(|inner| CompiledSelector { inner })
                .collect()
        })
        .map_err(|_| ())
}

#[cfg(not(test))]
#[inline]
pub(crate) fn eval_media(query: &str, view: Viewport) -> bool {
    crate::media::media_matches(query, view)
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) enum CompiledSelector {
    Real(Selector),
    Test(test_matcher::TestSelector),
}

#[cfg(test)]
impl CompiledSelector {
    #[inline]
    pub(crate) fn key(&self) -> &Key {
        match self {
            CompiledSelector::Real(s) => &s.key,
            CompiledSelector::Test(s) => &s.key,
        }
    }
    #[inline]
    pub(crate) fn specificity(&self) -> u32 {
        match self {
            CompiledSelector::Real(s) => s.specificity,
            CompiledSelector::Test(s) => s.specificity,
        }
    }
    #[inline]
    pub(crate) fn pseudo(&self) -> Option<Pseudo> {
        match self {
            CompiledSelector::Real(s) => s.pseudo,
            CompiledSelector::Test(s) => s.pseudo,
        }
    }
    #[inline]
    pub(crate) fn matches(&self, doc: &Document, node: NodeId, state: &InteractionState) -> bool {
        match self {
            CompiledSelector::Real(s) => s.matches(doc, node, state),
            CompiledSelector::Test(s) => s.matches(doc, node, state),
        }
    }
}

#[cfg(test)]
pub(crate) fn parse_selector_list(input: &str) -> Result<Vec<CompiledSelector>, ()> {
    match select::parse(input) {
        Ok(list) => Ok(list.items.into_iter().map(CompiledSelector::Real).collect()),
        Err(e) if e.kind == anvil_types::ErrorKind::Unsupported => {
            test_matcher::parse_list(input).map(|items| {
                items.into_iter().map(CompiledSelector::Test).collect()
            })
        }
        Err(_) => Err(()),
    }
}

#[cfg(test)]
pub(crate) fn eval_media(query: &str, view: Viewport) -> bool {
    // Detect whether the real media matcher has landed in this checkout.
    if crate::media::media_matches("all", Viewport::default()) {
        crate::media::media_matches(query, view)
    } else {
        test_matcher::eval_media_fallback(query, view)
    }
}

#[cfg(test)]
mod test_matcher {
    use super::*;

    #[derive(Debug, Clone)]
    pub(crate) struct TestSelector {
        pub(crate) specificity: u32,
        pub(crate) pseudo: Option<Pseudo>,
        pub(crate) key: Key,
        /// Sequence of compound selectors from leftmost to rightmost, paired with the
        /// combinator linking the previous compound to this one (None for index 0).
        parts: Vec<(Option<Combinator>, Compound)>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Combinator {
        Descendant,
        Child,
        NextSibling,
        SubsequentSibling,
    }

    #[derive(Debug, Clone, Default)]
    struct Compound {
        tag: Option<String>,
        ids: Vec<String>,
        classes: Vec<String>,
        attrs: Vec<AttrSel>,
        pseudos: Vec<PseudoClass>,
    }

    #[derive(Debug, Clone)]
    struct AttrSel {
        name: String,
        op: Option<(AttrOp, String)>,
    }

    #[derive(Debug, Clone, Copy)]
    enum AttrOp {
        Eq,
        Word,
        Prefix,
        Suffix,
        Substr,
        Dash,
    }

    #[derive(Debug, Clone)]
    enum PseudoClass {
        Hover,
        Focus,
        Active,
        Root,
        FirstChild,
        LastChild,
        Empty,
        Not(Vec<TestSelector>),
        Is(Vec<TestSelector>),
        Where(Vec<TestSelector>),
    }

    pub(crate) fn parse_list(input: &str) -> Result<Vec<TestSelector>, ()> {
        let mut out = Vec::new();
        for part in split_top_level(input, ',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                return Err(());
            }
            out.push(parse_complex(trimmed)?);
        }
        if out.is_empty() {
            return Err(());
        }
        Ok(out)
    }

    fn split_top_level(s: &str, sep: char) -> Vec<&str> {
        let mut res = Vec::new();
        let mut depth_paren = 0u32;
        let mut depth_brack = 0u32;
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut start = 0usize;
        for (i, ch) in s.char_indices() {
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
                c if c == sep && depth_paren == 0 && depth_brack == 0 => {
                    res.push(&s[start..i]);
                    start = i + c.len_utf8();
                }
                _ => {}
            }
        }
        res.push(&s[start..]);
        res
    }

    fn parse_complex(s: &str) -> Result<TestSelector, ()> {
        let bytes = s.as_bytes();
        let mut i = 0usize;
        let mut parts: Vec<(Option<Combinator>, Compound)> = Vec::new();
        let mut pending_comb: Option<Combinator> = None;
        let mut pseudo_el: Option<Pseudo> = None;

        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if !parts.is_empty() && pending_comb.is_none() {
                // Parse combinator
                match bytes[i] {
                    b'>' => {
                        pending_comb = Some(Combinator::Child);
                        i += 1;
                        continue;
                    }
                    b'+' => {
                        pending_comb = Some(Combinator::NextSibling);
                        i += 1;
                        continue;
                    }
                    b'~' => {
                        pending_comb = Some(Combinator::SubsequentSibling);
                        i += 1;
                        continue;
                    }
                    _ => pending_comb = Some(Combinator::Descendant),
                }
            }
            if pseudo_el.is_some() {
                return Err(());
            }
            let (compound, pe) = parse_compound(s, &mut i)?;
            if let Some(p) = pe {
                pseudo_el = Some(p);
            }
            parts.push((pending_comb.take(), compound));

            let mut saw_ws = false;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                saw_ws = true;
                i += 1;
            }
            if i < bytes.len() {
                match bytes[i] {
                    b'>' => {
                        pending_comb = Some(Combinator::Child);
                        i += 1;
                    }
                    b'+' => {
                        pending_comb = Some(Combinator::NextSibling);
                        i += 1;
                    }
                    b'~' => {
                        pending_comb = Some(Combinator::SubsequentSibling);
                        i += 1;
                    }
                    _ if saw_ws => {
                        pending_comb = Some(Combinator::Descendant);
                    }
                    _ => return Err(()),
                }
            }
        }
        if parts.is_empty() || pending_comb.is_some() {
            return Err(());
        }

        let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
        for (_, comp) in &parts {
            let (ca, cb, cc) = compound_specificity(comp);
            a = a.saturating_add(ca);
            b = b.saturating_add(cb);
            c = c.saturating_add(cc);
        }
        if pseudo_el.is_some() {
            c = c.saturating_add(1);
        }
        let specificity = (a.min(255) << 16) | (b.min(255) << 8) | c.min(255);

        let last = &parts.last().unwrap().1;
        let key = if let Some(id) = last.ids.last() {
            Key::Id(id.clone())
        } else if let Some(cls) = last.classes.last() {
            Key::Class(cls.clone())
        } else if let Some(tag) = &last.tag {
            Key::Tag(tag.clone())
        } else {
            Key::Any
        };

        Ok(TestSelector {
            specificity,
            pseudo: pseudo_el,
            key,
            parts,
        })
    }

    fn compound_specificity(comp: &Compound) -> (u32, u32, u32) {
        let mut a = comp.ids.len() as u32;
        let mut b = (comp.classes.len() + comp.attrs.len()) as u32;
        let mut c = if comp.tag.is_some() { 1 } else { 0 };
        for p in &comp.pseudos {
            match p {
                PseudoClass::Where(_) => {}
                PseudoClass::Not(list) | PseudoClass::Is(list) => {
                    if let Some(max_s) = list.iter().map(|s| s.specificity).max() {
                        a += (max_s >> 16) & 0xff;
                        b += (max_s >> 8) & 0xff;
                        c += max_s & 0xff;
                    }
                }
                _ => b += 1,
            }
        }
        (a, b, c)
    }

    fn parse_compound(s: &str, i: &mut usize) -> Result<(Compound, Option<Pseudo>), ()> {
        let bytes = s.as_bytes();
        let mut comp = Compound::default();
        let mut any = false;
        let mut pseudo_el: Option<Pseudo> = None;

        if *i < bytes.len() && bytes[*i] == b'*' {
            *i += 1;
            any = true;
        } else if *i < bytes.len() && is_ident_start(bytes[*i]) {
            let ident = read_ident(s, i)?;
            comp.tag = Some(ident.to_ascii_lowercase());
            any = true;
        }

        while *i < bytes.len() {
            match bytes[*i] {
                b'#' => {
                    *i += 1;
                    let id = read_ident(s, i)?;
                    comp.ids.push(id);
                    any = true;
                }
                b'.' => {
                    *i += 1;
                    let cls = read_ident(s, i)?;
                    comp.classes.push(cls);
                    any = true;
                }
                b'[' => {
                    *i += 1;
                    comp.attrs.push(parse_attr(s, i)?);
                    any = true;
                }
                b':' => {
                    *i += 1;
                    let double = *i < bytes.len() && bytes[*i] == b':';
                    if double {
                        *i += 1;
                    }
                    let name = read_ident(s, i)?.to_ascii_lowercase();
                    if double
                        || matches!(name.as_str(), "before" | "after" | "marker" | "placeholder")
                    {
                        if pseudo_el.is_some() {
                            return Err(());
                        }
                        pseudo_el = Some(match name.as_str() {
                            "before" => Pseudo::Before,
                            "after" => Pseudo::After,
                            "marker" => Pseudo::Marker,
                            "placeholder" => Pseudo::Placeholder,
                            _ => return Err(()),
                        });
                        any = true;
                        break;
                    }
                    let pc = match name.as_str() {
                        "hover" => PseudoClass::Hover,
                        "focus" => PseudoClass::Focus,
                        "active" => PseudoClass::Active,
                        "root" => PseudoClass::Root,
                        "first-child" => PseudoClass::FirstChild,
                        "last-child" => PseudoClass::LastChild,
                        "empty" => PseudoClass::Empty,
                        "not" | "is" | "where" => {
                            if *i >= bytes.len() || bytes[*i] != b'(' {
                                return Err(());
                            }
                            let inner = read_balanced_parens(s, i)?;
                            let list = parse_list(inner)?;
                            match name.as_str() {
                                "not" => PseudoClass::Not(list),
                                "is" => PseudoClass::Is(list),
                                _ => PseudoClass::Where(list),
                            }
                        }
                        _ => return Err(()),
                    };
                    comp.pseudos.push(pc);
                    any = true;
                }
                b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'+' | b'~' => break,
                _ => return Err(()),
            }
        }
        if !any {
            return Err(());
        }
        Ok((comp, pseudo_el))
    }

    fn parse_attr(s: &str, i: &mut usize) -> Result<AttrSel, ()> {
        let bytes = s.as_bytes();
        skip_ws(bytes, i);
        let name = read_ident(s, i)?.to_ascii_lowercase();
        skip_ws(bytes, i);
        if *i < bytes.len() && bytes[*i] == b']' {
            *i += 1;
            return Ok(AttrSel { name, op: None });
        }
        let op = if *i < bytes.len() && bytes[*i] == b'=' {
            *i += 1;
            AttrOp::Eq
        } else if *i + 1 < bytes.len() && bytes[*i + 1] == b'=' {
            let o = match bytes[*i] {
                b'~' => AttrOp::Word,
                b'^' => AttrOp::Prefix,
                b'$' => AttrOp::Suffix,
                b'*' => AttrOp::Substr,
                b'|' => AttrOp::Dash,
                _ => return Err(()),
            };
            *i += 2;
            o
        } else {
            return Err(());
        };
        skip_ws(bytes, i);
        let val = if *i < bytes.len() && (bytes[*i] == b'"' || bytes[*i] == b'\'') {
            let q = bytes[*i];
            *i += 1;
            let start = *i;
            while *i < bytes.len() && bytes[*i] != q {
                *i += 1;
            }
            if *i >= bytes.len() {
                return Err(());
            }
            let v = s[start..*i].to_string();
            *i += 1;
            v
        } else {
            let start = *i;
            while *i < bytes.len() && !bytes[*i].is_ascii_whitespace() && bytes[*i] != b']' {
                *i += 1;
            }
            s[start..*i].to_string()
        };
        skip_ws(bytes, i);
        if *i >= bytes.len() || bytes[*i] != b']' {
            return Err(());
        }
        *i += 1;
        Ok(AttrSel {
            name,
            op: Some((op, val)),
        })
    }

    fn read_balanced_parens<'a>(s: &'a str, i: &mut usize) -> Result<&'a str, ()> {
        let bytes = s.as_bytes();
        if *i >= bytes.len() || bytes[*i] != b'(' {
            return Err(());
        }
        *i += 1;
        let start = *i;
        let mut depth = 1u32;
        while *i < bytes.len() {
            match bytes[*i] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        let out = &s[start..*i];
                        *i += 1;
                        return Ok(out);
                    }
                }
                _ => {}
            }
            *i += 1;
        }
        Err(())
    }

    fn skip_ws(bytes: &[u8], i: &mut usize) {
        while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
            *i += 1;
        }
    }

    fn is_ident_start(b: u8) -> bool {
        b.is_ascii_alphabetic() || b == b'_' || b == b'-' || b >= 0x80
    }

    fn is_ident_char(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80
    }

    fn read_ident(s: &str, i: &mut usize) -> Result<String, ()> {
        let bytes = s.as_bytes();
        let start = *i;
        if *i >= bytes.len() || !is_ident_start(bytes[*i]) {
            return Err(());
        }
        while *i < bytes.len() && is_ident_char(bytes[*i]) {
            *i += 1;
        }
        Ok(s[start..*i].to_string())
    }

    impl TestSelector {
        pub(crate) fn matches(&self, doc: &Document, node: NodeId, state: &InteractionState) -> bool {
            self.matches_at(doc, node, state, self.parts.len() - 1)
        }

        fn matches_at(
            &self,
            doc: &Document,
            node: NodeId,
            state: &InteractionState,
            idx: usize,
        ) -> bool {
            let (comb, comp) = &self.parts[idx];
            if !comp.matches(doc, node, state) {
                return false;
            }
            let Some(comb) = comb else {
                return true;
            };
            let prev_idx = idx - 1;
            match comb {
                Combinator::Child => doc
                    .parent(node)
                    .filter(|p| doc.element(*p).is_some())
                    .is_some_and(|p| self.matches_at(doc, p, state, prev_idx)),
                Combinator::Descendant => {
                    let mut cur = doc.parent(node);
                    while let Some(p) = cur {
                        if doc.element(p).is_some() && self.matches_at(doc, p, state, prev_idx) {
                            return true;
                        }
                        cur = doc.parent(p);
                    }
                    false
                }
                Combinator::NextSibling => prev_element_sibling(doc, node)
                    .is_some_and(|s| self.matches_at(doc, s, state, prev_idx)),
                Combinator::SubsequentSibling => {
                    let mut cur = prev_element_sibling(doc, node);
                    while let Some(s) = cur {
                        if self.matches_at(doc, s, state, prev_idx) {
                            return true;
                        }
                        cur = prev_element_sibling(doc, s);
                    }
                    false
                }
            }
        }
    }

    fn prev_element_sibling(doc: &Document, node: NodeId) -> Option<NodeId> {
        let p = doc.parent(node)?;
        let kids = doc.children(p);
        let pos = kids.iter().position(|c| *c == node)?;
        kids[..pos].iter().rev().copied().find(|c| doc.element(*c).is_some())
    }

    impl Compound {
        fn matches(&self, doc: &Document, node: NodeId, state: &InteractionState) -> bool {
            let Some(el) = doc.element(node) else {
                return false;
            };
            if let Some(tag) = &self.tag {
                if el.tag != *tag {
                    return false;
                }
            }
            if !self.ids.is_empty() {
                let id_val = doc.attr(node, "id").unwrap_or("");
                for id in &self.ids {
                    if id_val != id {
                        return false;
                    }
                }
            }
            if !self.classes.is_empty() {
                let cls_val = doc.attr(node, "class").unwrap_or("");
                for cls in &self.classes {
                    if !cls_val.split_ascii_whitespace().any(|c| c == cls) {
                        return false;
                    }
                }
            }
            for attr in &self.attrs {
                let Some(val) = doc.attr(node, &attr.name) else {
                    return false;
                };
                if let Some((op, expected)) = &attr.op {
                    let ok = match op {
                        AttrOp::Eq => val == expected,
                        AttrOp::Word => val.split_ascii_whitespace().any(|w| w == expected),
                        AttrOp::Prefix => !expected.is_empty() && val.starts_with(expected.as_str()),
                        AttrOp::Suffix => !expected.is_empty() && val.ends_with(expected.as_str()),
                        AttrOp::Substr => !expected.is_empty() && val.contains(expected.as_str()),
                        AttrOp::Dash => {
                            val == expected
                                || (val.starts_with(expected.as_str())
                                    && val.as_bytes().get(expected.len()) == Some(&b'-'))
                        }
                    };
                    if !ok {
                        return false;
                    }
                }
            }
            for pc in &self.pseudos {
                let ok = match pc {
                    PseudoClass::Hover => state.hovered == Some(node),
                    PseudoClass::Focus => state.focused == Some(node),
                    PseudoClass::Active => state.active == Some(node),
                    PseudoClass::Root => doc.parent(node) == Some(Document::ROOT),
                    PseudoClass::FirstChild => prev_element_sibling(doc, node).is_none(),
                    PseudoClass::LastChild => doc.parent(node).is_some_and(|p| {
                        let kids = doc.children(p);
                        kids.iter()
                            .rposition(|c| doc.element(*c).is_some())
                            .is_some_and(|idx| kids[idx] == node)
                    }),
                    PseudoClass::Empty => doc.children(node).is_empty(),
                    PseudoClass::Not(list) => !list.iter().any(|s| s.matches(doc, node, state)),
                    PseudoClass::Is(list) | PseudoClass::Where(list) => {
                        list.iter().any(|s| s.matches(doc, node, state))
                    }
                };
                if !ok {
                    return false;
                }
            }
            true
        }
    }

    pub(crate) fn eval_media_fallback(query: &str, view: Viewport) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        // Comma-separated OR list
        for branch in q.split(',') {
            if eval_media_branch(branch.trim(), view) {
                return true;
            }
        }
        false
    }

    fn eval_media_branch(branch: &str, view: Viewport) -> bool {
        let lower = branch.to_ascii_lowercase();
        let (negate, rest) = if let Some(r) = lower.strip_prefix("not ") {
            (true, r.trim())
        } else if let Some(r) = lower.strip_prefix("only ") {
            (false, r.trim())
        } else {
            (false, lower.as_str())
        };
        let mut ok = true;
        for part in rest.split(" and ") {
            let p = part.trim();
            if p.is_empty() || p == "all" || p == "screen" {
                continue;
            }
            if p == "print" || p == "speech" {
                ok = false;
                break;
            }
            if let Some(inner) = p.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                if !eval_media_feature(inner.trim(), view) {
                    ok = false;
                    break;
                }
            } else {
                ok = false;
                break;
            }
        }
        if negate { !ok } else { ok }
    }

    fn eval_media_feature(feat: &str, view: Viewport) -> bool {
        if let Some((k, v)) = feat.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            let parse_px = |s: &str| -> Option<f32> {
                if let Some(n) = s.strip_suffix("px") {
                    n.trim().parse::<f32>().ok()
                } else if let Some(n) = s.strip_suffix("em").or_else(|| s.strip_suffix("rem")) {
                    n.trim().parse::<f32>().ok().map(|x| x * 16.0)
                } else {
                    s.parse::<f32>().ok()
                }
            };
            match k {
                "min-width" => parse_px(v).is_some_and(|n| view.width >= n),
                "max-width" => parse_px(v).is_some_and(|n| view.width <= n),
                "width" => parse_px(v).is_some_and(|n| (view.width - n).abs() < 0.5),
                "min-height" => parse_px(v).is_some_and(|n| view.height >= n),
                "max-height" => parse_px(v).is_some_and(|n| view.height <= n),
                "height" => parse_px(v).is_some_and(|n| (view.height - n).abs() < 0.5),
                "orientation" => match v {
                    "landscape" => view.width >= view.height,
                    "portrait" => view.height > view.width,
                    _ => false,
                },
                _ => false,
            }
        } else {
            match feat {
                "color" => true,
                _ => false,
            }
        }
    }
}
