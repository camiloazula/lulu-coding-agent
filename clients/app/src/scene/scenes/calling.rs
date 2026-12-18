//! The calling scene (`Scene::Calling`): its toolbox and the tool of each
//! kind of call, and where each layer is at a position in the scene's loop.

use super::super::motion::{bump, c01, key, key_out, key_overshoot, kf, lerp, seg, wave};
use super::super::rig::{put, Body, LayerPaint, Limb, Move, Reach, RigLayer};
use super::super::shape::{Seg, Shape};
use super::super::Prop;
use super::{prop, rect, start, whole, STAR_SHAPE};

static BIT_SQUARE: [Shape; 1] = [rect(-14., -14., 28., 28., 8.)];
static BIT_STICK: [Shape; 1] = [rect(-8., -20., 16., 40., 7.)];
static TOOLBOX: [Shape; 2] = [
    rect(146., 316., 248., 96., 16.),
    Shape::Stroke(
        &[
            Seg::Start(218., 318.),
            Seg::Line(218., 288.),
            Seg::Curve(218., 272., 234., 272.),
            Seg::Line(306., 272.),
            Seg::Curve(322., 272., 322., 288.),
            Seg::Line(322., 318.),
        ],
        20.,
    ),
];
static TOOLBOX_CUT: [Shape; 2] = [
    rect(146., 344., 248., 9., 0.),
    rect(256., 332., 28., 32., 7.),
];

/// A magnifier.
static SEARCH: [Shape; 2] = [
    Shape::Ring {
        cx: 0.,
        cy: -116.,
        rx: 40.,
        ry: 40.,
        stroke_width: 24.,
    },
    rect(-15., -74., 30., 112., 13.),
];
/// A pencil.
static EDIT: [Shape; 1] = [Shape::Blob(&[
    Seg::Start(0., -166.),
    Seg::Line(19., -118.),
    Seg::Line(19., 28.),
    Seg::Curve(19., 38., 9., 38.),
    Seg::Line(-9., 38.),
    Seg::Curve(-19., 38., -19., 28.),
    Seg::Line(-19., -118.),
])];
/// A page of text.
static READ: [Shape; 4] = [
    Shape::Frame {
        x: -46.,
        y: -160.,
        width: 92.,
        height: 128.,
        corner_radius: 10.,
        stroke_width: 20.,
    },
    rect(-24., -132., 48., 14., 7.),
    rect(-24., -104., 48., 14., 7.),
    rect(-24., -76., 30., 14., 7.),
];
/// A wrench: a handle and an open jaw, the arc of radius 34 about
/// `(0, -120.08)` from `(22, -146)` the long way round to `(-22, -146)`.
static RUN: [Shape; 2] = [
    rect(-16., -92., 32., 130., 13.),
    Shape::Arc {
        cx: 0.,
        cy: -120.08,
        radius: 34.,
        from: -49.66,
        sweep: 279.32,
        stroke_width: 28.,
    },
];
/// A globe: a ring, a meridian and the equator.
static FETCH: [Shape; 3] = [
    Shape::Ring {
        cx: 0.,
        cy: -92.,
        rx: 52.,
        ry: 52.,
        stroke_width: 20.,
    },
    Shape::Ring {
        cx: 0.,
        cy: -92.,
        rx: 21.,
        ry: 52.,
        stroke_width: 14.,
    },
    rect(-52., -99., 104., 14., 0.),
];

fn tool_shapes(tool: Prop) -> &'static [Shape] {
    match tool {
        Prop::Search => &SEARCH,
        Prop::Edit => &EDIT,
        Prop::Read => &READ,
        Prop::Run => &RUN,
        Prop::Fetch => &FETCH,
    }
}

/// Where the calling scene's keyframed numbers are at `position`: what its
/// layers are built from.
#[derive(Debug, Clone, Copy)]
struct CallingPose {
    /// The lean over the box: 1 while digging, more as the hand reaches
    /// in, 0 upright.
    lean: f32,
    /// How far the tool is up, 0 to 1.
    up: f32,
    /// The digging before the tool comes up, a bump to 0.44.
    dig: f32,
    /// Where the right hand reaches.
    hx: f32,
    hy: f32,
    /// The bump as the tool comes out of the box.
    out_of_box: f32,
    /// The tool's scale and its turn in the hand.
    tool_scale: f32,
    tr: f32,
    /// The star's scale.
    cheer: f32,
}

impl CallingPose {
    fn at(position: f32) -> Self {
        let lean = kf(
            position,
            &[
                key(0., 1.),
                key(0.40, 1.),
                key(0.47, 1.35),
                key_out(0.58, 0.),
                key(0.90, 0.),
                key(1., 1.),
            ],
        );
        let up = c01(kf(
            position,
            &[
                key(0., 0.),
                key(0.47, 0.),
                key(0.60, 1.),
                key(0.90, 1.),
                key(1., 0.),
            ],
        ));
        let dig = if position < 0.44 {
            bump(position, 0., 0.44)
        } else {
            0.
        };
        let hx = kf(
            position,
            &[
                key(0., 300.),
                key(0.47, 300.),
                key_overshoot(0.60, 478.),
                key(0.90, 478.),
                key(1., 300.),
            ],
        ) + 24. * wave(position, 4., 0.) * dig;
        let hy = kf(
            position,
            &[
                key(0., 374.),
                key(0.47, 374.),
                key_overshoot(0.60, 116.),
                key(0.90, 116.),
                key(1., 374.),
            ],
        );
        let out_of_box = bump(position, 0.5, 0.66);
        let tool_scale = kf(
            position,
            &[
                key(0., 0.5),
                key(0.47, 0.5),
                key_overshoot(0.58, 1.),
                key(0.90, 1.),
                key(1., 0.5),
            ],
        );
        let tr = kf(
            position,
            &[
                key(0., -25.),
                key(0.47, -25.),
                key_overshoot(0.62, 14.),
                key(0.90, 10.),
                key(1., -25.),
            ],
        ) + 3. * wave(position, 3., 0.) * up;
        let cheer = kf(
            position,
            &[
                key(0., 0.),
                key(0.60, 0.),
                key_overshoot(0.68, 1.),
                key(0.82, 1.),
                key(0.88, 0.),
                key(1., 0.),
            ],
        );
        Self {
            lean,
            up,
            dig,
            hx,
            hy,
            out_of_box,
            tool_scale,
            tr,
            cheer,
        }
    }
}

/// The calling scene's layers at `position`, with `tool` in the hand,
/// built from its pose.
pub(super) fn calling(position: f32, tool: Prop) -> Vec<RigLayer> {
    let CallingPose {
        lean,
        up,
        dig,
        hx,
        hy,
        out_of_box,
        tool_scale,
        tr,
        cheer,
    } = CallingPose::at(position);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(
                5. * wave(position, 4., 0.) * dig,
                20. * lean - 12. * out_of_box,
                3. * lean,
            ),
            sy: 1. - 0.07 * lean + 0.07 * out_of_box,
            look: [
                lerp(8. * wave(position, 2., 0.), 26., up),
                lerp(34., -22., up),
            ],
            shut: position > 0.2 && position < 0.24,
            ..Body::REST
        }
        .with(Limb::Right, Reach::To([hx, hy]))
        .with(Limb::Left, Reach::Turn(lerp(-100., 48., up)))
        .with(Limb::UpperLeft, Reach::Turn(lerp(-9., 7., up)))
        .with(Limb::UpperRight, Reach::Turn(lerp(9., -7., up))),
    );
    let fly =
        |name: &'static str, shapes: &'static [Shape], from: f32, to: f32, x0: f32, dx: f32| {
            let flight = seg(position, from, to);
            prop(
                name,
                shapes,
                LayerPaint::Muted,
                Move {
                    x: x0 + dx * flight,
                    y: 318. - 440. * flight * (1. - flight) + 42. * flight,
                    rotation: 300. * flight,
                    opacity: if flight > 0. && flight < 1. {
                        1. - seg(flight, 0.7, 1.)
                    } else {
                        0.
                    },
                    ..Move::REST
                },
            )
        };
    out.extend(fly("bit:1", &BIT_SQUARE, 0.08, 0.34, 200., -140.));
    out.extend(fly("bit:2", &BIT_STICK, 0.20, 0.44, 340., 160.));
    // The tool for the verb follows the right hand from inside the box.
    let grip = rigged.hand(Limb::Right);
    out.extend(prop(
        tool.name(),
        tool_shapes(tool),
        LayerPaint::Text,
        Move {
            x: grip[0],
            y: grip[1],
            rotation: tr,
            sx: tool_scale,
            sy: tool_scale,
            opacity: if position > 0.45 && position < 0.985 {
                1.
            } else {
                0.
            },
        },
    ));
    // The hand is drawn under the box, so that it vanishes inside it, and
    // over the tool.
    out.extend(rigged.disc("hand:r", Limb::Right));
    let rattle = Move {
        rotation: 2.2 * wave(position, 6., 0.) * dig,
        ..Move::REST
    };
    out.extend(put(
        "box",
        &TOOLBOX,
        LayerPaint::Muted,
        [270., 412.],
        rattle,
        None,
    ));
    out.extend(put(
        "box:cut",
        &TOOLBOX_CUT,
        LayerPaint::Ground,
        [270., 412.],
        rattle,
        None,
    ));
    out.extend(prop(
        "star",
        STAR_SHAPE,
        LayerPaint::Orange,
        Move {
            x: 566.,
            y: -44.,
            rotation: 40. * seg(position, 0.6, 0.88),
            sx: cheer,
            sy: cheer,
            opacity: if cheer > 0.02 { 1. } else { 0. },
        },
    ));
    out
}
