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
pub enum Seg {
    /// Lift the pen and start again here: SVG's `M`.
    Start(f32, f32),
    /// A line to here: SVG's `L`.
    Line(f32, f32),
    /// A curve to the second point, bent towards the first: SVG's `Q`.
    Curve(f32, f32, f32, f32),
}

/// One thing a layer draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A filled rectangle with round corners of radius `corner_radius`.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        corner_radius: f32,
    },
    /// A filled disc.
    Disc { cx: f32, cy: f32, radius: f32 },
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
    /// An ellipse stroked `stroke_width` wide.
    Ring {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stroke_width: f32,
    },
    /// A rectangle with round corners of radius `corner_radius`, stroked
    /// `stroke_width` wide.
    Frame {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        corner_radius: f32,
        stroke_width: f32,
    },
    /// A circle's arc about `(cx, cy)` from the angle `from` through `sweep`
    /// degrees (clockwise on screen when positive), stroked `stroke_width`
    /// wide with round caps.
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        from: f32,
        sweep: f32,
        stroke_width: f32,
    },
}

/// How many steps a quarter of a corner or a cap takes.
const CORNER: usize = 8;
/// How many corners a circle has.
const ROUND: usize = 40;

/// Twice a polygon's area, signed.
fn area(poly: &[[f32; 2]]) -> f32 {
    let mut sum = 0.;
    for (i, corner) in poly.iter().enumerate() {
        let next = poly[(i + 1) % poly.len()];
        sum += corner[0] * next[1] - next[0] * corner[1];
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
fn arc_points(
    (cx, cy): (f32, f32),
    (rx, ry): (f32, f32),
    from: f32,
    sweep: f32,
    steps: usize,
) -> impl Iterator<Item = [f32; 2]> {
    (0..=steps).map(move |i| {
        let angle = from + sweep * i as f32 / steps as f32;
        [cx + rx * cos_d(angle), cy + ry * sin_d(angle)]
    })
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Poly {
    (0..ROUND)
        .map(|i| {
            let angle = 360. * i as f32 / ROUND as f32;
            [cx + rx * cos_d(angle), cy + ry * sin_d(angle)]
        })
        .collect()
}

fn rounded(x: f32, y: f32, width: f32, height: f32, corner_radius: f32) -> Poly {
    let corner_radius = corner_radius.min(width / 2.).min(height / 2.).max(0.);
    if corner_radius < 0.01 {
        return vec![
            [x, y],
            [x + width, y],
            [x + width, y + height],
            [x, y + height],
        ];
    }
    let mut poly = Vec::with_capacity(4 * (CORNER + 1));
    for (cx, cy, from) in [
        (x + width - corner_radius, y + corner_radius, -90.),
        (x + width - corner_radius, y + height - corner_radius, 0.),
        (x + corner_radius, y + height - corner_radius, 90.),
        (x + corner_radius, y + corner_radius, 180.),
    ] {
        poly.extend(arc_points(
            (cx, cy),
            (corner_radius, corner_radius),
            from,
            90.,
            CORNER,
        ));
    }
    poly
}

/// A line from `from` to `to` `width` wide with round ends, as one polygon.
fn capsule(from: [f32; 2], to: [f32; 2], width: f32) -> Poly {
    let radius = width / 2.;
    let heading = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    let mut poly = Vec::with_capacity(2 * (CORNER * 2 + 1));
    poly.extend(arc_points(
        (to[0], to[1]),
        (radius, radius),
        heading - 90.,
        180.,
        CORNER * 2,
    ));
    poly.extend(arc_points(
        (from[0], from[1]),
        (radius, radius),
        heading + 90.,
        180.,
        CORNER * 2,
    ));
    outer(poly)
}

/// The points of an outline, one run for each pen-down stretch.
fn flatten(segs: &[Seg]) -> Vec<Vec<[f32; 2]>> {
    let mut runs: Vec<Vec<[f32; 2]>> = Vec::new();
    for seg in segs {
        match *seg {
            Seg::Start(x, y) => runs.push(vec![[x, y]]),
            Seg::Line(x, y) => {
                if let Some(run) = runs.last_mut() {
                    run.push([x, y]);
                }
            }
            Seg::Curve(cx, cy, x, y) => {
                if let Some(run) = runs.last_mut() {
                    let from = run.last().copied().unwrap_or([x, y]);
                    for i in 1..=CORNER {
                        let along = i as f32 / CORNER as f32;
                        let remaining = 1. - along;
                        run.push([
                            remaining * remaining * from[0]
                                + 2. * remaining * along * cx
                                + along * along * x,
                            remaining * remaining * from[1]
                                + 2. * remaining * along * cy
                                + along * along * y,
                        ]);
                    }
                }
            }
        }
    }
    runs
}

/// A convex polygon with a margin of `by` all round it, corners round.
fn grown(points: &[[f32; 2]], by: f32) -> Poly {
    let n = points.len();
    let centre = points.iter().fold([0., 0.], |sum, point| {
        [sum[0] + point[0] / n as f32, sum[1] + point[1] / n as f32]
    });
    // The edge leaving each corner, and the way out of it.
    let normal = |i: usize| {
        let (here, next) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = (next[0] - here[0], next[1] - here[1]);
        let len = dx.hypot(dy).max(1e-6);
        let mut out = (dy / len, -dx / len);
        let mid = [
            f32::midpoint(here[0], next[0]) - centre[0],
            f32::midpoint(here[1], next[1]) - centre[1],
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
        for step in 0..=steps {
            let angle = a0 + turn * step as f32 / steps as f32;
            poly.push([corner[0] + by * angle.cos(), corner[1] + by * angle.sin()]);
        }
    }
    outer(poly)
}

impl Shape {
    /// The polygons that fill the shape, in its own units.
    #[must_use]
    pub fn polygons(&self) -> Vec<Poly> {
        match *self {
            Self::Rect {
                x,
                y,
                width,
                height,
                corner_radius,
            } => vec![outer(rounded(x, y, width, height, corner_radius))],
            Self::Disc { cx, cy, radius } => vec![outer(ellipse(cx, cy, radius, radius))],
            Self::Poly(points) => vec![outer(points.to_vec())],
            Self::Blob(segs) => flatten(segs).into_iter().map(outer).collect(),
            Self::Grown(points, width) => vec![grown(points, width / 2.)],
            Self::Stroke(segs, width) => flatten(segs)
                .into_iter()
                .flat_map(|run| {
                    if let [only] = run[..] {
                        vec![outer(ellipse(only[0], only[1], width / 2., width / 2.))]
                    } else {
                        run.windows(2)
                            .map(|pair| capsule(pair[0], pair[1], width))
                            .collect()
                    }
                })
                .collect(),
            Self::Ring {
                cx,
                cy,
                rx,
                ry,
                stroke_width,
            } => vec![
                outer(ellipse(
                    cx,
                    cy,
                    rx + stroke_width / 2.,
                    ry + stroke_width / 2.,
                )),
                hole(ellipse(
                    cx,
                    cy,
                    rx - stroke_width / 2.,
                    ry - stroke_width / 2.,
                )),
            ],
            Self::Frame {
                x,
                y,
                width,
                height,
                corner_radius,
                stroke_width,
            } => {
                let half = stroke_width / 2.;
                vec![
                    outer(rounded(
                        x - half,
                        y - half,
                        width + stroke_width,
                        height + stroke_width,
                        corner_radius + half,
                    )),
                    hole(rounded(
                        x + half,
                        y + half,
                        width - stroke_width,
                        height - stroke_width,
                        (corner_radius - half).max(0.),
                    )),
                ]
            }
            Self::Arc {
                cx,
                cy,
                radius,
                from,
                sweep,
                stroke_width,
            } => {
                let (ro, ri, half) = (
                    radius + stroke_width / 2.,
                    radius - stroke_width / 2.,
                    stroke_width / 2.,
                );
                let steps = ((sweep.abs() / 8.).ceil() as usize).max(2);
                let dir = sweep.signum();
                let end = from + sweep;
                let at = |angle: f32| [cx + radius * cos_d(angle), cy + radius * sin_d(angle)];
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
mod tests;
