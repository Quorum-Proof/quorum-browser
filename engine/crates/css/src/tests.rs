use super::*;
use anvil_dom::Document;
use std::time::Instant;

fn doc_with_body() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let html = doc.create_element("html");
    let body = doc.create_element("body");
    doc.append(Document::ROOT, html);
    doc.append(html, body);
    (doc, html, body)
}

fn approx(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

#[test]
fn error_recovery_preserves_neighbors_and_rules() {
    let (mut doc, _, body) = doc_with_body();
    let div = doc.create_element("div");
    doc.set_attr(div, "class", "box");
    doc.append(body, div);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .box {
            color: not-a-color;
            width: 120px;
            unknown-prop: 123px foo bar;
            height: 80px;
            margin: ;
            opacity: 0.5;
            padding: -20px;
            z-index: 7;
        }
        @@@@ broken rule { color: yellow; }
        div >>> invalid { width: 999px; }
        div { background-color: #112233; }
        "#,
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let s = map.get(div).unwrap();
    assert_eq!(s.width, Length::Px(120.0));
    assert_eq!(s.height, Length::Px(80.0));
    assert!(approx(s.opacity, 0.5, 1e-4));
    assert_eq!(s.z_index, Some(7));
    assert_eq!(s.padding.top, Length::Px(0.0));
    assert_eq!(s.background_color, Color { r: 0x11, g: 0x22, b: 0x33, a: 255 });
}

#[test]
fn user_agent_stylesheet_defaults() {
    let (mut doc, html, body) = doc_with_body();
    let head = doc.create_element("head");
    let script = doc.create_element("script");
    let h1 = doc.create_element("h1");
    let span = doc.create_element("span");
    let strong = doc.create_element("strong");
    let em = doc.create_element("em");
    let link = doc.create_element("a");
    doc.set_attr(link, "href", "https://example.com");
    let ul = doc.create_element("ul");
    let li = doc.create_element("li");
    let ul2 = doc.create_element("ul");
    let table = doc.create_element("table");
    let tr = doc.create_element("tr");
    let th = doc.create_element("th");
    let hidden = doc.create_element("div");
    doc.set_attr(hidden, "hidden", "");
    let pre = doc.create_element("pre");

    doc.append(html, head);
    doc.append(head, script);
    doc.append(body, h1);
    doc.append(body, span);
    doc.append(body, strong);
    doc.append(body, em);
    doc.append(body, link);
    doc.append(body, ul);
    doc.append(ul, li);
    doc.append(li, ul2);
    doc.append(body, table);
    doc.append(table, tr);
    doc.append(tr, th);
    doc.append(body, hidden);
    doc.append(body, pre);

    let engine = StyleEngine::new();
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());

    assert_eq!(map.get(head).unwrap().display, Display::None);
    assert_eq!(map.get(script).unwrap().display, Display::None);
    assert_eq!(map.get(body).unwrap().display, Display::Block);
    assert_eq!(map.get(body).unwrap().margin.top, Length::Px(8.0));
    assert_eq!(map.get(h1).unwrap().display, Display::Block);
    assert!(approx(map.get(h1).unwrap().font.size, 32.0, 0.01));
    assert_eq!(map.get(h1).unwrap().font.weight, 700);
    assert_eq!(map.get(span).unwrap().display, Display::Inline);
    assert_eq!(map.get(strong).unwrap().font.weight, 700);
    assert!(map.get(em).unwrap().font.italic);
    assert!(map.get(link).unwrap().underline);
    assert_eq!(map.get(link).unwrap().color, Color { r: 0, g: 0, b: 0xee, a: 255 });
    assert_eq!(map.get(link).unwrap().cursor, "pointer");
    assert_eq!(map.get(ul).unwrap().list_style, "disc");
    assert_eq!(map.get(li).unwrap().display, Display::ListItem);
    assert_eq!(map.get(ul2).unwrap().list_style, "circle");
    assert_eq!(map.get(table).unwrap().display, Display::Table);
    assert_eq!(map.get(tr).unwrap().display, Display::TableRow);
    assert_eq!(map.get(th).unwrap().display, Display::TableCell);
    assert_eq!(map.get(th).unwrap().font.weight, 700);
    assert_eq!(map.get(hidden).unwrap().display, Display::None);
    assert_eq!(map.get(pre).unwrap().white_space, WhiteSpace::Pre);
    assert_eq!(map.get(pre).unwrap().font.families, vec!["monospace".to_string()]);
}

#[test]
fn cascade_origins_specificity_important_layers_and_revert() {
    let (mut doc, _, body) = doc_with_body();
    let d1 = doc.create_element("div");
    doc.set_attr(d1, "id", "hero");
    doc.set_attr(d1, "class", "card primary");
    doc.set_attr(d1, "style", "padding-top: 9px;");
    doc.append(body, d1);

    let d2 = doc.create_element("div");
    doc.set_attr(d2, "class", "rev");
    doc.append(body, d2);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        @layer base, components, utilities;

        @layer utilities {
            .card { color: green; padding-top: 1px !important; }
        }
        @layer base {
            #hero { color: red; z-index: 1 !important; padding-top: 2px !important; }
        }
        @layer components {
            .card.primary { color: blue; z-index: 2 !important; }
        }
        /* Unlayered normal beats all layers, even lower specificity */
        div { opacity: 0.75; }
        @layer utilities {
            #hero { opacity: 0.2; }
        }

        /* Nested layer a.sub ranks below a for normal, above a for !important */
        @layer a {
            #hero { order: 10; flex-grow: 1 !important; }
            @layer sub {
                #hero { order: 99; flex-grow: 5 !important; }
            }
        }

        /* revert rolls author back to UA (div => block); revert-layer rolls back to previous layer */
        @layer base {
            .rev { display: inline; color: rgb(10, 20, 30); }
        }
        @layer utilities {
            .rev { display: revert; color: revert-layer; }
        }
        "#,
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let s1 = map.get(d1).unwrap();
    // Normal layered: utilities beats base even though #hero has higher specificity!
    assert_eq!(s1.color, Color { r: 0, g: 128, b: 0, a: 255 });
    // Important layered: reversed! base beats components and utilities!
    assert_eq!(s1.z_index, Some(1));
    assert_eq!(s1.padding.top, Length::Px(2.0));
    // Unlayered normal beats layered normal
    assert!(approx(s1.opacity, 0.75, 1e-4));
    // Nested sublayer: `a` beats `a.sub` for normal, `a.sub` beats `a` for !important
    assert_eq!(s1.order, 10);
    assert!(approx(s1.flex_grow, 5.0, 1e-4));

    let s2 = map.get(d2).unwrap();
    // `display: revert` restored UA `div { display: block }`
    assert_eq!(s2.display, Display::Block);
    // `color: revert-layer` rolled back from utilities to base
    assert_eq!(s2.color, Color { r: 10, g: 20, b: 30, a: 255 });

    // `clear()` clears author sheets while retaining UA sheet
    engine.clear();
    let map2 = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    assert_eq!(map2.get(d1).unwrap().display, Display::Block);
    assert_eq!(map2.get(d1).unwrap().color, Color::BLACK);
}

#[test]
fn media_supports_import_font_face_and_container() {
    let (mut doc, _, body) = doc_with_body();
    let box_el = doc.create_element("div");
    doc.set_attr(box_el, "class", "wrap");
    let item = doc.create_element("div");
    doc.set_attr(item, "class", "item");
    doc.append(body, box_el);
    doc.append(box_el, item);

    let mut engine = StyleEngine::new();
    let imports = engine.add_sheet(
        r#"
        @charset "utf-8";
        @import "reset.css";
        @import url("../theme.css") layer(theme) supports(display: flex) screen;
        @import "skipped.css" supports(display: not-a-display);

        @font-face {
            font-family: "Inter";
            src: local("Inter"), url("fonts/inter.woff2") format("woff2");
            font-weight: 600;
            font-style: italic;
        }

        @supports (display: grid) and (not (bogus-prop: 123)) {
            .wrap {
                display: grid;
                container: card / inline-size;
                width: 420px;
                --mode: dark;
            }
        }
        @supports (bogus-prop: 123) {
            .wrap { display: none; }
        }

        .item { width: 100px; }
        @media (min-width: 800px) {
            .item { width: 200px; }
        }
        @container card (min-width: 400px) {
            .item { height: 55px; }
        }
        @container card (min-width: 500px) {
            .item { height: 99px; }
        }
        @container style(--mode: dark) {
            .item { color: white; }
        }
        /* Late @import after rules must be ignored */
        @import "late.css";
        "#,
        "https://example.com/assets/css/app.css",
        None,
    );

    assert_eq!(
        imports,
        vec![
            "https://example.com/assets/css/reset.css".to_string(),
            "https://example.com/assets/theme.css".to_string(),
        ]
    );
    assert_eq!(
        engine.font_faces(),
        vec![(
            "Inter".to_string(),
            "https://example.com/assets/css/fonts/inter.woff2".to_string(),
            600,
            true
        )]
    );

    let wide = engine.compute(
        &doc,
        Viewport { width: 1024.0, height: 768.0, scale: 1.0 },
        &InteractionState::default(),
    );
    assert_eq!(wide.get(box_el).unwrap().display, Display::Grid);
    assert_eq!(wide.get(item).unwrap().width, Length::Px(200.0));
    assert_eq!(wide.get(item).unwrap().height, Length::Px(55.0));
    assert_eq!(wide.get(item).unwrap().color, Color::WHITE);

    let narrow = engine.compute(
        &doc,
        Viewport { width: 500.0, height: 768.0, scale: 1.0 },
        &InteractionState::default(),
    );
    assert_eq!(narrow.get(item).unwrap().width, Length::Px(100.0));
}

#[test]
fn css_nesting_explicit_implicit_and_nested_media() {
    let (mut doc, _, body) = doc_with_body();
    let card = doc.create_element("div");
    doc.set_attr(card, "class", "card active");
    let title = doc.create_element("h2");
    doc.set_attr(title, "class", "title");
    doc.append(body, card);
    doc.append(card, title);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .card {
            color: red;
            &.active { background-color: #222; }
            > .title { font-size: 24px; }
            &:hover { opacity: 0.8; }
            @media (min-width: 600px) {
                width: 300px;
            }
            color: navy;
        }
        "#,
        "",
        None,
    );

    let state = InteractionState {
        hovered: Some(card),
        ..Default::default()
    };
    let map = engine.compute(&doc, Viewport::default(), &state);
    let cs = map.get(card).unwrap();
    // Trailing `color: navy` comes after nested rules in source order
    assert_eq!(cs.color, Color { r: 0, g: 0, b: 128, a: 255 });
    assert_eq!(cs.background_color, Color { r: 0x22, g: 0x22, b: 0x22, a: 255 });
    assert_eq!(cs.width, Length::Px(300.0));
    assert!(approx(cs.opacity, 0.8, 1e-4));
    assert!(approx(map.get(title).unwrap().font.size, 24.0, 0.01));
}

#[test]
fn presentational_attributes_and_inline_style() {
    let (mut doc, _, body) = doc_with_body();
    doc.set_attr(body, "bgcolor", "ffeedd");
    let table = doc.create_element("table");
    doc.set_attr(table, "width", "80%");
    doc.set_attr(table, "cellpadding", "6");
    doc.set_attr(table, "cellspacing", "4");
    doc.set_attr(table, "align", "center");
    let tr = doc.create_element("tr");
    let td = doc.create_element("td");
    doc.set_attr(td, "nowrap", "");
    doc.set_attr(td, "valign", "top");
    let img = doc.create_element("img");
    doc.set_attr(img, "width", "320");
    doc.set_attr(img, "height", "240");
    doc.set_attr(img, "align", "left");
    let overridden = doc.create_element("div");
    doc.set_attr(overridden, "align", "right");
    doc.set_attr(overridden, "class", "override");
    let inline_el = doc.create_element("div");
    doc.set_attr(inline_el, "style", "color: invalid; width: 77px; height: 33px !important;");

    doc.append(body, table);
    doc.append(table, tr);
    doc.append(tr, td);
    doc.append(body, img);
    doc.append(body, overridden);
    doc.append(body, inline_el);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        ".override { text-align: left; } div { height: 10px !important; }",
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    assert_eq!(
        map.get(body).unwrap().background_color,
        Color { r: 0xff, g: 0xee, b: 0xdd, a: 255 }
    );
    assert_eq!(map.get(table).unwrap().width, Length::Percent(80.0));
    assert_eq!(map.get(table).unwrap().border_spacing, (4.0, 4.0));
    assert_eq!(map.get(table).unwrap().margin.left, Length::Auto);
    assert_eq!(map.get(td).unwrap().padding.top, Length::Px(6.0));
    assert_eq!(map.get(td).unwrap().white_space, WhiteSpace::NoWrap);
    assert_eq!(map.get(td).unwrap().vertical_align, VerticalAlign::Top);
    assert_eq!(map.get(img).unwrap().width, Length::Px(320.0));
    assert_eq!(map.get(img).unwrap().height, Length::Px(240.0));
    assert_eq!(map.get(img).unwrap().float, Float::Left);
    // Author rule beats presentational attribute
    assert_eq!(map.get(overridden).unwrap().text_align, TextAlign::Left);
    // Inline !important beats author !important, and bad inline decl doesn't drop neighbors
    assert_eq!(map.get(inline_el).unwrap().width, Length::Px(77.0));
    assert_eq!(map.get(inline_el).unwrap().height, Length::Px(33.0));
}

#[test]
fn custom_properties_fallbacks_shorthands_and_cycles() {
    let (mut doc, html, body) = doc_with_body();
    let child = doc.create_element("div");
    doc.set_attr(child, "class", "child");
    doc.append(body, child);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        :root {
            --brand: #123456;
            --space: 12px;
            --double: calc(var(--space) * 2);
            --pad: 4px 8px;
            --cyc-a: var(--cyc-b, 10px);
            --cyc-b: var(--cyc-a, 20px);
            --bad-color: 99px;
        }
        .child {
            color: var(--brand);
            width: var(--double);
            padding: var(--pad);
            margin-top: var(--missing, 15px);
            font-family: var(--missing-font, "Helvetica Neue", Arial, sans-serif);
            /* External fallback on cyclic var works; direct cyclic var is IACVT -> unset */
            background-color: var(--cyc-a, #00ff00);
            border-top-width: 5px;
            border-top-style: solid;
            /* IACVT on color falls back to unset (inherits parent color: black), NOT red */
            border-top-color: red;
            border-top-color: var(--bad-color);
            height: 50px;
            height: var(--cyc-a);
        }
        "#,
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let s = map.get(child).unwrap();
    assert_eq!(s.color, Color { r: 0x12, g: 0x34, b: 0x56, a: 255 });
    assert_eq!(s.width, Length::Px(24.0));
    assert_eq!(s.padding.top, Length::Px(4.0));
    assert_eq!(s.padding.right, Length::Px(8.0));
    assert_eq!(s.margin.top, Length::Px(15.0));
    assert_eq!(
        s.font.families,
        vec!["Helvetica Neue".to_string(), "Arial".to_string(), "sans-serif".to_string()]
    );
    assert_eq!(s.background_color, Color { r: 0, g: 255, b: 0, a: 255 });
    // Cyclic vars must be absent from custom map (guaranteed-invalid)
    assert!(!map.get(html).unwrap().custom.contains_key("--cyc-a"));
    assert!(!map.get(html).unwrap().custom.contains_key("--cyc-b"));
    // IACVT height falls back to unset -> initial (`auto`), NOT 50px
    assert_eq!(s.height, Length::Auto);
    // IACVT border-top-color falls back to unset -> initial (`currentColor` = #123456), NOT red
    assert_eq!(s.border.top.color, Color { r: 0x12, g: 0x34, b: 0x56, a: 255 });
}

#[test]
fn units_calc_min_max_clamp_and_line_height_inheritance() {
    let (mut doc, html, body) = doc_with_body();
    let parent = doc.create_element("div");
    doc.set_attr(parent, "class", "p");
    let child = doc.create_element("div");
    doc.set_attr(child, "class", "c");
    doc.append(body, parent);
    doc.append(parent, child);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        html { font-size: 20px; }
        .p {
            font-size: 1.5em; /* 30px */
            line-height: 2;   /* unitless: 60px on .p, inherits multiplier 2 */
        }
        .c {
            font-size: 2rem;  /* 40px */
            width: calc(100% - 2rem);
            height: clamp(10px, 5vh, 100px);
            min-width: min(2in, 10cm);
            max-width: max(30pt, 2em);
            margin-left: 10vw;
            margin-right: 10dvh;
            padding-left: 4ch;
            padding-right: 2ex;
        }
        "#,
        "",
        None,
    );

    let view = Viewport { width: 1000.0, height: 800.0, scale: 1.0 };
    let map = engine.compute(&doc, view, &InteractionState::default());

    assert!(approx(map.get(html).unwrap().font.size, 20.0, 0.01));
    assert!(approx(map.get(parent).unwrap().font.size, 30.0, 0.01));
    assert!(approx(map.get(parent).unwrap().line_height.unwrap(), 60.0, 0.01));

    let cs = map.get(child).unwrap();
    assert!(approx(cs.font.size, 40.0, 0.01));
    // Inherited unitless line-height 2 * 40px = 80px!
    assert!(approx(cs.line_height.unwrap(), 80.0, 0.01));
    assert_eq!(cs.width, Length::Calc(-40.0, 100.0));
    assert_eq!(cs.height, Length::Px(40.0)); // 5vh of 800 = 40px
    assert_eq!(cs.min_width, Length::Px(192.0)); // min(192px, ~377.95px)
    assert_eq!(cs.max_width, Some(Length::Px(80.0))); // max(40px, 80px)
    assert_eq!(cs.margin.left, Length::Px(100.0)); // 10vw of 1000
    assert_eq!(cs.margin.right, Length::Px(80.0)); // 10dvh of 800
    assert_eq!(cs.padding.left, Length::Px(80.0)); // 4ch * (0.5 * 40)
    assert_eq!(cs.padding.right, Length::Px(40.0)); // 2ex * (0.5 * 40)
}

#[test]
fn colors_all_spaces_color_mix_and_currentcolor() {
    let (mut doc, _, body) = doc_with_body();
    let el = doc.create_element("div");
    doc.set_attr(el, "class", "c");
    let el2 = doc.create_element("div");
    doc.set_attr(el2, "class", "c2");
    let el3 = doc.create_element("div");
    doc.set_attr(el3, "class", "c3");
    doc.append(body, el);
    doc.append(body, el2);
    doc.append(body, el3);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .c {
            color: rebeccapurple;
            background-color: color-mix(in srgb, currentColor 50%, white);
            border-top: 2px solid rgb(255 0 128 / 50%);
            border-right: 2px solid hsl(120deg 100% 50%);
            border-bottom: 2px solid hwb(0 0% 0%);
            border-left: 2px solid #0f8c;
        }
        .c2 {
            color: oklab(0.627955 0.224863 0.125846);
            background-color: oklch(0.627955 0.257683 29.2339deg);
        }
        .c3 {
            color: color-mix(in oklch, red, blue);
            background-color: color-mix(in oklab, white 25%, black 75%);
        }
        "#,
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let s = map.get(el).unwrap();
    // rebeccapurple = (102, 51, 153)
    assert_eq!(s.color, Color { r: 102, g: 51, b: 153, a: 255 });
    // 50% rebeccapurple + 50% white = (179, 153, 204)
    assert!((s.background_color.r as i16 - 179).abs() <= 1);
    assert!((s.background_color.g as i16 - 153).abs() <= 1);
    assert!((s.background_color.b as i16 - 204).abs() <= 1);
    assert_eq!(s.border.top.color, Color { r: 255, g: 0, b: 128, a: 128 });
    assert_eq!(s.border.right.color, Color { r: 0, g: 255, b: 0, a: 255 });
    assert_eq!(s.border.bottom.color, Color { r: 255, g: 0, b: 0, a: 255 });
    assert_eq!(s.border.left.color, Color { r: 0, g: 255, b: 0x88, a: 0xcc });

    // oklab / oklch of sRGB pure red (#ff0000)
    let s2 = map.get(el2).unwrap();
    assert!(s2.color.r >= 250 && s2.color.g <= 5 && s2.color.b <= 5);
    assert!(s2.background_color.r >= 250 && s2.background_color.g <= 5 && s2.background_color.b <= 5);

    let s3 = map.get(el3).unwrap();
    assert_eq!(s3.color.a, 255);
    // Mid-gray in oklab (25% white, 75% black)
    assert!(s3.background_color.r > 20 && s3.background_color.r < 100);
    assert_eq!(s3.background_color.r, s3.background_color.g);
}

#[test]
fn all_computed_style_properties_and_shorthands() {
    let (mut doc, _, body) = doc_with_body();
    let el = doc.create_element("div");
    doc.set_attr(el, "class", "full");
    doc.set_attr(el, "data-badge", "NEW");
    doc.append(body, el);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .full {
            display: grid;
            position: sticky;
            float: right;
            clear: both;
            box-sizing: border-box;
            overflow: hidden scroll;
            visibility: hidden;
            opacity: 60%;
            z-index: 42;
            width: 400px;
            height: 200px;
            min-width: min-content;
            max-height: 90%;
            aspect-ratio: 16 / 9;
            inset: 10px 20px;
            margin: 1px 2px 3px 4px;
            padding: 5px 10px 15px;
            border: 2px dashed #336699;
            border-radius: 4px 8px 12px 16px / 2px;
            background: url("img/bg.png") center / cover no-repeat, linear-gradient(90deg, red, blue) #eeeeee;
            box-shadow: inset 1px 2px 3px 4px rgba(0, 0, 0, 0.5);
            text-shadow: 2px 3px 4px black;
            font: italic 700 18px/1.5 "Fira Code", monospace;
            letter-spacing: 1px;
            word-spacing: 3px;
            text-align: justify;
            text-indent: 12px;
            text-transform: uppercase;
            white-space: pre-wrap;
            vertical-align: middle;
            text-decoration: underline line-through wavy red;
            text-overflow: ellipsis;
            overflow-wrap: anywhere;
            word-break: break-all;
            direction: rtl;
            list-style: square inside;
            flex-flow: column-reverse wrap;
            flex: 2 0 150px;
            order: -3;
            place-content: space-between center;
            place-items: stretch flex-end;
            place-self: center start;
            gap: 8px 16px;
            grid-template-columns: repeat(3, minmax(100px, 1fr)) auto;
            grid-template-rows: 50px repeat(auto-fill, 100px);
            grid-auto-columns: 60px;
            grid-auto-rows: minmax(40px, 80px);
            grid-template-areas: "hdr hdr" "nav main";
            grid-auto-flow: column dense;
            grid-row: 1 / span 2;
            grid-column: main;
            object-fit: cover;
            transform: translate(10px, 50%) scale(2, 3);
            transform-origin: left bottom;
            border-collapse: collapse;
            border-spacing: 4px 6px;
            pointer-events: none;
            cursor: grab;
        }
        .full::before { content: "[" attr(data-badge) "]"; color: red; }
        .full::after { content: ""; display: block; }
        .full::marker { content: "• "; color: green; }
        .full::placeholder { color: #999; }
        "#,
        "https://cdn.example.com/app/",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let s = map.get(el).unwrap();

    assert_eq!(s.display, Display::Grid);
    assert_eq!(s.position, Position::Sticky);
    assert_eq!(s.float, Float::Right);
    assert_eq!(s.clear, Clear::Both);
    assert_eq!(s.box_sizing, BoxSizing::BorderBox);
    assert_eq!(s.overflow_x, Overflow::Hidden);
    assert_eq!(s.overflow_y, Overflow::Scroll);
    assert_eq!(s.visibility, Visibility::Hidden);
    assert!(approx(s.opacity, 0.6, 1e-4));
    assert_eq!(s.z_index, Some(42));
    assert_eq!(s.min_width, Length::MinContent);
    assert_eq!(s.max_height, Some(Length::Percent(90.0)));
    assert!(approx(s.aspect_ratio.unwrap(), 16.0 / 9.0, 1e-4));
    assert_eq!(s.inset.top, Length::Px(10.0));
    assert_eq!(s.inset.right, Length::Px(20.0));
    assert_eq!(s.margin, Sides { top: Length::Px(1.0), right: Length::Px(2.0), bottom: Length::Px(3.0), left: Length::Px(4.0) });
    assert_eq!(s.padding, Sides { top: Length::Px(5.0), right: Length::Px(10.0), bottom: Length::Px(15.0), left: Length::Px(10.0) });
    assert_eq!(s.border.top.width, 2.0);
    assert_eq!(s.border.top.style, BorderStyle::Dashed);
    assert_eq!(s.border.top.color, Color { r: 0x33, g: 0x66, b: 0x99, a: 255 });
    assert_eq!(s.radius, [Length::Px(4.0), Length::Px(8.0), Length::Px(12.0), Length::Px(16.0)]);
    assert_eq!(s.background_color, Color { r: 0xee, g: 0xee, b: 0xee, a: 255 });
    assert_eq!(s.background.len(), 2);
    assert_eq!(s.background[0].image, BackgroundImage::Url("https://cdn.example.com/app/img/bg.png".into()));
    assert_eq!(s.background[0].size, BgSize::Cover);
    assert_eq!(s.background[0].repeat, (false, false));
    assert!(matches!(s.background[1].image, BackgroundImage::Linear { dir: LinearDirection::Angle(angle), .. } if approx(angle, 90.0, 1e-3)));
    assert_eq!(s.shadows.len(), 1);
    assert!(s.shadows[0].inset);
    assert_eq!(s.text_shadows.len(), 1);
    assert!(s.font.italic);
    assert_eq!(s.font.weight, 700);
    assert!(approx(s.font.size, 18.0, 0.01));
    assert!(approx(s.line_height.unwrap(), 27.0, 0.01));
    assert_eq!(s.font.families, vec!["Fira Code".to_string(), "monospace".to_string()]);
    assert!(approx(s.font.letter_spacing, 1.0, 0.01));
    assert!(approx(s.font.word_spacing, 3.0, 0.01));
    assert_eq!(s.text_align, TextAlign::Justify);
    assert_eq!(s.text_indent, Length::Px(12.0));
    assert_eq!(s.text_transform, TextTransform::Uppercase);
    assert_eq!(s.white_space, WhiteSpace::PreWrap);
    assert_eq!(s.vertical_align, VerticalAlign::Middle);
    assert!(s.underline && s.line_through);
    assert!(s.text_overflow_ellipsis);
    assert!(s.overflow_wrap_anywhere);
    assert!(s.word_break_all);
    assert!(s.rtl);
    assert_eq!(s.list_style, "square");
    assert_eq!(s.flex_direction, FlexDirection::ColumnReverse);
    assert_eq!(s.flex_wrap, FlexWrap::Wrap);
    assert!(approx(s.flex_grow, 2.0, 1e-4));
    assert!(approx(s.flex_shrink, 0.0, 1e-4));
    assert_eq!(s.flex_basis, Length::Px(150.0));
    assert_eq!(s.order, -3);
    assert_eq!(s.align_content, Align::SpaceBetween);
    assert_eq!(s.justify_content, Align::Center);
    assert_eq!(s.align_items, Align::Stretch);
    assert_eq!(s.justify_items, Align::FlexEnd);
    assert_eq!(s.align_self, Align::Center);
    assert_eq!(s.justify_self, Align::Start);
    assert_eq!(s.row_gap, Length::Px(8.0));
    assert_eq!(s.column_gap, Length::Px(16.0));
    assert_eq!(s.grid_columns.len(), 2);
    assert_eq!(s.grid_rows.len(), 2);
    assert_eq!(s.grid_auto_columns, vec![Track::Px(60.0)]);
    assert_eq!(s.grid_auto_rows, vec![Track::MinMaxPx(40.0, 80.0)]);
    assert_eq!(s.grid_areas.len(), 2);
    assert!(s.grid_auto_flow_column && s.grid_auto_flow_dense);
    assert_eq!(s.grid_row, (GridLine::Line(1), GridLine::Span(2)));
    assert_eq!(s.grid_column, (GridLine::Named("main".into()), GridLine::Named("main".into())));
    assert_eq!(s.object_fit, ObjectFit::Cover);
    let tf = s.transform.unwrap();
    assert!(approx(tf.m[0], 2.0, 1e-4) && approx(tf.m[3], 3.0, 1e-4) && approx(tf.m[4], 10.0, 1e-4));
    assert_eq!(tf.translate_percent, (0.0, 50.0));
    assert_eq!(s.transform_origin, (Length::Percent(0.0), Length::Percent(100.0)));
    assert!(s.border_collapse);
    assert_eq!(s.border_spacing, (4.0, 6.0));
    assert!(s.pointer_events_none);
    assert_eq!(s.cursor, "grab");

    // Pseudo-elements
    let before = map.pseudo.get(&(el, Pseudo::Before)).unwrap();
    assert_eq!(before.content.as_deref(), Some("[NEW]"));
    assert_eq!(before.color, Color { r: 255, g: 0, b: 0, a: 255 });
    let after = map.pseudo.get(&(el, Pseudo::After)).unwrap();
    assert_eq!(after.content.as_deref(), Some(""));
    assert_eq!(after.display, Display::Block);
    let marker = map.pseudo.get(&(el, Pseudo::Marker)).unwrap();
    assert_eq!(marker.content.as_deref(), Some("• "));
    let ph = map.pseudo.get(&(el, Pseudo::Placeholder)).unwrap();
    assert_eq!(ph.color, Color { r: 0x99, g: 0x99, b: 0x99, a: 255 });
}

#[test]
fn hostile_inputs_do_not_panic_hang_or_oom() {
    let mut engine = StyleEngine::new();

    // Deeply nested blocks
    let mut deep_blocks = String::new();
    for _ in 0..500 {
        deep_blocks.push_str("@media all { ");
    }
    deep_blocks.push_str("div { color: red; }");
    for _ in 0..500 {
        deep_blocks.push('}');
    }
    engine.add_sheet(&deep_blocks, "", None);

    // Deeply nested calc() and color-mix()
    let deep_calc = format!(
        "div {{ width: {}1px{}; color: {}red, blue{}; }}",
        "calc(".repeat(120),
        ")".repeat(120),
        "color-mix(in srgb, ".repeat(60),
        ")".repeat(60),
    );
    engine.add_sheet(&deep_calc, "", None);

    // Cut-off files, huge numbers, huge repeat counts
    engine.add_sheet("div { width: 1e309px; grid-template-columns: repeat(999999999, 1fr); content: \"unclosed", "", None);
    engine.add_sheet("/* unclosed comment", "", None);
    engine.add_sheet("div { opacity: calc(1 / 0); ", "", None);

    // Billion-laughs var() expansion bomb
    let mut bomb = String::from(":root { --v0: aaaaaaaaaaaaaaaa;");
    for i in 1..25 {
        bomb.push_str(&format!("--v{i}: var(--v{p}) var(--v{p});", p = i - 1));
    }
    bomb.push_str("} div { font-family: var(--v24); }");
    engine.add_sheet(&bomb, "", None);

    // Deep DOM tree (2,000 nested divs)
    let mut doc = Document::new();
    let mut cur = Document::ROOT;
    for _ in 0..2000 {
        let d = doc.create_element("div");
        doc.append(cur, d);
        cur = d;
    }

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    assert_eq!(map.nodes.len(), 2000);
}

#[test]
fn benchmark_10k_rules_5k_elements() {
    let mut engine = StyleEngine::new();

    // Build 10,000 rules across id, class, tag, and a few universal rules
    let mut css = String::with_capacity(512 * 1024);
    for i in 0u32..4000 {
        css.push_str(&format!(
            "#id-{i} {{ width: {}px; color: #{:06x}; }}\n",
            (i % 400) + 10,
            i.wrapping_mul(2654435) & 0xffffff
        ));
    }
    for i in 0..5500 {
        css.push_str(&format!(
            ".cls-{i} {{ margin: {}px; padding: {}px; opacity: 0.9; }}\n",
            i % 20,
            i % 12
        ));
    }
    for i in 0..495 {
        css.push_str(&format!(
            "section.cls-{i} {{ display: flex; gap: 8px; }}\n"
        ));
    }
    for i in 0..5 {
        css.push_str(&format!("* {{ box-sizing: border-box; z-index: {i}; }}\n"));
    }
    engine.add_sheet(&css, "https://example.com/", None);

    // Build 5,000 elements
    let mut doc = Document::new();
    let html = doc.create_element("html");
    let body = doc.create_element("body");
    doc.append(Document::ROOT, html);
    doc.append(html, body);
    let mut sample_id = body;
    for i in 0..4998 {
        let tag = if i % 5 == 0 { "section" } else { "div" };
        let el = doc.create_element(tag);
        doc.set_attr(el, "id", &format!("id-{}", i % 4000));
        doc.set_attr(el, "class", &format!("cls-{} cls-{}", i % 5500, (i * 7) % 5500));
        doc.append(body, el);
        if i == 100 {
            sample_id = el;
        }
    }

    let t0 = Instant::now();
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let elapsed = t0.elapsed();

    assert_eq!(map.nodes.len(), 5000);
    let sample = map.get(sample_id).unwrap();
    assert_eq!(sample.box_sizing, BoxSizing::BorderBox);
    assert_eq!(sample.z_index, Some(4));
    assert_eq!(sample.width, Length::Px(110.0));
    assert_eq!(sample.display, Display::Flex);
    eprintln!(
        "BENCH 10,000 rules x 5,000 elements computed in {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    #[cfg(not(debug_assertions))]
    assert!(
        elapsed.as_millis() < 1000,
        "release compute took {:?}, expected well under 1s",
        elapsed
    );
}

#[test]
fn logical_properties_rtl_border_edge_cases_and_css_wide() {
    let (mut doc, _, body) = doc_with_body();
    let parent = doc.create_element("div");
    doc.set_attr(parent, "class", "parent");
    let ltr = doc.create_element("div");
    doc.set_attr(ltr, "class", "ltr");
    let rtl = doc.create_element("div");
    doc.set_attr(rtl, "class", "rtl");
    let b1 = doc.create_element("div");
    doc.set_attr(b1, "class", "b-solid-only");
    let b2 = doc.create_element("div");
    doc.set_attr(b2, "class", "b-width-only");
    let b3 = doc.create_element("div");
    doc.set_attr(b3, "class", "b-reset");
    doc.append(body, parent);
    doc.append(parent, ltr);
    doc.append(parent, rtl);
    doc.append(body, b1);
    doc.append(body, b2);
    doc.append(body, b3);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .parent {
            color: #aa0000;
            margin: 12px;
            font-size: 16px;
            line-height: 200%; /* 32px computed, inherits as 32px */
            font-weight: 400;
        }
        .ltr {
            margin: inherit;
            color: initial;
            margin-left: 5px;
            margin-inline-start: 22px;
            font-size: 40px; /* inherited percentage line-height stays 32px! */
            font-weight: bolder;
        }
        .rtl {
            direction: rtl;
            margin-inline-start: 30px;
            margin-inline-end: 7px;
            border-inline-start: 4px solid #0000ff;
            background-color: red;
            background-color: unset;
            font-weight: lighter;
        }
        .b-solid-only { color: #008000; border-style: solid; }
        .b-width-only { border-width: 10px; }
        .b-reset { color: #123456; border: 6px solid red; border-width: initial; border-color: initial; }
        "#,
        "",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());

    let s_ltr = map.get(ltr).unwrap();
    assert_eq!(s_ltr.margin.top, Length::Px(12.0));
    assert_eq!(s_ltr.margin.left, Length::Px(22.0));
    assert_eq!(s_ltr.color, Color::BLACK);
    assert!(approx(s_ltr.line_height.unwrap(), 32.0, 0.01));
    assert_eq!(s_ltr.font.weight, 700);

    let s_rtl = map.get(rtl).unwrap();
    assert!(s_rtl.rtl);
    assert_eq!(s_rtl.margin.right, Length::Px(30.0));
    assert_eq!(s_rtl.margin.left, Length::Px(7.0));
    assert_eq!(s_rtl.border.right.width, 4.0);
    assert_eq!(s_rtl.border.right.style, BorderStyle::Solid);
    assert_eq!(s_rtl.border.right.color, Color { r: 0, g: 0, b: 255, a: 255 });
    assert_eq!(s_rtl.background_color, Color::TRANSPARENT);
    assert_eq!(s_rtl.font.weight, 100);

    let sb1 = map.get(b1).unwrap();
    assert_eq!(sb1.border.top.width, 3.0);
    assert_eq!(sb1.border.top.color, Color { r: 0, g: 128, b: 0, a: 255 });

    let sb2 = map.get(b2).unwrap();
    assert_eq!(sb2.border.top.width, 0.0);

    let sb3 = map.get(b3).unwrap();
    assert_eq!(sb3.border.top.width, 3.0);
    assert_eq!(sb3.border.top.color, Color { r: 0x12, g: 0x34, b: 0x56, a: 255 });
}

#[test]
fn pseudo_generation_base_href_sheet_media_and_color_mix_alpha() {
    let (mut doc, html, body) = doc_with_body();
    let head = doc.create_element("head");
    let base = doc.create_element("base");
    doc.set_attr(base, "href", "https://site.example/docs/page.html");
    doc.append(html, head);
    doc.append(head, base);

    let el = doc.create_element("div");
    doc.set_attr(el, "class", "box");
    doc.set_attr(
        el,
        "style",
        "--x: 44px; width: calc(var(--x) + 6px); background-image: url(hero.png); display: inline; display: revert;",
    );
    doc.append(body, el);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        .box {
            color: color-mix(in srgb, red 20%, blue 20%);
            &::before { color: red; } /* no content -> must NOT generate ::before */
            &::after { content: "ok"; color: currentColor; }
        }
        "#,
        "https://cdn.example/css/a.css",
        None,
    );
    engine.add_sheet(
        ".box { opacity: 0.25; }",
        "https://cdn.example/css/mobile.css",
        Some("(max-width: 600px)"),
    );

    let desktop = engine.compute(
        &doc,
        Viewport { width: 1200.0, height: 800.0, scale: 1.0 },
        &InteractionState::default(),
    );
    let sd = desktop.get(el).unwrap();
    assert_eq!(sd.width, Length::Px(50.0));
    // `display: revert` inside inline style rolls back to UA `div { display: block }`
    assert_eq!(sd.display, Display::Block);
    assert_eq!(
        sd.background[0].image,
        BackgroundImage::Url("https://site.example/docs/hero.png".into())
    );
    // color-mix(in srgb, red 20%, blue 20%): sum = 40% -> 50/50 purple with alpha 40% (~102)
    assert!((sd.color.r as i16 - 128).abs() <= 1);
    assert_eq!(sd.color.g, 0);
    assert!((sd.color.b as i16 - 128).abs() <= 1);
    assert!((sd.color.a as i16 - 102).abs() <= 1);
    assert!(approx(sd.opacity, 1.0, 1e-4));
    // ::before has no `content`, so must NOT exist in pseudo map; ::after MUST exist
    assert!(!desktop.pseudo.contains_key(&(el, Pseudo::Before)));
    assert_eq!(
        desktop.pseudo.get(&(el, Pseudo::After)).unwrap().content.as_deref(),
        Some("ok")
    );

    let mobile = engine.compute(
        &doc,
        Viewport { width: 480.0, height: 800.0, scale: 1.0 },
        &InteractionState::default(),
    );
    assert!(approx(mobile.get(el).unwrap().opacity, 0.25, 1e-4));
}

/// Layout read these four from `custom` and nothing ever wrote them, so real pages lost them without a word.
#[test]
fn table_and_grid_line_settings_reach_the_style() {
    let (mut doc, _, body) = doc_with_body();
    let (table, caption) = (doc.create_element("table"), doc.create_element("caption"));
    doc.append(body, table);
    doc.append(table, caption);
    let mut engine = StyleEngine::new();
    engine.add_sheet(
        "table { table-layout: fixed; caption-side: bottom }
         body { grid-template-columns: [full a] 10px [b] repeat(2, [c] 1fr 2fr [d]) [end]; grid-template-rows: [top] 5px repeat(auto-fill, [x] 9px) [lost];
                background: repeating-radial-gradient(red, blue 10px) }",
        "https://a.test/", None,
    );
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let (t, c, b) = (map.get(table).unwrap(), map.get(caption).unwrap(), map.get(body).unwrap());
    assert!(t.table_fixed && !c.table_fixed, "table-layout is not inherited");
    assert!(t.caption_bottom && c.caption_bottom, "caption-side is inherited");
    let names = |l: &[(u16, String)]| l.iter().map(|(n, s)| format!("{n}{s}")).collect::<Vec<_>>().join(" ");
    let mut column_lines = b.grid_column_lines.clone();
    anvil_types::GridTrack::visit_repeat_lines(&b.grid_columns, 5, |line, name| column_lines.push((line, name.to_string())));
    assert_eq!(names(&column_lines), "1full 1a 2b 2c 4d 4c 6d 6end");
    assert_eq!(b.grid_columns.len(), 2, "one track and one compact repeated group");
    assert_eq!(computed_value(b, "grid-template-columns").as_deref(),
        Some("[full a] 10px [b] repeat(2, [c] 1fr 2fr [d]) [end]"));
    assert_eq!((names(&b.grid_row_lines).as_str(), b.grid_rows.len()), ("1top", 2));
    assert!(matches!(b.background[0].image, BackgroundImage::Radial { repeating: true, .. }));
    assert_eq!(computed_value(t, "table-layout").as_deref(), Some("fixed"));
}

/// Wikipedia asks for one element after each change it makes; restyling the page each time took over 15 seconds.
#[test]
fn one_element_gets_the_same_style_as_in_the_whole_page() {
    let (mut doc, _, body) = doc_with_body();
    let mut nodes = vec![body];
    for i in 0..60 {
        let n = doc.create_element(["div", "p", "span", "ul", "li"][i % 5]);
        doc.set_attr(n, "class", ["a", "b c", "d"][i % 3]);
        doc.append(nodes[i / 2], n);
        nodes.push(n);
    }
    let mut engine = StyleEngine::new();
    engine.add_sheet(":root { font-size: 20px; --x: 3px } .a .b { color: red } .a > .c { margin: 1em } .d ~ .a { width: 2rem } .a + .c .d { padding: var(--x) } div .b.c p.a { opacity: .5 } li:nth-child(2) { height: 10% }", "https://a.test/", None);
    let (view, state) = (Viewport::default(), InteractionState::default());
    let all = engine.compute(&doc, view, &state);
    for n in &nodes { assert_eq!(all.nodes[n], engine.compute_one(&doc, view, &state, *n).unwrap(), "{n:?}") }
    let loose = doc.create_element("p");
    assert!(engine.compute_one(&doc, view, &state, loose).is_none());
}

#[test]
fn visual_properties_defaults_inheritance_parsing_and_computed_values() {
    let (mut doc, html, body) = doc_with_body();
    let parent = doc.create_element("div");
    let child = doc.create_element("span");
    let grad = doc.create_element("div");
    let dark_el = doc.create_element("div");
    doc.set_attr(parent, "class", "parent");
    doc.set_attr(child, "class", "child");
    doc.set_attr(grad, "class", "grad");
    doc.set_attr(dark_el, "class", "dark");
    doc.append(body, parent);
    doc.append(parent, child);
    doc.append(body, grad);
    doc.append(body, dark_el);

    let mut engine = StyleEngine::new();
    engine.add_sheet(
        r#"
        html { color-scheme: light dark; background: light-dark(#eee, #222); }
        .dark { color-scheme: dark; background-color: light-dark(#eee, #222); }
        .parent {
            background-clip: content-box;
            background-origin: border-box;
            background-attachment: fixed;
            clip-path: circle(42% at 35% 65%);
            filter: grayscale(100%) sepia(50%) contrast(1.2) blur(3px) brightness(1.08) drop-shadow(6px 10px 6px rgba(15, 76, 92, 0.45));
            mix-blend-mode: multiply;
            outline: 4px solid #d97706;
            outline-offset: 4px;
            object-position: right top;
            text-decoration: underline wavy #c2410c 2px;
            text-underline-offset: 3px;
            -webkit-text-fill-color: transparent;
        }
        .grad {
            background-image:
                conic-gradient(from 45deg at 30% 40%, #0f4c5c 0deg, #22c55e 90deg, #ef4444 100%),
                radial-gradient(circle 40px at 35% 35%, #fef08a, #ea580c 24px, #1e1b4b 100%),
                repeating-linear-gradient(45deg, #1e293b 0px, #1e293b 14px, #334155 14px, #334155 28px);
            -webkit-background-clip: text;
        }
        "#,
        "https://example.com/",
        None,
    );

    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());

    // light-dark() with light dark -> light (#eee); with dark -> dark (#222)
    let hs = map.get(html).unwrap();
    assert_eq!(hs.background_color, Color { r: 0xee, g: 0xee, b: 0xee, a: 255 });
    let ds = map.get(dark_el).unwrap();
    assert_eq!(ds.background_color, Color { r: 0x22, g: 0x22, b: 0x22, a: 255 });

    // Parent values & computed_value outputs
    let p = map.get(parent).unwrap();
    assert_eq!(p.background_clip, BackgroundBox::ContentBox);
    assert_eq!(p.background_origin, BackgroundBox::BorderBox);
    assert_eq!(p.background_attachment, BackgroundAttachment::Fixed);
    assert_eq!(computed_value(p, "background-clip").as_deref(), Some("content-box"));
    assert_eq!(computed_value(p, "background-origin").as_deref(), Some("border-box"));
    assert_eq!(computed_value(p, "background-attachment").as_deref(), Some("fixed"));
    assert_eq!(computed_value(p, "clip-path").as_deref(), Some("circle(42% at 35% 65%)"));
    assert!(computed_value(p, "filter").unwrap().contains("grayscale(1)"));
    assert!(computed_value(p, "filter").unwrap().contains("blur(3px)"));
    assert!(computed_value(p, "filter").unwrap().contains("drop-shadow("));
    assert_eq!(computed_value(p, "mix-blend-mode").as_deref(), Some("multiply"));
    assert_eq!(computed_value(p, "outline-width").as_deref(), Some("4px"));
    assert_eq!(computed_value(p, "outline-style").as_deref(), Some("solid"));
    assert_eq!(computed_value(p, "outline-color").as_deref(), Some("rgb(217, 119, 6)"));
    assert_eq!(computed_value(p, "outline-offset").as_deref(), Some("4px"));
    assert_eq!(computed_value(p, "object-position").as_deref(), Some("100% 0%"));
    assert_eq!(computed_value(p, "text-decoration-line").as_deref(), Some("underline"));
    assert_eq!(computed_value(p, "text-decoration-style").as_deref(), Some("wavy"));
    assert_eq!(computed_value(p, "text-decoration-color").as_deref(), Some("rgb(194, 65, 12)"));
    assert_eq!(computed_value(p, "text-underline-offset").as_deref(), Some("3px"));
    assert_eq!(computed_value(p, "text-decoration-thickness").as_deref(), Some("2px"));
    assert_eq!(computed_value(p, "-webkit-text-fill-color").as_deref(), Some("rgba(0, 0, 0, 0)"));

    // Inheritance checks on child
    let c = map.get(child).unwrap();
    assert_eq!(c.background_clip, BackgroundBox::BorderBox);
    assert_eq!(c.background_origin, BackgroundBox::PaddingBox);
    assert_eq!(c.background_attachment, BackgroundAttachment::Scroll);
    assert_eq!(c.clip_path, None);
    assert!(c.filter.is_empty());
    assert_eq!(c.mix_blend_mode, BlendMode::Normal);
    assert_eq!(c.outline.width, 0.0);
    assert_eq!(c.object_position, (Length::Percent(50.0), Length::Percent(50.0)));
    assert_eq!(c.text_decoration_style, TextDecorationStyle::Solid);
    assert_eq!(c.text_decoration_color, None);
    // Inherited: text-underline-offset and -webkit-text-fill-color
    assert_eq!(c.text_underline_offset, Some(Length::Px(3.0)));
    assert_eq!(c.text_fill_color, Some(Color::TRANSPARENT));

    // Gradients: conic, radial with radius+position+px stop, repeating linear with px stops, -webkit-background-clip: text
    let g = map.get(grad).unwrap();
    assert_eq!(g.background.len(), 3);
    assert_eq!(g.background[0].clip, BackgroundBox::Text);
    assert!(matches!(g.background[0].image, BackgroundImage::Conic { from_angle, .. } if approx(from_angle, 45.0, 1e-3)));
    assert!(matches!(
        &g.background[1].image,
        BackgroundImage::Radial {
            circle: true,
            size: RadialSize::CircleRadius(Length::Px(r)),
            center: (Length::Percent(cx), Length::Percent(cy)),
            stops,
            ..
        } if approx(*r, 40.0, 1e-3) && approx(*cx, 35.0, 1e-3) && approx(*cy, 35.0, 1e-3) && stops[1].pos == Some(Length::Px(24.0))
    ));
    assert!(matches!(
        &g.background[2].image,
        BackgroundImage::Linear { repeating: true, stops, .. } if stops[1].pos == Some(Length::Px(14.0)) && stops[3].pos == Some(Length::Px(28.0))
    ));
}

/// quorumproof.com draws its arrows as `.i { fill: none; stroke: currentColor }`; they came out as black shapes.
#[test]
fn svg_properties_cascade_inherit_and_resolve_variables() {
    let (mut doc, _, body) = doc_with_body();
    let (svg, path) = (doc.create_element("svg"), doc.create_element("path"));
    doc.set_attr(svg, "class", "i");
    doc.append(body, svg);
    doc.append(svg, path);
    let mut engine = StyleEngine::new();
    engine.add_sheet(":root { --w: 2 } svg { fill: red } .i { fill: none; STROKE: currentColor; stroke-width: var(--w) }", "https://a.test/", None);
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let get = |n, p| computed_value(map.get(n).unwrap(), p).unwrap();
    assert_eq!((get(svg, "fill"), get(path, "fill"), get(path, "stroke").as_str(), get(path, "stroke-width").trim()), ("none".into(), "none".into(), "currentColor", "2"));
    assert_eq!((get(body, "fill").as_str(), get(body, "stroke").as_str()), ("rgb(0, 0, 0)", "none"));
}

/// quorumproof.com: `main { isolation: isolate }` holds a robot at `z-index: -1`; without it the robot sits behind the page.
#[test]
fn isolation_will_change_and_contain_stack_and_are_not_inherited() {
    let (mut doc, _, body) = doc_with_body();
    let kids: Vec<_> = ["a", "b", "c", "d", "e"].iter().map(|c| { let n = doc.create_element("div"); doc.set_attr(n, "class", c); doc.append(body, n); n }).collect();
    let inner = doc.create_element("p");
    doc.append(kids[0], inner);
    let mut engine = StyleEngine::new();
    engine.add_sheet(".a { isolation: isolate } .b { will-change: scroll-position, transform } .c { contain: size layout } .d { will-change: contents; contain: size; isolation: auto } .e { isolation: nonsense }", "https://a.test/", None);
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    let got: Vec<bool> = kids.iter().chain([&inner]).map(|n| map.get(*n).unwrap().stacks_alone()).collect();
    assert_eq!(got, [true, true, true, false, false, false]);
}
