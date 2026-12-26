//! XML parsing for network documents served as application/xhtml+xml.
//! The XML parser handles CDATA, element case, namespaces and self-closing
//! non-void elements. It does not resolve external or custom entities.
use anvil_dom::{Document, Element, NodeData};
use roxmltree::{NodeType, ParsingOptions};
use std::borrow::Cow;

const XHTML: &str = "http://www.w3.org/1999/xhtml";

/// A public or system doctype identifies a document type, but loading its
/// DTD is outside this parser. Remove just that prolog token before parsing
/// with DTDs disabled. Internal subsets and malformed declarations fail.
fn prolog(src: &str) -> Option<(Cow<'_, str>, Option<NodeData>)> {
    let mut tail = src.trim_start();
    loop {
        if let Some(rest) = tail.strip_prefix("<?") {
            tail = rest.split_once("?>")?.1.trim_start();
        } else if let Some(rest) = tail.strip_prefix("<!--") {
            tail = rest.split_once("-->")?.1.trim_start();
        } else {
            break;
        }
    }
    let Some(body) = tail.strip_prefix("<!DOCTYPE") else {
        return Some((Cow::Borrowed(src), None));
    };
    if !body.starts_with(char::is_whitespace) {
        return None;
    }
    let mut quoted = None;
    for (i, c) in body.char_indices() {
        if let Some(delimiter) = quoted {
            if delimiter == c {
                quoted = None;
            }
        } else if matches!(c, '\'' | '"') {
            quoted = Some(c);
        } else if c == '[' || c == '<' {
            return None;
        } else if c == '>' {
            let start = src.len() - tail.len();
            let end = src.len() - body.len() + i + 1;
            let d = crate::parse_document(&src[start..end]);
            let token = d.children(Document::ROOT).iter().find_map(|&id| {
                let node = &d.node(id).data;
                matches!(node, NodeData::Doctype { .. }).then(|| node.clone())
            })?;
            let mut xml = String::with_capacity(src.len());
            xml.push_str(&src[..start]);
            xml.push_str(&src[end..]);
            return Some((Cow::Owned(xml), Some(token)));
        }
    }
    None
}

pub fn parse_xhtml(source: &str) -> Option<Document> {
    let (xml, doctype) = prolog(source)?;
    let parsed = roxmltree::Document::parse_with_options(
        &xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
            entity_resolver: None,
        },
    )
    .ok()?;
    let root = parsed.root_element();
    if root.tag_name().namespace() != Some(XHTML) || root.tag_name().name() != "html" {
        return None;
    }
    let mut doc = Document::new();
    if let Some(data) = doctype {
        let id = doc.create(data);
        doc.append(Document::ROOT, id);
    }
    let mut pending = Vec::new();
    pending.extend(
        parsed
            .root()
            .children()
            .rev()
            .map(|node| (node, Document::ROOT, 1)),
    );
    while let Some((node, parent, depth)) = pending.pop() {
        if depth > 512 {
            return None;
        }
        let mut namespaces = Vec::new();
        let data = match node.node_type() {
            NodeType::Root => continue,
            NodeType::PI => {
                let pi = node.pi()?;
                let id = doc.create_instruction(pi.target, pi.value.unwrap_or(""));
                doc.append(parent, id);
                continue;
            }
            NodeType::Comment => NodeData::Comment(node.text().unwrap_or("").into()),
            NodeType::Text => NodeData::Text(node.text().unwrap_or("").into()),
            NodeType::Element => {
                let ns = match node.tag_name().namespace() {
                    Some(XHTML) => "html",
                    Some("http://www.w3.org/2000/svg") => "svg",
                    Some("http://www.w3.org/1998/Math/MathML") => "mathml",
                    _ => "xml",
                };
                let tag = node.tag_name().name().to_string();
                let mut attrs = Vec::new();
                for binding in node.namespaces() {
                    if node
                        .parent()
                        .and_then(|p| p.lookup_namespace_uri(binding.name()))
                        == Some(binding.uri())
                    {
                        continue;
                    }
                    let key = binding
                        .name()
                        .map_or_else(|| "xmlns".to_string(), |p| format!("xmlns:{p}"));
                    namespaces.push((key.clone(), "http://www.w3.org/2000/xmlns/"));
                    attrs.push((key, binding.uri().into()));
                }
                for attr in node.attributes() {
                    let key = match attr.namespace() {
                        Some("http://www.w3.org/XML/1998/namespace") => {
                            format!("xml:{}", attr.name())
                        }
                        Some(uri) => {
                            format!("{}:{}", node.lookup_prefix(uri).unwrap_or(""), attr.name())
                        }
                        None => attr.name().into(),
                    };
                    if let Some(ns) = attr.namespace() { namespaces.push((key.clone(), ns)); }
                    attrs.push((key, attr.value().into()));
                }
                let template = if ns == "html" && tag == "template" {
                    Some(doc.create(NodeData::Fragment))
                } else {
                    None
                };
                NodeData::Element(Element {
                    tag,
                    ns,
                    attrs,
                    template,
                    ..Default::default()
                })
            }
        };
        let id = doc.create(data);
        for (name, ns) in namespaces { doc.set_attr_namespace(id, &name, ns); }
        doc.append(parent, id);
        let target = doc.element(id).and_then(|e| e.template).unwrap_or(id);
        pending.extend(
            node.children()
                .rev()
                .map(|child| (child, target, depth + 1)),
        );
    }
    Some(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xhtml_parses_cdata_and_self_closing_elements_without_changing_html() {
        let raw = r#"<?xml version="1.0"?><!DOCTYPE html PUBLIC "sample" "about:legacy-compat">
            <html xmlns="http://www.w3.org/1999/xhtml"><head>
            <style><![CDATA[div > p {color:green}]]></style></head>
            <body><div/><p xml:lang="en">a &amp; b</p></body></html>"#;
        let d = parse_xhtml(raw).unwrap();
        assert_eq!(
            d.text_content(d.find_tag("style").unwrap()),
            "div > p {color:green}"
        );
        assert_eq!(d.parent(d.find_tag("p").unwrap()), d.find_tag("body"));
        assert_eq!(d.attr(d.find_tag("p").unwrap(), "xml:lang"), Some("en"));
        let html = crate::parse_document(raw);
        assert!(html
            .text_content(html.find_tag("style").unwrap())
            .starts_with("<![CDATA["));
    }

    #[test]
    fn malformed_xml_and_custom_entities_are_not_reparsed_as_html() {
        assert!(parse_xhtml(r#"<html xmlns="http://www.w3.org/1999/xhtml"><p></html>"#).is_none());
        assert!(parse_xhtml(r#"<!DOCTYPE html [<!ENTITY example "hello">]><html xmlns="http://www.w3.org/1999/xhtml">&example;</html>"#).is_none());
    }
}
