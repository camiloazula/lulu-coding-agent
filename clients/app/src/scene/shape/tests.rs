//! The shapes a layer is drawn from: boxes, lines, rings, frames, arcs, grown polygons.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn bounds(polys: &[Poly]) -> (f32, f32, f32, f32) {
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in polys.iter().flatten() {
        b = (b.0.min(p[0]), b.1.min(p[1]), b.2.max(p[0]), b.3.max(p[1]));
    }
    b
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

#[test]
fn a_rounded_rectangle_fills_its_own_box() {
    let b = bounds(
        &Shape::Rect {
            x: 120.,
            y: 60.,
            w: 300.,
            h: 300.,
            r: 114.,
        }
        .polygons(),
    );
    assert!(
        close(b.0, 120.) && close(b.1, 60.) && close(b.2, 420.) && close(b.3, 360.),
        "{b:?}"
    );
}

#[test]
fn a_line_with_round_ends_reaches_half_its_width_past_its_ends() {
    const LINE: &[Seg] = &[Seg::M(198., 102.), Seg::L(150., 33.)];
    let polys = Shape::Stroke(LINE, 57.).polygons();
    assert_eq!(polys.len(), 1, "one capsule");
    let b = bounds(&polys);
    assert!(close(b.0, 150. - 28.5) && close(b.2, 198. + 28.5), "{b:?}");
    assert!(close(b.1, 33. - 28.5) && close(b.3, 102. + 28.5), "{b:?}");
}

#[test]
fn a_ring_is_an_outer_polygon_and_a_hole_wound_the_other_way() {
    let polys = Shape::Ring {
        cx: 0.,
        cy: -116.,
        rx: 40.,
        ry: 40.,
        w: 24.,
    }
    .polygons();
    assert_eq!(polys.len(), 2);
    assert!(area(&polys[0]) > 0. && area(&polys[1]) < 0.);
    let b = bounds(&polys[..1]);
    assert!(close(b.0, -52.) && close(b.2, 52.), "{b:?}");
    let inner = bounds(&polys[1..]);
    assert!(close(inner.0, -28.) && close(inner.2, 28.), "{inner:?}");
}

#[test]
fn a_frame_is_a_box_with_the_stroke_half_in_and_half_out() {
    let polys = Shape::Frame {
        x: -46.,
        y: -160.,
        w: 92.,
        h: 128.,
        r: 10.,
        sw: 20.,
    }
    .polygons();
    let outer = bounds(&polys[..1]);
    assert!(close(outer.0, -56.) && close(outer.3, -22.), "{outer:?}");
    let inner = bounds(&polys[1..]);
    assert!(close(inner.0, -36.) && close(inner.3, -42.), "{inner:?}");
}

#[test]
fn a_wrench_arc_is_open_on_the_top_and_reaches_its_ends() {
    // The wrench's jaw: radius 34 about (0, -120.08), 28 wide, 279 degrees
    // from the upper right round the bottom to the upper left.
    let arc = Shape::Arc {
        cx: 0.,
        cy: -120.08,
        r: 34.,
        from: -49.66,
        sweep: 279.32,
        w: 28.,
    };
    let polys = arc.polygons();
    let b = bounds(&polys);
    assert!(
        (b.3 - (-120.08 + 48.)).abs() < 0.3,
        "the bottom is the outer radius: {b:?}"
    );
    assert!(b.1 > -120.08 - 48. + 5., "open at the top: {b:?}");
    // Its ends are at (22, -146) and (-22, -146), each a round cap.
    let (end, start) = ([22.0_f32, -146.], [-22.0_f32, -146.]);
    let reach = |p: [f32; 2]| {
        polys[0]
            .iter()
            .map(|q| (q[0] - p[0]).hypot(q[1] - p[1]))
            .fold(f32::MAX, f32::min)
    };
    assert!(
        reach(end) > 13. && reach(start) > 13.,
        "no corner inside the caps"
    );
}

#[test]
fn a_grown_polygon_is_the_polygon_with_a_round_margin() {
    const PAGE: &[[f32; 2]] = &[[128., 262.], [270., 288.], [270., 404.], [128., 378.]];
    let polys = Shape::Grown(PAGE, 12.).polygons();
    let b = bounds(&polys);
    assert!(close(b.0, 122.) && close(b.2, 276.), "{b:?}");
    assert!(b.1 < 262. - 5. && b.3 > 404. + 5., "{b:?}");
    assert!(area(&polys[0]) > 0.);
}

#[test]
fn every_outer_polygon_is_wound_the_same_way() {
    const STAR: &[Seg] = &[
        Seg::M(0., -30.),
        Seg::Q(5., -5., 30., 0.),
        Seg::Q(5., 5., 0., 30.),
        Seg::Q(-5., 5., -30., 0.),
        Seg::Q(-5., -5., 0., -30.),
    ];
    for shape in [
        Shape::Disc {
            cx: 0.,
            cy: 0.,
            r: 5.,
        },
        Shape::Blob(STAR),
        Shape::Poly(&[[0., 0.], [0., 4.], [4., 4.]]),
        Shape::Poly(&[[0., 0.], [4., 4.], [0., 4.]]),
    ] {
        for poly in shape.polygons() {
            assert!(area(&poly) > 0., "{shape:?}");
        }
    }
}
