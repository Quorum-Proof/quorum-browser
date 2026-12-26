use anvil_dom::{Document, Element, NodeData};
use anvil_html::{
    decode, parse_document, parse_document_with_scripting, parse_fragment,
    parse_fragment_with_scripting, serialize,
};
use anvil_types::NodeId;

/// Dumps a Document or Fragment subtree in html5lib tree format for exact structural assertions.
fn dump_tree(doc: &Document, root: NodeId) -> String {
    let mut lines = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = Vec::new();
    for &c in doc.children(root).iter().rev() {
        stack.push((c, 0));
    }

    while let Some((id, depth)) = stack.pop() {
        let indent = "  ".repeat(depth);
        match &doc.node(id).data {
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => {
                if !public_id.is_empty() || !system_id.is_empty() {
                    lines.push(format!(
                        "| {indent}<!DOCTYPE {name} \"{public_id}\" \"{system_id}\">"
                    ));
                } else {
                    lines.push(format!("| {indent}<!DOCTYPE {name}>"));
                }
            }
            NodeData::Comment(text) => {
                lines.push(format!("| {indent}<!-- {text} -->"));
            }
            NodeData::Text(text) => {
                lines.push(format!("| {indent}\"{text}\""));
            }
            NodeData::Element(e) => {
                let tag = match e.ns {
                    "svg" => format!("svg {}", e.tag),
                    "mathml" => format!("math {}", e.tag),
                    _ => e.tag.clone(),
                };
                lines.push(format!("| {indent}<{tag}>"));
                let mut attrs: Vec<(String, &str)> = e
                    .attrs
                    .iter()
                    .map(|(k, v)| (format_attr_for_dump(e.ns, k), v.as_str()))
                    .collect();
                attrs.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
                let attr_indent = "  ".repeat(depth + 1);
                for (k, v) in attrs {
                    lines.push(format!("| {attr_indent}{k}=\"{v}\""));
                }
                if e.ns == "html" && e.tag == "template" {
                    if let Some(tpl) = e.template {
                        lines.push(format!("| {attr_indent}content"));
                        for &c in doc.children(tpl).iter().rev() {
                            stack.push((c, depth + 2));
                        }
                    }
                } else {
                    for &c in doc.children(id).iter().rev() {
                        stack.push((c, depth + 1));
                    }
                }
            }
            NodeData::Document | NodeData::Fragment => {
                for &c in doc.children(id).iter().rev() {
                    stack.push((c, depth));
                }
            }
        }
    }
    lines.join("\n")
}

fn format_attr_for_dump(ns: &str, name: &str) -> String {
    if ns == "svg" || ns == "mathml" {
        match name {
            "xlink:actuate" => "xlink actuate".into(),
            "xlink:arcrole" => "xlink arcrole".into(),
            "xlink:href" => "xlink href".into(),
            "xlink:role" => "xlink role".into(),
            "xlink:show" => "xlink show".into(),
            "xlink:title" => "xlink title".into(),
            "xlink:type" => "xlink type".into(),
            "xml:lang" => "xml lang".into(),
            "xml:space" => "xml space".into(),
            "xmlns" => "xmlns xmlns".into(),
            "xmlns:xlink" => "xmlns xlink".into(),
            other => other.into(),
        }
    } else {
        name.into()
    }
}

fn assert_tree(case_name: &str, html: &str, expected: &str) {
    let doc = parse_document(html);
    let actual = dump_tree(&doc, Document::ROOT);
    assert_eq!(
        actual,
        expected.trim(),
        "tree mismatch in case `{case_name}` for input:\n{html}"
    );
}

fn assert_tree_noscript(case_name: &str, html: &str, expected: &str) {
    let doc = parse_document_with_scripting(html, false);
    let actual = dump_tree(&doc, Document::ROOT);
    assert_eq!(
        actual,
        expected.trim(),
        "tree mismatch (script-off) in case `{case_name}` for input:\n{html}"
    );
}

#[test]
fn broken_markup_65_cases() {
    // 1. Adoption agency: classic misnested b/i
    assert_tree(
        "01_aaa_misnested_b_i",
        "<b><i>foo</b>bar</i>",
        r#"
| <html>
|   <head>
|   <body>
|     <b>
|       <i>
|         "foo"
|     <i>
|       "bar"
"#,
    );

    // 2. Adoption agency: inside p
    assert_tree(
        "02_aaa_inside_p",
        "<p><b>1<i>2</b>3</i></p>",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       <b>
|         "1"
|         <i>
|           "2"
|       <i>
|         "3"
"#,
    );

    // 3. Adoption agency: nested anchors
    assert_tree(
        "03_aaa_nested_anchor",
        "<a href=\"1\">a<a href=\"2\">b</a>c</a>",
        r#"
| <html>
|   <head>
|   <body>
|     <a>
|       href="1"
|       "a"
|     <a>
|       href="2"
|       "b"
|     "c"
"#,
    );

    // 4. Adoption agency: formatting across block p
    assert_tree(
        "04_aaa_across_p",
        "<b><p>foo</b>bar</p>",
        r#"
| <html>
|   <head>
|   <body>
|     <b>
|     <p>
|       <b>
|         "foo"
|       "bar"
"#,
    );

    // 5. Adoption agency: formatting across div and p (2-iteration outer loop clones <b> into <div> and <p>)
    assert_tree(
        "05_aaa_across_div_p",
        "<b><div><p>a</b>b</p></div>",
        r#"
| <html>
|   <head>
|   <body>
|     <b>
|     <div>
|       <b>
|       <p>
|         <b>
|           "a"
|         "b"
"#,
    );

    // 6. Adoption agency: triple nested formatting
    assert_tree(
        "06_aaa_triple_formatting",
        "<i><b><u>1</i>2</b>3</u>",
        r#"
| <html>
|   <head>
|   <body>
|     <i>
|       <b>
|         <u>
|           "1"
|     <b>
|       <u>
|         "2"
|     <u>
|       "3"
"#,
    );

    // 7. Adoption agency: formatting with attributes cloned
    assert_tree(
        "07_aaa_clones_attrs",
        "<b class=\"hi\"><p>1</b>2</p>",
        r#"
| <html>
|   <head>
|   <body>
|     <b>
|       class="hi"
|     <p>
|       <b>
|         class="hi"
|         "1"
|       "2"
"#,
    );

    // 8. Adoption agency: Noah's Ark clause (caps identical active formatting elements at 3)
    assert_tree(
        "08_aaa_noahs_ark",
        "<p><b><b><b><b>x</p><p>y</p>",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       <b>
|         <b>
|           <b>
|             <b>
|               "x"
|     <p>
|       <b>
|         <b>
|           <b>
|             "y"
"#,
    );

    // 9. Adoption agency: anchor closed inside bold
    assert_tree(
        "09_aaa_anchor_in_bold",
        "<a href=\"x\"><b>1</a>2</b>",
        r#"
| <html>
|   <head>
|   <body>
|     <a>
|       href="x"
|       <b>
|         "1"
|     <b>
|       "2"
"#,
    );

    // 10. Adoption agency: nobr closes prior nobr
    assert_tree(
        "10_aaa_nested_nobr",
        "<nobr>a<nobr>b</nobr>",
        r#"
| <html>
|   <head>
|   <body>
|     <nobr>
|       "a"
|     <nobr>
|       "b"
"#,
    );

    // 11. Adoption agency: strike across block and bold (second AAA leaves empty <b> before <p>)
    assert_tree(
        "11_aaa_strike_block",
        "<s><b><p>1</s>2</b>3</p>",
        r#"
| <html>
|   <head>
|   <body>
|     <s>
|       <b>
|     <b>
|     <p>
|       <b>
|         <s>
|           "1"
|         "2"
|       "3"
"#,
    );

    // 12. Adoption agency: em/b/i overlap
    assert_tree(
        "12_aaa_em_b_i",
        "<em><b><i>a</em>b</b>c</i>",
        r#"
| <html>
|   <head>
|   <body>
|     <em>
|       <b>
|         <i>
|           "a"
|     <b>
|       <i>
|         "b"
|     <i>
|       "c"
"#,
    );

    // 13. Foster parenting: bare text in table
    assert_tree(
        "13_foster_text_in_table",
        "<table>foo<tr><td>bar</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     "foo"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "bar"
"#,
    );

    // 14. Foster parenting: div inside table
    assert_tree(
        "14_foster_div_in_table",
        "<table><div>foster</div><tr><td>cell</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <div>
|       "foster"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "cell"
"#,
    );

    // 15. Foster parenting: formatting element in table
    assert_tree(
        "15_foster_bold_in_table",
        "<table><b>bold</b><tr><td>cell</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <b>
|       "bold"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "cell"
"#,
    );

    // 16. Foster parenting: text inside tr
    assert_tree(
        "16_foster_text_in_tr",
        "<table><tr>text</tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     "text"
|     <table>
|       <tbody>
|         <tr>
"#,
    );

    // 17. Foster parenting: p inside tbody
    assert_tree(
        "17_foster_p_in_tbody",
        "<table><tbody><p>para</p><tr><td>x</td></tr></tbody></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       "para"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 18. Foster parenting: non-hidden input fostered
    assert_tree(
        "18_foster_visible_input",
        "<table><input type=\"text\"><tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <input>
|       type="text"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 19. Table special case: hidden input stays inside table
    assert_tree(
        "19_table_hidden_input_not_fostered",
        "<table><input type=\"hidden\"><tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <input>
|         type="hidden"
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 20. Table special case: comment is NOT fostered
    assert_tree(
        "20_table_comment_not_fostered",
        "<table><!-- note --><tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <!--  note  -->
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 21. Table special case: whitespace-only text stays in table
    assert_tree(
        "21_table_whitespace_stays",
        "<table>  <tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       "  "
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 22. Foster parenting: whitespace mixed with text is fostered together
    assert_tree(
        "22_foster_mixed_ws_and_text",
        "<table>  abc  <tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     "  abc  "
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 23. Table + template: template stays in table, contents NOT fostered
    assert_tree(
        "23_table_template_not_fostered",
        "<table><template><div>in tpl</div></template><tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <template>
|         content
|           <div>
|             "in tpl"
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 24. Nested table foster parenting fosters before inner table inside td
    assert_tree(
        "24_nested_table_foster",
        "<table><tr><td><table>bad<tr><td>inner</td></tr></table></td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "bad"
|             <table>
|               <tbody>
|                 <tr>
|                   <td>
|                     "inner"
"#,
    );

    // 25. Form directly inside table is self-closing in tree builder
    assert_tree(
        "25_table_form_special",
        "<table><form id=\"f\"><input type=\"hidden\"></form><tr><td>a</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <form>
|         id="f"
|       <input>
|         type="hidden"
|       <tbody>
|         <tr>
|           <td>
|             "a"
"#,
    );

    // 26. Implicit p closing
    assert_tree(
        "26_implicit_p_close",
        "<p>one<p>two<p>three",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       "one"
|     <p>
|       "two"
|     <p>
|       "three"
"#,
    );

    // 27. Block inside p + stray </p> creates empty <p>
    assert_tree(
        "27_p_closed_by_div_and_stray_end_p",
        "<p><div>block</div></p>",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|     <div>
|       "block"
|     <p>
"#,
    );

    // 28. Unclosed nested li
    assert_tree(
        "28_unclosed_nested_li",
        "<ul><li>a<li>b<ul><li>c</ul><li>d</ul>",
        r#"
| <html>
|   <head>
|   <body>
|     <ul>
|       <li>
|         "a"
|       <li>
|         "b"
|         <ul>
|           <li>
|             "c"
|       <li>
|         "d"
"#,
    );

    // 29. Unclosed dt/dd
    assert_tree(
        "29_unclosed_dt_dd",
        "<dl><dt>term<dd>def<dt>t2<dd>d2</dl>",
        r#"
| <html>
|   <head>
|   <body>
|     <dl>
|       <dt>
|         "term"
|       <dd>
|         "def"
|       <dt>
|         "t2"
|       <dd>
|         "d2"
"#,
    );

    // 30. Implicit tbody and tr in table
    assert_tree(
        "30_table_implicit_tbody_tr",
        "<table><td>a<td>b<tr><td>c</table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             "a"
|           <td>
|             "b"
|         <tr>
|           <td>
|             "c"
"#,
    );

    // 31. Mismatched heading end tag closes open heading
    assert_tree(
        "31_mismatched_headings",
        "<h1>one<h2>two</h3>",
        r#"
| <html>
|   <head>
|   <body>
|     <h1>
|       "one"
|     <h2>
|       "two"
"#,
    );

    // 32. Unclosed select / option / optgroup
    assert_tree(
        "32_unclosed_select_options",
        "<select><option>1<option>2<optgroup label=\"g\"><option>3</select>",
        r#"
| <html>
|   <head>
|   <body>
|     <select>
|       <option>
|         "1"
|       <option>
|         "2"
|       <optgroup>
|         label="g"
|         <option>
|           "3"
"#,
    );

    // 33. Implicit colgroup around col
    assert_tree(
        "33_implicit_colgroup",
        "<table><col><col><tr><td>x</td></tr></table>",
        r#"
| <html>
|   <head>
|   <body>
|     <table>
|       <colgroup>
|         <col>
|         <col>
|       <tbody>
|         <tr>
|           <td>
|             "x"
"#,
    );

    // 34. Button closes prior button
    assert_tree(
        "34_nested_button_closes_previous",
        "<button>a<button>b</button>",
        r#"
| <html>
|   <head>
|   <body>
|     <button>
|       "a"
|     <button>
|       "b"
"#,
    );

    // 35. Nested form ignored
    assert_tree(
        "35_nested_form_ignored",
        "<form id=\"1\"><form id=\"2\"><input></form></form>",
        r#"
| <html>
|   <head>
|   <body>
|     <form>
|       id="1"
|       <input>
"#,
    );

    // 36. Body content inside head closes head
    assert_tree(
        "36_p_in_head_breaks_to_body",
        "<head><title>T</title><p>body</p></head>",
        r#"
| <html>
|   <head>
|     <title>
|       "T"
|   <body>
|     <p>
|       "body"
"#,
    );

    // 37. Duplicate body merges missing attributes without overwriting existing ones
    assert_tree(
        "37_duplicate_body_merges_attrs",
        "<html><body class=\"a\"><body class=\"b\" id=\"x\">hi</body></html>",
        r#"
| <html>
|   <head>
|   <body>
|     class="a"
|     id="x"
|     "hi"
"#,
    );

    // 38. Duplicate html merges missing attributes
    assert_tree(
        "38_duplicate_html_merges_attrs",
        "<html lang=\"en\"><html lang=\"fr\" dir=\"ltr\"><body>hi</body></html>",
        r#"
| <html>
|   dir="ltr"
|   lang="en"
|   <head>
|   <body>
|     "hi"
"#,
    );

    // 39. Frameset replaces empty body
    assert_tree(
        "39_frameset_replaces_body",
        "<frameset><frame><noframes>nf</noframes></frameset>",
        r#"
| <html>
|   <head>
|   <frameset>
|     <frame>
|     <noframes>
|       "nf"
"#,
    );

    // 40. Ruby auto-closing rt/rp
    assert_tree(
        "40_ruby_rt_rp",
        "<ruby>base<rp>(<rt>top<rp>)</ruby>",
        r#"
| <html>
|   <head>
|   <body>
|     <ruby>
|       "base"
|       <rp>
|         "("
|       <rt>
|         "top"
|       <rp>
|         ")"
"#,
    );

    // 41. Pre strips single leading LF, keeps second
    assert_tree(
        "41_pre_leading_lf",
        "<pre>\n\nline</pre>",
        "| <html>\n|   <head>\n|   <body>\n|     <pre>\n|       \"\nline\"",
    );

    // 42. Template contents live in Element.template fragment
    assert_tree(
        "42_template_basic",
        "<template><p>inside</p></template>",
        r#"
| <html>
|   <head>
|     <template>
|       content
|         <p>
|           "inside"
|   <body>
"#,
    );

    // 43. Template with bare td (no synthetic table/tbody/tr!)
    assert_tree(
        "43_template_bare_td",
        "<template><td>cell</td></template>",
        r#"
| <html>
|   <head>
|     <template>
|       content
|         <td>
|           "cell"
|   <body>
"#,
    );

    // 44. Template with bare tr and col
    assert_tree(
        "44_template_bare_tr",
        "<template><tr><td>a</td></tr></template>",
        r#"
| <html>
|   <head>
|     <template>
|       content
|         <tr>
|           <td>
|             "a"
|   <body>
"#,
    );

    // 45. Nested templates
    assert_tree(
        "45_nested_templates",
        "<div><template><template><span>deep</span></template></template></div>",
        r#"
| <html>
|   <head>
|   <body>
|     <div>
|       <template>
|         content
|           <template>
|             content
|               <span>
|                 "deep"
"#,
    );

    // 46. SVG namespace, camelCase tags and attributes, foreignObject integration point
    assert_tree(
        "46_svg_case_and_foreignobject",
        "<svg viewbox=\"0 0 10 10\" preserveaspectratio=\"none\"><lineargradient gradientunits=\"userSpaceOnUse\"><stop/></lineargradient><foreignobject><div>in</div></foreignobject></svg>",
        r#"
| <html>
|   <head>
|   <body>
|     <svg svg>
|       preserveAspectRatio="none"
|       viewBox="0 0 10 10"
|       <svg linearGradient>
|         gradientUnits="userSpaceOnUse"
|         <svg stop>
|       <svg foreignObject>
|         <div>
|           "in"
"#,
    );

    // 47. SVG filter & clipPath & textPath casing
    assert_tree(
        "47_svg_filter_clip_textpath",
        "<svg><fegaussianblur stddeviation=\"5\"/><clippath clippathunits=\"objectBoundingBox\"/><textpath textlength=\"10\"/></svg>",
        r#"
| <html>
|   <head>
|   <body>
|     <svg svg>
|       <svg feGaussianBlur>
|         stdDeviation="5"
|       <svg clipPath>
|         clipPathUnits="objectBoundingBox"
|       <svg textPath>
|         textLength="10"
"#,
    );

    // 48. SVG foreign attributes (xlink, xml, xmlns) vs HTML literal attribute
    assert_tree(
        "48_svg_foreign_attrs_vs_html",
        "<body xlink:href=\"raw\"><svg><a xlink:href=\"u\" xml:lang=\"en\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">x</a></svg>",
        r#"
| <html>
|   <head>
|   <body>
|     xlink:href="raw"
|     <svg svg>
|       <svg a>
|         xlink href="u"
|         xml lang="en"
|         xmlns xlink="http://www.w3.org/1999/xlink"
|         "x"
"#,
    );

    // 49. HTML breakout tag closes SVG
    assert_tree(
        "49_svg_html_breakout",
        "<svg><g><p>out</p></g></svg>",
        r#"
| <html>
|   <head>
|   <body>
|     <svg svg>
|       <svg g>
|     <p>
|       "out"
"#,
    );

    // 50. SVG desc is an HTML integration point
    assert_tree(
        "50_svg_desc_integration_point",
        "<svg><desc><p>inside desc</p></desc></svg>",
        r#"
| <html>
|   <head>
|   <body>
|     <svg svg>
|       <svg desc>
|         <p>
|           "inside desc"
"#,
    );

    // 51. MathML basic & definitionURL camelCase adjustment
    assert_tree(
        "51_mathml_definitionurl",
        "<math><csymbol definitionurl=\"http://example.com\">f</csymbol><mi>x</mi></math>",
        r#"
| <html>
|   <head>
|   <body>
|     <math math>
|       <math csymbol>
|         definitionURL="http://example.com"
|         "f"
|       <math mi>
|         "x"
"#,
    );

    // 52. MathML mtext text integration point
    assert_tree(
        "52_mathml_mtext_integration_point",
        "<math><mtext><b>bold</b></mtext></math>",
        r#"
| <html>
|   <head>
|   <body>
|     <math math>
|       <math mtext>
|         <b>
|           "bold"
"#,
    );

    // 53. MathML annotation-xml with text/html IS an HTML integration point
    assert_tree(
        "53_mathml_annotation_xml_html",
        "<math><annotation-xml encoding=\"text/html\"><div>html</div></annotation-xml></math>",
        r#"
| <html>
|   <head>
|   <body>
|     <math math>
|       <math annotation-xml>
|         encoding="text/html"
|         <div>
|           "html"
"#,
    );

    // 54. MathML annotation-xml with non-HTML encoding breaks out on <div>
    assert_tree(
        "54_mathml_annotation_xml_non_html",
        "<math><annotation-xml encoding=\"application/xml\"><div>out</div></annotation-xml></math>",
        r#"
| <html>
|   <head>
|   <body>
|     <math math>
|       <math annotation-xml>
|         encoding="application/xml"
|     <div>
|       "out"
"#,
    );

    // 55. Script raw data with fake tags and double-escaped comment (<script> inside <!-- keeps script open)
    assert_tree(
        "55_script_raw_and_double_escaped",
        "<script>if (a < b) { const x = \"</p>\"; } <!-- <script></script> --> ok</script>",
        r#"
| <html>
|   <head>
|     <script>
|       "if (a < b) { const x = "</p>"; } <!-- <script></script> --> ok"
|   <body>
"#,
    );

    // 56. Style raw text
    assert_tree(
        "56_style_raw_text",
        "<style>a > b { content: \"</div>\"; }</style>",
        r#"
| <html>
|   <head>
|     <style>
|       "a > b { content: "</div>"; }"
|   <body>
"#,
    );

    // 57. Textarea RCDATA decodes entities, ignores tags, strips 1 leading LF
    assert_tree(
        "57_textarea_rcdata",
        "<textarea>\n<b>raw</b> &amp; &lt;</textarea>",
        r#"
| <html>
|   <head>
|   <body>
|     <textarea>
|       "<b>raw</b> & <"
"#,
    );

    // 58. Plaintext consumes everything until EOF
    assert_tree(
        "58_plaintext_eof",
        "<plaintext><div></plaintext>still text",
        r#"
| <html>
|   <head>
|   <body>
|     <plaintext>
|       "<div></plaintext>still text"
"#,
    );

    // 59. Abruptly closed comments and bogus PI comment
    assert_tree(
        "59_abrupt_comments_and_pi",
        "<!--><!---><?xml version=\"1.0\"?><div>hi</div>",
        r#"
| <!--  -->
| <!--  -->
| <!-- ?xml version="1.0"? -->
| <html>
|   <head>
|   <body>
|     <div>
|       "hi"
"#,
    );

    // 60. Duplicate attributes keep first value
    assert_tree(
        "60_duplicate_attrs_keep_first",
        "<div a=1 b=\"2\" c='3' a=dup>hi</div>",
        r#"
| <html>
|   <head>
|   <body>
|     <div>
|       a="1"
|       b="2"
|       c="3"
|       "hi"
"#,
    );

    // 61. Character references including C1 windows-1252 and NUL/out-of-range
    assert_tree(
        "61_char_references",
        "<div>&amp;&lt;&gt;&quot;&copy;&#x41;&#66;&#x0;&#x110000;&#x80;</div>",
        "| <html>\n|   <head>\n|   <body>\n|     <div>\n|       \"&<>\"\u{00A9}AB\u{FFFD}\u{FFFD}\u{20AC}\"",
    );

    // 62. Stray </br> becomes <br> and stray </p> becomes <p></p>
    assert_tree(
        "62_stray_end_br_and_p",
        "</br></p>",
        r#"
| <html>
|   <head>
|   <body>
|     <br>
|     <p>
"#,
    );

    // 63. NUL stripped in HTML body, replaced with U+FFFD in SVG foreign content
    assert_tree(
        "63_nul_html_vs_svg",
        "<div>a\0b</div><svg><g>c\0d</g></svg>",
        "| <html>\n|   <head>\n|   <body>\n|     <div>\n|       \"ab\"\n|     <svg svg>\n|       <svg g>\n|         \"c\u{FFFD}d\"",
    );

    // 64. Noscript in <head> and <body> with scripting enabled vs disabled
    assert_tree(
        "64_noscript_in_head_script_on",
        "<noscript><p>raw</p></noscript>",
        r#"
| <html>
|   <head>
|     <noscript>
|       "<p>raw</p>"
|   <body>
"#,
    );
    assert_tree_noscript(
        "64b_noscript_in_head_script_off",
        "<noscript><p>breakout</p></noscript>",
        r#"
| <html>
|   <head>
|     <noscript>
|   <body>
|     <p>
|       "breakout"
"#,
    );
    assert_tree(
        "64c_noscript_in_body_script_on",
        "<body><noscript><p>raw</p></noscript></body>",
        r#"
| <html>
|   <head>
|   <body>
|     <noscript>
|       "<p>raw</p>"
"#,
    );
    assert_tree_noscript(
        "64d_noscript_in_body_script_off",
        "<body><noscript><p>parsed</p></noscript></body>",
        r#"
| <html>
|   <head>
|   <body>
|     <noscript>
|       <p>
|         "parsed"
"#,
    );

    // 65. Cut-off tag and unclosed comment at EOF
    assert_tree(
        "65_cutoff_eof",
        "<p>ok<!-- unclosed",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       "ok"
|       <!--  unclosed -->
"#,
    );

    // 66. Unclosed tag attribute at EOF is dropped cleanly without panic
    assert_tree(
        "66_cutoff_open_tag",
        "<p>before</p><div id=\"unclosed",
        r#"
| <html>
|   <head>
|   <body>
|     <p>
|       "before"
"#,
    );
}

#[test]
fn quirks_mode_detection() {
    assert!(!parse_document("<!DOCTYPE html><p>hi</p>").quirks);
    assert!(parse_document("<p>no doctype</p>").quirks);
    assert!(
        parse_document("<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\"><p>q</p>")
            .quirks
    );
    // Limited-quirks ("almost standards") is NOT full quirks mode.
    assert!(
        !parse_document(
            "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"http://www.w3.org/TR/html4/loose.dtd\"><p>lq</p>"
        )
        .quirks
    );
    assert!(
        parse_document(
            "<!DOCTYPE html SYSTEM \"http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd\"><p>q</p>"
        )
        .quirks
    );
    assert!(parse_document("<!DOCTYPE nonsense><p>q</p>").quirks);
}

#[test]
fn template_node_structure_in_dom() {
    let doc = parse_document("<div><template id=\"t\"><p>hello</p><span>world</span></template></div>");
    let tpl_id = doc.find_tag("template").expect("template element missing");
    // Template element has NO direct children; contents live in Element.template.
    assert!(doc.children(tpl_id).is_empty());
    let tpl_frag = doc
        .element(tpl_id)
        .and_then(|e| e.template)
        .expect("Element.template must be Some");
    assert_eq!(doc.node(tpl_frag).data, NodeData::Fragment);
    assert_eq!(doc.parent(tpl_frag), None);
    assert_eq!(doc.children(tpl_frag).len(), 2);
    assert_eq!(doc.text_content(tpl_frag), "helloworld");
    // Document::walk skips template contents as documented.
    assert_eq!(doc.text_content(Document::ROOT), "");
}

#[test]
fn parse_fragment_honours_context_element() {
    // Table context wraps <tr> in <tbody>
    let mut doc = parse_document("<!DOCTYPE html><table></table>");
    let table = doc.find_tag("table").unwrap();
    let frag = parse_fragment(&mut doc, "<tr><td>a</td></tr>", table);
    assert_eq!(doc.parent(frag), None);
    assert_eq!(
        dump_tree(&doc, frag),
        "| <tbody>\n|   <tr>\n|     <td>\n|       \"a\""
    );

    // <tr> context parses bare <td> directly without <table>/<tbody>/<tr>
    let tr = doc.create_element("tr");
    let frag = parse_fragment(&mut doc, "<td>x</td><th>y</th>", tr);
    assert_eq!(
        dump_tree(&doc, frag),
        "| <td>\n|   \"x\"\n| <th>\n|   \"y\""
    );

    // <tbody> context parses bare <tr> directly
    let tbody = doc.create_element("tbody");
    let frag = parse_fragment(&mut doc, "<tr><td>row</td></tr>", tbody);
    assert_eq!(
        dump_tree(&doc, frag),
        "| <tr>\n|   <td>\n|     \"row\""
    );

    // <select> context auto-closes <option> on next <option> and ignores table cell tags
    let select = doc.create_element("select");
    let frag = parse_fragment(&mut doc, "<td>nope</td><option>a<option>b", select);
    assert_eq!(
        dump_tree(&doc, frag),
        "| \"nope\"\n| <option>\n|   \"a\"\n| <option>\n|   \"b\""
    );

    // <template> context parses bare <td> without synthetic table
    let tpl = doc.create_element("template");
    let frag = parse_fragment(&mut doc, "<td>bare</td>", tpl);
    assert_eq!(dump_tree(&doc, frag), "| <td>\n|   \"bare\"");

    // <textarea> context parses as RCDATA (tags become literal text, entities decoded)
    let textarea = doc.create_element("textarea");
    let frag = parse_fragment(&mut doc, "<b>hi</b> &amp;", textarea);
    assert_eq!(dump_tree(&doc, frag), "| \"<b>hi</b> &\"");

    // <style> context parses as RAWTEXT
    let style = doc.create_element("style");
    let frag = parse_fragment(&mut doc, "a > b &amp; c", style);
    assert_eq!(dump_tree(&doc, frag), "| \"a > b &amp; c\"");

    // <svg> context creates SVG elements with adjusted case
    let svg = doc.create(NodeData::Element(Element {
        tag: "svg".into(),
        ns: "svg",
        ..Default::default()
    }));
    let frag = parse_fragment(
        &mut doc,
        "<lineargradient gradientunits=\"userSpaceOnUse\"/><g/>",
        svg,
    );
    assert_eq!(
        dump_tree(&doc, frag),
        "| <svg linearGradient>\n|   gradientUnits=\"userSpaceOnUse\"\n| <svg g>"
    );

    // <math> context creates MathML elements
    let math = doc.create(NodeData::Element(Element {
        tag: "math".into(),
        ns: "mathml",
        ..Default::default()
    }));
    let frag = parse_fragment(&mut doc, "<mi>x</mi><csymbol definitionurl=\"u\"/>", math);
    assert_eq!(
        dump_tree(&doc, frag),
        "| <math mi>\n|   \"x\"\n| <math csymbol>\n|   definitionURL=\"u\""
    );

    // MathML <annotation-xml encoding="text/html"> context uses HTML integration point
    let annot = doc.create(NodeData::Element(Element {
        tag: "annotation-xml".into(),
        ns: "mathml",
        attrs: vec![("encoding".into(), "text/html".into())],
        ..Default::default()
    }));
    let frag = parse_fragment(&mut doc, "<div>html</div>", annot);
    assert_eq!(dump_tree(&doc, frag), "| <div>\n|   \"html\"");

    // <form> context ignores nested <form>
    let form = doc.create_element("form");
    let frag = parse_fragment(&mut doc, "<form><input></form>", form);
    assert_eq!(dump_tree(&doc, frag), "| <input>");

    // <noscript> context respects scripting flag
    let noscript = doc.create_element("noscript");
    let frag_on = parse_fragment_with_scripting(&mut doc, "<p>raw</p>", noscript, true);
    assert_eq!(dump_tree(&doc, frag_on), "| \"<p>raw</p>\"");
    let frag_off = parse_fragment_with_scripting(&mut doc, "<p>parsed</p>", noscript, false);
    assert_eq!(dump_tree(&doc, frag_off), "| <p>\n|   \"parsed\"");

    // Fragment parsing does not mutate host document quirks mode
    let mut quirks_doc = parse_document("<p>quirky</p>");
    assert!(quirks_doc.quirks);
    let body = quirks_doc.find_tag("body").unwrap();
    let _ = parse_fragment(&mut quirks_doc, "<!DOCTYPE html><span>x</span>", body);
    assert!(quirks_doc.quirks);
}

#[test]
fn serialize_html_standard() {
    // Full document with doctype, comments, void elements, escaping, raw text, templates, SVG
    let html = concat!(
        "<!DOCTYPE html>",
        "<html><head><meta charset=\"utf-8\"><title>a &lt; b &amp; c</title>",
        "<style>a > b & c { content: \"<x>\"; }</style>",
        "<script>if (1 < 2 && 3 > 1) console.log(\"&\");</script>",
        "</head><body>",
        "<!-- comment -->",
        "<div data-x=\"a&quot;b&amp;c&nbsp;<>\">x &lt; y &gt; z &amp; &nbsp;</div>",
        "<br><hr><img src=\"x.png\"><input type=\"text\"><wbr>",
        "<textarea><b>1 &amp; 2</b></textarea>",
        "<template id=\"t\"><p>in &lt;tpl&gt;</p></template>",
        "<svg viewBox=\"0 0 10 10\"><rect width=\"5\"></rect></svg>",
        "</body></html>"
    );
    let doc = parse_document(html);
    let out = serialize(&doc, Document::ROOT, true);
    assert_eq!(
        out,
        concat!(
            "<!DOCTYPE html>",
            "<html><head><meta charset=\"utf-8\"><title>a &lt; b &amp; c</title>",
            "<style>a > b & c { content: \"<x>\"; }</style>",
            "<script>if (1 < 2 && 3 > 1) console.log(\"&\");</script>",
            "</head><body>",
            "<!-- comment -->",
            "<div data-x=\"a&quot;b&amp;c&nbsp;&lt;&gt;\">x &lt; y &gt; z &amp; &nbsp;</div>",
            "<br><hr><img src=\"x.png\"><input type=\"text\"><wbr>",
            "<textarea>&lt;b&gt;1 &amp; 2&lt;/b&gt;</textarea>",
            "<template id=\"t\"><p>in &lt;tpl&gt;</p></template>",
            "<svg viewBox=\"0 0 10 10\"><rect width=\"5\"></rect></svg>",
            "</body></html>"
        )
    );

    // include_self = false on element and on <template>
    let div = doc.find_tag("div").unwrap();
    assert_eq!(
        serialize(&doc, div, false),
        "x &lt; y &gt; z &amp; &nbsp;"
    );
    let tpl = doc.find_tag("template").unwrap();
    assert_eq!(serialize(&doc, tpl, false), "<p>in &lt;tpl&gt;</p>");
    assert_eq!(
        serialize(&doc, tpl, true),
        "<template id=\"t\"><p>in &lt;tpl&gt;</p></template>"
    );

    // Raw text innerHTML when include_self = false
    let script = doc.find_tag("script").unwrap();
    assert_eq!(
        serialize(&doc, script, false),
        "if (1 < 2 && 3 > 1) console.log(\"&\");"
    );

    // Round-trip: parse -> serialize -> parse produces identical DOM tree
    let reparsed = parse_document(&out);
    assert_eq!(
        dump_tree(&doc, Document::ROOT),
        dump_tree(&reparsed, Document::ROOT)
    );

    // All 18 WHATWG §13.3 HTML void/no-end-tag elements omit closing tag & children
    let mut manual = Document::new();
    for tag in [
        "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img",
        "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
    ] {
        let el = manual.create_element(tag);
        let stray = manual.create_text("ignored");
        manual.append(el, stray);
        assert_eq!(serialize(&manual, el, true), format!("<{tag}>"));
    }

    // Foreign <link> inside SVG is NOT an HTML void element and gets an end tag
    let svg_link = manual.create(NodeData::Element(Element {
        tag: "link".into(),
        ns: "svg",
        ..Default::default()
    }));
    assert_eq!(serialize(&manual, svg_link, true), "<link></link>");

    // Out-of-bounds NodeId does not panic
    assert_eq!(serialize(&manual, NodeId(999_999), true), "");
}

#[test]
fn decode_bom_header_meta_utf8_and_win1252() {
    // 1. UTF-8 BOM stripped and overrides conflicting Content-Type
    let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
    utf8_bom.extend_from_slice("café 日本".as_bytes());
    assert_eq!(
        decode(&utf8_bom, Some("text/html; charset=windows-1252")),
        "café 日本"
    );

    // 2. UTF-16LE BOM
    let utf16le: Vec<u8> = [0xFF, 0xFE, b'H', 0, b'i', 0, 0xE9, 0].to_vec();
    assert_eq!(decode(&utf16le, Some("text/html; charset=utf-8")), "Hié");

    // 3. UTF-16BE BOM
    let utf16be: Vec<u8> = [0xFE, 0xFF, 0, b'O', 0, b'K', 0x20, 0xAC].to_vec();
    assert_eq!(decode(&utf16be, None), "OK€");

    // 4. Content-Type charset (unquoted, double-quoted, single-quoted, overrides <meta>)
    let win_bytes = b"<meta charset=\"utf-8\">caf\xe9 \x8010";
    assert_eq!(
        decode(win_bytes, Some("text/html; charset=windows-1252")),
        "<meta charset=\"utf-8\">café €10"
    );
    assert_eq!(
        decode(win_bytes, Some("text/html; charset=\"ISO-8859-1\"")),
        "<meta charset=\"utf-8\">café €10"
    );
    assert_eq!(
        decode(win_bytes, Some("TEXT/HTML ; CHARSET='latin1' ; foo=bar")),
        "<meta charset=\"utf-8\">café €10"
    );

    // 5. Shift_JIS via Content-Type
    let sjis = &[0x82, 0xA0, 0x82, 0xA2]; // あい
    assert_eq!(decode(sjis, Some("text/html; charset=shift_jis")), "あい");

    // 6. Unknown Content-Type charset falls through to <meta>
    let mut meta_sjis = b"<meta charset=shift_jis>".to_vec();
    meta_sjis.extend_from_slice(sjis);
    assert_eq!(
        decode(&meta_sjis, Some("text/html; charset=not-a-real-charset")),
        "<meta charset=shift_jis>あい"
    );

    // 7. <meta http-equiv="Content-Type" content="text/html; charset=...">
    let mut meta_equiv =
        b"<!doctype html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1252\"></head>".to_vec();
    meta_equiv.extend_from_slice(b"\x80\x93\x94\xe9");
    assert_eq!(
        decode(&meta_equiv, None),
        "<!doctype html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1252\"></head>€\u{201C}\u{201D}é"
    );

    // 8. <meta> inside HTML comment must be ignored
    let commented_meta = b"<!-- <meta charset=\"shift_jis\"> -->caf\xc3\xa9";
    assert_eq!(decode(commented_meta, None), "<!-- <meta charset=\"shift_jis\"> -->café");

    // 9. <meta> after 1024 bytes is ignored -> valid UTF-8 stays UTF-8
    let mut late_meta = vec![b' '; 1024];
    late_meta.extend_from_slice(b"<meta charset=\"shift_jis\">caf\xc3\xa9");
    let decoded_late = decode(&late_meta, None);
    assert!(decoded_late.ends_with("café"));

    // 10. <meta charset="utf-16"> maps to UTF-8 per WHATWG §13.2.3.2
    let meta_utf16 = "<meta charset=\"utf-16\">héllo".as_bytes();
    assert_eq!(decode(meta_utf16, None), "<meta charset=\"utf-16\">héllo");

    // 11. No BOM, no header, no meta: valid UTF-8 decodes as UTF-8
    assert_eq!(decode("héllo 世界 🚀".as_bytes(), None), "héllo 世界 🚀");

    // 12. No BOM, no header, no meta: invalid UTF-8 falls back to windows-1252
    assert_eq!(decode(b"caf\xe9 \x8010 \x97 ok", None), "café €10 — ok");

    // 13. Explicit UTF-8 header with invalid bytes uses UTF-8 replacement (no windows-1252 fallback)
    assert_eq!(
        decode(b"caf\xe9", Some("text/html; charset=utf-8")),
        "caf\u{FFFD}"
    );

    // 14. Hostile truncated <meta> in 1024 bytes does not panic or hang
    assert_eq!(decode(b"<meta charset=\"unclosed", None), "<meta charset=\"unclosed");
    assert_eq!(decode(b"<meta charset=euc-jp", None), "<meta charset=euc-jp");
    assert_eq!(decode(b"<!-- unclosed comment", None), "<!-- unclosed comment");
    assert_eq!(decode(b"", None), "");
}

#[test]
fn hostile_100k_nested_divs_no_stack_overflow() {
    const DEPTH: usize = 100_000;
    let mut html = String::with_capacity(DEPTH * 11 + 32);
    for _ in 0..DEPTH {
        html.push_str("<div>");
    }
    html.push_str("leaf");
    for _ in 0..DEPTH {
        html.push_str("</div>");
    }
    html.push_str("<p>after</p>");

    let doc = parse_document(&html);
    assert!(doc.len() >= DEPTH + 4);
    assert_eq!(doc.text_content(Document::ROOT), "leafafter");
    // Trailing <p>after</p> must sit outside all closed <div>s as a direct child of <body>.
    let body = doc.find_tag("body").unwrap();
    let last_in_body = *doc.children(body).last().unwrap();
    assert_eq!(doc.tag(last_in_body), "p");
    assert_eq!(doc.text_content(last_in_body), "after");

    let serialized = serialize(&doc, Document::ROOT, true);
    assert!(serialized.contains("<div>leaf</div>"));
    assert_eq!(serialized.matches("<div>").count(), DEPTH);
    assert_eq!(serialized.matches("</div>").count(), DEPTH);

    // Also verify parse_fragment survives 100,000 nested divs without stack overflow.
    let mut fdoc = Document::new();
    let ctx = fdoc.create_element("body");
    let frag = parse_fragment(&mut fdoc, &html, ctx);
    assert_eq!(fdoc.text_content(frag), "leafafter");
}

#[test]
fn hostile_malformed_inputs_do_not_panic_or_hang() {
    // Huge numeric entity
    let d1 = parse_document("&#9999999999999999999999999999999999;");
    assert_eq!(d1.text_content(Document::ROOT), "\u{FFFD}");

    // Deeply nested unclosed formatting elements
    let many_b = "<b>".repeat(10_000) + "x" + &"</b>".repeat(10_000);
    let d2 = parse_document(&many_b);
    assert_eq!(d2.text_content(Document::ROOT), "x");

    // Repeated broken tables
    let tables = "<table><tr><td>bad".repeat(5_000);
    let d3 = parse_document(&tables);
    assert!(!d3.is_empty());

    // Arbitrary binary noise through decode -> parse_document -> serialize
    let garbage: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    let text = decode(&garbage, None);
    let d4 = parse_document(&text);
    let _ = serialize(&d4, Document::ROOT, true);
}
