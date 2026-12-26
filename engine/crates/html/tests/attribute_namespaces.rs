use anvil_dom::Document;
use anvil_html::{parse_document, serialize};

#[test]
fn parsed_foreign_attributes_preserve_namespaces_and_serialization() {
    let mut doc = parse_document(r##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><use href="#local" xlink:href="#other"/></svg>"##);
    let svg = doc.find_tag("svg").unwrap();
    let node = doc.find_tag("use").unwrap();
    assert_eq!(doc.attr_namespace(svg, "xmlns:xlink"), Some("http://www.w3.org/2000/xmlns/"));
    assert_eq!(doc.attr_namespace(node, "xlink:href"), Some("http://www.w3.org/1999/xlink"));
    assert_eq!(doc.attr_namespace(node, "href"), None);
    doc.set_attr(svg, "alt:lang", "es");
    let before = doc.style_version();
    doc.set_attr_namespace(svg, "alt:lang", "http://www.w3.org/XML/1998/namespace");
    assert!(doc.style_version() > before);
    assert_eq!(doc.attr(svg, "alt:lang"), Some("es"));
    assert!(serialize(&doc, Document::ROOT, false).contains("xml:lang=\"es\""));
    doc.remove_attr(svg, "alt:lang");
    assert_eq!(doc.attr_namespace(svg, "alt:lang"), None);
}
