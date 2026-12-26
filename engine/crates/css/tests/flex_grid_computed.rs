use anvil_css::{computed_value, InteractionState, StyleEngine};
use anvil_dom::Document;
use anvil_types::*;

fn compute_target(css: &str) -> std::sync::Arc<ComputedStyle> {
    let mut doc = Document::new();
    let html = doc.create_element("html");
    let body = doc.create_element("body");
    let target = doc.create_element("div");
    doc.set_attr(target, "id", "target");
    doc.append(Document::ROOT, html);
    doc.append(html, body);
    doc.append(body, target);

    let mut engine = StyleEngine::new();
    engine.add_sheet(css, "", None);
    let map = engine.compute(&doc, Viewport::default(), &InteractionState::default());
    map.nodes.get(&target).expect("target style").clone()
}

// =========================================================================
// 1. grid-auto-flow shortest serialization (CSS Grid 1 §7.6)
// =========================================================================

#[test]
fn grid_auto_flow_shortest_serialization_direct_and_css() {
    let mut s = ComputedStyle::default();
    assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("row"));

    s.grid_auto_flow_dense = true;
    assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("dense"));

    s.grid_auto_flow_column = true;
    assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("column dense"));

    s.grid_auto_flow_dense = false;
    assert_eq!(computed_value(&s, "grid-auto-flow").as_deref(), Some("column"));

    for (decl, expected) in [
        ("row", "row"),
        ("column", "column"),
        ("row dense", "dense"),
        ("dense row", "dense"),
        ("dense", "dense"),
        ("column dense", "column dense"),
        ("dense column", "column dense"),
    ] {
        let st = compute_target(&format!("#target {{ grid-auto-flow: {decl}; }}"));
        assert_eq!(
            computed_value(&st, "grid-auto-flow").as_deref(),
            Some(expected),
            "grid-auto-flow: {decl}"
        );
    }
}

// =========================================================================
// 2. grid-template-areas normalization (CSS Grid 1 §7.3.1)
// =========================================================================

#[test]
fn grid_template_areas_null_cell_and_whitespace_normalization() {
    for (decl, expected) in [
        ("none", "none"),
        ("\"first\"", "\"first\""),
        ("\"first second\"", "\"first second\""),
        ("\"1st 2nd 3rd\"", "\"1st 2nd 3rd\""),
        ("\"first second\" \"third fourth\"", "\"first second\" \"third fourth\""),
        ("\"  a  \t  b  \"", "\"a b\""),
        ("\"c\td\"", "\"c d\""),
        ("\"first ...\"", "\"first .\""),
        ("\"first...\"", "\"first .\""),
        ("\"a..b\"", "\"a . b\""),
        ("\"a .... b ..\"", "\"a . b .\""),
        ("\"café..naïve\"", "\"café . naïve\""),
    ] {
        let st = compute_target(&format!("#target {{ grid-template-areas: {decl}; }}"));
        assert_eq!(
            computed_value(&st, "grid-template-areas").as_deref(),
            Some(expected),
            "grid-template-areas: {decl}"
        );
    }

    // Defensive direct struct construction with raw multi-dot cells and extra spaces.
    let mut s = ComputedStyle::default();
    s.grid_areas = vec![
        vec!["first".into(), "...".into()],
        vec!["  x..y  ".into(), "....".into()],
    ];
    assert_eq!(
        computed_value(&s, "grid-template-areas").as_deref(),
        Some("\"first .\" \"x . y .\"")
    );
}

// =========================================================================
// 3. Grid line identifier escaping & placement shorthands (CSS Grid 2 §8)
// =========================================================================

#[test]
fn grid_line_identifier_escaping_cssom() {
    let mut s = ComputedStyle::default();
    let cases = [
        ("1st", "\\31 st"),
        ("-1a", "-\\31 a"),
        ("-", "\\-"),
        ("--1", "--1"),
        ("_9", "_9"),
        ("AZ", "AZ"),
        ("-zπ", "-zπ"),
        ("-_π", "-_π"),
        ("a:b", "a\\:b"),
        ("a b", "a\\ b"),
        ("a\x01b", "a\\1 b"),
        ("a\0b", "a\u{FFFD}b"),
    ];
    for (raw, expected) in cases {
        s.grid_column.1 = GridLine::Named(raw.into());
        assert_eq!(
            computed_value(&s, "grid-column-end").as_deref(),
            Some(expected),
            "raw ident: {raw:?}"
        );
    }

    // End-to-end CSS escape round-trip from WPT grid-area-computed.html.
    for decl in ["\\31st", "\\31 st"] {
        let st = compute_target(&format!("#target {{ grid-column-end: {decl}; }}"));
        assert_eq!(
            computed_value(&st, "grid-column-end").as_deref(),
            Some("\\31 st"),
            "grid-column-end: {decl}"
        );
    }
}

#[test]
fn grid_placement_shorthands_shortest_serialization_and_clamping() {
    let mut s = ComputedStyle::default();

    // Named / Auto does NOT omit `/ auto` (omission would mean `main / main`).
    s.grid_column = (GridLine::Named("main".into()), GridLine::Auto);
    assert_eq!(computed_value(&s, "grid-column").as_deref(), Some("main / auto"));

    // Named / same Named omits the second part.
    s.grid_column = (GridLine::Named("main".into()), GridLine::Named("main".into()));
    assert_eq!(computed_value(&s, "grid-column").as_deref(), Some("main"));

    // Integer or Span / Auto omits `/ auto`.
    s.grid_row = (GridLine::Line(-10), GridLine::Auto);
    assert_eq!(computed_value(&s, "grid-row").as_deref(), Some("-10"));
    s.grid_row = (GridLine::Span(2), GridLine::Auto);
    assert_eq!(computed_value(&s, "grid-row").as_deref(), Some("span 2"));

    // Defensive clamping: Span(0) never emits invalid `span 0`.
    s.grid_row = (GridLine::Span(0), GridLine::Auto);
    assert_eq!(computed_value(&s, "grid-row-start").as_deref(), Some("span 1"));
    assert_eq!(computed_value(&s, "grid-row").as_deref(), Some("span 1"));

    // grid-area 1-, 2-, 3-, and 4-part shortest forms.
    s.grid_row = (GridLine::Auto, GridLine::Auto);
    s.grid_column = (GridLine::Named("i".into()), GridLine::Named("i".into()));
    assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("auto / i"));

    s.grid_row = (GridLine::Auto, GridLine::Line(2));
    s.grid_column = (GridLine::Named("i".into()), GridLine::Named("i".into()));
    assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("auto / i / 2"));

    s.grid_row = (GridLine::Auto, GridLine::Line(2));
    s.grid_column = (GridLine::Named("i".into()), GridLine::Span(3));
    assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("auto / i / 2 / span 3"));

    s.grid_row = (GridLine::Named("hero".into()), GridLine::Named("hero".into()));
    s.grid_column = (GridLine::Named("hero".into()), GridLine::Named("hero".into()));
    assert_eq!(computed_value(&s, "grid-area").as_deref(), Some("hero"));
}

// =========================================================================
// 4. grid-template-columns / grid-template-rows: line names & resolution
// =========================================================================

#[test]
fn grid_template_tracks_nogrid_preserves_line_names_repeat_and_percent() {
    let cases = [
        ("none", "none"),
        ("1px", "1px"),
        ("1px [a]", "1px [a]"),
        ("1px [a] 2px", "1px [a] 2px"),
        ("[a] 1px", "[a] 1px"),
        ("[a] 1px [b]", "[a] 1px [b]"),
        ("[a] [b] 1px [] [c]", "[a b] 1px [c]"),
        ("1px repeat(1, 2px) 3px", "1px repeat(1, 2px) 3px"),
        ("1px [a] repeat(2, 2px 3px) [b] 4px", "1px [a] repeat(2, 2px 3px) [b] 4px"),
        ("1px repeat(auto-fill, 2px) 3px", "1px repeat(auto-fill, 2px) 3px"),
        ("1px repeat(auto-fit, 2px) 3px", "1px repeat(auto-fit, 2px) 3px"),
        ("100% 200%", "100% 200%"),
        ("[\\31st] 1em [end]", "[\\31 st] 10px [end]"),
    ];
    for (decl, expected) in cases {
        let st = compute_target(&format!(
            "#target {{ display: block; width: 100px; height: 100px; font-size: 10px; \
             grid-template-columns: {decl}; grid-template-rows: {decl}; }}"
        ));
        assert_eq!(
            computed_value(&st, "grid-template-columns").as_deref(),
            Some(expected),
            "nogrid columns: {decl}"
        );
        assert_eq!(
            computed_value(&st, "grid-template-rows").as_deref(),
            Some(expected),
            "nogrid rows: {decl}"
        );
    }
}

#[test]
fn grid_template_tracks_grid_container_resolves_lines_repeats_percents_and_autofill() {
    // Mirrors WPT grid-template-columns-computed.html (width: 1px, font-size: 1px).
    let cases_1px = [
        ("none", "none"),
        ("1px", "1px"),
        ("1px [a]", "1px [a]"),
        ("1px [a] 2px", "1px [a] 2px"),
        ("[a] 1px", "[a] 1px"),
        ("[a] 1px [b]", "[a] 1px [b]"),
        ("1px repeat(1, 2px) 3px", "1px 2px 3px"),
        ("1px repeat(auto-fill, 2px) 3px", "1px 2px 3px"),
        ("1px [a] repeat(1, 2px 3px) [b] 4px", "1px [a] 2px 3px [b] 4px"),
        ("1px [a] repeat(1, [b] 2px [c]) [d] 3px", "1px [a b] 2px [c d] 3px"),
        ("[a] 1px repeat(1, 2px [b] 3px) 4px [d]", "[a] 1px 2px [b] 3px 4px [d]"),
        ("100% [a] repeat(1, [b] 200% [c]) [d] 300%", "1px [a b] 2px [c d] 3px"),
        ("[a] 1em repeat(1, 2em [b] 3em) 4em [d]", "[a] 1px 2px [b] 3px 4px [d]"),
    ];
    for (decl, expected) in cases_1px {
        let st_col = compute_target(&format!(
            "#target {{ display: grid; width: 1px; font-size: 1px; grid-template-columns: {decl}; }}"
        ));
        assert_eq!(
            computed_value(&st_col, "grid-template-columns").as_deref(),
            Some(expected),
            "grid columns (1px): {decl}"
        );
        let st_row = compute_target(&format!(
            "#target {{ display: grid; height: 1px; font-size: 1px; grid-template-rows: {decl}; }}"
        ));
        assert_eq!(
            computed_value(&st_row, "grid-template-rows").as_deref(),
            Some(expected),
            "grid rows (1px): {decl}"
        );
    }

    // Mirrors WPT grid-columns-rows-get-set-multiple.html definite percent grid.
    let st_pct = compute_target(
        "#target { display: grid; width: 800px; height: 600px; \
         grid-template-columns: 50% 100%; grid-template-rows: 25% 75%; }",
    );
    assert_eq!(computed_value(&st_pct, "grid-template-columns").as_deref(), Some("400px 800px"));
    assert_eq!(computed_value(&st_pct, "grid-template-rows").as_deref(), Some("150px 450px"));

    // auto-fill with gaps and definite container size.
    let st_gap = compute_target(
        "#target { display: inline-grid; width: 320px; column-gap: 10px; \
         grid-template-columns: repeat(auto-fill, 100px); }",
    );
    assert_eq!(
        computed_value(&st_gap, "grid-template-columns").as_deref(),
        Some("100px 100px 100px")
    );

    let st_gap2 = compute_target(
        "#target { display: grid; width: 300px; column-gap: 10px; \
         grid-template-columns: repeat(auto-fill, 100px); }",
    );
    assert_eq!(computed_value(&st_gap2, "grid-template-columns").as_deref(), Some("100px 100px"));

    // auto-fill with minmax(100px, 5fr) expands to exact repetition count.
    let st_mm = compute_target(
        "#target { display: grid; width: 300px; \
         grid-template-columns: repeat(auto-fill, minmax(100px, 5fr)); }",
    );
    assert_eq!(
        computed_value(&st_mm, "grid-template-columns").as_deref(),
        Some("minmax(100px, 5fr) minmax(100px, 5fr) minmax(100px, 5fr)")
    );
}

#[test]
fn grid_template_tracks_box_sizing_clamping_indefinite_and_hostile_bounds() {
    // border-box subtracts padding and border before resolving percentages.
    let mut s = ComputedStyle::default();
    s.display = Display::Grid;
    s.box_sizing = BoxSizing::BorderBox;
    s.width = Length::Px(300.0);
    s.padding.left = Length::Px(20.0);
    s.padding.right = Length::Px(20.0);
    s.border.left.width = 5.0;
    s.border.right.width = 5.0;
    s.grid_columns = vec![GridTrack::One(Track::Percent(50.0))];
    assert_eq!(computed_value(&s, "grid-template-columns").as_deref(), Some("125px"));

    // min-width beats max-width per CSS Sizing 3.
    let mut s_clamp = ComputedStyle::default();
    s_clamp.display = Display::Grid;
    s_clamp.width = Length::Px(200.0);
    s_clamp.min_width = Length::Px(250.0);
    s_clamp.max_width = Some(Length::Px(150.0));
    s_clamp.grid_columns = vec![GridTrack::One(Track::Percent(50.0))];
    assert_eq!(computed_value(&s_clamp, "grid-template-columns").as_deref(), Some("125px"));

    // Indefinite container size (auto or percent max-width) must NOT guess a pixel width.
    let mut s_indef = ComputedStyle::default();
    s_indef.display = Display::Grid;
    s_indef.width = Length::Auto;
    s_indef.grid_columns = vec![GridTrack::One(Track::Percent(50.0))];
    assert_eq!(computed_value(&s_indef, "grid-template-columns").as_deref(), Some("50%"));

    s_indef.width = Length::Px(400.0);
    s_indef.max_width = Some(Length::Percent(50.0));
    assert_eq!(computed_value(&s_indef, "grid-template-columns").as_deref(), Some("50%"));

    // Zero-size auto-fill and intrinsic auto-fill stay safe (no div-by-zero / panic).
    let mut s_zero = ComputedStyle::default();
    s_zero.display = Display::Grid;
    s_zero.width = Length::Px(300.0);
    s_zero.grid_columns = vec![GridTrack::AutoFill(vec![Track::Px(0.0)])];
    assert_eq!(
        computed_value(&s_zero, "grid-template-columns").as_deref(),
        Some("repeat(auto-fill, 0px)")
    );
    s_zero.grid_columns = vec![GridTrack::AutoFill(vec![Track::Auto])];
    assert_eq!(
        computed_value(&s_zero, "grid-template-columns").as_deref(),
        Some("repeat(auto-fill, auto)")
    );
    // auto-fit is never falsely collapsed to 0px without layout/child occupancy info.
    s_zero.grid_columns = vec![GridTrack::AutoFit(vec![Track::Px(100.0)])];
    assert_eq!(
        computed_value(&s_zero, "grid-template-columns").as_deref(),
        Some("repeat(auto-fit, 100px)")
    );

    // Hostile huge repeat count caps cleanly; degenerate Repeat(0, ..) never duplicates line names.
    let mut s_hostile = ComputedStyle::default();
    s_hostile.display = Display::Grid;
    s_hostile.grid_columns = vec![GridTrack::Repeat(u16::MAX, vec![Track::Fr(1.0)])];
    let out = computed_value(&s_hostile, "grid-template-columns").unwrap();
    assert_eq!(out.split_ascii_whitespace().count(), 4096);

    let mut s_deg = ComputedStyle::default();
    s_deg.display = Display::Grid;
    s_deg.grid_columns = vec![
        GridTrack::Repeat(0, vec![Track::Px(10.0)]),
        GridTrack::One(Track::Px(20.0)),
    ];
    s_deg.grid_column_lines = vec![(1, "a".into()), (2, "b".into())];
    assert_eq!(computed_value(&s_deg, "grid-template-columns").as_deref(), Some("[a] 20px [b]"));
}

// =========================================================================
// 5. grid-template and grid shorthands (CSS Grid 1 §7.4, §7.7)
// =========================================================================

#[test]
fn grid_template_shorthand_areas_line_names_and_non_representable() {
    // None
    let s_def = ComputedStyle::default();
    assert_eq!(computed_value(&s_def, "grid-template").as_deref(), Some("none"));

    // <rows> / <columns> with line names
    let st_rc = compute_target(
        "#target { grid-template-rows: [a] 10px; grid-template-columns: none; }",
    );
    assert_eq!(computed_value(&st_rc, "grid-template").as_deref(), Some("[a] 10px / none"));

    // Area template with line names and auto omission (WPT grid-template-shorthand-composition.html)
    let st_comp = compute_target(
        r#"#target {
            grid-template-rows: [header-top] auto [header-bottom main-top] 1fr [main-bottom];
            grid-template-columns: auto 1fr auto;
            grid-template-areas: "a a a" "b b b";
        }"#,
    );
    assert_eq!(
        computed_value(&st_comp, "grid-template").as_deref(),
        Some("[header-top] \"a a a\" [header-bottom main-top] \"b b b\" 1fr [main-bottom] / auto 1fr auto")
    );

    // Area template omitting auto row tracks and empty columns
    let st_only_area = compute_target(
        r#"#target { grid-template-rows: auto; grid-template-areas: "a ..."; }"#,
    );
    assert_eq!(computed_value(&st_only_area, "grid-template").as_deref(), Some("\"a .\""));

    let st_multi = compute_target(
        r#"#target {
            grid-template-rows: min-content auto auto auto;
            grid-template-columns: min-content;
            grid-template-areas: "a a a" "b b b" "c c c" "d d d";
        }"#,
    );
    assert_eq!(
        computed_value(&st_multi, "grid-template").as_deref(),
        Some("\"a a a\" min-content \"b b b\" \"c c c\" \"d d d\" / min-content")
    );

    // Non-representable: areas with row count mismatch or repeat() must serialize as "".
    let st_mismatch = compute_target(
        r#"#target { grid-template-rows: auto; grid-template-columns: auto; grid-template-areas: "a" "b"; }"#,
    );
    assert_eq!(computed_value(&st_mismatch, "grid-template").as_deref(), Some(""));

    let st_none_rows = compute_target(
        r#"#target { grid-template-rows: none; grid-template-columns: 1px; grid-template-areas: "a"; }"#,
    );
    assert_eq!(computed_value(&st_none_rows, "grid-template").as_deref(), Some(""));

    let st_repeat_cols = compute_target(
        r#"#target {
            grid-template-rows: auto auto;
            grid-template-columns: repeat(2, 3px);
            grid-template-areas: "one two" "three four";
        }"#,
    );
    assert_eq!(computed_value(&st_repeat_cols, "grid-template").as_deref(), Some(""));
}

#[test]
fn grid_shorthand_all_forms_and_non_representable() {
    // Default is "none"
    let s_def = ComputedStyle::default();
    assert_eq!(computed_value(&s_def, "grid").as_deref(), Some("none"));

    // Prefers <'grid-template'> when grid-auto-* are all initial (WPT grid-shorthand-serialization.html).
    let st_auto_flow_initial = compute_target("#target { grid: auto-flow auto / 100px 100px; }");
    assert_eq!(
        computed_value(&st_auto_flow_initial, "grid").as_deref(),
        Some("none / 100px 100px")
    );

    // Row auto-flow forms
    let st_r1 = compute_target("#target { grid: auto-flow 1px / 2px; }");
    assert_eq!(computed_value(&st_r1, "grid").as_deref(), Some("auto-flow 1px / 2px"));

    let st_r2 = compute_target("#target { grid: auto-flow dense / 2px; }");
    assert_eq!(computed_value(&st_r2, "grid").as_deref(), Some("auto-flow dense / 2px"));

    let st_r3 = compute_target("#target { grid: auto-flow dense 1fr / 100px; }");
    assert_eq!(computed_value(&st_r3, "grid").as_deref(), Some("auto-flow dense 1fr / 100px"));

    // Multi-track `auto auto` is NOT initial single `auto`!
    let mut s_multi_auto = ComputedStyle::default();
    s_multi_auto.grid_auto_rows = vec![Track::Auto, Track::Auto];
    s_multi_auto.grid_columns = vec![GridTrack::One(Track::Px(10.0))];
    assert_eq!(computed_value(&s_multi_auto, "grid").as_deref(), Some("auto-flow auto auto / 10px"));

    // Column auto-flow forms
    let st_c1 = compute_target("#target { grid: 1px / auto-flow 2px; }");
    assert_eq!(computed_value(&st_c1, "grid").as_deref(), Some("1px / auto-flow 2px"));

    let st_c2 = compute_target("#target { grid: 1px / auto-flow; }");
    assert_eq!(computed_value(&st_c2, "grid").as_deref(), Some("1px / auto-flow"));

    let st_c3 = compute_target("#target { grid: 100px / auto-flow dense 100px; }");
    assert_eq!(
        computed_value(&st_c3, "grid").as_deref(),
        Some("100px / auto-flow dense 100px")
    );

    // Non-representable combinations MUST serialize as "".
    let st_bad1 = compute_target("#target { grid: 30px 40px / 50px 60px; grid-auto-flow: column; }");
    assert_eq!(computed_value(&st_bad1, "grid").as_deref(), Some(""));

    let st_bad2 = compute_target("#target { grid: auto-flow 1px / 2px; grid-auto-columns: 3px; }");
    assert_eq!(computed_value(&st_bad2, "grid").as_deref(), Some(""));

    let st_bad3 = compute_target("#target { grid: 1px / auto-flow 2px; grid-auto-rows: 3px; }");
    assert_eq!(computed_value(&st_bad3, "grid").as_deref(), Some(""));

    let st_bad4 = compute_target("#target { grid: auto-flow 1px / none; grid-template-rows: 3px; }");
    assert_eq!(computed_value(&st_bad4, "grid").as_deref(), Some(""));

    let st_bad5 = compute_target(
        r#"#target { grid: auto-flow 1px / 2px; grid-template-areas: "a"; }"#,
    );
    assert_eq!(computed_value(&st_bad5, "grid").as_deref(), Some(""));
}

// =========================================================================
// 6. Flexbox, box alignment, gap, tracks & -webkit- legacy aliases
// =========================================================================

#[test]
fn webkit_flexbox_and_alignment_legacy_aliases() {
    let mut s = ComputedStyle::default();
    s.flex_direction = FlexDirection::ColumnReverse;
    s.flex_wrap = FlexWrap::WrapReverse;
    s.flex_grow = 2.5;
    s.flex_shrink = 0.25;
    s.flex_basis = Length::Percent(0.0);
    s.order = 2147483647;
    s.justify_content = Align::SpaceEvenly;
    s.align_items = Align::Center;
    s.align_self = Align::Baseline;
    s.align_content = Align::SpaceAround;

    let pairs = [
        ("-webkit-flex-direction", "flex-direction", "column-reverse"),
        ("-webkit-flex-wrap", "flex-wrap", "wrap-reverse"),
        ("-webkit-flex-flow", "flex-flow", "column-reverse wrap-reverse"),
        ("-webkit-flex-grow", "flex-grow", "2.5"),
        ("-webkit-flex-shrink", "flex-shrink", "0.25"),
        ("-webkit-flex-basis", "flex-basis", "0%"),
        ("-webkit-flex", "flex", "2.5 0.25 0%"),
        ("-webkit-order", "order", "2147483647"),
        ("-webkit-justify-content", "justify-content", "space-evenly"),
        ("-webkit-align-items", "align-items", "center"),
        ("-webkit-align-self", "align-self", "baseline"),
        ("-webkit-align-content", "align-content", "space-around"),
    ];
    for (alias, canonical, expected) in pairs {
        assert_eq!(computed_value(&s, canonical).as_deref(), Some(expected), "{canonical}");
        assert_eq!(computed_value(&s, alias).as_deref(), Some(expected), "{alias}");
        assert_eq!(
            computed_value(&s, &alias.to_ascii_uppercase()).as_deref(),
            Some(expected),
            "{alias} uppercase"
        );
    }
}

#[test]
fn flex_numbers_clamping_calc_and_order_precision() {
    let mut s = ComputedStyle::default();
    s.flex_grow = 2.34e6;
    s.flex_shrink = 6.78e8;
    s.order = -1234567;
    assert_eq!(computed_value(&s, "flex-grow").as_deref(), Some("2340000"));
    assert_eq!(computed_value(&s, "flex-shrink").as_deref(), Some("678000000"));
    assert_eq!(computed_value(&s, "order").as_deref(), Some("-1234567"));

    // Negative / non-finite defensive clamping on flex-grow, flex-shrink, flex-basis.
    s.flex_grow = -3.0;
    s.flex_shrink = f32::NAN;
    s.flex_basis = Length::Px(-10.0);
    assert_eq!(computed_value(&s, "flex-grow").as_deref(), Some("0"));
    assert_eq!(computed_value(&s, "flex-shrink").as_deref(), Some("0"));
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("0px"));
    assert_eq!(computed_value(&s, "flex").as_deref(), Some("0 0 0px"));

    s.flex_basis = Length::Calc(-10.0, 0.0);
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("0px"));
    s.flex_basis = Length::Calc(0.0, -5.0);
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("0%"));
    s.flex_basis = Length::Calc(10.0, 50.0);
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("calc(50% + 10px)"));
    s.flex_basis = Length::Calc(-10.0, 50.0);
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("calc(50% - 10px)"));
    s.flex_basis = Length::Calc(f32::NAN, 50.0);
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("50%"));
    s.flex_basis = Length::MinContent;
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("min-content"));
    s.flex_basis = Length::MaxContent;
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("max-content"));
    s.flex_basis = Length::FitContent;
    assert_eq!(computed_value(&s, "flex-basis").as_deref(), Some("fit-content"));
}

#[test]
fn alignment_shorthands_gap_and_auto_tracks() {
    let mut s = ComputedStyle::default();
    assert_eq!(computed_value(&s, "place-content").as_deref(), Some("normal"));
    assert_eq!(computed_value(&s, "place-items").as_deref(), Some("normal"));
    assert_eq!(computed_value(&s, "place-self").as_deref(), Some("auto"));

    // Gap normal, non-negative clamping, and 1- vs 2-value collapse.
    s.row_gap = Length::Auto;
    s.column_gap = Length::Auto;
    assert_eq!(computed_value(&s, "row-gap").as_deref(), Some("normal"));
    assert_eq!(computed_value(&s, "column-gap").as_deref(), Some("normal"));
    assert_eq!(computed_value(&s, "gap").as_deref(), Some("normal"));
    assert_eq!(computed_value(&s, "grid-gap").as_deref(), Some("normal"));

    s.row_gap = Length::Px(-4.0);
    s.column_gap = Length::Percent(5.0);
    assert_eq!(computed_value(&s, "row-gap").as_deref(), Some("0px"));
    assert_eq!(computed_value(&s, "grid-row-gap").as_deref(), Some("0px"));
    assert_eq!(computed_value(&s, "grid-column-gap").as_deref(), Some("5%"));
    assert_eq!(computed_value(&s, "gap").as_deref(), Some("0px 5%"));

    // Auto track lists & non-negative clamping.
    s.grid_auto_columns = vec![
        Track::Px(0.0),
        Track::Percent(0.0),
        Track::Fr(0.0),
        Track::MinMaxPx(-5.0, 20.0),
        Track::MinMaxFr(10.0, -2.0),
        Track::FitContent(-3.0),
    ];
    assert_eq!(
        computed_value(&s, "grid-auto-columns").as_deref(),
        Some("0px 0% 0fr minmax(0px, 20px) minmax(10px, 0fr) fit-content(0px)")
    );
}

#[test]
fn grid_numbered_names_and_spans_survive_the_cascade() {
    for (raw, expected) in [
        ("2 first / auto", "2 first"), ("last -2", "-2 last"),
        ("span first", "span first"), ("span 1 first", "span first"),
        ("last 2 span / 4 end", "span 2 last / 4 end"),
        ("first / span 2 last", "first / span 2 last"),
        ("1 first / 1 first", "1 first / 1 first"),
    ] {
        let style = compute_target(&format!("#target {{ grid-row: {raw} }}"));
        assert_eq!(computed_value(&style, "grid-row").as_deref(), Some(expected), "{raw}");
    }
    for raw in ["0 name", "span", "span -1 first", "first second", "span 1 2", "auto 2"] {
        let style = compute_target(&format!("#target {{ grid-column: 3; grid-column: {raw} }}"));
        assert_eq!(computed_value(&style, "grid-column").as_deref(), Some("3"), "{raw}");
    }
}

#[test]
fn auto_repeat_names_follow_the_actual_count_including_the_last_boundary() {
    let st = compute_target("#target { grid-template-columns: [outside] 10px [pre] repeat(auto-fill, [a] 20px [b] 10px [c]) [tail] 30px [end]; }");
    assert_eq!(computed_value(&st, "grid-template-columns").as_deref(),
        Some("[outside] 10px [pre] repeat(auto-fill, [a] 20px [b] 10px [c]) [tail] 30px [end]"));
    let names = |expanded| {
        let mut result = Vec::new();
        GridTrack::visit_repeat_lines(&st.grid_columns, expanded, |n, name| result.push(format!("{n}{name}")));
        result.join(" ")
    };
    assert_eq!(names(4), "2a 3b 4c 4tail 5end");
    assert_eq!(names(6), "2a 3b 4c 4a 5b 6c 6tail 7end");
    assert_eq!(names(8), "2a 3b 4c 4a 5b 6c 6a 7b 8c 8tail 9end");
}

#[test]
fn legacy_flex_alignment_keywords_round_trip_as_flow_positions() {
    for (old, new) in [("flex-start", "flow-start"), ("flex-end", "flow-end")] {
        for prop in ["align-items", "align-content", "align-self", "justify-content", "place-items", "place-self", "place-content"] {
            let parse = |value| compute_target(&format!("#target {{ display: flex; flex-direction: row-reverse; {prop}: {value} }}"));
            let a = parse(old);
            let b = parse(new);
            assert_eq!(a, b, "{prop} should lay out the same for {old} and {new}");
            assert_eq!(computed_value(&a, prop).as_deref(), Some(new), "{prop} serializes its canonical keyword");
        }
    }
}

#[test]
fn grid_track_bounds_retain_percentages_and_intrinsic_keywords_until_layout() {
    let st = compute_target("#target { font-size:40px; grid-auto-columns:minmax(calc(10px + .5em), max-content) minmax(4%, auto) minmax(min-content, 30px) fit-content(4%); grid-auto-rows:minmax(auto, 0%) 5fr calc(30% + 40px) }");
    assert_eq!(computed_value(&st, "grid-auto-columns").as_deref(),
        Some("minmax(30px, max-content) minmax(4%, auto) minmax(min-content, 30px) fit-content(4%)"));
    assert_eq!(computed_value(&st, "grid-auto-rows").as_deref(), Some("minmax(auto, 0%) 5fr calc(30% + 40px)"));
    for prop in ["grid-auto-columns","grid-auto-rows"] {
        let st = compute_target(&format!("#target {{ {prop}: minmax(0, 2fr) minmax(auto, 3fr) minmax(25%, 1fr) }}"));
        assert_eq!(computed_value(&st, prop).as_deref(), Some("minmax(0px, 2fr) minmax(auto, 3fr) minmax(25%, 1fr)"));
    }
}

#[test]
fn named_repeat_serialization_switches_only_on_grid_containers() {
    let css = "[outer] repeat(2, [a] 12px [b] 3px [c]) [tail] 50px";
    for prop in ["grid-template-columns", "grid-template-rows"] {
        let plain = compute_target(&format!("#target {{ {prop}: {css} }}"));
        let grid = compute_target(&format!("#target {{ display: grid; {prop}: {css} }}"));
        assert_eq!(computed_value(&plain, prop).as_deref(), Some(css));
        assert_eq!(computed_value(&grid, prop).as_deref(),
            Some("[outer a] 12px [b] 3px [c a] 12px [b] 3px [c tail] 50px"));
    }
    let huge = compute_target("#target { grid-template-columns: repeat(60000, [x] 1px [y]) }");
    assert_eq!(huge.grid_columns.len(), 1);
    assert_eq!(computed_value(&huge, "grid-template-columns").as_deref(), Some("repeat(60000, [x] 1px [y])"));
}

#[test]
fn grid_integer_math_rounds_ties_up_and_clamps_spans() {
    let s = compute_target("#target { grid-row: calc(1.5) first / span calc(-5); grid-column: calc(-2.5); grid-template-columns:repeat(calc(1 + 3), 8px) }");
    assert_eq!(computed_value(&s, "grid-row").as_deref(), Some("2 first / span 1"));
    assert_eq!(computed_value(&s, "grid-column").as_deref(), Some("-2"));
    assert_eq!(computed_value(&s, "grid-template-columns").as_deref(), Some("repeat(4, 8px)"));
    let invalid = compute_target("#target { grid-column:3; grid-column:1.5; grid-row:2; grid-row:calc(2px) }");
    assert_eq!(computed_value(&invalid, "grid-column").as_deref(), Some("3"));
    assert_eq!(computed_value(&invalid, "grid-row").as_deref(), Some("2"));
}

#[test]
fn preserve_intrinsic_basis_and_its_argument_across_shorthand_and_cascade() {
    for (css, expected) in [
        ("flex-basis:content", "content"),
        ("flex:2 3 fit-content(10%)", "fit-content(10%)"),
        ("flex-basis:stretch(calc(3px + 1em))", "stretch(23px)"),
        ("flex-basis:content;flex-basis:auto", "auto"),
        ("flex-basis:calc(0% + 7px)", "calc(0% + 7px)"),
        ("flex-basis:12px;flex-basis:fit-content(-2px)", "12px"),
        ("flex-basis:12px;flex-basis:stretch(1px 2px)", "12px"),
    ] {
        let style=compute_target(&format!("#target{{font-size:20px;{css}}}"));
        assert_eq!(computed_value(&style, "flex-basis").as_deref(),Some(expected),"{css}");
    }
}
