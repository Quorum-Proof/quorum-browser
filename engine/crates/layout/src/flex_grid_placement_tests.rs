//! Regression tests for CSS Grid named line/area placement, `grid-template-areas`
//! implicit track sizing, and auto-placement starting at leading implicit tracks.
use crate::tests::{near, r, T};
use crate::LayoutTree;
use anvil_types::*;

fn px(v: f32) -> Length {
    Length::Px(v)
}

fn named(s: &str) -> GridLine {
    GridLine::Named(s.to_string())
}

fn assert_rect(tr: &LayoutTree, n: NodeId, x: f32, y: f32, w: f32, h: f32) {
    let got = r(tr, n);
    assert!(
        near(got.x, x) && near(got.y, y) && near(got.w, w) && near(got.h, h),
        "expected Rect({x}, {y}, {w}, {h}), got Rect({}, {}, {}, {})",
        got.x,
        got.y,
        got.w,
        got.h
    );
}

#[test]
fn grid_template_areas_unsized_tracks_use_grid_auto_tracks() {
    // 1. Explicit column added by `grid-template-areas: "a ."` beyond `grid-template-columns: 10px`
    //    must take `grid-auto-columns: 5px` (not `auto`).
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_rows = vec![GridTrack::One(Track::Px(10.0))];
        s.grid_columns = vec![GridTrack::One(Track::Px(10.0))];
        s.grid_areas = vec![vec!["a".into(), ".".into()]];
        s.grid_auto_rows = vec![Track::Px(5.0)];
        s.grid_auto_columns = vec![Track::Px(5.0)];
        s.grid_auto_flow_dense = true;
    });
    let first = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Auto, GridLine::Auto);
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    let second = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (GridLine::Auto, GridLine::Auto);
    });
    let third = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Auto, GridLine::Auto);
        s.grid_column = (GridLine::Auto, GridLine::Auto);
    });
    let tr = t.run();
    assert_rect(&tr, first, 0.0, 10.0, 10.0, 5.0);
    assert_rect(&tr, second, 0.0, 0.0, 10.0, 10.0);
    assert_rect(&tr, third, 10.0, 0.0, 5.0, 10.0);

    // 2. Inline grid with `grid-template-areas: "A . . ."`, no `grid-template-rows`,
    //    `grid-auto-rows: 50px`, and repeated `[col]` lines: row 0 gets 50px (from `grid-auto-rows`),
    //    and the 5th item with `grid-column: col` lands in row 1 col 0.
    let mut t2 = T::new();
    let g2 = t2.el(t2.html, "div", |s| {
        s.display = Display::InlineGrid;
        s.grid_columns = vec![GridTrack::One(Track::Px(50.0)); 4];
        s.grid_column_lines = vec![
            (1, "col".into()),
            (2, "col".into()),
            (3, "col".into()),
            (4, "col".into()),
        ];
        s.grid_auto_rows = vec![Track::Px(50.0)];
        s.grid_areas = vec![vec!["A".into(), ".".into(), ".".into(), ".".into()]];
    });
    let mut items = Vec::new();
    for _ in 0..4 {
        items.push(t2.el(g2, "div", |_| {}));
    }
    let fifth = t2.el(g2, "div", |s| {
        s.grid_column = (named("col"), named("col"));
    });
    let tr2 = t2.run();
    assert_rect(&tr2, g2, 0.0, 0.0, 200.0, 100.0);
    for (i, &id) in items.iter().enumerate() {
        assert_rect(&tr2, id, i as f32 * 50.0, 0.0, 50.0, 50.0);
    }
    assert_rect(&tr2, fifth, 0.0, 50.0, 50.0, 50.0);

    // 3. Multi-track `grid-auto-columns` cycles across tracks created by `grid-template-areas`.
    let mut t3 = T::new();
    let g3 = t3.el(t3.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![GridTrack::One(Track::Px(10.0))];
        s.grid_areas = vec![vec!["a".into(), "b".into(), "c".into()]];
        s.grid_auto_columns = vec![Track::Px(20.0), Track::Px(30.0)];
        s.grid_auto_rows = vec![Track::Px(15.0)];
    });
    let a = t3.el(g3, "div", |_| {});
    let b = t3.el(g3, "div", |_| {});
    let c = t3.el(g3, "div", |_| {});
    let tr3 = t3.run();
    assert_rect(&tr3, a, 0.0, 0.0, 10.0, 15.0);
    assert_rect(&tr3, b, 10.0, 0.0, 20.0, 15.0);
    assert_rect(&tr3, c, 30.0, 0.0, 30.0, 15.0);
}

#[test]
fn grid_unknown_named_lines_and_areas_resolve_to_first_implicit_line() {
    // Unknown named lines/areas resolve to the 1st implicit line after the explicit grid
    // (0-based index `explicit_count + 1`).
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_rows = vec![
            GridTrack::One(Track::Px(10.0)),
            GridTrack::One(Track::Px(20.0)),
        ];
        s.grid_auto_rows = vec![Track::Px(5.0)];
        s.grid_columns = vec![
            GridTrack::One(Track::Px(30.0)),
            GridTrack::One(Track::Px(40.0)),
        ];
        s.grid_auto_columns = vec![Track::Px(15.0)];
        s.justify_content = Align::Start;
    });
    let first = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    let unknown_row = t.el(g, "div", |s| {
        s.grid_row = (named("missing"), named("missing"));
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    let unknown_col_span = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (named("missing"), GridLine::Span(3));
    });
    let reversed = t.el(g, "div", |s| {
        s.grid_row = (named("missing"), GridLine::Line(1));
        s.grid_column = (GridLine::Line(1), named("missing"));
    });
    let tr = t.run();
    assert_rect(&tr, first, 0.0, 0.0, 30.0, 10.0);
    assert_rect(&tr, unknown_row, 0.0, 35.0, 30.0, 5.0);
    assert_rect(&tr, unknown_col_span, 85.0, 0.0, 45.0, 10.0);
    assert_rect(&tr, reversed, 0.0, 0.0, 85.0, 35.0);

    // With 0 explicit tracks, the 1st implicit line is index 1, so the item lands in track 1
    // (the 2nd `grid-auto-*` entry: `100%`).
    let mut t2 = T::new();
    let g2 = t2.el(t2.html, "div", |s| {
        s.display = Display::Grid;
        s.width = px(100.0);
        s.height = px(100.0);
        s.grid_auto_columns = vec![Track::Px(0.0), Track::Percent(100.0)];
        s.grid_auto_rows = vec![Track::Px(0.0), Track::Percent(100.0)];
    });
    let item = t2.el(g2, "div", |s| {
        s.grid_row = (named("area"), named("area"));
        s.grid_column = (named("area"), named("area"));
    });
    let tr2 = t2.run();
    assert_rect(&tr2, item, 0.0, 0.0, 100.0, 100.0);
}

#[test]
fn grid_named_lines_precedence_and_implicit_areas() {
    // 1. Explicit `[a-start]` / `[d-start]` defined before the area's start line take precedence.
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Px(200.0)),
        ];
        s.grid_rows = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Px(200.0)),
        ];
        s.grid_column_lines = vec![
            (1, "a-start".into()),
            (1, "c-start".into()),
            (2, "d-start".into()),
        ];
        s.grid_row_lines = vec![(1, "c-start".into()), (2, "d-start".into())];
        s.grid_areas = vec![
            vec![".".into(), "a".into(), "a".into()],
            vec!["c".into(), "a".into(), "a".into()],
            vec![".".into(), ".".into(), "d".into()],
        ];
    });
    let ad = t.el(g, "div", |s| {
        s.grid_column = (named("a"), named("a"));
        s.grid_row = (named("d"), named("d"));
    });
    let tr = t.run();
    assert_rect(&tr, ad, 0.0, 50.0, 350.0, 300.0);

    // 2. Explicit `[a-end]` before the area's end line takes precedence.
    let mut t2 = T::new();
    let g2 = t2.el(t2.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Px(200.0)),
        ];
        s.grid_rows = vec![GridTrack::One(Track::Px(50.0))];
        s.grid_column_lines = vec![(3, "a-end".into())];
        s.grid_areas = vec![vec![".".into(), "a".into(), "a".into()]];
    });
    let a_end = t2.el(g2, "div", |s| {
        s.grid_column = (named("a"), named("a"));
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
    });
    let tr2 = t2.run();
    assert_rect(&tr2, a_end, 50.0, 0.0, 100.0, 50.0);

    // 3. Explicit `[z-start]` / `[z-end]` lines create an implicit named area `z`, while
    //    `grid-row-start: z` with `grid-row-end: auto` spans a single track.
    let mut t3 = T::new();
    let g3 = t3.el(t3.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Px(200.0)),
        ];
        s.grid_rows = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Px(200.0)),
        ];
        s.grid_column_lines = vec![(2, "z-start".into()), (3, "z-end".into())];
        s.grid_row_lines = vec![(2, "z-start".into()), (4, "z-end".into())];
    });
    let z_full = t3.el(g3, "div", |s| {
        s.grid_column = (named("z"), named("z"));
        s.grid_row = (named("z"), named("z"));
    });
    let z_single = t3.el(g3, "div", |s| {
        s.grid_column = (GridLine::Auto, named("z"));
        s.grid_row = (named("z"), GridLine::Auto);
    });
    let tr3 = t3.run();
    assert_rect(&tr3, z_full, 50.0, 50.0, 100.0, 300.0);
    assert_rect(&tr3, z_single, 50.0, 50.0, 100.0, 100.0);

    // 4. Repeated named line `[c] 50px 100px [c]`: `grid-column: c` resolves both ends to
    //    the first `c` (index 0), yielding a 1-track span (`50px`, not `150px`).
    let mut t4 = T::new();
    let g4 = t4.el(t4.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
        ];
        s.grid_rows = vec![GridTrack::One(Track::Px(20.0))];
        s.grid_column_lines = vec![(1, "c".into()), (3, "c".into())];
    });
    let rep = t4.el(g4, "div", |s| {
        s.grid_column = (named("c"), named("c"));
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
    });
    let tr4 = t4.run();
    assert_rect(&tr4, rep, 0.0, 0.0, 50.0, 20.0);
}

#[test]
fn grid_auto_placement_starts_at_leading_implicit_tracks() {
    // 1. Explicit 50px x 100px grid with an item at (-3, -3) (track (-1, -1)):
    //    auto-placed item must start at implicit (-1, -1), advance to (-1, 0), and get
    //    implicit row -1 height (16px) rather than explicit row 0 height (50px).
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_rows = vec![GridTrack::One(Track::Px(50.0))];
        s.grid_columns = vec![GridTrack::One(Track::Px(100.0))];
        s.justify_content = Align::Start;
    });
    let neg = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(-3), GridLine::Auto);
        s.grid_column = (GridLine::Line(-3), GridLine::Auto);
    });
    t.text(neg, "X");
    let auto_item = t.el(g, "div", |_| {});
    t.text(auto_item, "XX");
    let tr = t.run();
    assert_rect(&tr, neg, 0.0, 0.0, 8.0, 16.0);
    assert_rect(&tr, auto_item, 8.0, 0.0, 100.0, 16.0);

    // 2. Multiple leading implicit rows and columns before the explicit grid:
    //    auto-placed item lands at the start-most cell (-2, -2) and sizes leading tracks.
    let mut t2 = T::new();
    let g2 = t2.el(t2.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_rows = vec![GridTrack::One(Track::Px(50.0))];
        s.grid_columns = vec![GridTrack::One(Track::Px(100.0))];
        s.justify_content = Align::Start;
    });
    let i1 = t2.el(g2, "div", |s| {
        s.grid_row = (GridLine::Line(-4), GridLine::Auto);
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    t2.text(i1, "X");
    let i2 = t2.el(g2, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (GridLine::Line(-4), GridLine::Auto);
    });
    t2.text(i2, "XX");
    let i3 = t2.el(g2, "div", |s| {
        s.grid_row = (GridLine::Line(-3), GridLine::Auto);
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    t2.text(i3, "XXX");
    let i4 = t2.el(g2, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (GridLine::Line(-3), GridLine::Auto);
    });
    t2.text(i4, "XXXX");
    let i5 = t2.el(g2, "div", |_| {});
    t2.text(i5, "XXXXX");
    let tr2 = t2.run();
    assert_rect(&tr2, i1, 72.0, 0.0, 100.0, 16.0);
    assert_rect(&tr2, i2, 0.0, 32.0, 40.0, 50.0);
    assert_rect(&tr2, i3, 72.0, 16.0, 100.0, 16.0);
    assert_rect(&tr2, i4, 40.0, 32.0, 32.0, 50.0);
    assert_rect(&tr2, i5, 0.0, 0.0, 40.0, 16.0);
}

#[test]
fn grid_negative_lines_on_empty_explicit_axis_align_step2_and_step4() {
    // 1. Explicit columns `[50, 100]`, 0 explicit rows: `auto / -1` places `i2` at row `-1`,
    //    and Step 4 auto-placement places `i1` (`grid-column: 3; grid-row: auto`) in row `-1`
    //    so both share the 30px row height.
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.width = px(10.0);
        s.grid_columns = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
        ];
    });
    let i1 = t.el(g, "div", |s| {
        s.width = Length::Percent(100.0);
        s.height = Length::Percent(100.0);
        s.grid_column = (GridLine::Line(3), GridLine::Auto);
    });
    t.el(i1, "div", |s| {
        s.width = px(60.0);
        s.height = px(30.0);
    });
    let i2 = t.el(g, "div", |s| {
        s.width = Length::Percent(100.0);
        s.height = Length::Percent(100.0);
        s.grid_row = (GridLine::Auto, GridLine::Line(-1));
        s.grid_column = (GridLine::Auto, GridLine::Line(-1));
    });
    let tr = t.run();
    assert_rect(&tr, i1, 150.0, 0.0, 60.0, 30.0);
    assert_rect(&tr, i2, 50.0, 0.0, 100.0, 30.0);

    // 2. Explicit rows `[50, 100]`, 0 explicit columns: `auto / -1` places `j2` at col `-1`,
    //    and Step 2 (`grid-row: 3; grid-column: auto`) starts at `min_c = -1`, placing `j1`
    //    in col `-1` so both share the 60px column width.
    let mut t2 = T::new();
    let g2 = t2.el(t2.html, "div", |s| {
        s.display = Display::Grid;
        s.width = px(10.0);
        s.grid_rows = vec![
            GridTrack::One(Track::Px(50.0)),
            GridTrack::One(Track::Px(100.0)),
        ];
    });
    let j1 = t2.el(g2, "div", |s| {
        s.width = Length::Percent(100.0);
        s.height = Length::Percent(100.0);
        s.grid_row = (GridLine::Line(3), GridLine::Auto);
    });
    t2.el(j1, "div", |s| {
        s.width = px(60.0);
        s.height = px(30.0);
    });
    let j2 = t2.el(g2, "div", |s| {
        s.width = Length::Percent(100.0);
        s.height = Length::Percent(100.0);
        s.grid_row = (GridLine::Auto, GridLine::Line(-1));
        s.grid_column = (GridLine::Auto, GridLine::Line(-1));
    });
    let tr2 = t2.run();
    assert_rect(&tr2, j1, 0.0, 150.0, 60.0, 30.0);
    assert_rect(&tr2, j2, 0.0, 50.0, 60.0, 100.0);
}

#[test]
fn grid_dense_packing_with_leading_implicit_tracks() {
    // Dense packing must inspect `[sec_start, sec_end)` starting at `min_p` when leading
    // implicit tracks exist, backfilling open cells in negative rows/columns.
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![GridTrack::One(Track::Px(50.0))];
        s.grid_rows = vec![GridTrack::One(Track::Px(20.0))];
        s.grid_auto_columns = vec![Track::Px(30.0)];
        s.grid_auto_rows = vec![Track::Px(20.0)];
        s.grid_auto_flow_dense = true;
        s.justify_content = Align::Start;
    });
    let top_right = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(-3), GridLine::Auto);
        s.grid_column = (GridLine::Line(1), GridLine::Auto);
    });
    let mid_left = t.el(g, "div", |s| {
        s.grid_row = (GridLine::Line(1), GridLine::Auto);
        s.grid_column = (GridLine::Line(-3), GridLine::Auto);
    });
    let wide = t.el(g, "div", |s| {
        s.grid_column = (GridLine::Auto, GridLine::Span(2));
    });
    let fill1 = t.el(g, "div", |_| {});
    let fill2 = t.el(g, "div", |_| {});
    let tr = t.run();
    assert_rect(&tr, top_right, 30.0, 0.0, 50.0, 20.0);
    assert_rect(&tr, mid_left, 0.0, 20.0, 30.0, 20.0);
    assert_rect(&tr, wide, 0.0, 40.0, 80.0, 20.0);
    assert_rect(&tr, fill1, 0.0, 0.0, 30.0, 20.0);
    assert_rect(&tr, fill2, 30.0, 20.0, 50.0, 20.0);
}

#[test]
fn indexed_named_lines_and_named_spans_count_in_both_directions() {
    let mut tree = T::new();
    let grid = tree.el(tree.html, "div", |s| {
        s.display = Display::Grid;
        s.grid_columns = vec![GridTrack::One(Track::Px(20.0)); 6];
        s.grid_column_lines = vec![(1, "edge".into()), (3, "edge".into()), (6, "edge".into())];
        s.grid_auto_columns = vec![Track::Px(20.0)];
        s.grid_auto_rows = vec![Track::Px(10.0)];
    });
    let at = |n| GridLine::NamedLine(n, "edge".into());
    let span = |n| GridLine::NamedSpan(n, "edge".into());
    let mut add = |a, b| tree.el(grid, "div", |s| s.grid_column = (a, b));
    let numbered = add(at(2), at(-1));
    let forward = add(at(1), span(2));
    let backward = add(span(2), at(-1));
    let implicit = add(at(-1), at(4));
    let tr = tree.run();
    assert_rect(&tr, numbered, 40.0, 0.0, 60.0, 10.0);
    assert_rect(&tr, forward, 0.0, 10.0, 100.0, 10.0);
    assert_rect(&tr, backward, 0.0, 20.0, 100.0, 10.0);
    assert_rect(&tr, implicit, 100.0, 20.0, 40.0, 10.0);
}

#[test]
fn relative_grid_bounds_resolve_against_each_axis_and_follow_resizing() {
    let mut tree = T::new();
    let grid = tree.el(tree.html, "div", |s| {
        s.display = Display::Grid;
        s.width = Length::Px(1000.0);
        s.height = Length::Px(300.0);
        let tracks = vec![
            GridTrack::One(Track::MinMax(Length::Percent(30.0), Length::Px(100.0))),
            GridTrack::One(Track::Calc(40.0, 30.0)),
        ];
        s.grid_columns = tracks.clone();
        s.grid_rows = tracks;
    });
    let tr = tree.run();
    assert_eq!(tr.grid_tracks[&grid].columns.sizes, [300.0,340.0]);
    assert_eq!(tr.grid_tracks[&grid].rows.sizes, [100.0,130.0]);
    tree.style(grid, |s| s.width = Length::Px(600.0));
    let next = tree.run();
    assert_eq!(next.grid_tracks[&grid].columns.sizes, [180.0,220.0]);
    assert_eq!(next.grid_tracks[&grid].rows.sizes, [100.0,130.0]);
}
