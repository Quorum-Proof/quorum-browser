use super::*;

fn px(v: f32) -> Length { Length::Px(v) }
fn abs_box(t: &mut T, parent: NodeId, x: f32, y: f32, w: f32, h: f32, f: impl FnOnce(&mut ComputedStyle)) -> NodeId {
    t.el(parent, "div", |s| { s.position = Position::Absolute; s.inset.left = px(x); s.inset.top = px(y); s.width = px(w); s.height = px(h); f(s) })
}
fn hit(t: &T, tr: &LayoutTree, x: f32, y: f32) -> Option<NodeId> { tr.hit_test(&t.styles, Point { x, y }) }

#[test]
fn z_index_and_tree_order() {
    let mut t = T::new();
    t.style(t.html, |s| s.height = px(600.0));
    let html = t.html;
    let a = abs_box(&mut t, html, 0.0, 0.0, 100.0, 100.0, |s| s.z_index = Some(5));
    let b = abs_box(&mut t, html, 50.0, 50.0, 100.0, 100.0, |_| {});
    let c = abs_box(&mut t, html, 50.0, 50.0, 20.0, 20.0, |s| s.z_index = Some(-1));
    let tr = t.run();
    assert_eq!(hit(&t, &tr, 60.0, 60.0), Some(a));
    assert_eq!(hit(&t, &tr, 120.0, 120.0), Some(b));
    assert_eq!(hit(&t, &tr, 300.0, 300.0), Some(t.html));
    assert_ne!(hit(&t, &tr, 55.0, 55.0), Some(c));
}

#[test]
fn positioned_beats_later_flow_and_text_maps_to_element() {
    let mut t = T::new();
    let rel = t.el(t.html, "div", |s| { s.position = Position::Relative; s.height = px(20.0) });
    let over = t.el(t.html, "div", |s| { s.height = px(20.0); s.margin.top = px(-20.0) });
    let p = t.el(t.html, "p", |_| {});
    t.text(p, "hello");
    let tr = t.run();
    assert_eq!(hit(&t, &tr, 5.0, 5.0), Some(rel));
    let _ = over;
    assert_eq!(hit(&t, &tr, 5.0, 25.0), Some(p));
}

#[test]
fn overflow_clips_and_pointer_events_and_visibility() {
    let mut t = T::new();
    let clip = t.el(t.html, "div", |s| { s.width = px(50.0); s.height = px(50.0); s.overflow_x = Overflow::Hidden; s.overflow_y = Overflow::Hidden });
    let big = t.el(clip, "div", |s| { s.width = px(200.0); s.height = px(40.0) });
    let ghost = t.el(t.html, "div", |s| { s.height = px(30.0); s.pointer_events_none = true });
    let hidden = t.el(t.html, "div", |s| { s.height = px(30.0); s.visibility = Visibility::Hidden });
    let tr = t.run();
    assert_eq!(hit(&t, &tr, 10.0, 10.0), Some(big));
    assert_eq!(hit(&t, &tr, 100.0, 10.0), Some(t.html));
    assert_eq!(hit(&t, &tr, 10.0, 60.0), Some(t.html), "{ghost:?} lets clicks through");
    assert_eq!(hit(&t, &tr, 10.0, 90.0), Some(t.html), "{hidden:?} is not hit");
}

#[test]
fn transforms_move_hit_area_and_bounds() {
    let mut t = T::new();
    let d = t.el(t.html, "div", |s| {
        s.width = px(100.0); s.height = px(50.0);
        s.transform = Some(Transform { m: [1.0, 0.0, 0.0, 1.0, 200.0, 0.0], translate_percent: (0.0, 0.0) });
    });
    let tr = t.run();
    assert_eq!(r(&tr, d), Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(tr.bounds_transformed(&t.styles, d), Some(Rect::new(200.0, 0.0, 100.0, 50.0)));
    assert_eq!(hit(&t, &tr, 250.0, 10.0), Some(d));
    assert_eq!(hit(&t, &tr, 50.0, 10.0), Some(t.html));
    let mut t2 = T::new();
    let s = t2.el(t2.html, "div", |s| {
        s.width = px(100.0); s.height = px(100.0);
        s.transform = Some(Transform { m: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], translate_percent: (0.0, 0.0) });
    });
    let tr2 = t2.run();
    assert_eq!(tr2.bounds_transformed(&t2.styles, s), Some(Rect::new(-50.0, -50.0, 200.0, 200.0)));
}

#[test]
fn fixed_escapes_clip() {
    let mut t = T::new();
    let clip = t.el(t.html, "div", |s| { s.width = px(10.0); s.height = px(10.0); s.overflow_x = Overflow::Hidden; s.overflow_y = Overflow::Hidden });
    let f = abs_box(&mut t, clip, 100.0, 100.0, 20.0, 20.0, |s| s.position = Position::Fixed);
    let tr = t.run();
    assert_eq!(hit(&t, &tr, 110.0, 110.0), Some(f));
}
