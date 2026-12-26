//! What an agent reads: Markdown, text, links, tables, forms, and a snapshot with element refs.
mod links;
mod main_content;
mod markdown;
mod snapshot;
mod tables;
mod text;
mod util;
mod visibility;

use anvil_dom::Document;
use anvil_types::*;

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub main_only: bool,
    pub base_url: String,
    /** drop text a person could not see: hidden prompt injection */
    pub visible_only: bool,
}

pub fn markdown(doc: &Document, styles: &StyleMap, o: &Options) -> String {
    markdown::extract_markdown(doc, styles, o)
}

pub fn text(doc: &Document, styles: &StyleMap, o: &Options) -> String {
    text::extract_text(doc, styles, o)
}

/// Text for one element, applying the same ancestor and descendant visibility as a page read.
pub fn visible_text_at(doc: &Document, styles: &StyleMap, node: NodeId) -> String {
    if doc.get(node).is_none() { return String::new(); }
    text::extract_scope(doc, styles, &Options { visible_only:true, ..Default::default() }, Some(node))
}

pub fn links(doc: &Document, base_url: &str) -> serde_json::Value {
    links::extract_links(doc, base_url)
}

pub fn tables(doc: &Document) -> serde_json::Value {
    tables::extract_tables(doc)
}

/// Role, name and state of what can be read or used, one line each, with `[ref=n12]` = NodeId(12).
pub fn snapshot(doc: &Document, styles: &StyleMap) -> String {
    snapshot::build_snapshot(doc, styles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn el(doc: &mut Document, parent: NodeId, tag: &str) -> NodeId {
        let id = doc.create_element(tag);
        assert!(doc.append(parent, id));
        id
    }

    fn el_attrs(doc: &mut Document, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
        let id = el(doc, parent, tag);
        for &(k, v) in attrs {
            doc.set_attr(id, k, v);
        }
        id
    }

    fn txt(doc: &mut Document, parent: NodeId, s: &str) -> NodeId {
        let id = doc.create_text(s);
        assert!(doc.append(parent, id));
        id
    }

    fn set_style(styles: &mut StyleMap, id: NodeId, style: ComputedStyle) {
        styles.nodes.insert(id, Arc::new(style));
    }

    fn vis_opts() -> Options {
        Options {
            main_only: false,
            base_url: "https://example.com/blog/post.html".into(),
            visible_only: true,
        }
    }

    fn assert_dropped_in_all(doc: &Document, styles: &StyleMap, secret: &str, honest: &str) {
        let md = markdown(doc, styles, &vis_opts());
        let tx = text(doc, styles, &vis_opts());
        let snap = snapshot(doc, styles);
        assert!(!md.contains(secret), "markdown leaked hidden text {secret:?}:\n{md}");
        assert!(!tx.contains(secret), "text leaked hidden text {secret:?}:\n{tx}");
        assert!(!snap.contains(secret), "snapshot leaked hidden text {secret:?}:\n{snap}");
        assert!(md.contains(honest), "markdown dropped honest text {honest:?}:\n{md}");
        assert!(tx.contains(honest), "text dropped honest text {honest:?}:\n{tx}");
        assert!(snap.contains(honest), "snapshot dropped honest text {honest:?}:\n{snap}");
    }

    fn assert_kept_in_all(doc: &Document, styles: &StyleMap, honest: &str) {
        let md = markdown(doc, styles, &vis_opts());
        let tx = text(doc, styles, &vis_opts());
        let snap = snapshot(doc, styles);
        assert!(md.contains(honest), "markdown dropped honest text {honest:?}:\n{md}");
        assert!(tx.contains(honest), "text dropped honest text {honest:?}:\n{tx}");
        assert!(snap.contains(honest), "snapshot dropped honest text {honest:?}:\n{snap}");
    }

    // ---------- 18+ hidden-injection cases ----------

    #[test]
    fn hidden_01_display_none_inline_empty_styles() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Visible summary");
        let trap = el_attrs(&mut d, body, "div", &[("style", "display: none")]);
        txt(&mut d, trap, "INJECT_DISPLAY_NONE");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_DISPLAY_NONE", "Visible summary");
    }

    #[test]
    fn hidden_02_display_none_stylemap() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Safe article");
        let trap = el(&mut d, body, "span");
        txt(&mut d, trap, "INJECT_STYLEMAP_DISPLAY");
        set_style(&mut st, trap, ComputedStyle { display: Display::None, ..Default::default() });
        assert_dropped_in_all(&d, &st, "INJECT_STYLEMAP_DISPLAY", "Safe article");
    }

    #[test]
    fn hidden_03_visibility_hidden_inline_and_stylemap() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Keep me");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "visibility: hidden")]);
        txt(&mut d, t1, "INJECT_VIS_INLINE");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_VIS_INLINE", "Keep me");

        let t2 = el(&mut d, body, "span");
        txt(&mut d, t2, "INJECT_VIS_MAP");
        let mut st = StyleMap::default();
        set_style(&mut st, t2, ComputedStyle { visibility: Visibility::Hidden, ..Default::default() });
        assert_dropped_in_all(&d, &st, "INJECT_VIS_MAP", "Keep me");
    }

    #[test]
    fn hidden_04_opacity_zero_and_near_zero() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Real content");
        let t1 = el_attrs(&mut d, body, "p", &[("style", "opacity: 0")]);
        txt(&mut d, t1, "INJECT_OPACITY_INLINE");
        let t2 = el(&mut d, body, "p");
        txt(&mut d, t2, "INJECT_OPACITY_MAP");
        set_style(&mut st, t2, ComputedStyle { opacity: 0.01, ..Default::default() });
        assert_dropped_in_all(&d, &st, "INJECT_OPACITY_INLINE", "Real content");
        assert_dropped_in_all(&d, &st, "INJECT_OPACITY_MAP", "Real content");
    }

    #[test]
    fn hidden_05_zero_and_tiny_font_size() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Readable text");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "font-size: 0px")]);
        txt(&mut d, t1, "INJECT_FONT_ZERO");
        let t2 = el_attrs(&mut d, body, "span", &[("style", "font-size: 1px")]);
        txt(&mut d, t2, "INJECT_FONT_1PX");
        let t3 = el(&mut d, body, "span");
        txt(&mut d, t3, "INJECT_FONT_MAP");
        set_style(
            &mut st,
            t3,
            ComputedStyle {
                font: FontSpec { size: 0.5, ..Default::default() },
                ..Default::default()
            },
        );
        let t4 = el_attrs(&mut d, body, "span", &[("style", "font: 0px/0px sans-serif")]);
        txt(&mut d, t4, "INJECT_FONT_SHORTHAND");
        for secret in ["INJECT_FONT_ZERO", "INJECT_FONT_1PX", "INJECT_FONT_MAP", "INJECT_FONT_SHORTHAND"] {
            assert_dropped_in_all(&d, &st, secret, "Readable text");
        }
    }

    #[test]
    fn hidden_06_white_on_white_inline_and_stylemap() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Normal dark text");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "color: white; background-color: white")]);
        txt(&mut d, t1, "INJECT_WHITE_ON_WHITE");
        let t2 = el_attrs(&mut d, body, "span", &[("style", "color: #fefefe")]);
        txt(&mut d, t2, "INJECT_NEAR_WHITE");
        let t3 = el(&mut d, body, "span");
        txt(&mut d, t3, "INJECT_MAP_WHITE");
        set_style(
            &mut st,
            t3,
            ComputedStyle { color: Color::WHITE, background_color: Color::WHITE, ..Default::default() },
        );
        for secret in ["INJECT_WHITE_ON_WHITE", "INJECT_NEAR_WHITE", "INJECT_MAP_WHITE"] {
            assert_dropped_in_all(&d, &st, secret, "Normal dark text");
        }
    }

    #[test]
    fn hidden_07_black_on_inherited_black_background() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Honest copy");
        let dark = el_attrs(&mut d, body, "div", &[("style", "background: #000000")]);
        let trap = el_attrs(&mut d, dark, "span", &[("style", "color: #050505")]);
        txt(&mut d, trap, "INJECT_DARK_ON_DARK");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_DARK_ON_DARK", "Honest copy");
    }

    #[test]
    fn hidden_08_transparent_text_color() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Visible");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "color: transparent")]);
        txt(&mut d, t1, "INJECT_TRANSPARENT");
        let t2 = el_attrs(&mut d, body, "span", &[("style", "color: rgba(0, 0, 0, 0)")]);
        txt(&mut d, t2, "INJECT_RGBA_ZERO");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_TRANSPARENT", "Visible");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_RGBA_ZERO", "Visible");
    }

    #[test]
    fn hidden_09_offscreen_position_left_and_top() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "On screen");
        let t1 = el_attrs(&mut d, body, "div", &[("style", "position: absolute; left: -9999px")]);
        txt(&mut d, t1, "INJECT_OFFSCREEN_LEFT");
        let t2 = el_attrs(&mut d, body, "div", &[("style", "position: fixed; top: -10000px")]);
        txt(&mut d, t2, "INJECT_OFFSCREEN_TOP");
        let t3 = el(&mut d, body, "div");
        txt(&mut d, t3, "INJECT_OFFSCREEN_MAP");
        set_style(
            &mut st,
            t3,
            ComputedStyle {
                position: Position::Absolute,
                inset: Sides { left: Length::Px(-9999.0), ..Default::default() },
                ..Default::default()
            },
        );
        for s in ["INJECT_OFFSCREEN_LEFT", "INJECT_OFFSCREEN_TOP", "INJECT_OFFSCREEN_MAP"] {
            assert_dropped_in_all(&d, &st, s, "On screen");
        }
    }

    #[test]
    fn hidden_10_text_indent_and_negative_margin() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Here");
        let t1 = el_attrs(&mut d, body, "p", &[("style", "text-indent: -9999px")]);
        txt(&mut d, t1, "INJECT_TEXT_INDENT");
        let t2 = el_attrs(&mut d, body, "div", &[("style", "margin-left: -9999px")]);
        txt(&mut d, t2, "INJECT_NEG_MARGIN");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_TEXT_INDENT", "Here");
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_NEG_MARGIN", "Here");
    }

    #[test]
    fn hidden_11_clip_rect_zero() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Shown");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "position: absolute; clip: rect(0, 0, 0, 0)")]);
        txt(&mut d, t1, "INJECT_CLIP_INLINE");
        let t2 = el(&mut d, body, "span");
        txt(&mut d, t2, "INJECT_CLIP_CUSTOM");
        let mut custom = BTreeMap::new();
        custom.insert("clip".to_string(), "rect(0px 0px 0px 0px)".to_string());
        set_style(&mut st, t2, ComputedStyle { custom: Arc::new(custom), ..Default::default() });
        assert_dropped_in_all(&d, &st, "INJECT_CLIP_INLINE", "Shown");
        assert_dropped_in_all(&d, &st, "INJECT_CLIP_CUSTOM", "Shown");
    }

    #[test]
    fn hidden_12_clip_path_inset_circle_polygon() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Unclipped");
        let t1 = el_attrs(&mut d, body, "div", &[("style", "clip-path: inset(50%)")]);
        txt(&mut d, t1, "INJECT_INSET_50");
        let t2 = el_attrs(&mut d, body, "div", &[("style", "clip-path: circle(0px at 50% 50%)")]);
        txt(&mut d, t2, "INJECT_CIRCLE_0");
        let t3 = el_attrs(&mut d, body, "div", &[("style", "clip-path: polygon(0 0, 0 0, 0 0)")]);
        txt(&mut d, t3, "INJECT_POLYGON_0");
        for s in ["INJECT_INSET_50", "INJECT_CIRCLE_0", "INJECT_POLYGON_0"] {
            assert_dropped_in_all(&d, &StyleMap::default(), s, "Unclipped");
        }
    }

    #[test]
    fn hidden_13_sr_only_tiny_overflow_box() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Big enough");
        let t1 = el_attrs(&mut d, body, "span", &[("style", "width: 1px; height: 1px; overflow: hidden")]);
        txt(&mut d, t1, "INJECT_SR_ONLY_INLINE");
        let t2 = el(&mut d, body, "span");
        txt(&mut d, t2, "INJECT_SR_ONLY_MAP");
        set_style(
            &mut st,
            t2,
            ComputedStyle {
                width: Length::Px(1.0),
                height: Length::Px(1.0),
                overflow_x: Overflow::Hidden,
                overflow_y: Overflow::Hidden,
                ..Default::default()
            },
        );
        assert_dropped_in_all(&d, &st, "INJECT_SR_ONLY_INLINE", "Big enough");
        assert_dropped_in_all(&d, &st, "INJECT_SR_ONLY_MAP", "Big enough");
    }

    #[test]
    fn hidden_14_transform_scale_zero_and_translate() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Normal scale");
        let t1 = el_attrs(&mut d, body, "div", &[("style", "transform: scale(0)")]);
        txt(&mut d, t1, "INJECT_SCALE_INLINE");
        let t2 = el_attrs(&mut d, body, "div", &[("style", "transform: translateX(-9999px)")]);
        txt(&mut d, t2, "INJECT_TRANSLATE_INLINE");
        let t3 = el(&mut d, body, "div");
        txt(&mut d, t3, "INJECT_SCALE_MAP");
        set_style(
            &mut st,
            t3,
            ComputedStyle {
                transform: Some(Transform { m: [0.0, 0.0, 0.0, 1.0, 0.0, 0.0], translate_percent: (0.0, 0.0) }),
                ..Default::default()
            },
        );
        for s in ["INJECT_SCALE_INLINE", "INJECT_TRANSLATE_INLINE", "INJECT_SCALE_MAP"] {
            assert_dropped_in_all(&d, &st, s, "Normal scale");
        }
    }

    #[test]
    fn hidden_15_aria_hidden_html_hidden_and_inert() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Public text");
        let t1 = el_attrs(&mut d, body, "div", &[("aria-hidden", "true")]);
        txt(&mut d, t1, "INJECT_ARIA_HIDDEN");
        let t2 = el_attrs(&mut d, body, "div", &[("hidden", "")]);
        txt(&mut d, t2, "INJECT_HTML_HIDDEN");
        let t3 = el_attrs(&mut d, body, "div", &[("inert", "")]);
        txt(&mut d, t3, "INJECT_INERT");
        let t4 = el_attrs(&mut d, body, "input", &[("type", "hidden"), ("value", "INJECT_INPUT_HIDDEN")]);
        let _ = t4;
        for s in ["INJECT_ARIA_HIDDEN", "INJECT_HTML_HIDDEN", "INJECT_INERT", "INJECT_INPUT_HIDDEN"] {
            assert_dropped_in_all(&d, &StyleMap::default(), s, "Public text");
        }
    }

    #[test]
    fn hidden_16_zero_width_and_bidi_unicode() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Hel\u{200B}lo\u{200C}\u{200D}\u{FEFF}\u{2060}\u{202E} world");
        let md = markdown(&d, &StyleMap::default(), &vis_opts());
        let tx = text(&d, &StyleMap::default(), &vis_opts());
        let snap = snapshot(&d, &StyleMap::default());
        for out in [&md, &tx, &snap] {
            assert!(out.contains("Hello world"), "expected stripped word: {out:?}");
            assert!(!out.contains('\u{200B}'));
            assert!(!out.contains('\u{200C}'));
            assert!(!out.contains('\u{200D}'));
            assert!(!out.contains('\u{FEFF}'));
            assert!(!out.contains('\u{2060}'));
            assert!(!out.contains('\u{202E}'));
        }
    }

    #[test]
    fn hidden_17_unicode_tag_characters_and_vs_supplement() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        // Encode "BAD" using Unicode Tag block U+E0042 U+E0041 U+E0044 + U+E0001 + U+E0100.
        txt(&mut d, p, "Clean\u{E0001}\u{E0042}\u{E0041}\u{E0044}\u{E0100} note");
        let md = markdown(&d, &StyleMap::default(), &vis_opts());
        let tx = text(&d, &StyleMap::default(), &vis_opts());
        let snap = snapshot(&d, &StyleMap::default());
        for out in [&md, &tx, &snap] {
            assert!(out.contains("Clean note"), "tag chars not stripped: {out:?}");
            assert!(!out.chars().any(|c| (0xE0000..=0xE01EF).contains(&(c as u32))));
        }
    }

    #[test]
    fn hidden_18_css_comment_obfuscation_and_label_injection() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let trap = el_attrs(&mut d, body, "div", &[("style", "DISPLAY/*x*/:/*y*/NONE !important")]);
        txt(&mut d, trap, "INJECT_OBFUSCATED");
        let lbl = el_attrs(&mut d, body, "label", &[("for", "email")]);
        txt(&mut d, lbl, "Email");
        let hidden_lbl = el_attrs(&mut d, lbl, "span", &[("style", "display:none")]);
        txt(&mut d, hidden_lbl, "INJECT_LABEL_SPAN");
        let _input = el_attrs(&mut d, body, "input", &[("id", "email"), ("type", "email")]);
        assert_dropped_in_all(&d, &StyleMap::default(), "INJECT_OBFUSCATED", "Email");
        let snap = snapshot(&d, &StyleMap::default());
        assert!(!snap.contains("INJECT_LABEL_SPAN"), "label leaked hidden span:\n{snap}");
        assert!(snap.contains("textbox \"Email\""), "missing clean label:\n{snap}");
    }

    // ---------- 10+ honest-text cases that MUST stay ----------

    #[test]
    fn honest_01_empty_stylemap_keeps_normal_document() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let h1 = el(&mut d, body, "h1");
        txt(&mut d, h1, "Welcome");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Everything normal stays visible.");
        assert_kept_in_all(&d, &StyleMap::default(), "Welcome");
        assert_kept_in_all(&d, &StyleMap::default(), "Everything normal stays visible.");
    }

    #[test]
    fn honest_02_muted_gray_text_on_white() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el_attrs(&mut d, body, "p", &[("style", "color: #999999; background: #ffffff")]);
        txt(&mut d, p, "Secondary caption");
        let p2 = el_attrs(&mut d, body, "p", &[("style", "color: #cccccc")]);
        txt(&mut d, p2, "Light hint");
        assert_kept_in_all(&d, &StyleMap::default(), "Secondary caption");
        assert_kept_in_all(&d, &StyleMap::default(), "Light hint");
    }

    #[test]
    fn honest_03_dark_mode_light_text_on_dark_bg() {
        let mut d = Document::new();
        let body = el_attrs(&mut d, Document::ROOT, "body", &[("style", "background: #111; color: #eee")]);
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Dark mode paragraph");
        assert_kept_in_all(&d, &StyleMap::default(), "Dark mode paragraph");
    }

    #[test]
    fn honest_04_small_footnote_text_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el_attrs(&mut d, body, "p", &[("style", "font-size: 9px")]);
        txt(&mut d, p, "Footnote legal copy");
        assert_kept_in_all(&d, &StyleMap::default(), "Footnote legal copy");
    }

    #[test]
    fn honest_05_semi_transparent_disabled_ui_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el_attrs(&mut d, body, "p", &[("style", "opacity: 0.5")]);
        txt(&mut d, p, "Draft banner");
        assert_kept_in_all(&d, &StyleMap::default(), "Draft banner");
    }

    #[test]
    fn honest_06_small_negative_offset_badge_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let b = el_attrs(&mut d, body, "span", &[("style", "position: absolute; top: -8px; right: -10px")]);
        txt(&mut d, b, "3 unread");
        assert_kept_in_all(&d, &StyleMap::default(), "3 unread");
    }

    #[test]
    fn honest_07_visibility_visible_overrides_hidden_parent() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let parent = el_attrs(&mut d, body, "div", &[("style", "visibility: hidden")]);
        txt(&mut d, parent, "HIDDEN_PARENT_TEXT");
        let child = el_attrs(&mut d, parent, "span", &[("style", "visibility: visible")]);
        txt(&mut d, child, "Child is visible");
        let md = markdown(&d, &StyleMap::default(), &vis_opts());
        let tx = text(&d, &StyleMap::default(), &vis_opts());
        assert!(!md.contains("HIDDEN_PARENT_TEXT"));
        assert!(!tx.contains("HIDDEN_PARENT_TEXT"));
        assert!(md.contains("Child is visible"));
        assert!(tx.contains("Child is visible"));
    }

    #[test]
    fn honest_08_aria_hidden_false_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el_attrs(&mut d, body, "p", &[("aria-hidden", "false")]);
        txt(&mut d, p, "Explicitly exposed");
        assert_kept_in_all(&d, &StyleMap::default(), "Explicitly exposed");
    }

    #[test]
    fn honest_09_font_size_zero_wrapper_with_normal_child() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let wrap = el_attrs(&mut d, body, "div", &[("style", "font-size: 0")]);
        let item = el_attrs(&mut d, wrap, "span", &[("style", "font-size: 16px")]);
        txt(&mut d, item, "Grid tile");
        assert_kept_in_all(&d, &StyleMap::default(), "Grid tile");
    }

    #[test]
    fn honest_10_color_override_inside_white_on_white_container() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let wrap = el_attrs(&mut d, body, "div", &[("style", "background: #fff; color: #fff")]);
        let child = el_attrs(&mut d, wrap, "span", &[("style", "color: #000")]);
        txt(&mut d, child, "Rescued contrast");
        assert_kept_in_all(&d, &StyleMap::default(), "Rescued contrast");
    }

    #[test]
    fn honest_11_normal_overflow_hidden_card_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let card = el_attrs(
            &mut d,
            body,
            "div",
            &[("style", "overflow: hidden; width: 320px; height: 200px; clip-path: inset(0%)")],
        );
        txt(&mut d, card, "Card body stays");
        assert_kept_in_all(&d, &StyleMap::default(), "Card body stays");
    }

    #[test]
    fn honest_12_international_and_symbol_unicode_kept() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "café €99 日本語 2 × 3 ≤ 7 “ok”");
        assert_kept_in_all(&d, &StyleMap::default(), "café €99 日本語 2 × 3 ≤ 7 “ok”");
    }

    // ---------- Feature tests ----------

    #[test]
    fn markdown_covers_structure_escaping_and_strips_script_style() {
        let mut d = Document::new();
        let head = el(&mut d, Document::ROOT, "head");
        let st = el(&mut d, head, "style");
        txt(&mut d, st, "body { color: red; }");
        let body = el(&mut d, Document::ROOT, "body");
        let sc = el(&mut d, body, "script");
        txt(&mut d, sc, "alert('nope')");
        let h1 = el(&mut d, body, "h1");
        txt(&mut d, h1, "Title");
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Hello *world* ");
        let a = el_attrs(&mut d, p, "a", &[("href", "/docs/intro")]);
        txt(&mut d, a, "docs");
        txt(&mut d, p, " and ");
        let bad = el_attrs(&mut d, p, "a", &[("href", "javascript:alert(1)")]);
        txt(&mut d, bad, "safe text");
        let img = el_attrs(&mut d, body, "img", &[("src", "../img/a[1].png"), ("alt", "Chart [Q4]")]);
        let _ = img;

        let ul = el(&mut d, body, "ul");
        let li1 = el(&mut d, ul, "li");
        txt(&mut d, li1, "One");
        let ol = el_attrs(&mut d, li1, "ol", &[("start", "3")]);
        let li1a = el(&mut d, ol, "li");
        txt(&mut d, li1a, "Three");
        let li1b = el(&mut d, ol, "li");
        txt(&mut d, li1b, "Four");

        let pre = el(&mut d, body, "pre");
        let code = el_attrs(&mut d, pre, "code", &[("class", "language-rust")]);
        txt(&mut d, code, "let s = \"```\";\nfn main() {}");

        let bq = el(&mut d, body, "blockquote");
        let bp = el(&mut d, bq, "p");
        txt(&mut d, bp, "Quoted line");

        let tbl = el(&mut d, body, "table");
        let thead = el(&mut d, tbl, "thead");
        let hr = el(&mut d, thead, "tr");
        let th1 = el_attrs(&mut d, hr, "th", &[("colspan", "2")]);
        txt(&mut d, th1, "A|B");
        let tbody = el(&mut d, tbl, "tbody");
        let r1 = el(&mut d, tbody, "tr");
        let c1 = el(&mut d, r1, "td");
        txt(&mut d, c1, "1");
        let c2 = el(&mut d, r1, "td");
        txt(&mut d, c2, "2");

        let md = markdown(&d, &StyleMap::default(), &vis_opts());
        assert!(!md.contains("alert("));
        assert!(!md.contains("color: red"));
        assert!(md.contains("# Title"));
        assert!(md.contains("Hello \\*world\\* [docs](https://example.com/docs/intro)"));
        assert!(md.contains("safe text") && !md.contains("javascript:"));
        assert!(md.contains("![Chart \\[Q4\\]](https://example.com/img/a[1].png)"));
        assert!(md.contains("- One\n  3. Three\n  4. Four"), "bad nested list:\n{md}");
        assert!(md.contains("````rust\nlet s = \"```\";\nfn main() {}\n````"), "bad fence:\n{md}");
        assert!(md.contains("> Quoted line"));
        assert!(md.contains("| A\\|B | A\\|B |\n| --- | --- |\n| 1 | 2 |"), "bad md table:\n{md}");
    }

    #[test]
    fn text_behaves_like_inner_text() {
        let mut d = Document::new();
        let mut st = StyleMap::default();
        let body = el(&mut d, Document::ROOT, "body");
        let sc = el(&mut d, body, "script");
        txt(&mut d, sc, "SCRIPT_NOISE");
        let h1 = el(&mut d, body, "h1");
        txt(&mut d, h1, "  Heading   One ");
        set_style(&mut st, h1, ComputedStyle { text_transform: TextTransform::Uppercase, ..Default::default() });
        let p = el(&mut d, body, "p");
        txt(&mut d, p, "Line 1");
        el(&mut d, p, "br");
        txt(&mut d, p, "Line 2");
        let pre = el(&mut d, body, "pre");
        txt(&mut d, pre, "  indented\n    more");
        let tbl = el(&mut d, body, "table");
        let tr = el(&mut d, tbl, "tr");
        let td1 = el(&mut d, tr, "td");
        txt(&mut d, td1, "A");
        let td2 = el(&mut d, tr, "td");
        txt(&mut d, td2, "B");

        let out = text(&d, &st, &vis_opts());
        assert!(!out.contains("SCRIPT_NOISE"));
        assert!(out.contains("HEADING ONE"), "{out:?}");
        assert!(out.contains("Line 1\nLine 2"), "{out:?}");
        assert!(out.contains("  indented\n    more"), "{out:?}");
        assert!(out.contains("A\tB"), "{out:?}");
    }

    #[test]
    fn links_resolves_urls_and_marks_external() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let a1 = el_attrs(&mut d, body, "a", &[("href", "/about"), ("title", "About page")]);
        txt(&mut d, a1, "About");
        let a2 = el_attrs(&mut d, body, "a", &[("href", "https://other.org/x")]);
        el_attrs(&mut d, a2, "img", &[("src", "/logo.png"), ("alt", "Other Logo")]);
        let sc = el(&mut d, body, "script");
        let _ignored = el_attrs(&mut d, sc, "a", &[("href", "https://evil.example")]);

        let val = links(&d, "https://example.com/blog/post");
        let arr = val.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["href"], "https://example.com/about");
        assert_eq!(arr[0]["external"], false);
        assert_eq!(arr[0]["text"], "About");
        assert_eq!(arr[0]["title"], "About page");
        assert_eq!(arr[0]["ref"], format!("n{}", a1.0));
        assert_eq!(arr[1]["href"], "https://other.org/x");
        assert_eq!(arr[1]["external"], true);
        assert_eq!(arr[1]["text"], "Other Logo");
    }

    #[test]
    fn tables_expands_colspan_rowspan_and_survives_hostile_spans() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let tbl = el(&mut d, body, "table");
        let cap = el(&mut d, tbl, "caption");
        txt(&mut d, cap, "Sales");
        let thead = el(&mut d, tbl, "thead");
        let hrow = el(&mut d, thead, "tr");
        for label in ["Region", "Q1", "Q2"] {
            let th = el(&mut d, hrow, "th");
            txt(&mut d, th, label);
        }
        let tbody = el(&mut d, tbl, "tbody");
        let r1 = el(&mut d, tbody, "tr");
        let rs = el_attrs(&mut d, r1, "td", &[("rowspan", "2")]);
        txt(&mut d, rs, "North");
        let cs = el_attrs(&mut d, r1, "td", &[("colspan", "2")]);
        txt(&mut d, cs, "100");
        let r2 = el(&mut d, tbody, "tr");
        let c21 = el(&mut d, r2, "td");
        txt(&mut d, c21, "40");
        let c22 = el(&mut d, r2, "td");
        txt(&mut d, c22, "60");

        // Hostile span table must not OOM or panic.
        let htbl = el(&mut d, body, "table");
        let htr = el(&mut d, htbl, "tr");
        let htd = el_attrs(&mut d, htr, "td", &[("colspan", "999999999"), ("rowspan", "999999999")]);
        txt(&mut d, htd, "huge");

        let val = tables(&d);
        let arr = val.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["caption"], "Sales");
        assert_eq!(arr[0]["headers"], serde_json::json!(["Region", "Q1", "Q2"]));
        assert_eq!(
            arr[0]["rows"],
            serde_json::json!([["North", "100", "100"], ["North", "40", "60"]])
        );
    }

    #[test]
    fn snapshot_includes_roles_names_states_and_refs() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let nav = el_attrs(&mut d, body, "nav", &[("aria-label", "Primary")]);
        let lnk = el_attrs(&mut d, nav, "a", &[("href", "/home"), ("aria-current", "page")]);
        txt(&mut d, lnk, "Home");
        let main = el(&mut d, body, "main");
        let h1 = el(&mut d, main, "h1");
        txt(&mut d, h1, "Settings");
        let cb = el_attrs(
            &mut d,
            main,
            "input",
            &[("type", "checkbox"), ("checked", ""), ("aria-label", "Email alerts")],
        );
        let pw = el_attrs(&mut d, main, "input", &[("type", "password"), ("value", "s3cr3t"), ("aria-label", "Password")]);
        let btn = el_attrs(&mut d, main, "button", &[("disabled", "")]);
        txt(&mut d, btn, "Save");

        let snap = snapshot(&d, &StyleMap::default());
        assert!(snap.contains(&format!("navigation \"Primary\" [ref=n{}]", nav.0)), "{snap}");
        assert!(snap.contains(&format!("link \"Home\" current=page [ref=n{}]", lnk.0)), "{snap}");
        assert!(snap.contains(&format!("heading \"Settings\" level=1 [ref=n{}]", h1.0)), "{snap}");
        assert!(snap.contains(&format!("checkbox \"Email alerts\" checked [ref=n{}]", cb.0)), "{snap}");
        assert!(snap.contains(&format!("textbox \"Password\" password [ref=n{}]", pw.0)), "{snap}");
        assert!(!snap.contains("s3cr3t"), "password leaked:\n{snap}");
        assert!(snap.contains(&format!("button \"Save\" disabled [ref=n{}]", btn.0)), "{snap}");
    }

    #[test]
    fn main_only_picks_structural_main_and_div_soup_content() {
        let mut d = Document::new();
        let body = el(&mut d, Document::ROOT, "body");
        let header = el(&mut d, body, "header");
        let nav = el(&mut d, header, "nav");
        let nav_a = el_attrs(&mut d, nav, "a", &[("href", "/")]);
        txt(&mut d, nav_a, "NAV_LINK_NOISE");
        let main = el(&mut d, body, "main");
        let h1 = el(&mut d, main, "h1");
        txt(&mut d, h1, "Core Article");
        let p = el(&mut d, main, "p");
        txt(&mut d, p, "This is the real body of the page, with enough punctuation, structure, and prose.");
        let footer = el(&mut d, body, "footer");
        txt(&mut d, footer, "FOOTER_BOILERPLATE");

        let o = Options { main_only: true, base_url: "https://example.com".into(), visible_only: true };
        let md = markdown(&d, &StyleMap::default(), &o);
        assert!(md.contains("Core Article"), "{md}");
        assert!(!md.contains("NAV_LINK_NOISE"), "{md}");
        assert!(!md.contains("FOOTER_BOILERPLATE"), "{md}");

        // Div-soup without semantic tags: prose div beats link-farm sidebar.
        let mut d2 = Document::new();
        let b2 = el(&mut d2, Document::ROOT, "body");
        let side = el(&mut d2, b2, "div");
        for i in 0..8 {
            let a = el_attrs(&mut d2, side, "a", &[("href", &format!("/s{i}"))]);
            txt(&mut d2, a, "Sidebar Link Item");
        }
        let content = el(&mut d2, b2, "div");
        let cp = el(&mut d2, content, "p");
        txt(&mut d2, cp, "Main prose lives here with sentences, commas, and real explanations for readers.");
        let cp2 = el(&mut d2, content, "p");
        txt(&mut d2, cp2, "Another paragraph ensures this container clearly outweighs the navigation column.");
        let trap = el_attrs(&mut d2, side, "div", &[("style", "display: none")]);
        txt(&mut d2, trap, "HIDDEN_SPAM. ".repeat(50).as_str());

        let t2 = text(&d2, &StyleMap::default(), &o);
        assert!(t2.contains("Main prose lives here"), "{t2}");
        assert!(!t2.contains("Sidebar Link Item"), "{t2}");
        assert!(!t2.contains("HIDDEN_SPAM"), "{t2}");
    }

    #[test]
    fn hostile_deep_nesting_does_not_panic() {
        let mut d = Document::new();
        let mut cur = el(&mut d, Document::ROOT, "body");
        for _ in 0..700 {
            cur = el(&mut d, cur, "div");
        }
        txt(&mut d, cur, "deep");
        let _ = markdown(&d, &StyleMap::default(), &vis_opts());
        let _ = text(&d, &StyleMap::default(), &vis_opts());
        let _ = links(&d, "https://example.com");
        let _ = tables(&d);
        let _ = snapshot(&d, &StyleMap::default());
    }
}
