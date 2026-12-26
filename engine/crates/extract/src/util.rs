//! Shared DOM, URL, whitespace and Unicode sanitization helpers.
use anvil_dom::{Document, NodeData};
use anvil_types::NodeId;
use url::Url;

pub(crate) const MAX_DEPTH: usize = 512;

pub(crate) fn attr_ci<'a>(doc: &'a Document, id: NodeId, name: &str) -> Option<&'a str> {
    let elem = doc.element(id)?;
    if let Some((_, v)) = elem.attrs.iter().find(|(k, _)| k == name) {
        return Some(v.as_str());
    }
    elem.attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn has_attr_ci(doc: &Document, id: NodeId, name: &str) -> bool {
    attr_ci(doc, id, name).is_some()
}

pub(crate) fn is_non_content_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "noscript" | "template" | "head" | "meta" | "link" | "title" | "base"
    )
}

pub(crate) fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "caption"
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
            | "html"
            | "legend"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "search"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

pub(crate) fn is_paragraph_tag(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "ul" | "ol" | "table"
            | "figure" | "hr"
    )
}

pub(crate) fn resolve_url(base_url: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !base_url.trim().is_empty() {
        if let Ok(base) = Url::parse(base_url.trim()) {
            if let Ok(joined) = base.join(trimmed) {
                return Some(joined.to_string());
            }
        }
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        return Some(parsed.to_string());
    }
    Some(trimmed.to_string())
}

pub(crate) fn is_dangerous_scheme(url: &str) -> bool {
    let cleaned: String = url
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect();
    let lower = cleaned.to_ascii_lowercase();
    lower.starts_with("javascript:") || lower.starts_with("vbscript:")
}

/// Drops zero-width, bidi-override, Unicode Tag (U+E0000..=U+E007F), variation-selector
/// smuggling (U+E0100..=U+E01EF), invisible fillers, and non-whitespace control characters.
pub(crate) fn sanitize_unicode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_invisible_injection_char(c) {
            continue;
        }
        out.push(c);
    }
    out
}

pub(crate) fn is_invisible_injection_char(c: char) -> bool {
    let code = c as u32;
    matches!(
        code,
        // C0 controls except \t (0x09), \n (0x0A), \x0C (FF), \r (0x0D)
        0x0000..=0x0008
            | 0x000B
            | 0x000E..=0x001F
            // DEL and C1 controls
            | 0x007F..=0x009F
            // Soft hyphen
            | 0x00AD
            // Combining grapheme joiner
            | 0x034F
            // Arabic letter mark
            | 0x061C
            // Hangul fillers
            | 0x115F..=0x1160
            | 0x3164
            | 0xFFA0
            // Khmer inherent vowels
            | 0x17B4..=0x17B5
            // Mongolian vowel separator
            | 0x180E
            // Zero-width spaces, joiners, LRM/RLM
            | 0x200B..=0x200F
            // Bidi embedding/override/pop
            | 0x202A..=0x202E
            // Word joiner & invisible math operators
            | 0x2060..=0x2064
            // Bidi isolates
            | 0x2066..=0x2069
            // BOM / ZWNBSP
            | 0xFEFF
            // Unicode Tags block (classic hidden prompt injection)
            | 0xE0000..=0xE007F
            // Variation Selectors Supplement (byte smuggling)
            | 0xE0100..=0xE01EF
    )
}

pub(crate) fn is_css_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

pub(crate) fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for c in s.chars() {
        if is_css_ws(c) || c == '\u{00A0}' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(c);
            prev_ws = false;
        }
    }
    out
}

pub(crate) fn find_body(doc: &Document) -> NodeId {
    if let Some(body) = doc.find_tag("body") {
        return body;
    }
    Document::ROOT
}

pub(crate) fn node_text_simple(doc: &Document, root: NodeId, sanitize: bool) -> String {
    let mut out = String::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        match &node.data {
            NodeData::Text(t) => {
                if sanitize {
                    out.push_str(&sanitize_unicode(t));
                } else {
                    out.push_str(t);
                }
            }
            NodeData::Element(e) => {
                if is_non_content_tag(&e.tag) {
                    continue;
                }
                if e.tag == "br" {
                    out.push(' ');
                    continue;
                }
                for &child in node.children.iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
            NodeData::Document | NodeData::Fragment => {
                for &child in node.children.iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
            NodeData::Doctype { .. } | NodeData::Comment(_) => {}
        }
    }
    collapse_ws(&out).trim().to_string()
}

pub(crate) fn find_descendant_by_id(doc: &Document, target_id: &str) -> Option<NodeId> {
    if target_id.is_empty() {
        return None;
    }
    let mut stack = vec![(Document::ROOT, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        if let NodeData::Element(_) = &node.data {
            if attr_ci(doc, id, "id") == Some(target_id) {
                return Some(id);
            }
        }
        for &child in node.children.iter().rev() {
            stack.push((child, depth + 1));
        }
    }
    None
}
