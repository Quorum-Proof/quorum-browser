use anvil_dom::{Document, NodeData};
use anvil_html::{parse_document, parse_fragment, parse_xhtml, serialize};

#[test]
fn instruction_target_data_and_real_comments_remain_distinct() {
    let mut doc = Document::new();
    let div = doc.create_element("div");
    let frag = parse_fragment(&mut doc, "<?foo  bar??><!--?foo bar?--><?xml v?><?_name_2?>", div);
    let nodes = doc.children(frag);
    assert_eq!(nodes.len(), 4);
    assert_eq!(doc.instruction_target(nodes[0]), Some("foo"));
    assert_eq!(doc.instruction_target(nodes[1]), None);
    assert_eq!(doc.instruction_target(nodes[2]), None);
    assert_eq!(doc.instruction_target(nodes[3]), Some("_name_2"));
    assert_eq!(doc.text_content(frag), "");
    assert_eq!(serialize(&doc, frag, false), "<?foo bar??><!--?foo bar?--><!--?xml v?--><?_name_2 ?>");
}

#[test]
fn processing_data_is_inert_and_truncated_tokens_do_not_create_nodes() {
    let mut doc = parse_document("<?proc data?><div>before<?note a\r\nb?>after</div>");
    assert_eq!(doc.instruction_target(doc.children(Document::ROOT)[0]), Some("proc"));
    let div = doc.find_tag("div").unwrap();
    assert_eq!(doc.text_content(div), "beforeafter");
    let instruction = doc.children(div)[1];
    doc.set_text(instruction,"updated");
    assert_eq!(serialize(&doc, div, false), "before<?note updated?>after");
    for fragment in ["x<?", "x<?a", "x<?a   ", "x<?a b?", "x<?valid"] {
        let parsed = parse_fragment(&mut doc, fragment, div);
        assert_eq!(doc.children(parsed).len(), 1, "{fragment}");
        assert_eq!(doc.text_content(parsed), "x");
    }
    let script = parse_document("<script>let text='<?pi literal?>';</script>");
    assert_eq!(script.text_content(script.find_tag("script").unwrap()), "let text='<?pi literal?>';");
}

#[test]
fn xhtml_and_html_serialization_agree_on_instructions_and_void_contexts() {
    let mut doc = parse_xhtml(r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><?note text?></body></html>"#).unwrap();
    assert_eq!(serialize(&doc, doc.find_tag("body").unwrap(), false), "<?note text?>");
    let br = doc.create_element("br");
    let invisible = doc.create(NodeData::Text("hidden".into()));
    doc.append(br, invisible);
    assert_eq!(serialize(&doc, br, false), "");
    assert_eq!(serialize(&doc, br, true), "<br>");
    assert_eq!(doc.text_content(br), "hidden");
}
