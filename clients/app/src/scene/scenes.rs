//! The eight scenes, one for each phase of a turn: what each layer is made of
//! and where it is at a position (0 to 1) in the scene's loop. A scene lists
//! its layers in the order they are drawn, back to front: the critter, then
//! the props, with the hands where a hand holds one.

use std::f32::consts::TAU;

use super::motion::{
    bump, c01, cos_d, k, kb, kf, ki, kl, ko, lerp, seg, sin_d, ss, wave, wave1, Ease,
};
use super::rig::{put, rig, Body, LayerPaint, Limb, Move, Reach, RigLayer, Rigged, Whole};
use super::shape::{Seg, Shape};
use super::{Prop, Scene};

const UL: Limb = Limb::UpperLeft;
const UR: Limb = Limb::UpperRight;
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const L: Limb = Limb::Left;
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const R: Limb = Limb::Right;
const LL: Limb = Limb::LowerLeft;
const LR: Limb = Limb::LowerRight;

#[expect(
    clippy::many_single_char_names,
    reason = "a box's x, y, w, h and radius"
)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const fn rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape::Rect { x, y, w, h, r }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const fn disc(cx: f32, cy: f32, r: f32) -> Shape {
    Shape::Disc { cx, cy, r }
}

/// A four-point star, the sparks and the cheer.
const STAR: &[Seg] = &[
    Seg::M(0., -30.),
    Seg::Q(5., -5., 30., 0.),
    Seg::Q(5., 5., 0., 30.),
    Seg::Q(-5., 5., -30., 0.),
    Seg::Q(-5., -5., 0., -30.),
];
const STAR_SHAPE: &[Shape] = &[Shape::Blob(STAR)];

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const fn whole(x: f32, y: f32, r: f32) -> Whole {
    Whole { x, y, r }
}

/// The layers of `scene` at `p`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn draw(scene: Scene, p: f32) -> Vec<RigLayer> {
    match scene {
        Scene::Reading => reading(p),
        Scene::Thinking => thinking(p),
        Scene::Writing => writing(p),
        Scene::Calling(tool) => calling(p, tool),
        Scene::Running => running(p),
        Scene::Compacting => compacting(p),
        Scene::Hook => hook(p),
        Scene::Working => working(p),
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

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn reading(p: f32) -> Vec<RigLayer> {
    let lx = kf(
        p,
        &[
            k(0., -24.),
            k(0.02, -24.),
            kl(0.22, 24.),
            k(0.27, -24.),
            k(0.29, -24.),
            kl(0.49, 24.),
            k(0.54, -24.),
            k(0.56, -24.),
            kl(0.76, 24.),
            k(0.82, 24.),
            k(0.96, -24.),
            k(1., -24.),
        ],
    );
    let ly = kf(
        p,
        &[
            k(0., 20.),
            k(0.22, 20.),
            k(0.27, 25.),
            k(0.49, 25.),
            k(0.54, 30.),
            k(0.76, 30.),
            k(0.96, 20.),
            k(1., 20.),
        ],
    );
    let f = bump(p, 0.78, 0.96);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., 0., lx / 24. * 1.2),
            sy: 1. + 0.012 * wave1(p),
            look: [lx, ly],
            shut: p > 0.865 && p < 0.905,
            ..Body::REST
        }
        .with(L, Reach::To([150., 324.]))
        .with(R, Reach::To([390. - 46. * f, 324. - 44. * f]))
        .with(UL, Reach::Turn(2. * wave(p, 2., 0.) + 7. * f))
        .with(UR, Reach::Turn(-2. * wave(p, 2., 0.) - 7. * f)),
    );
    out.extend(prop("page:l", &BOOK_LEFT, LayerPaint::Text, Move::REST));
    out.extend(prop("page:r", &BOOK_RIGHT, LayerPaint::Text, Move::REST));
    out.extend(prop("rules", &RULES, LayerPaint::Ground, Move::REST));
    // The page that turns: the right one stands up about the spine, then the
    // left one lays down and fades.
    let up_r = ss(seg(p, 0.78, 0.87));
    let up_l = ss(seg(p, 0.87, 0.96));
    out.extend(put(
        "flip:r",
        &BOOK_RIGHT,
        LayerPaint::Muted,
        [270., 404.],
        Move {
            sx: (1. - up_r).max(0.02),
            sy: 1. + 0.1 * up_r,
            o: if (0.78..0.87).contains(&p) { 1. } else { 0. },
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
            o: if (0.87..0.96).contains(&p) {
                1. - seg(p, 0.92, 0.96)
            } else {
                0.
            },
            ..Move::REST
        },
        None,
    ));
    out.extend(rigged.disc("hand:l", L));
    out.extend(rigged.disc("hand:r", R));
    out
}

// --- Thinking ------------------------------------------------------------

static DOT_SMALL: [Shape; 1] = [disc(0., 0., 12.)];
static DOT_BIG: [Shape; 1] = [disc(0., 0., 17.)];
static BULB: [Shape; 2] = [disc(0., -8., 36.), rect(-16., 20., 32., 26., 7.)];
static RAYS: [Shape; 1] = [Shape::Stroke(
    &[
        Seg::M(0., -58.),
        Seg::L(0., -76.),
        Seg::M(-46., -38.),
        Seg::L(-60., -50.),
        Seg::M(46., -38.),
        Seg::L(60., -50.),
    ],
    13.,
)];

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn thinking(p: f32) -> Vec<RigLayer> {
    let pop = |a: f32| {
        kf(
            p,
            &[
                k(0., 0.),
                k(a, 0.),
                kb(a + 0.08, 1.),
                k(0.9, 1.),
                k(0.97, 0.),
                k(1., 0.),
            ],
        )
    };
    let hop = bump(p, 0.5, 0.62);
    let dip = bump(p, 0.44, 0.5);
    let rub = c01(1. - seg(p, 0.44, 0.52) + seg(p, 0.94, 1.));
    let sway = wave(p, 5., 0.) * rub;
    let (_, mut out) = start(
        &Body {
            whole: whole(0., -14. * hop + 6. * dip, 1.6 * wave1(p)),
            sy: 1. + 0.05 * hop - 0.04 * dip,
            look: [16. + 4. * seg(p, 0.5, 0.56), -24.],
            shut: p > 0.34 && p < 0.38,
            ..Body::REST
        }
        .with(
            L,
            Reach::To([
                lerp(70., 116. + 6. * sway, rub),
                lerp(110., 94. - 12. * sway, rub),
            ]),
        )
        .with(R, Reach::Turn(62.))
        .with(UL, Reach::Turn(6. * hop))
        .with(UR, Reach::Turn(-6. * hop)),
    );
    let (s1, s2, s3) = (pop(0.06), pop(0.22), pop(0.42));
    let shown = |s: f32| if s > 0.02 { 1. } else { 0. };
    let grow = |x: f32, y: f32, s: f32, o: f32| Move {
        x,
        y,
        sx: s,
        sy: s,
        o,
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
        p,
        &[
            k(0., 0.),
            k(0.52, 0.),
            k(0.57, 1.),
            k(0.66, 0.5),
            k(0.74, 1.),
            k(0.9, 1.),
            k(0.95, 0.),
            k(1., 0.),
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
    Seg::M(0., 0.),
    Seg::L(18., -42.),
    Seg::L(18., -190.),
    Seg::Q(18., -200., 8., -200.),
    Seg::L(-8., -200.),
    Seg::Q(-18., -200., -18., -190.),
    Seg::L(-18., -42.),
])];
const INK_NAMES: [&str; 3] = ["ink:1", "ink:2", "ink:3"];

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn writing(p: f32) -> Vec<RigLayer> {
    let lines = [(0.02, 0.24), (0.30, 0.52), (0.58, 0.80)];
    let tx = kf(
        p,
        &[
            k(0., 170.),
            k(0.02, 170.),
            kl(0.24, 322.),
            k(0.30, 170.),
            kl(0.52, 322.),
            k(0.58, 170.),
            kl(0.80, 322.),
            k(0.88, 346.),
            k(0.95, 346.),
            k(1., 170.),
        ],
    );
    let mut ty = kf(
        p,
        &[
            k(0., 299.),
            k(0.24, 299.),
            k(0.30, 331.),
            k(0.52, 331.),
            k(0.58, 363.),
            k(0.80, 363.),
            k(0.88, 318.),
            k(0.95, 318.),
            k(1., 299.),
        ],
    );
    ty -= 16. * (bump(p, 0.24, 0.30) + bump(p, 0.52, 0.58));
    let w = if lines.iter().any(|&(a, b)| p > a && p < b) {
        wave(p, 14., 0.)
    } else {
        0.
    };
    let done = bump(p, 0.84, 0.98);
    let th = 40. + 6. * w + 14. * done;
    let tip = [tx, ty + 5. * w];
    let grip = [tip[0] + 80. * sin_d(th), tip[1] - 80. * cos_d(th)];
    let lean = (tx - 246.) / 76.;
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -10. * done, 1.5 * lean * (1. - done)),
            sy: 1. + 0.04 * done,
            look: [20. * lean * (1. - done), 24. * (1. - done)],
            shut: p > 0.9 && p < 0.94,
            ..Body::REST
        }
        .with(L, Reach::To([152., 330.]))
        .with(R, Reach::To(grip))
        .with(UL, Reach::Turn(2. * w + 6. * done))
        .with(UR, Reach::Turn(-2. * w - 6. * done)),
    );
    out.extend(prop("pad", &PAD, LayerPaint::Muted, Move::REST));
    for (n, &(a, b)) in lines.iter().enumerate() {
        let u = seg(p, a, b);
        out.extend(put(
            INK_NAMES[n],
            &INK[n],
            LayerPaint::Ground,
            [166., 299. + 32. * n as f32],
            Move {
                sx: u,
                o: if u > 0. { 1. - seg(p, 0.9, 0.98) } else { 0. },
                ..Move::REST
            },
            None,
        ));
    }
    out.extend(rigged.disc("hand:l", L));
    out.extend(prop(
        "pencil",
        &PENCIL,
        LayerPaint::Text,
        Move {
            x: tip[0],
            y: tip[1],
            r: th,
            ..Move::REST
        },
    ));
    out.extend(rigged.disc("hand:r", R));
    out
}

// --- Calling -------------------------------------------------------------

static BIT_SQUARE: [Shape; 1] = [rect(-14., -14., 28., 28., 8.)];
static BIT_STICK: [Shape; 1] = [rect(-8., -20., 16., 40., 7.)];
static TOOLBOX: [Shape; 2] = [
    rect(146., 316., 248., 96., 16.),
    Shape::Stroke(
        &[
            Seg::M(218., 318.),
            Seg::L(218., 288.),
            Seg::Q(218., 272., 234., 272.),
            Seg::L(306., 272.),
            Seg::Q(322., 272., 322., 288.),
            Seg::L(322., 318.),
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
        w: 24.,
    },
    rect(-15., -74., 30., 112., 13.),
];
/// A pencil.
static EDIT: [Shape; 1] = [Shape::Blob(&[
    Seg::M(0., -166.),
    Seg::L(19., -118.),
    Seg::L(19., 28.),
    Seg::Q(19., 38., 9., 38.),
    Seg::L(-9., 38.),
    Seg::Q(-19., 38., -19., 28.),
    Seg::L(-19., -118.),
])];
/// A page of text.
static READ: [Shape; 4] = [
    Shape::Frame {
        x: -46.,
        y: -160.,
        w: 92.,
        h: 128.,
        r: 10.,
        sw: 20.,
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
        r: 34.,
        from: -49.66,
        sweep: 279.32,
        w: 28.,
    },
];
/// A globe: a ring, a meridian and the equator.
static FETCH: [Shape; 3] = [
    Shape::Ring {
        cx: 0.,
        cy: -92.,
        rx: 52.,
        ry: 52.,
        w: 20.,
    },
    Shape::Ring {
        cx: 0.,
        cy: -92.,
        rx: 21.,
        ry: 52.,
        w: 14.,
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

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn calling(p: f32, tool: Prop) -> Vec<RigLayer> {
    let lean = kf(
        p,
        &[
            k(0., 1.),
            k(0.40, 1.),
            k(0.47, 1.35),
            ko(0.58, 0.),
            k(0.90, 0.),
            k(1., 1.),
        ],
    );
    let up = c01(kf(
        p,
        &[k(0., 0.), k(0.47, 0.), k(0.60, 1.), k(0.90, 1.), k(1., 0.)],
    ));
    let dig = if p < 0.44 { bump(p, 0., 0.44) } else { 0. };
    let hx = kf(
        p,
        &[
            k(0., 300.),
            k(0.47, 300.),
            kb(0.60, 478.),
            k(0.90, 478.),
            k(1., 300.),
        ],
    ) + 24. * wave(p, 4., 0.) * dig;
    let hy = kf(
        p,
        &[
            k(0., 374.),
            k(0.47, 374.),
            kb(0.60, 116.),
            k(0.90, 116.),
            k(1., 374.),
        ],
    );
    let out_of_box = bump(p, 0.5, 0.66);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(
                5. * wave(p, 4., 0.) * dig,
                20. * lean - 12. * out_of_box,
                3. * lean,
            ),
            sy: 1. - 0.07 * lean + 0.07 * out_of_box,
            look: [lerp(8. * wave(p, 2., 0.), 26., up), lerp(34., -22., up)],
            shut: p > 0.2 && p < 0.24,
            ..Body::REST
        }
        .with(R, Reach::To([hx, hy]))
        .with(L, Reach::Turn(lerp(-100., 48., up)))
        .with(UL, Reach::Turn(lerp(-9., 7., up)))
        .with(UR, Reach::Turn(lerp(9., -7., up))),
    );
    let fly = |name: &'static str, shapes: &'static [Shape], a: f32, b: f32, x0: f32, dx: f32| {
        let u = seg(p, a, b);
        prop(
            name,
            shapes,
            LayerPaint::Muted,
            Move {
                x: x0 + dx * u,
                y: 318. - 440. * u * (1. - u) + 42. * u,
                r: 300. * u,
                o: if u > 0. && u < 1. {
                    1. - seg(u, 0.7, 1.)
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
    let tool_scale = kf(
        p,
        &[
            k(0., 0.5),
            k(0.47, 0.5),
            kb(0.58, 1.),
            k(0.90, 1.),
            k(1., 0.5),
        ],
    );
    let tr = kf(
        p,
        &[
            k(0., -25.),
            k(0.47, -25.),
            kb(0.62, 14.),
            k(0.90, 10.),
            k(1., -25.),
        ],
    ) + 3. * wave(p, 3., 0.) * up;
    let grip = rigged.hand(R);
    out.extend(prop(
        tool.name(),
        tool_shapes(tool),
        LayerPaint::Text,
        Move {
            x: grip[0],
            y: grip[1],
            r: tr,
            sx: tool_scale,
            sy: tool_scale,
            o: if p > 0.45 && p < 0.985 { 1. } else { 0. },
        },
    ));
    // The hand is drawn under the box, so that it vanishes inside it, and
    // over the tool.
    out.extend(rigged.disc("hand:r", R));
    let rattle = Move {
        r: 2.2 * wave(p, 6., 0.) * dig,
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
    let cheer = kf(
        p,
        &[
            k(0., 0.),
            k(0.60, 0.),
            kb(0.68, 1.),
            k(0.82, 1.),
            k(0.88, 0.),
            k(1., 0.),
        ],
    );
    out.extend(prop(
        "star",
        STAR_SHAPE,
        LayerPaint::Orange,
        Move {
            x: 566.,
            y: -44.,
            r: 40. * seg(p, 0.6, 0.88),
            sx: cheer,
            sy: cheer,
            o: if cheer > 0.02 { 1. } else { 0. },
        },
    ));
    out
}

// --- Running -------------------------------------------------------------

static PEG: [Shape; 1] = [rect(518., 306., 60., 60., 10.)];
static BLOCK: [Shape; 1] = [rect(492., 350., 112., 62., 14.)];
static HAMMER: [Shape; 2] = [
    rect(-13., -112., 26., 150., 12.),
    rect(-50., -148., 100., 56., 14.),
];
const SPARK_NAMES: [&str; 3] = ["spark:1", "spark:2", "spark:3"];

#[expect(
    clippy::many_single_char_names,
    reason = "the design's own names: p, n, u, v, d for the loop, the hit, the stage of it"
)]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn running(p: f32) -> Vec<RigLayer> {
    // Two hits a loop.
    let n = usize::from(p >= 0.5);
    let u = (p * 2.) % 1.;
    let push = 12. * Ease::O.at(seg(u, 0.74, 0.8));
    let sink = if n == 0 {
        if u < 0.74 {
            kf(u, &[k(0., 24.), k(0.1, 24.), kb(0.3, 0.), k(1., 0.)])
        } else {
            push
        }
    } else {
        12. + push
    };
    let th = kf(
        u,
        &[
            k(0., 90.),
            k(0.1, 86.),
            k(0.5, -24.),
            k(0.6, -20.),
            ki(0.74, 90.),
            ko(0.8, 84.),
            k(0.88, 90.),
            k(1., 90.),
        ],
    );
    let gx = kf(
        u,
        &[
            k(0., 428.),
            k(0.1, 430.),
            k(0.5, 488.),
            k(0.6, 486.),
            ki(0.74, 428.),
            k(1., 428.),
        ],
    );
    let gyb = kf(
        u,
        &[
            k(0., 256.),
            k(0.1, 250.),
            k(0.5, 100.),
            k(0.6, 106.),
            ki(0.74, 256.),
            k(1., 256.),
        ],
    );
    let gy = gyb + sink * c01((gyb - 106.) / 150.);
    let raise = kf(
        u,
        &[
            k(0., 0.),
            k(0.1, 0.),
            k(0.5, 1.),
            k(0.6, 1.),
            ki(0.74, 0.),
            k(1., 0.),
        ],
    );
    let hit = bump(u, 0.74, 0.92);
    let v = seg(u, 0.74, 1.);
    let jig = if u > 0.74 {
        9. * (TAU * 2.5 * v).sin() * (1. - v)
    } else {
        0.
    };
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -6. * raise + 6. * hit, -6. * raise + 5. * hit),
            sy: 1. + 0.05 * raise - 0.07 * hit,
            look: [lerp(22., 14., raise), lerp(16., -10., raise)],
            shut: u > 0.74 && u < 0.84,
            ..Body::REST
        }
        .with(R, Reach::To([gx, gy]))
        .with(L, Reach::Turn(lerp(-38., 28., raise)))
        .with(UL, Reach::Turn(-jig + 4. * raise))
        .with(UR, Reach::Turn(jig - 4. * raise))
        .with(LL, Reach::Turn(6. * hit))
        .with(LR, Reach::Turn(-6. * hit)),
    );
    out.extend(prop(
        "peg",
        &PEG,
        LayerPaint::Text,
        Move {
            y: sink,
            ..Move::REST
        },
    ));
    out.extend(prop("block", &BLOCK, LayerPaint::Muted, Move::REST));
    out.extend(prop(
        "hammer",
        &HAMMER,
        LayerPaint::Text,
        Move {
            x: gx,
            y: gy,
            r: th,
            ..Move::REST
        },
    ));
    out.extend(rigged.disc("hand:r", R));
    let dirs = if n == 0 {
        [195., 240., 300.]
    } else {
        [185., 225., 285.]
    };
    let sv = seg(u, 0.74, 0.98);
    let d = 30. + 52. * Ease::O.at(sv);
    let sc = 0.6 - 0.4 * sv;
    for (i, dir) in dirs.into_iter().enumerate() {
        out.extend(prop(
            SPARK_NAMES[i],
            STAR_SHAPE,
            LayerPaint::Orange,
            Move {
                x: 548. + cos_d(dir) * d,
                y: 300. + sink + sin_d(dir) * d,
                r: 90. * sv,
                sx: sc,
                sy: sc,
                o: if sv > 0. && sv < 1. { 1. - sv * sv } else { 0. },
            },
        ));
    }
    out
}

// --- Compacting ----------------------------------------------------------

static CARTON: [Shape; 1] = [rect(150., 290., 240., 122., 14.)];
static TAPE: [Shape; 2] = [
    rect(259., 290., 22., 122., 0.),
    rect(150., 322., 240., 8., 0.),
];
static PUFF_LEFT: [Shape; 3] = [disc(0., 0., 18.), disc(-22., 6., 13.), disc(-8., -14., 12.)];
static PUFF_RIGHT: [Shape; 3] = [disc(0., 0., 18.), disc(22., 6., 13.), disc(8., -14., 12.)];

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn compacting(p: f32) -> Vec<RigLayer> {
    let drop = kf(p, &[k(0., -520.), ki(0.14, 0.), k(1., 0.)]);
    let land = if p < 0.3 { bump(p, 0.14, 0.26) } else { 0. };
    let press = kf(
        p,
        &[
            k(0., 0.),
            k(0.42, 0.),
            ki(0.52, 1.),
            ko(0.56, 0.94),
            k(0.60, 1.),
            k(1., 1.),
        ],
    );
    let bsy = (1. - 0.70 * press) * (1. - 0.12 * land);
    let bsx = 1. + 0.12 * press + 0.06 * land;
    let slide = seg(p, 0.82, 0.98);
    let top = 412. - 122. * bsy + drop;
    let down = kf(
        p,
        &[
            k(0., 0.),
            k(0.42, 0.),
            ki(0.52, 1.),
            k(0.70, 1.),
            k(0.80, 0.),
            k(1., 0.),
        ],
    );
    let wind = bump(p, 0.32, 0.44);
    let hy = top - 6.;
    let ax = kf(
        p,
        &[
            k(0., 60.),
            k(0.04, 70.),
            k(0.18, 70.),
            k(0.26, 60.),
            k(0.34, 190.),
            k(0.72, 190.),
            k(0.80, 60.),
            k(1., 60.),
        ],
    );
    let ay = kf(
        p,
        &[
            k(0., 250.),
            k(0.04, 130.),
            k(0.18, 130.),
            k(0.26, 250.),
            k(0.34, hy),
            k(0.72, hy),
            k(0.80, 250.),
            k(1., 250.),
        ],
    );
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., 24. * down - 10. * wind + 5. * land, 0.),
            sy: 1. - 0.13 * down + 0.06 * wind,
            look: [
                -22. * bump(p, 0.82, 1.),
                if p < 0.14 {
                    lerp(-30., 26., seg(p, 0., 0.14))
                } else {
                    27.
                },
            ],
            shut: p > 0.46 && p < 0.66,
            ..Body::REST
        }
        .with(L, Reach::To([ax, ay]))
        .with(R, Reach::To([540. - ax, ay]))
        .with(LL, Reach::Turn(20. * down))
        .with(LR, Reach::Turn(-20. * down))
        .with(UL, Reach::Turn(-10. * down + 6. * wind))
        .with(UR, Reach::Turn(10. * down - 6. * wind)),
    );
    let carton = Move {
        x: -230. * Ease::I.at(slide),
        y: drop,
        sx: bsx,
        sy: bsy,
        o: 1. - slide,
        ..Move::REST
    };
    out.extend(put(
        "carton",
        &CARTON,
        LayerPaint::Text,
        [270., 412.],
        carton,
        None,
    ));
    out.extend(put(
        "carton:tape",
        &TAPE,
        LayerPaint::Ground,
        [270., 412.],
        carton,
        None,
    ));
    out.extend(rigged.disc("hand:l", L));
    out.extend(rigged.disc("hand:r", R));
    let v = seg(p, 0.50, 0.74);
    let ps = 0.5 + 0.7 * v;
    let po = if v > 0. && v < 1. { 1. - v } else { 0. };
    let puff = |x: f32| Move {
        x,
        y: 394. - 10. * v,
        sx: ps,
        sy: ps,
        o: po,
        ..Move::REST
    };
    out.extend(prop(
        "puff:l",
        &PUFF_LEFT,
        LayerPaint::Muted,
        puff(138. - 70. * Ease::O.at(v)),
    ));
    out.extend(prop(
        "puff:r",
        &PUFF_RIGHT,
        LayerPaint::Muted,
        puff(402. + 70. * Ease::O.at(v)),
    ));
    out
}

// --- Hook ----------------------------------------------------------------

static ROD: [Shape; 1] = [Shape::Stroke(&[Seg::M(0., 34.), Seg::L(0., -230.)], 20.)];
static LINE: [Shape; 1] = [rect(-4.5, 0., 9., 292., 0.)];
static BOBBER: [Shape; 3] = [
    disc(0., 306., 24.),
    Shape::Stroke(&[Seg::M(0., 330.), Seg::L(0., 352.)], 10.),
    Shape::Arc {
        cx: -15.,
        cy: 352.,
        r: 15.,
        from: 0.,
        sweep: 180.,
        w: 10.,
    },
];

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn hook(p: f32) -> Vec<RigLayer> {
    let nib = bump(p, 0.60, 0.66) + 0.7 * bump(p, 0.68, 0.74);
    let perk = bump(p, 0.6, 0.86);
    let th = 28. + 1.2 * wave1(p) + 5. * nib;
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -8. * bump(p, 0.62, 0.76), 1.5 + nib),
            sy: 0.985 + 0.012 * wave1(p) + 0.03 * bump(p, 0.62, 0.8),
            look: [26., lerp(14., 22., c01(nib))],
            shut: (p > 0.16 && p < 0.21) || (p > 0.9 && p < 0.96),
            ..Body::REST
        }
        .with(R, Reach::To([445., 165. + 2. * wave1(p)]))
        .with(L, Reach::Turn(-52.))
        .with(UL, Reach::Turn(8. * perk))
        .with(UR, Reach::Turn(-8. * perk)),
    );
    let grip = rigged.hand(R);
    let tip = [grip[0] + 230. * sin_d(th), grip[1] - 230. * cos_d(th)];
    out.extend(prop(
        "rod",
        &ROD,
        LayerPaint::Text,
        Move {
            x: grip[0],
            y: grip[1],
            r: th,
            ..Move::REST
        },
    ));
    // The line and the bobber are moved to the rod's tip and swing a little
    // about it.
    let sway = Move {
        x: tip[0],
        y: tip[1],
        r: 2.5 * wave(p, 1., 0.2),
        ..Move::REST
    };
    out.extend(prop("line", &LINE, LayerPaint::Muted, sway));
    out.extend(prop("bobber", &BOBBER, LayerPaint::Text, sway));
    out.extend(rigged.disc("hand:r", R));
    out
}

// --- Working -------------------------------------------------------------

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn working(p: f32) -> Vec<RigLayer> {
    let s = wave1(p);
    let b = s.abs();
    let follow = 6. * wave(p, 2., -0.12);
    start(
        &Body {
            whole: whole(0., -14. * b, 0.),
            sy: 0.96 + 0.08 * b,
            look: [5. * s, 0.],
            shut: p > 0.9 && p < 0.95,
            ..Body::REST
        }
        .with(L, Reach::Turn(34. * s))
        .with(R, Reach::Turn(34. * s))
        .with(LL, Reach::Turn(16. * s.max(0.)))
        .with(LR, Reach::Turn(-16. * (-s).max(0.)))
        .with(UL, Reach::Turn(-follow))
        .with(UR, Reach::Turn(follow)),
    )
    .1
}
