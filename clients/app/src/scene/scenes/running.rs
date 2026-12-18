//! The running scene (`Scene::Running`): the peg, the block, the hammer
//! and the sparks, and where each layer is at a position in the scene's
//! loop.

use std::f32::consts::TAU;

use super::super::motion::{
    bump, c01, cos_d, key, key_in, key_out, key_overshoot, kf, lerp, seg, sin_d, Ease,
};
use super::super::rig::{Body, LayerPaint, Limb, Move, Reach, RigLayer};
use super::super::shape::Shape;
use super::{prop, rect, start, whole, STAR_SHAPE};

static PEG: [Shape; 1] = [rect(518., 306., 60., 60., 10.)];
static BLOCK: [Shape; 1] = [rect(492., 350., 112., 62., 14.)];
static HAMMER: [Shape; 2] = [
    rect(-13., -112., 26., 150., 12.),
    rect(-50., -148., 100., 56., 14.),
];
const SPARK_NAMES: [&str; 3] = ["spark:1", "spark:2", "spark:3"];

/// Where the running scene's keyframed numbers are at `position`: what its
/// layers are built from.
#[derive(Debug, Clone, Copy)]
struct RunningPose {
    /// Which of the loop's two hits: 0, then 1.
    n: usize,
    /// Where the hit under way is, 0 to 1.
    beat: f32,
    /// How far the peg is down.
    sink: f32,
    /// The hammer's turn, and where the hand holds it.
    th: f32,
    gx: f32,
    gy: f32,
    /// How far the hammer is raised, 0 to 1.
    raise: f32,
    /// The bump of the hit.
    hit: f32,
    /// The arms' shake after the hit.
    jig: f32,
}

impl RunningPose {
    fn at(position: f32) -> Self {
        // Two hits a loop.
        let n = usize::from(position >= 0.5);
        let beat = (position * 2.) % 1.;
        let push = 12. * Ease::Out.at(seg(beat, 0.74, 0.8));
        let sink = if n == 0 {
            if beat < 0.74 {
                kf(
                    beat,
                    &[
                        key(0., 24.),
                        key(0.1, 24.),
                        key_overshoot(0.3, 0.),
                        key(1., 0.),
                    ],
                )
            } else {
                push
            }
        } else {
            12. + push
        };
        let th = kf(
            beat,
            &[
                key(0., 90.),
                key(0.1, 86.),
                key(0.5, -24.),
                key(0.6, -20.),
                key_in(0.74, 90.),
                key_out(0.8, 84.),
                key(0.88, 90.),
                key(1., 90.),
            ],
        );
        let gx = kf(
            beat,
            &[
                key(0., 428.),
                key(0.1, 430.),
                key(0.5, 488.),
                key(0.6, 486.),
                key_in(0.74, 428.),
                key(1., 428.),
            ],
        );
        let gyb = kf(
            beat,
            &[
                key(0., 256.),
                key(0.1, 250.),
                key(0.5, 100.),
                key(0.6, 106.),
                key_in(0.74, 256.),
                key(1., 256.),
            ],
        );
        let gy = gyb + sink * c01((gyb - 106.) / 150.);
        let raise = kf(
            beat,
            &[
                key(0., 0.),
                key(0.1, 0.),
                key(0.5, 1.),
                key(0.6, 1.),
                key_in(0.74, 0.),
                key(1., 0.),
            ],
        );
        let hit = bump(beat, 0.74, 0.92);
        let after_hit = seg(beat, 0.74, 1.);
        let jig = if beat > 0.74 {
            9. * (TAU * 2.5 * after_hit).sin() * (1. - after_hit)
        } else {
            0.
        };
        Self {
            n,
            beat,
            sink,
            th,
            gx,
            gy,
            raise,
            hit,
            jig,
        }
    }
}

/// The running scene's layers at `position`, built from its pose.
pub(super) fn running(position: f32) -> Vec<RigLayer> {
    let RunningPose {
        n,
        beat,
        sink,
        th,
        gx,
        gy,
        raise,
        hit,
        jig,
    } = RunningPose::at(position);
    let (rigged, mut out) = start(
        &Body {
            whole: whole(0., -6. * raise + 6. * hit, -6. * raise + 5. * hit),
            sy: 1. + 0.05 * raise - 0.07 * hit,
            look: [lerp(22., 14., raise), lerp(16., -10., raise)],
            shut: beat > 0.74 && beat < 0.84,
            ..Body::REST
        }
        .with(Limb::Right, Reach::To([gx, gy]))
        .with(Limb::Left, Reach::Turn(lerp(-38., 28., raise)))
        .with(Limb::UpperLeft, Reach::Turn(-jig + 4. * raise))
        .with(Limb::UpperRight, Reach::Turn(jig - 4. * raise))
        .with(Limb::LowerLeft, Reach::Turn(6. * hit))
        .with(Limb::LowerRight, Reach::Turn(-6. * hit)),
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
            rotation: th,
            ..Move::REST
        },
    ));
    out.extend(rigged.disc("hand:r", Limb::Right));
    let dirs = if n == 0 {
        [195., 240., 300.]
    } else {
        [185., 225., 285.]
    };
    let sv = seg(beat, 0.74, 0.98);
    let distance = 30. + 52. * Ease::Out.at(sv);
    let sc = 0.6 - 0.4 * sv;
    for (i, dir) in dirs.into_iter().enumerate() {
        out.extend(prop(
            SPARK_NAMES[i],
            STAR_SHAPE,
            LayerPaint::Orange,
            Move {
                x: 548. + cos_d(dir) * distance,
                y: 300. + sink + sin_d(dir) * distance,
                rotation: 90. * sv,
                sx: sc,
                sy: sc,
                opacity: if sv > 0. && sv < 1. { 1. - sv * sv } else { 0. },
            },
        ));
    }
    out
}
