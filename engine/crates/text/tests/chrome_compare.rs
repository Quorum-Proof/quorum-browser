//! Compares widths and line heights for 20 strings against headless `google-chrome`
//! (fresh temporary profile, never touching port 9222 or the owner's Chrome).

use anvil_text::Fonts;
use anvil_types::FontSpec;
use std::process::Command;

struct Case {
    name: &'static str,
    text: &'static str,
    families: &'static [&'static str],
    css_family: &'static str,
    size: f32,
    weight: u16,
    italic: bool,
    letter_spacing: f32,
    word_spacing: f32,
    rtl: bool,
}

const CASES: &[Case] = &[
    Case { name: "01_serif_16", text: "The quick brown fox jumps over the lazy dog.", families: &["serif"], css_family: "serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "02_sans_16", text: "The quick brown fox jumps over the lazy dog.", families: &["sans-serif"], css_family: "sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "03_mono_14", text: "fn main() { println!(\"hello\"); }", families: &["monospace"], css_family: "monospace", size: 14.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "04_arial_16", text: "Hello, World! 0123456789", families: &["Arial", "sans-serif"], css_family: "Arial, sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "05_helvetica_16", text: "Typography & Metrics Test", families: &["Helvetica", "sans-serif"], css_family: "Helvetica, sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "06_times_16", text: "Times New Roman Serif Sample", families: &["Times New Roman", "serif"], css_family: "\"Times New Roman\", serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "07_courier_16", text: "Courier New 1234567890", families: &["Courier New", "monospace"], css_family: "\"Courier New\", monospace", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "08_bold_24", text: "Bold Heading Text", families: &["Arial", "sans-serif"], css_family: "Arial, sans-serif", size: 24.0, weight: 700, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "09_italic_18", text: "Italic emphasized phrase", families: &["Arial", "sans-serif"], css_family: "Arial, sans-serif", size: 18.0, weight: 400, italic: true, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "10_bold_italic", text: "Bold Italic Emphasis", families: &["Times New Roman", "serif"], css_family: "\"Times New Roman\", serif", size: 20.0, weight: 700, italic: true, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "11_kerning_32", text: "AVATAR WAVE To Yo", families: &["Liberation Sans", "sans-serif"], css_family: "\"Liberation Sans\", sans-serif", size: 32.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "12_ligatures_24", text: "office waffle flying fish", families: &["Noto Serif", "serif"], css_family: "\"Noto Serif\", serif", size: 24.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "13_letter_sp", text: "Spaced Letters Here", families: &["Arial", "sans-serif"], css_family: "Arial, sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 2.0, word_spacing: 0.0, rtl: false },
    Case { name: "14_word_sp", text: "Wide words between spaces", families: &["Arial", "sans-serif"], css_family: "Arial, sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 6.0, rtl: false },
    Case { name: "15_rtl_arabic", text: "مرحبا بالعالم", families: &["sans-serif"], css_family: "sans-serif", size: 20.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: true },
    Case { name: "16_rtl_hebrew", text: "שלום עולם 123", families: &["serif"], css_family: "serif", size: 20.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: true },
    Case { name: "17_cjk_16", text: "日本語のテキスト測定", families: &["sans-serif"], css_family: "sans-serif", size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "18_emoji_20", text: "Hello 😀🚀 World", families: &["sans-serif"], css_family: "sans-serif", size: 20.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "19_var_wght600", text: "Variable Weight Six Hundred", families: &["Ubuntu Sans", "sans-serif"], css_family: "\"Ubuntu Sans\", sans-serif", size: 18.0, weight: 600, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
    Case { name: "20_system_ui", text: "System UI Dashboard Label", families: &["system-ui"], css_family: "system-ui", size: 15.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0, rtl: false },
];

fn js_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn compare_20_strings_against_headless_chrome() {
    let has_chrome = Command::new("google-chrome")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_chrome {
        eprintln!("google-chrome not installed on this host; skipping live Chrome comparison");
        return;
    }

    let tmp_dir = std::env::temp_dir().join(format!(
        "anvil-text-chrome-cmp-{}",
        std::process::id()
    ));
    let profile_dir = tmp_dir.join("profile");
    std::fs::create_dir_all(&profile_dir).unwrap();

    let mut js_cases = String::from("[");
    for (idx, c) in CASES.iter().enumerate() {
        if idx > 0 {
            js_cases.push(',');
        }
        js_cases.push_str(&format!(
            "{{name:{},text:{},family:{},size:{},weight:{},italic:{},ls:{},ws:{},rtl:{}}}",
            js_escape(c.name),
            js_escape(c.text),
            js_escape(c.css_family),
            c.size,
            c.weight,
            c.italic,
            c.letter_spacing,
            c.word_spacing,
            c.rtl
        ));
    }
    js_cases.push(']');

    let html = format!(
        r#"<!doctype html><meta charset="utf-8"><style>
body {{ margin: 0; padding: 0; }}
.s {{ display: inline; white-space: pre; }}
.b {{ display: block; line-height: normal; }}
</style><body><div id="root"></div><pre id="res"></pre><script>
const cases = {js_cases};
const root = document.getElementById("root");
const lines = [];
for (const c of cases) {{
  const div = document.createElement("div");
  div.className = "b";
  div.style.fontFamily = c.family;
  div.style.fontSize = c.size + "px";
  div.style.fontWeight = String(c.weight);
  div.style.fontStyle = c.italic ? "italic" : "normal";
  div.style.letterSpacing = c.ls + "px";
  div.style.wordSpacing = c.ws + "px";
  div.style.direction = c.rtl ? "rtl" : "ltr";
  div.style.unicodeBidi = "isolate";
  const span = document.createElement("span");
  span.className = "s";
  span.textContent = c.text;
  div.appendChild(span);
  root.appendChild(div);
  const sRect = span.getBoundingClientRect();
  const dRect = div.getBoundingClientRect();
  lines.push(c.name + "|" + sRect.width.toFixed(3) + "|" + dRect.height.toFixed(3));
}}
document.getElementById("res").textContent = lines.join("\n");
</script></body>"#
    );

    let html_path = tmp_dir.join("compare.html");
    std::fs::write(&html_path, html).unwrap();

    let out = Command::new("google-chrome")
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--no-first-run",
            "--no-default-browser-check",
            &format!("--user-data-dir={}", profile_dir.display()),
            "--dump-dom",
            &format!("file://{}", html_path.display()),
        ])
        .output()
        .expect("failed to execute google-chrome");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    assert!(out.status.success(), "google-chrome exited with {:?}", out.status);

    let dom = String::from_utf8_lossy(&out.stdout);
    let start = dom.find("<pre id=\"res\">").expect("missing #res in Chrome DOM") + 14;
    let end = dom[start..].find("</pre>").expect("missing </pre>") + start;
    let mut chrome_rows: Vec<(String, f32, f32)> = Vec::new();
    for line in dom[start..end].lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() == 3 {
            chrome_rows.push((
                parts[0].to_owned(),
                parts[1].parse().unwrap(),
                parts[2].parse().unwrap(),
            ));
        }
    }
    assert_eq!(chrome_rows.len(), 20);

    let fonts = Fonts::new();
    println!(
        "\n{:<16} {:>9} {:>9} {:>8} {:>7} | {:>7} {:>7} {:>7}",
        "case", "anvil_w", "chrome_w", "dw_px", "dw_%", "anvil_h", "chr_h", "dh_px"
    );
    println!("{}", "-".repeat(82));

    let mut max_w_pct = 0.0f32;
    let mut max_h_diff = 0.0f32;

    for (case, (_, cw, ch)) in CASES.iter().zip(chrome_rows.iter()) {
        let fs = FontSpec {
            families: case.families.iter().map(|s| (*s).to_owned()).collect(),
            size: case.size,
            weight: case.weight,
            italic: case.italic,
            letter_spacing: case.letter_spacing,
            word_spacing: case.word_spacing,
        };
        let shaped = fonts.shape(case.text, &fs, case.rtl);
        let aw = shaped.width;
        let ah = shaped.ascent + shaped.descent + shaped.line_gap;
        let dw = aw - *cw;
        let dw_pct = if *cw > 0.0 { dw.abs() / *cw * 100.0 } else { 0.0 };
        let dh = ah - *ch;

        max_w_pct = max_w_pct.max(dw_pct);
        max_h_diff = max_h_diff.max(dh.abs());

        println!(
            "{:<16} {:>9.3} {:>9.3} {:>+8.3} {:>6.2}% | {:>7.2} {:>7.2} {:>+7.2}",
            case.name, aw, cw, dw, dw_pct, ah, ch, dh
        );
    }
    println!("{}", "-".repeat(82));
    println!("max |width diff| = {max_w_pct:.2}%, max |line_height diff| = {max_h_diff:.2} px");

    assert!(
        max_w_pct < 1.0,
        "width diverged from Chrome by {max_w_pct:.2}% (> 1.0%)"
    );
    assert!(
        max_h_diff < 1.5,
        "line height diverged from Chrome by {max_h_diff:.2} px (> 1.5 px)"
    );
}
