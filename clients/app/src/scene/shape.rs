//! The shapes a layer is drawn from, in the stage's units, and how each
//! becomes polygons. A layer is one colour: all its polygons are filled
//! together under the non-zero rule, so two shapes that overlap are one
//! shape, and a ring is an outer polygon wound one way with a hole wound the
//! other. Strokes are worked out here (a capsule for each piece of a line,
//! a band for an arc), so the window needs no stroker, and a stroke turns and
//! scales as the geometry it is.

use super::motion::{cos_d, sin_d};

/// A polygon: its corners in order. Filled with the non-zero rule, a polygon
/// wound the way [`Shape::polygons`] winds an outer one adds to the fill and
/// the other way takes away from it.
pub type Poly = Vec<[f32; 2]>;

/// A piece of an outline: where it starts, or a straight or curved way on.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub enum Seg {
    /// Lift the pen and start again here.
    M(f32, f32),
    /// A line to here.
    L(f32, f32),
    /// A curve to the second point, bent towards the first.
    Q(f32, f32, f32, f32),
}

/// One thing a layer draws.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub enum Shape {
    /// A filled rectangle with round corners of radius `r`.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
    },
    /// A filled disc.
    Disc { cx: f32, cy: f32, r: f32 },
    /// A filled polygon.
    Poly(&'static [[f32; 2]]),
    /// A filled outline of lines and curves, closed.
    Blob(&'static [Seg]),
    /// A convex polygon filled and stroked `.1` wide, in one colour, with
    /// round corners: the polygon grown by half the stroke.
    Grown(&'static [[f32; 2]], f32),
    /// An outline of lines and curves stroked `.1` wide with round caps and
    /// joins.
    Stroke(&'static [Seg], f32),
    /// An ellipse stroked `w` wide.
    Ring {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        w: f32,
    },
    /// A rectangle with round corners of radius `r`, stroked `w` wide.
    Frame {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        sw: f32,
    },
    /// A circle's arc about `(cx, cy)` from the angle `from` through `sweep`
    /// degrees (clockwise on screen when positive), stroked `w` wide with
    /// round caps.
    Arc {
        cx: f32,
        cy: f32,
        r: f32,
        from: f32,
        sweep: f32,
        w: f32,
    },
}

/// How many steps a quarter of a corner or a cap takes.
const CORNER: usize = 8;
/// How many corners a circle has.
const ROUND: usize = 40;

/// Twice a polygon's area, signed.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn area(poly: &[[f32; 2]]) -> f32 {
    let mut sum = 0.;
    for (i, p) in poly.iter().enumerate() {
        let q = poly[(i + 1) % poly.len()];
        sum += p[0] * q[1] - q[0] * p[1];
    }
    sum
}

/// `poly` wound so that it adds to a fill.
fn outer(mut poly: Poly) -> Poly {
    if area(&poly) < 0. {
        poly.reverse();
    }
    poly
}

/// `poly` wound so that it takes from a fill.
fn hole(mut poly: Poly) -> Poly {
    if area(&poly) > 0. {
        poly.reverse();
    }
    poly
}

/// The points of an arc of an ellipse, `steps + 1` of them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn arc_points(
    (cx, cy): (f32, f32),
    (rx, ry): (f32, f32),
    from: f32,
    sweep: f32,
    steps: usize,
) -> impl Iterator<Item = [f32; 2]> {
    (0..=steps).map(move |i| {
        let a = from + sweep * i as f32 / steps as f32;
        [cx + rx * cos_d(a), cy + ry * sin_d(a)]
    })
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Poly {
    (0..ROUND)
        .map(|i| {
            let a = 360. * i as f32 / ROUND as f32;
            [cx + rx * cos_d(a), cy + ry * sin_d(a)]
        })
        .collect()
}

#[expect(
    clippy::many_single_char_names,
    reason = "a box's x, y, w, h and radius"
)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Poly {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    if r < 0.01 {
        return vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    }
    let mut poly = Vec::with_capacity(4 * (CORNER + 1));
    for (cx, cy, from) in [
        (x + w - r, y + r, -90.),
        (x + w - r, y + h - r, 0.),
        (x + r, y + h - r, 90.),
        (x + r, y + r, 180.),
    ] {
        poly.extend(arc_points((cx, cy), (r, r), from, 90., CORNER));
    }
    poly
}

/// A line from `a` to `b` `w` wide with round ends, as one polygon.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn capsule(a: [f32; 2], b: [f32; 2], w: f32) -> Poly {
    let r = w / 2.;
    let heading = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
    let mut poly = Vec::with_capacity(2 * (CORNER * 2 + 1));
    poly.extend(arc_points(
        (b[0], b[1]),
        (r, r),
        heading - 90.,
        180.,
        CORNER * 2,
    ));
    poly.extend(arc_points(
        (a[0], a[1]),
        (r, r),
        heading + 90.,
        180.,
        CORNER * 2,
    ));
    outer(poly)
}

/// The points of an outline, one run for each pen-down stretch.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn flatten(segs: &[Seg]) -> Vec<Vec<[f32; 2]>> {
    let mut runs: Vec<Vec<[f32; 2]>> = Vec::new();
    for seg in segs {
        match *seg {
            Seg::M(x, y) => runs.push(vec![[x, y]]),
            Seg::L(x, y) => {
                if let Some(run) = runs.last_mut() {
                    run.push([x, y]);
                }
            }
            Seg::Q(cx, cy, x, y) => {
                if let Some(run) = runs.last_mut() {
                    let from = run.last().copied().unwrap_or([x, y]);
                    for i in 1..=CORNER {
                        let t = i as f32 / CORNER as f32;
                        let u = 1. - t;
                        run.push([
                            u * u * from[0] + 2. * u * t * cx + t * t * x,
                            u * u * from[1] + 2. * u * t * cy + t * t * y,
                        ]);
                    }
                }
            }
        }
    }
    runs
}

/// A convex polygon with a margin of `by` all round it, corners round.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn grown(points: &[[f32; 2]], by: f32) -> Poly {
    let n = points.len();
    let centre = points.iter().fold([0., 0.], |acc, p| {
        [acc[0] + p[0] / n as f32, acc[1] + p[1] / n as f32]
    });
    // The edge leaving each corner, and the way out of it.
    let normal = |i: usize| {
        let (p, q) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len = dx.hypot(dy).max(1e-6);
        let mut out = (dy / len, -dx / len);
        let mid = [
            f32::midpoint(p[0], q[0]) - centre[0],
            f32::midpoint(p[1], q[1]) - centre[1],
        ];
        if out.0 * mid[0] + out.1 * mid[1] < 0. {
            out = (-out.0, -out.1);
        }
        out
    };
    let mut poly = Vec::new();
    for (i, corner) in points.iter().enumerate() {
        let (before, after) = (normal((i + n - 1) % n), normal(i));
        let a0 = before.1.atan2(before.0);
        let mut turn = after.1.atan2(after.0) - a0;
        while turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        while turn < -std::f32::consts::PI {
            turn += std::f32::consts::TAU;
        }
        let steps = ((turn.abs() / (std::f32::consts::PI / 12.)).ceil() as usize).max(1);
        for s in 0..=steps {
            let a = a0 + turn * s as f32 / steps as f32;
            poly.push([corner[0] + by * a.cos(), corner[1] + by * a.sin()]);
        }
    }
    outer(poly)
}

impl Shape {
    /// The polygons that fill the shape, in its own units.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn polygons(&self) -> Vec<Poly> {
        match *self {
            Self::Rect { x, y, w, h, r } => vec![outer(rounded(x, y, w, h, r))],
            Self::Disc { cx, cy, r } => vec![outer(ellipse(cx, cy, r, r))],
            Self::Poly(points) => vec![outer(points.to_vec())],
            Self::Blob(segs) => flatten(segs).into_iter().map(outer).collect(),
            Self::Grown(points, w) => vec![grown(points, w / 2.)],
            Self::Stroke(segs, w) => flatten(segs)
                .into_iter()
                .flat_map(|run| {
                    if let [only] = run[..] {
                        vec![outer(ellipse(only[0], only[1], w / 2., w / 2.))]
                    } else {
                        run.windows(2)
                            .map(|pair| capsule(pair[0], pair[1], w))
                            .collect()
                    }
                })
                .collect(),
            Self::Ring { cx, cy, rx, ry, w } => vec![
                outer(ellipse(cx, cy, rx + w / 2., ry + w / 2.)),
                hole(ellipse(cx, cy, rx - w / 2., ry - w / 2.)),
            ],
            Self::Frame { x, y, w, h, r, sw } => {
                let half = sw / 2.;
                vec![
                    outer(rounded(x - half, y - half, w + sw, h + sw, r + half)),
                    hole(rounded(
                        x + half,
                        y + half,
                        w - sw,
                        h - sw,
                        (r - half).max(0.),
                    )),
                ]
            }
            Self::Arc {
                cx,
                cy,
                r,
                from,
                sweep,
                w,
            } => {
                let (ro, ri, half) = (r + w / 2., r - w / 2., w / 2.);
                let steps = ((sweep.abs() / 8.).ceil() as usize).max(2);
                let dir = sweep.signum();
                let end = from + sweep;
                let at = |a: f32| [cx + r * cos_d(a), cy + r * sin_d(a)];
                let mut poly: Poly = arc_points((cx, cy), (ro, ro), from, sweep, steps).collect();
                poly.extend(arc_points(
                    (at(end)[0], at(end)[1]),
                    (half, half),
                    end,
                    dir * 180.,
                    CORNER * 2,
                ));
                poly.extend(arc_points((cx, cy), (ri, ri), end, -sweep, steps));
                poly.extend(arc_points(
                    (at(from)[0], at(from)[1]),
                    (half, half),
                    from + 180.,
                    dir * 180.,
                    CORNER * 2,
                ));
                vec![outer(poly)]
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
