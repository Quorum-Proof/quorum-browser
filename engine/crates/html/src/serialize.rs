use anvil_dom::{Document, Element, NodeData};
use anvil_types::NodeId;

/// Iterative HTML serializer following WHATWG HTML Living Standard §13.3.
pub(crate) fn serialize_node(doc: &Document, node: NodeId, include_self: bool, scripting: bool) -> String {
    let Some(root) = doc.get(node) else {
        return String::new();
    };

    let mut out = String::new();
    let mut stack: Vec<Frame<'_>> = Vec::new();

    if include_self {
        stack.push(Frame::Visit(node));
    } else {
        if matches!(&root.data, NodeData::Element(e) if is_html_void_element(e)) {
            return out;
        }
        // WHATWG §13.3 step 1: serializing an HTML <template>'s children serializes its template contents.
        let container = match &root.data {
            NodeData::Element(e) if e.ns == "html" && e.tag == "template" => {
                e.template.unwrap_or(node)
            }
            _ => node,
        };
        push_children(&mut stack, doc.children(container));
    }

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::EndTag(tag) => {
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
            Frame::Visit(id) => {
                let Some(n) = doc.get(id) else { continue };
                match &n.data {
                    NodeData::Document | NodeData::Fragment => {
                        push_children(&mut stack, &n.children);
                    }
                    NodeData::Doctype { name, .. } => {
                        out.push_str("<!DOCTYPE ");
                        out.push_str(name);
                        out.push('>');
                    }
                    NodeData::Comment(text) => {
                        if let Some(target) = doc.instruction_target(id) {
                            out.push_str("<?");
                            out.push_str(target);
                            out.push(' ');
                            out.push_str(text);
                            out.push_str("?>");
                            continue;
                        }
                        out.push_str("<!--");
                        out.push_str(text);
                        out.push_str("-->");
                    }
                    NodeData::Text(text) => {
                        if parent_is_raw_text(doc, id, scripting) {
                            out.push_str(text);
                        } else {
                            write_escaped(&mut out, text, false);
                        }
                    }
                    NodeData::Element(elem) => {
                        out.push('<');
                        out.push_str(&elem.tag);
                        for (name, value) in &elem.attrs {
                            out.push(' ');
                            let local = name.split_once(':').map_or(name.as_str(), |(_, l)| l);
                            let prefix = match doc.attr_namespace(id, name) {
                                Some("http://www.w3.org/XML/1998/namespace") => Some("xml:"),
                                Some("http://www.w3.org/2000/xmlns/") if local != "xmlns" => Some("xmlns:"),
                                Some("http://www.w3.org/1999/xlink") => Some("xlink:"),
                                _ => None,
                            };
                            if let Some(prefix) = prefix {
                                out.push_str(prefix);
                                out.push_str(local);
                            } else {
                                out.push_str(name);
                            }
                            out.push_str("=\"");
                            write_escaped(&mut out, value, true);
                            out.push('"');
                        }
                        out.push('>');

                        if is_html_void_element(elem) {
                            continue;
                        }

                        stack.push(Frame::EndTag(&elem.tag));
                        if elem.ns == "html" && elem.tag == "template" {
                            if let Some(tpl) = elem.template {
                                push_children(&mut stack, doc.children(tpl));
                            }
                        } else {
                            push_children(&mut stack, &n.children);
                        }
                    }
                }
            }
        }
    }

    out
}

enum Frame<'a> {
    Visit(NodeId),
    EndTag(&'a str),
}

fn push_children(stack: &mut Vec<Frame<'_>>, children: &[NodeId]) {
    for &child in children.iter().rev() {
        stack.push(Frame::Visit(child));
    }
}

/// Elements in the HTML namespace whose children are omitted and that have no end tag per §13.3.
fn is_html_void_element(elem: &Element) -> bool {
    elem.ns == "html"
        && matches!(
            elem.tag.as_str(),
            "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "br"
                | "col"
                | "embed"
                | "frame"
                | "hr"
                | "img"
                | "input"
                | "keygen"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        )
}

/// Elements in the HTML namespace whose Text children are emitted unescaped per §13.3.
fn parent_is_raw_text(doc: &Document, node: NodeId, scripting: bool) -> bool {
    let Some(parent_id) = doc.parent(node) else {
        return false;
    };
    let Some(parent) = doc.element(parent_id) else {
        return false;
    };
    if parent.tag == "noscript" { return scripting && parent.ns == "html"; }
    parent.ns == "html"
        && matches!(
            parent.tag.as_str(),
            "style"
                | "script"
                | "xmp"
                | "iframe"
                | "noembed"
                | "noframes"
                | "plaintext"
        )
}

/// WHATWG §13.3 "escaping a string".
fn write_escaped(out: &mut String, text: &str, attr_mode: bool) {
    let mut last = 0;
    for (idx, ch) in text.char_indices() {
        let replacement = match ch {
            '&' => "&amp;",
            '\u{00A0}' => "&nbsp;",
            '"' if attr_mode => "&quot;",
            '<' => "&lt;",
            '>' => "&gt;",
            _ => continue,
        };
        out.push_str(&text[last..idx]);
        out.push_str(replacement);
        last = idx + ch.len_utf8();
    }
    out.push_str(&text[last..]);
}
