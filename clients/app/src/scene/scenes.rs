//! The eight scenes, one for each phase of a turn: what each layer is made of
//! and where it is at a position (0 to 1) in the scene's loop. A scene lists
//! its layers in the order they are drawn, back to front: the critter, then
//! the props, with the hands where a hand holds one.

use super::motion::{
    bump, c01, cos_d, key, key_linear, key_overshoot, kf, lerp, seg, sin_d, ss, wave, wave1,
};
use super::rig::{put, rig, Body, LayerPaint, Limb, Move, Reach, RigLayer, Rigged, Whole};
use super::shape::{Seg, Shape};
use super::Scene;

mod calling;
mod compacting;
mod running;

use self::calling::calling;
use self::compacting::compacting;
use self::running::running;

const fn rect(x: f32, y: f32, width: f32, height: f32, corner_radius: f32) -> Shape {
    Shape::Rect {
        x,
        y,
        width,
        height,
        corner_radius,
    }
}

const fn disc(cx: f32, cy: f32, radius: f32) -> Shape {
    Shape::Disc { cx, cy, radius }
}

/// A four-point star, the sparks and the cheer.
const STAR: &[Seg] = &[
    Seg::Start(0., -30.),
    Seg::Curve(5., -5., 30., 0.),
    Seg::Curve(5., 5., 0., 30.),
    Seg::Curve(-5., 5., -30., 0.),
    Seg::Curve(-5., -5., 0., -30.),
];
const STAR_SHAPE: &[Shape] = &[Shape::Blob(STAR)];

const fn whole(x: f32, y: f32, rotation: f32) -> Whole {
    Whole { x, y, rotation }
}

/// The layers of `scene` at `position`.
pub(super) fn draw(scene: Scene, position: f32) -> Vec<RigLayer> {
    match scene {
        Scene::Reading => reading(position),
        Scene::Thinking => thinking(position),
        Scene::Writing => writing(position),
        Scene::Calling(tool) => calling(position, tool),
        Scene::Running => running(position),
        Scene::Compacting => compacting(position),
        Scene::Hook => hook(position),
        Scene::Working => working(position),
    }
}

/// A prop with no pivot, moved by `by`.
fn prop(
    name: &'static str,
    shapes: &'static [Shape],
    paint: LayerPaint,
    by: Move,
) -> Option<RigLayer> {
    put(name, shapes, paint, [0., 0.], by, None)
}

fn start(body: &Body) -> (Rigged, Vec<RigLayer>) {
    let rigged = rig(body);
    let layers = rigged.layers.clone();
    (rigged, layers)
}

// --- Reading -------------------------------------------------------------

const PAGE_LEFT: [[f32; 2]; 4] = [[128., 262.], [270., 288.], [270., 404.], [128., 378.]];
const PAGE_RIGHT: [[f32; 2]; 4] = [[412., 262.], [270., 288.], [270., 404.], [412., 378.]];
static BOOK_LEFT: [Shape; 1] = [Shape::Grown(&PAGE_LEFT, 12.)];
static BOOK_RIGHT: [Shape; 1] = [Shape::Grown(&PAGE_RIGHT, 12.)];
/// Three ruled lines on each page, in the ground's colour.
static RULES: [Shape; 6] = [
    Shape::Poly(&[[152., 298.], [246., 315.], [246., 329.], [152., 312.]]),
    Shape::Poly(&[[388., 298.], [294., 315.], [294., 329.], [388., 312.]]),
    Shape::Poly(&[[152., 328.], [246., 345.], [246., 359.], [152., 342.]]),
    Shape::Poly(&[[388., 328.], [294., 345.], [294., 359.], [388., 342.]]),
    Shape::Poly(&[[152., 358.], [246., 375.], [246., 389.], [152., 372.]]),
    Shape::Poly(&[[388., 358.], [294., 375.], [294., 389.], [388., 372.]]),
];

fn reading(position: f32) -> Vec<RigLayer> {
    let lx = kf(
        position,
        &[
            key(0., -24.),
            key(0.02, -24.),
            key_linear(0.22, 24.),
            key(0.27, -24.),
            key(0.29, -24.),
            key_linear(0.49, 24.),
            key(0.54, -24.),
            key(0.56, -24.),
            key_linear(0.76, 24.),
            key(0.82, 24.),
            key(0.96, -24.),
            key(1., -24.),
        ],
    );
    let ly = kf(
        position,
        &[
            key(0., 20.),
            key(0.22, 20.),
            key(0.27, 25.),
            key(0.49, 25.),
            key(0.54, 30.),
            key(0.76, 30.),
            key(0.96, 20.),
            key(1., 20.),
        ],
    );
    let flip = bump(position, 0.78, 0.96);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., 0., lx / 24. * 1.2),
            sy: 1. + 0.012 * wave1(position),
            look: [lx, ly],
            shut: position > 0.865 && position < 0.905,
            ..Body::REST
        }
        .with(Limb::Left, Reach::To([150., 324.]))
        .with(
            Limb::Right,
            Reach::To([390. - 46. * flip, 324. - 44. * flip]),
        )
        .with(
            Limb::UpperLeft,
            Reach::Turn(2. * wave(position, 2., 0.) + 7. * flip),
        )
        .with(
            Limb::UpperRight,
            Reach::Turn(-2. * wave(position, 2., 0.) - 7. * flip),
        ),
    );
    out.extend(prop("page:l", &BOOK_LEFT, LayerPaint::Text, Move::REST));
    out.extend(prop("page:r", &BOOK_RIGHT, LayerPaint::Text, Move::REST));
    out.extend(prop("rules", &RULES, LayerPaint::Ground, Move::REST));
    // The page that turns: the right one stands up about the spine, then the
    // left one lays down and fades.
    let up_r = ss(seg(position, 0.78, 0.87));
    let up_l = ss(seg(position, 0.87, 0.96));
    out.extend(put(
        "flip:r",
        &BOOK_RIGHT,
        LayerPaint::Muted,
        [270., 404.],
        Move {
            sx: (1. - up_r).max(0.02),
            sy: 1. + 0.1 * up_r,
            opacity: if (0.78..0.87).contains(&position) {
                1.
            } else {
                0.
            },
            ..Move::REST
        },
        None,
    ));
    out.extend(put(
        "flip:l",
        &BOOK_LEFT,
        LayerPaint::Muted,
        [270., 404.],
        Move {
            sx: up_l.max(0.02),
            sy: 1.1 - 0.1 * up_l,
            opacity: if (0.87..0.96).contains(&position) {
                1. - seg(position, 0.92, 0.96)
            } else {
                0.
            },
            ..Move::REST
        },
        None,
    ));
    out.extend(rigged.disc("hand:l", Limb::Left));
    out.extend(rigged.disc("hand:r", Limb::Right));
    out
}

// --- Thinking ------------------------------------------------------------

static DOT_SMALL: [Shape; 1] = [disc(0., 0., 12.)];
static DOT_BIG: [Shape; 1] = [disc(0., 0., 17.)];
static BULB: [Shape; 2] = [disc(0., -8., 36.), rect(-16., 20., 32., 26., 7.)];
static RAYS: [Shape; 1] = [Shape::Stroke(
    &[
        Seg::Start(0., -58.),
        Seg::Line(0., -76.),
        Seg::Start(-46., -38.),
        Seg::Line(-60., -50.),
        Seg::Start(46., -38.),
        Seg::Line(60., -50.),
    ],
    13.,
)];

fn thinking(position: f32) -> Vec<RigLayer> {
    let pop = |begin: f32| {
        kf(
            position,
            &[
                key(0., 0.),
                key(begin, 0.),
                key_overshoot(begin + 0.08, 1.),
                key(0.9, 1.),
                key(0.97, 0.),
                key(1., 0.),
            ],
        )
    };
    let hop = bump(position, 0.5, 0.62);
    let dip = bump(position, 0.44, 0.5);
    let rub = c01(1. - seg(position, 0.44, 0.52) + seg(position, 0.94, 1.));
    let sway = wave(position, 5., 0.) * rub;
    let (_, mut out) = start(
        &Body {
            whole: whole(0., -14. * hop + 6. * dip, 1.6 * wave1(position)),
            sy: 1. + 0.05 * hop - 0.04 * dip,
            look: [16. + 4. * seg(position, 0.5, 0.56), -24.],
            shut: position > 0.34 && position < 0.38,
            ..Body::REST
        }
        .with(
            Limb::Left,
            Reach::To([
                lerp(70., 116. + 6. * sway, rub),
                lerp(110., 94. - 12. * sway, rub),
            ]),
        )
        .with(Limb::Right, Reach::Turn(62.))
        .with(Limb::UpperLeft, Reach::Turn(6. * hop))
        .with(Limb::UpperRight, Reach::Turn(-6. * hop)),
    );
    let (s1, s2, s3) = (pop(0.06), pop(0.22), pop(0.42));
    let shown = |scale: f32| if scale > 0.02 { 1. } else { 0. };
    let grow = |x: f32, y: f32, scale: f32, opacity: f32| Move {
        x,
        y,
        sx: scale,
        sy: scale,
        opacity,
        ..Move::REST
    };
    out.extend(prop(
        "dot:1",
        &DOT_SMALL,
        LayerPaint::Muted,
        grow(444., 78., s1, shown(s1)),
    ));
    out.extend(prop(
        "dot:2",
        &DOT_BIG,
        LayerPaint::Muted,
        grow(478., 52., s2, shown(s2)),
    ));
    out.extend(prop(
        "bulb",
        &BULB,
        LayerPaint::Text,
        grow(540., 10., s3, shown(s3)),
    ));
    let twinkle = kf(
        position,
        &[
            key(0., 0.),
            key(0.52, 0.),
            key(0.57, 1.),
            key(0.66, 0.5),
            key(0.74, 1.),
            key(0.9, 1.),
            key(0.95, 0.),
            key(1., 0.),
        ],
    );
    out.extend(prop(
        "rays",
        &RAYS,
        LayerPaint::Orange,
        grow(540., 10., s3, twinkle),
    ));
    out
}

// --- Writing -------------------------------------------------------------

static PAD: [Shape; 1] = [rect(138., 268., 264., 140., 16.)];
static INK: [[Shape; 1]; 3] = [
    [rect(166., 292., 160., 14., 7.)],
    [rect(166., 324., 160., 14., 7.)],
    [rect(166., 356., 160., 14., 7.)],
];
static PENCIL: [Shape; 1] = [Shape::Blob(&[
    Seg::Start(0., 0.),
    Seg::Line(18., -42.),
    Seg::Line(18., -190.),
    Seg::Curve(18., -200., 8., -200.),
    Seg::Line(-8., -200.),
    Seg::Curve(-18., -200., -18., -190.),
    Seg::Line(-18., -42.),
])];
const INK_NAMES: [&str; 3] = ["ink:1", "ink:2", "ink:3"];

fn writing(position: f32) -> Vec<RigLayer> {
    let lines = [(0.02, 0.24), (0.30, 0.52), (0.58, 0.80)];
    let tx = kf(
        position,
        &[
            key(0., 170.),
            key(0.02, 170.),
            key_linear(0.24, 322.),
            key(0.30, 170.),
            key_linear(0.52, 322.),
            key(0.58, 170.),
            key_linear(0.80, 322.),
            key(0.88, 346.),
            key(0.95, 346.),
            key(1., 170.),
        ],
    );
    let mut ty = kf(
        position,
        &[
            key(0., 299.),
            key(0.24, 299.),
            key(0.30, 331.),
            key(0.52, 331.),
            key(0.58, 363.),
            key(0.80, 363.),
            key(0.88, 318.),
            key(0.95, 318.),
            key(1., 299.),
        ],
    );
    ty -= 16. * (bump(position, 0.24, 0.30) + bump(position, 0.52, 0.58));
    let wiggle = if lines
        .iter()
        .any(|&(from, to)| position > from && position < to)
    {
        wave(position, 14., 0.)
    } else {
        0.
    };
    let done = bump(position, 0.84, 0.98);
    let th = 40. + 6. * wiggle + 14. * done;
    let tip = [tx, ty + 5. * wiggle];
    let grip = [tip[0] + 80. * sin_d(th), tip[1] - 80. * cos_d(th)];
    let lean = (tx - 246.) / 76.;
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -10. * done, 1.5 * lean * (1. - done)),
            sy: 1. + 0.04 * done,
            look: [20. * lean * (1. - done), 24. * (1. - done)],
            shut: position > 0.9 && position < 0.94,
            ..Body::REST
        }
        .with(Limb::Left, Reach::To([152., 330.]))
        .with(Limb::Right, Reach::To(grip))
        .with(Limb::UpperLeft, Reach::Turn(2. * wiggle + 6. * done))
        .with(Limb::UpperRight, Reach::Turn(-2. * wiggle - 6. * done)),
    );
    out.extend(prop("pad", &PAD, LayerPaint::Muted, Move::REST));
    for (n, &(from, to)) in lines.iter().enumerate() {
        let drawn = seg(position, from, to);
        out.extend(put(
            INK_NAMES[n],
            &INK[n],
            LayerPaint::Ground,
            [166., 299. + 32. * n as f32],
            Move {
                sx: drawn,
                opacity: if drawn > 0. {
                    1. - seg(position, 0.9, 0.98)
                } else {
                    0.
                },
                ..Move::REST
            },
            None,
        ));
    }
    out.extend(rigged.disc("hand:l", Limb::Left));
    out.extend(prop(
        "pencil",
        &PENCIL,
        LayerPaint::Text,
        Move {
            x: tip[0],
            y: tip[1],
            rotation: th,
            ..Move::REST
        },
    ));
    out.extend(rigged.disc("hand:r", Limb::Right));
    out
}

// --- Hook ----------------------------------------------------------------

static ROD: [Shape; 1] = [Shape::Stroke(
    &[Seg::Start(0., 34.), Seg::Line(0., -230.)],
    20.,
)];
static LINE: [Shape; 1] = [rect(-4.5, 0., 9., 292., 0.)];
static BOBBER: [Shape; 3] = [
    disc(0., 306., 24.),
    Shape::Stroke(&[Seg::Start(0., 330.), Seg::Line(0., 352.)], 10.),
    Shape::Arc {
        cx: -15.,
        cy: 352.,
        radius: 15.,
        from: 0.,
        sweep: 180.,
        stroke_width: 10.,
    },
];

fn hook(position: f32) -> Vec<RigLayer> {
    let nib = bump(position, 0.60, 0.66) + 0.7 * bump(position, 0.68, 0.74);
    let perk = bump(position, 0.6, 0.86);
    let th = 28. + 1.2 * wave1(position) + 5. * nib;
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -8. * bump(position, 0.62, 0.76), 1.5 + nib),
            sy: 0.985 + 0.012 * wave1(position) + 0.03 * bump(position, 0.62, 0.8),
            look: [26., lerp(14., 22., c01(nib))],
            shut: (position > 0.16 && position < 0.21) || (position > 0.9 && position < 0.96),
            ..Body::REST
        }
        .with(Limb::Right, Reach::To([445., 165. + 2. * wave1(position)]))
        .with(Limb::Left, Reach::Turn(-52.))
        .with(Limb::UpperLeft, Reach::Turn(8. * perk))
        .with(Limb::UpperRight, Reach::Turn(-8. * perk)),
    );
    let grip = rigged.hand(Limb::Right);
    let tip = [grip[0] + 230. * sin_d(th), grip[1] - 230. * cos_d(th)];
    out.extend(prop(
        "rod",
        &ROD,
        LayerPaint::Text,
        Move {
            x: grip[0],
            y: grip[1],
            rotation: th,
            ..Move::REST
        },
    ));
    // The line and the bobber are moved to the rod's tip and swing a little
    // about it.
    let sway = Move {
        x: tip[0],
        y: tip[1],
        rotation: 2.5 * wave(position, 1., 0.2),
        ..Move::REST
    };
    out.extend(prop("line", &LINE, LayerPaint::Muted, sway));
    out.extend(prop("bobber", &BOBBER, LayerPaint::Text, sway));
    out.extend(rigged.disc("hand:r", Limb::Right));
    out
}

// --- Working -------------------------------------------------------------

fn working(position: f32) -> Vec<RigLayer> {
    let swing = wave1(position);
    let bounce = swing.abs();
    let follow = 6. * wave(position, 2., -0.12);
    start(
        &Body {
            whole: whole(0., -14. * bounce, 0.),
            sy: 0.96 + 0.08 * bounce,
            look: [5. * swing, 0.],
            shut: position > 0.9 && position < 0.95,
            ..Body::REST
        }
        .with(Limb::Left, Reach::Turn(34. * swing))
        .with(Limb::Right, Reach::Turn(34. * swing))
        .with(Limb::LowerLeft, Reach::Turn(16. * swing.max(0.)))
        .with(Limb::LowerRight, Reach::Turn(-16. * (-swing).max(0.)))
        .with(Limb::UpperLeft, Reach::Turn(-follow))
        .with(Limb::UpperRight, Reach::Turn(follow)),
    )
    .1
}
