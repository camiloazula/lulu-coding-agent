//! The compacting scene (`Scene::Compacting`): the carton, its tape and
//! the puffs, and where each layer is at a position in the scene's loop.

use super::super::motion::{bump, key, key_in, key_out, kf, lerp, seg, Ease};
use super::super::rig::{put, Body, LayerPaint, Limb, Move, Reach, RigLayer};
use super::super::shape::Shape;
use super::{disc, prop, rect, start, whole};

static CARTON: [Shape; 1] = [rect(150., 290., 240., 122., 14.)];
static TAPE: [Shape; 2] = [
    rect(259., 290., 22., 122., 0.),
    rect(150., 322., 240., 8., 0.),
];
static PUFF_LEFT: [Shape; 3] = [disc(0., 0., 18.), disc(-22., 6., 13.), disc(-8., -14., 12.)];
static PUFF_RIGHT: [Shape; 3] = [disc(0., 0., 18.), disc(22., 6., 13.), disc(8., -14., 12.)];

/// Where the compacting scene's keyframed numbers are at `position`: what
/// its layers are built from.
#[derive(Debug, Clone, Copy)]
struct CompactingPose {
    /// How far above its place the carton is as it falls.
    drop: f32,
    /// The bump as the carton lands.
    land: f32,
    /// The carton's scale as it is pressed.
    bsx: f32,
    bsy: f32,
    /// How far the carton has slid away at the end, 0 to 1.
    slide: f32,
    /// How far the critter is down on the carton, 0 to 1.
    down: f32,
    /// The wind-up before the press.
    wind: f32,
    /// Where the left hand reaches; the right is its mirror.
    ax: f32,
    ay: f32,
}

impl CompactingPose {
    fn at(position: f32) -> Self {
        let drop = kf(position, &[key(0., -520.), key_in(0.14, 0.), key(1., 0.)]);
        let land = if position < 0.3 {
            bump(position, 0.14, 0.26)
        } else {
            0.
        };
        let press = kf(
            position,
            &[
                key(0., 0.),
                key(0.42, 0.),
                key_in(0.52, 1.),
                key_out(0.56, 0.94),
                key(0.60, 1.),
                key(1., 1.),
            ],
        );
        let bsy = (1. - 0.70 * press) * (1. - 0.12 * land);
        let bsx = 1. + 0.12 * press + 0.06 * land;
        let slide = seg(position, 0.82, 0.98);
        let top = 412. - 122. * bsy + drop;
        let down = kf(
            position,
            &[
                key(0., 0.),
                key(0.42, 0.),
                key_in(0.52, 1.),
                key(0.70, 1.),
                key(0.80, 0.),
                key(1., 0.),
            ],
        );
        let wind = bump(position, 0.32, 0.44);
        let hy = top - 6.;
        let ax = kf(
            position,
            &[
                key(0., 60.),
                key(0.04, 70.),
                key(0.18, 70.),
                key(0.26, 60.),
                key(0.34, 190.),
                key(0.72, 190.),
                key(0.80, 60.),
                key(1., 60.),
            ],
        );
        let ay = kf(
            position,
            &[
                key(0., 250.),
                key(0.04, 130.),
                key(0.18, 130.),
                key(0.26, 250.),
                key(0.34, hy),
                key(0.72, hy),
                key(0.80, 250.),
                key(1., 250.),
            ],
        );
        Self {
            drop,
            land,
            bsx,
            bsy,
            slide,
            down,
            wind,
            ax,
            ay,
        }
    }
}

/// The compacting scene's layers at `position`, built from its pose.
pub(super) fn compacting(position: f32) -> Vec<RigLayer> {
    let CompactingPose {
        drop,
        land,
        bsx,
        bsy,
        slide,
        down,
        wind,
        ax,
        ay,
    } = CompactingPose::at(position);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., 24. * down - 10. * wind + 5. * land, 0.),
            sy: 1. - 0.13 * down + 0.06 * wind,
            look: [
                -22. * bump(position, 0.82, 1.),
                if position < 0.14 {
                    lerp(-30., 26., seg(position, 0., 0.14))
                } else {
                    27.
                },
            ],
            shut: position > 0.46 && position < 0.66,
            ..Body::REST
        }
        .with(Limb::Left, Reach::To([ax, ay]))
        .with(Limb::Right, Reach::To([540. - ax, ay]))
        .with(Limb::LowerLeft, Reach::Turn(20. * down))
        .with(Limb::LowerRight, Reach::Turn(-20. * down))
        .with(Limb::UpperLeft, Reach::Turn(-10. * down + 6. * wind))
        .with(Limb::UpperRight, Reach::Turn(10. * down - 6. * wind)),
    );
    let carton = Move {
        x: -230. * Ease::In.at(slide),
        y: drop,
        sx: bsx,
        sy: bsy,
        opacity: 1. - slide,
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
    out.extend(rigged.disc("hand:l", Limb::Left));
    out.extend(rigged.disc("hand:r", Limb::Right));
    let spread = seg(position, 0.50, 0.74);
    let ps = 0.5 + 0.7 * spread;
    let po = if spread > 0. && spread < 1. {
        1. - spread
    } else {
        0.
    };
    let puff = |x: f32| Move {
        x,
        y: 394. - 10. * spread,
        sx: ps,
        sy: ps,
        opacity: po,
        ..Move::REST
    };
    out.extend(prop(
        "puff:l",
        &PUFF_LEFT,
        LayerPaint::Muted,
        puff(138. - 70. * Ease::Out.at(spread)),
    ));
    out.extend(prop(
        "puff:r",
        &PUFF_RIGHT,
        LayerPaint::Muted,
        puff(402. + 70. * Ease::Out.at(spread)),
    ));
    out
}
