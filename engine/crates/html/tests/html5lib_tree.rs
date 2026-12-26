//! Runner for the MIT-licensed html5lib-tests tree-construction and encoding suites.
//! Download html5lib-tests on the build PC (e.g. ~/anvil-build/html5lib-tests), not on the Mac,
//! and run with:
//!   ./x html test --test html5lib_tree -- --ignored --nocapture

use anvil_dom::{Document, Element, NodeData};
use anvil_html::{
    decode, parse_document_with_scripting, parse_fragment_with_scripting, prescan_charset,
};
use anvil_types::NodeId;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
struct TreeCase {
    data: String,
    fragment_context: Option<String>,
    script_mode: ScriptMode,
    expected_tree: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptMode {
    Both,
    OnOnly,
    OffOnly,
}

fn find_html5lib_dir() -> PathBuf {
    if let Ok(p) = std::env::var("HTML5LIB_TESTS_DIR") {
        return PathBuf::from(p);
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("anvil-build/html5lib-tests");
    }
    panic!("Set HTML5LIB_TESTS_DIR to a checkout of html5lib-tests on the PC");
}

fn parse_dat_file(content: &str) -> Vec<TreeCase> {
    let mut cases = Vec::new();
    let lines: Vec<&str> = content.split('\n').collect();
    let mut i = 0;

    while i < lines.len() {
        while i < lines.len() && lines[i].is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            break;
        }
        if lines[i] != "#data" {
            i += 1;
            continue;
        }
        i += 1;

        let mut data_lines = Vec::new();
        while i < lines.len() && lines[i] != "#errors" {
            data_lines.push(lines[i]);
            i += 1;
        }
        let data = data_lines.join("\n");

        // Skip #errors and optional #new-errors
        let mut fragment_context = None;
        let mut script_mode = ScriptMode::Both;
        let mut expected_lines = Vec::new();

        while i < lines.len() {
            match lines[i] {
                "#errors" | "#new-errors" => {
                    i += 1;
                    while i < lines.len()
                        && !matches!(
                            lines[i],
                            "#new-errors"
                                | "#document-fragment"
                                | "#script-off"
                                | "#script-on"
                                | "#document"
                                | "#data"
                        )
                    {
                        i += 1;
                    }
                }
                "#document-fragment" => {
                    i += 1;
                    if i < lines.len() {
                        fragment_context = Some(lines[i].to_string());
                        i += 1;
                    }
                }
                "#script-on" => {
                    script_mode = ScriptMode::OnOnly;
                    i += 1;
                }
                "#script-off" => {
                    script_mode = ScriptMode::OffOnly;
                    i += 1;
                }
                "#document" => {
                    i += 1;
                    while i < lines.len() {
                        if lines[i].is_empty()
                            && (i + 1 >= lines.len() || lines[i + 1] == "#data")
                        {
                            i += 1;
                            break;
                        }
                        expected_lines.push(lines[i]);
                        i += 1;
                    }
                    break;
                }
                _ => {
                    i += 1;
                }
            }
        }

        // Trim trailing empty line caused by final LF at EOF
        while expected_lines.last().is_some_and(|l| l.is_empty()) {
            expected_lines.pop();
        }

        cases.push(TreeCase {
            data,
            fragment_context,
            script_mode,
            expected_tree: expected_lines.join("\n"),
        });
    }

    cases
}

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
                    .map(|(k, v)| (format_attr(e.ns, k), v.as_str()))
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

fn format_attr(ns: &str, name: &str) -> String {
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

fn run_case(case: &TreeCase, scripting: bool) -> Result<(), String> {
    let actual = if let Some(ref ctx_spec) = case.fragment_context {
        let mut doc = Document::new();
        let (ns, tag) = if let Some(t) = ctx_spec.strip_prefix("svg ") {
            ("svg", t)
        } else if let Some(t) = ctx_spec.strip_prefix("math ") {
            ("mathml", t)
        } else {
            ("html", ctx_spec.as_str())
        };
        let ctx_id = doc.create(NodeData::Element(Element {
            tag: tag.to_string(),
            ns,
            ..Default::default()
        }));
        let frag = parse_fragment_with_scripting(&mut doc, &case.data, ctx_id, scripting);
        dump_tree(&doc, frag)
    } else {
        let doc = parse_document_with_scripting(&case.data, scripting);
        dump_tree(&doc, Document::ROOT)
    };

    if actual == case.expected_tree {
        Ok(())
    } else {
        Err(format!(
            "scripting={scripting} ctx={:?}\nINPUT:\n{}\nEXPECTED:\n{}\nACTUAL:\n{}",
            case.fragment_context, case.data, case.expected_tree, actual
        ))
    }
}

fn collect_dat_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("dat"))
        .collect();
    files.sort();
    files
}

#[test]
#[ignore = "runs against html5lib-tests checkout on the build PC"]
fn html5lib_tree_construction_suite() {
    let root = find_html5lib_dir().join("tree-construction");
    assert!(
        root.is_dir(),
        "html5lib-tests tree-construction dir not found at {}",
        root.display()
    );

    let files = collect_dat_files(&root);
    assert!(!files.is_empty(), "no .dat files in {}", root.display());

    let mut total_runs = 0usize;
    let mut passed_runs = 0usize;
    let mut failed_samples: Vec<String> = Vec::new();

    for path in &files {
        let fname = path.file_name().unwrap().to_string_lossy();
        let content = fs::read_to_string(path).expect("read .dat file");
        let cases = parse_dat_file(&content);

        let mut file_total = 0usize;
        let mut file_pass = 0usize;

        for (idx, case) in cases.iter().enumerate() {
            let modes: &[bool] = match case.script_mode {
                ScriptMode::Both => &[false, true],
                ScriptMode::OnOnly => &[true],
                ScriptMode::OffOnly => &[false],
            };
            for &scripting in modes {
                file_total += 1;
                total_runs += 1;
                match run_case(case, scripting) {
                    Ok(()) => {
                        file_pass += 1;
                        passed_runs += 1;
                    }
                    Err(msg) => {
                        if failed_samples.len() < 25 {
                            failed_samples.push(format!("--- {fname}#{idx} ---\n{msg}"));
                        }
                    }
                }
            }
        }

        if file_pass < file_total {
            println!("{fname}: {file_pass}/{file_total}");
        }
    }

    let pct = if total_runs > 0 {
        (passed_runs as f64 / total_runs as f64) * 100.0
    } else {
        0.0
    };
    println!(
        "\nhtml5lib-tests tree-construction: {passed_runs}/{total_runs} ({pct:.2}%) across {} files",
        files.len()
    );
    for s in &failed_samples {
        println!("{s}");
    }
    assert!(total_runs > 1000, "expected full suite to run >1000 checks");
    // Ensure a high honest baseline (report exact rate from stdout).
    assert!(
        pct >= 95.0,
        "pass rate too low: {passed_runs}/{total_runs} ({pct:.2}%)"
    );
}

#[test]
#[ignore = "runs against html5lib-tests encoding checkout on the build PC"]
fn html5lib_encoding_prescan_suite() {
    let enc_dir = find_html5lib_dir().join("encoding");
    assert!(enc_dir.is_dir(), "encoding dir not found at {}", enc_dir.display());

    let mut total = 0usize;
    let mut passed = 0usize;
    let mut failures = Vec::new();

    for name in ["tests1.dat", "tests2.dat"] {
        let raw = fs::read(enc_dir.join(name)).expect("read encoding dat");
        // Parse #data ... #encoding ... blocks on raw bytes.
        let mut i = 0usize;
        let mut idx = 0usize;
        while i < raw.len() {
            while i < raw.len() && (raw[i] == b'\n' || raw[i] == b'\r') {
                i += 1;
            }
            if !raw[i..].starts_with(b"#data\n") {
                if let Some(nl) = raw[i..].iter().position(|&b| b == b'\n') {
                    i += nl + 1;
                    continue;
                } else {
                    break;
                }
            }
            i += 6;
            let data_start = i;
            let Some(enc_marker) = raw[i..].windows(10).position(|w| w == b"#encoding\n") else {
                break;
            };
            let data = &raw[data_start..data_start + enc_marker];
            let data = data.strip_suffix(b"\n").unwrap_or(data);
            i = data_start + enc_marker + 10;
            let line_end = raw[i..]
                .iter()
                .position(|&b| b == b'\n')
                .map(|r| i + r)
                .unwrap_or(raw.len());
            let expected_label = std::str::from_utf8(&raw[i..line_end])
                .unwrap_or("")
                .trim();
            i = line_end;

            // Always verify decode() handles the raw bytes safely.
            let _ = decode(data, None);

            total += 1;
            idx += 1;
            let got = prescan_charset(data).unwrap_or("windows-1252");
            let expected_canon = encoding_rs::Encoding::for_label(expected_label.as_bytes())
                .map(|e| e.name())
                .unwrap_or(expected_label);
            if got.eq_ignore_ascii_case(expected_canon) {
                passed += 1;
            } else if failures.len() < 15 {
                failures.push(format!(
                    "{name}#{idx}: expected {expected_canon} ({expected_label}), got {got} | data={:?}",
                    String::from_utf8_lossy(data)
                ));
            }
        }
    }

    let pct = if total > 0 {
        (passed as f64 / total as f64) * 100.0
    } else {
        0.0
    };
    println!("html5lib-tests encoding prescan (tests1+tests2): {passed}/{total} ({pct:.2}%)");
    for f in &failures {
        println!("  FAIL {f}");
    }
    assert!(total >= 50, "expected >= 50 encoding prescan tests");
}
