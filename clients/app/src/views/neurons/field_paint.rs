//! The neurons, painted: each depth's resting cells built once as a few
//! large shapes, the light of what fires, and the list of what to paint,
//! in order.

use gpui::{BoxShadow, Path, PathBuilder};
use gpui_kit::{point, px, size, Bounds, Corners, Hsla, Pixels, Point, Window};

use super::STEP;
use crate::neuron_field::{fan, At, NeuronField, DEPTHS, GLOW, PRESENCE};
use crate::theme::neuron_colours::NeuronColours;

/// How strong the light of depth `depth` is in `look`.
fn glow(look: NeuronColours, depth: usize) -> f32 {
    let lift = if look.dark {
        0.
    } else {
        [0.1, 0.05, 0.05][depth]
    };
    GLOW * (DEPTHS[depth].glow + lift)
}

/// One depth's resting cells, built once for a field and a look.
pub(super) struct CellLayer {
    /// The membranes, the dendrites and the axons, as a few large shapes.
    pub(super) rim: Vec<Path<Pixels>>,
    pub(super) rim_colour: Hsla,
    /// Inside the membranes, for the depths that have one.
    pub(super) body: Vec<Path<Pixels>>,
    pub(super) body_colour: Hsla,
    /// The nuclei and the light on the membranes.
    pub(super) marks: Vec<CellMark>,
}

/// A round mark on a cell: a nucleus or the light on its membrane.
#[derive(Debug, Clone, Copy)]
pub(super) struct CellMark {
    at: At,
    radius: f32,
    colour: Hsla,
    soft: bool,
}

/// One thing to paint, in order.
pub(super) enum PaintOp {
    /// The ground.
    Ground(Bounds<Pixels>, Hsla),
    /// A shape.
    Shape(Path<Pixels>, Hsla),
    /// A round dot.
    Dot(Point<Pixels>, f32, Hsla),
    /// A soft round light that fades out by its radius.
    Glow(Point<Pixels>, f32, Hsla),
    /// The ground drawn softly over the middle, where the welcome's block is.
    Fog(Bounds<Pixels>, f32, Hsla),
}

/// Depth `depth`'s resting cells in `look`.
pub(super) fn layer(field: &NeuronField, depth: usize, look: NeuronColours) -> CellLayer {
    let style = DEPTHS[depth];
    let strength = style.alpha * PRESENCE;
    let neurons = field.neurons.iter().filter(|n| n.depth == depth);
    let fibres = field.fibres.iter().filter(|fibre| fibre.depth == depth);
    let rim = shape(
        fibres.clone().map(|fibre| fibre.triangles(0.)),
        neurons.clone().map(|n| body(n.at, n.radius, n.turn, 0.)),
    );
    let body_shape = if style.edge > 0. {
        shape(
            // Inside the fibres only for the near cells: on the others it would
            // not show, and would double what a frame draws.
            fibres
                .filter(|fibre| !fibre.is_axon() && depth + 1 == DEPTHS.len())
                .map(|fibre| fibre.triangles(style.edge)),
            neurons
                .clone()
                .map(|n| body(n.at, n.radius, n.turn, style.edge)),
        )
    } else {
        Vec::new()
    };
    let mut marks = Vec::new();
    if style.edge > 0. {
        let nucleus = look.nucleus((if look.dark { 0.3 } else { 0.23 }) * strength);
        let shine = look.shine((if look.dark { 0.28 } else { 0.6 }) * strength);
        for n in neurons {
            let inner = n.radius - style.edge;
            marks.push(CellMark {
                at: [n.at[0] - inner * 0.3, n.at[1] - inner * 0.35],
                radius: inner * 1.1,
                colour: shine,
                soft: true,
            });
            marks.push(CellMark {
                at: [
                    n.at[0] + n.nucleus[0] * inner * 0.4,
                    n.at[1] + n.nucleus[1] * inner * 0.4,
                ],
                radius: inner * 0.48,
                colour: nucleus,
                soft: false,
            });
        }
    }
    CellLayer {
        rim,
        rim_colour: look.cells(style.rim * strength),
        body: body_shape,
        body_colour: look.cells(style.body * strength),
        marks,
    }
}

/// A cell's body: an ellipse leaning `turn`, `inset` in from its membrane,
/// going round the way a fibre's outline does.
pub(super) fn body(at: At, radius: f32, turn: f32, inset: f32) -> Vec<At> {
    const STEPS: usize = 20;
    let (rx, ry) = (
        (radius * 1.06 - inset).max(0.5),
        (radius * 0.94 - inset).max(0.5),
    );
    let (sin, cos) = turn.sin_cos();
    (0..STEPS)
        .map(|step| {
            let angle = -std::f32::consts::TAU * step as f32 / STEPS as f32;
            let (x, y) = (angle.cos() * rx, angle.sin() * ry);
            [at[0] + x * cos - y * sin, at[1] + x * sin + y * cos]
        })
        .collect()
}

/// Fibres as triangles and bodies as convex polygons, as one solid shape:
/// its triangles are drawn as they are, with no tessellation, and where they
/// overlap it does not show, since the colour is solid. Empty, no shape.
fn shape(
    fibres: impl Iterator<Item = Vec<[At; 3]>>,
    bodies: impl Iterator<Item = Vec<At>>,
) -> Vec<Path<Pixels>> {
    let mut triangles: Vec<[At; 3]> = fibres.flatten().collect();
    for polygon in bodies {
        fan(&mut triangles, &polygon);
    }
    let Some(first) = triangles.first() else {
        return Vec::new();
    };
    let to_point = |spot: At| point(px(spot[0]), px(spot[1]));
    let solid = point(0., 1.);
    let mut path = Path::new(to_point(first[0]));
    for [first_corner, second_corner, third_corner] in triangles {
        path.push_triangle(
            (
                to_point(first_corner),
                to_point(second_corner),
                to_point(third_corner),
            ),
            (solid, solid, solid),
        );
    }
    vec![path]
}

/// `length` rounded up to the next [`STEP`].
pub(super) fn stepped(length: f32) -> f32 {
    (length / STEP).ceil().max(1.) * STEP
}

/// `path` moved by `by`.
fn moved(path: &Path<Pixels>, by: Point<Pixels>) -> Path<Pixels> {
    let mut path = path.clone();
    path.bounds.origin += by;
    for vertex in &mut path.vertices {
        vertex.xy_position += by;
    }
    path
}

fn at(spot: At, by: Point<Pixels>) -> Point<Pixels> {
    by + point(px(spot[0]), px(spot[1]))
}

/// One depth's resting cells, moved by `by`.
pub(super) fn paint_layer(ops: &mut Vec<PaintOp>, layer: &CellLayer, by: Point<Pixels>) {
    for rim in &layer.rim {
        ops.push(PaintOp::Shape(moved(rim, by), layer.rim_colour));
    }
    for body in &layer.body {
        ops.push(PaintOp::Shape(moved(body, by), layer.body_colour));
    }
    for mark in &layer.marks {
        let centre = at(mark.at, by);
        ops.push(if mark.soft {
            PaintOp::Glow(centre, mark.radius, mark.colour)
        } else {
            PaintOp::Dot(centre, mark.radius, mark.colour)
        });
    }
}

/// One depth's light, moved by `by`: the fibres a signal crossed, the
/// signals with their streaks, the flashes at dendrites' ends, and the
/// bodies that fired.
pub(super) fn paint_light(
    ops: &mut Vec<PaintOp>,
    field: &NeuronField,
    depth: usize,
    by: Point<Pixels>,
    look: NeuronColours,
) {
    let style = DEPTHS[depth];
    let glow = glow(look, depth);
    let hot = if look.dark { 0.4 } else { 0.75 };
    for fibre in field
        .fibres
        .iter()
        .filter(|fibre| fibre.depth == depth && fibre.heat > 0.03)
    {
        let mut line = PathBuilder::stroke(px(style.line));
        let mut points = fibre.points.iter();
        let Some(first) = points.next() else {
            continue;
        };
        line.move_to(at(*first, by));
        for point in points {
            line.line_to(at(*point, by));
        }
        if let Ok(line) = line.build() {
            ops.push(PaintOp::Shape(line, look.halo(fibre.heat * hot * glow)));
        }
    }
    let (trail, head) = if look.dark { (0.8, 0.6) } else { (1.2, 0.75) };
    for pulse in field
        .pulses
        .iter()
        .filter(|pulse| field.fibres[pulse.fibre].depth == depth)
    {
        let fibre = &field.fibres[pulse.fibre];
        let strength = pulse.strength;
        for step in 1..=8 {
            let back = pulse.at - step as f32 * style.bead * 2.5;
            if back < 0. {
                break;
            }
            let fade = 1. - step as f32 / 9.;
            ops.push(PaintOp::Dot(
                at(fibre.point_at(back), by),
                f32::midpoint(style.bead * 1.7 * fade, 0.4),
                look.halo(fade * fade * strength * glow * trail),
            ));
        }
        let centre = at(fibre.point_at(pulse.at), by);
        ops.push(PaintOp::Glow(
            centre,
            style.halo,
            look.halo(head * strength * glow),
        ));
        ops.push(PaintOp::Dot(
            centre,
            style.bead,
            look.core(strength * 1.2 * glow),
        ));
    }
    let flash = if look.dark { 0.7 } else { 0.85 };
    for spark in field.sparks.iter().filter(|spark| spark.depth == depth) {
        let centre = at(spark.at, by);
        let strength = spark.strength;
        ops.push(PaintOp::Glow(
            centre,
            style.halo * (0.7 + strength),
            look.halo(flash * strength * glow),
        ));
        ops.push(PaintOp::Dot(
            centre,
            style.bead * 0.9,
            look.core(strength * glow),
        ));
    }
    let (halo, core) = if look.dark { (0.55, 0.85) } else { (0.7, 0.7) };
    for n in field
        .neurons
        .iter()
        .filter(|n| n.depth == depth && n.lit > 0.03)
    {
        let centre = at(n.at, by);
        ops.push(PaintOp::Glow(
            centre,
            n.radius * 2.4 + style.halo * n.lit,
            look.halo(n.lit * halo * glow),
        ));
        ops.push(PaintOp::Glow(
            centre,
            n.radius * 0.95,
            look.core(n.lit * core * glow),
        ));
    }
}

/// A round box `radius` round `centre`.
fn round(centre: Point<Pixels>, radius: f32) -> Bounds<Pixels> {
    Bounds::new(
        centre - point(px(radius), px(radius)),
        size(px(radius * 2.), px(radius * 2.)),
    )
}

/// A soft light: the shadow of a small round box, blurred out to `radius`.
fn soft(window: &mut Window, bounds: Bounds<Pixels>, corner: f32, blur: f32, colour: Hsla) {
    window.paint_drop_shadows(
        bounds,
        Corners::all(px(corner)),
        &[BoxShadow {
            color: colour,
            offset: point(px(0.), px(0.)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }],
    );
}

pub(super) fn paint(op: PaintOp, window: &mut Window) {
    match op {
        PaintOp::Ground(bounds, colour) => window.paint_quad(gpui_kit::fill(bounds, colour)),
        PaintOp::Shape(path, colour) => window.paint_path(path, colour),
        PaintOp::Dot(centre, radius, colour) => {
            window
                .paint_quad(gpui_kit::fill(round(centre, radius), colour).corner_radii(px(radius)));
        }
        PaintOp::Glow(centre, radius, colour) => {
            let core = radius * 0.3;
            soft(window, round(centre, core), core, radius * 0.7, colour);
        }
        PaintOp::Fog(bounds, blur, colour) => {
            let corner = bounds.size.height.as_f32() / 2.;
            soft(window, bounds, corner, blur, colour);
        }
    }
}
