use anvil_dom::Document;
use anvil_html::{parse_detached_document, parse_document, parse_fragment};
use anvil_types::NodeId;

const MARKUP: &str = "<section><div><form id=f></div><aside><input id=i></aside></form></section>";

fn ids(doc: &Document, root: NodeId) -> (NodeId, NodeId) {
    (
        doc.find_by_id(root, "f").unwrap(),
        doc.find_by_id(root, "i").unwrap(),
    )
}

#[test]
fn parser_pointer_is_specific_to_documents_and_not_templates_or_fragments() {
    let mut doc = parse_document(MARKUP);
    let (form, input) = ids(&doc, Document::ROOT);
    assert!(!doc.is_ancestor(form, input));
    assert_eq!(doc.parser_form_owner(input), Some(form));
    let (detached, _) = parse_detached_document(&mut doc, MARKUP, false);
    let (other_form, other_input) = ids(&doc, detached);
    assert_eq!(doc.parser_form_owner(other_input), Some(other_form));
    let context = doc.create_element("div");
    let fragment = parse_fragment(&mut doc, MARKUP, context);
    let (_, fragment_input) = ids(&doc, fragment);
    assert_eq!(doc.parser_form_owner(fragment_input), None);
    let template_doc = parse_document(&format!("<template>{MARKUP}</template>"));
    let root = template_doc
        .element(template_doc.find_tag("template").unwrap())
        .unwrap()
        .template
        .unwrap();
    let (_, template_input) = ids(&template_doc, root);
    assert_eq!(template_doc.parser_form_owner(template_input), None);
}

#[test]
fn removal_of_either_endpoint_or_ancestor_breaks_association_permanently() {
    for connected in [true, false] {
        for tag in ["div", "aside", "form", "input", "section"] {
            let mut doc = if connected {
                parse_document(MARKUP)
            } else {
                Document::new()
            };
            let root = if connected {
                Document::ROOT
            } else {
                parse_detached_document(&mut doc, MARKUP, false).0
            };
            let (form, input) = ids(&doc, root);
            let node = doc.find_by_tag(root, tag, true)[0];
            let parent = doc.parent(node).unwrap();
            assert_eq!(doc.parser_form_owner(input), Some(form));
            doc.detach(node);
            doc.append(parent, node);
            assert_eq!(doc.parser_form_owner(input), None, "moved {tag}");
        }
    }
}

#[test]
fn explicit_override_and_metadata_do_not_change_selector_tracking() {
    let mut doc = parse_document(MARKUP);
    let (form, input) = ids(&doc, Document::ROOT);
    let script = doc.create_element("script");
    doc.append(Document::ROOT, script);
    let versions = |d: &Document| {
        (
            d.version(),
            d.style_version(),
            d.sheet_version(),
            d.render_version(),
        )
    };
    let before = versions(&doc);
    doc.set_parser_form_owner(input, form);
    doc.mark_script_started(script);
    doc.mark_script_started(input);
    assert_eq!(versions(&doc), before);
    assert!(doc.element(script).unwrap().script_started);
    assert!(!doc.element(input).unwrap().script_started);
    assert!(!doc.is_checked(script));
    doc.set_attr(input, "form", "");
    assert_eq!(doc.parser_form_owner(input), None);
    doc.remove_attr(input, "form");
    assert_eq!(doc.parser_form_owner(input), None);
    assert!(doc.style_version() > before.1);
}
