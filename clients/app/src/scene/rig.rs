//! The critter and the layers it is posed in: nine of them, six limbs behind,
//! the soma, the open eyes and the closed ones, drawn from the mark's own
//! shapes. Squash and stretch is the soma's alone: it and the eyes scale
//! about the bottom centre, and each limb is moved so that its root stays
//! where the soma's edge went. A limb's root hides behind the soma, so a limb
//! may slide along its own axis as well as turn: its end lands exactly on a
//! target, and a small orange disc, the hand, is drawn over what it holds.

use super::motion::{cos_d, sin_d, Affine};
use super::shape::{Seg, Shape};

/// One colour a layer is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The brand's orange: the critter, its hands and what it throws.
    Orange,
    /// The ground the line is on: the eyes, and what is cut out of a prop.
    Ground,
    /// The theme's text: the prop the scene is about.
    Text,
    /// The theme's muted: the furniture the prop is on.
    Muted,
}

/// One drawing of one colour, placed. Its shapes are in the stage's units and
/// `at` takes them to where they are now.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// What it is, for a test and a reader: `soma`, `limb:ul`, `hand:r`,
    /// `tool:Search`.
    pub name: &'static str,
    pub shapes: &'static [Shape],
    pub paint: Paint,
    pub at: Affine,
    /// How opaque, over 0.
    pub opacity: f32,
}

/// What a layer is moved by, about its pivot: scaled, turned and moved, in
/// that order, then faded.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) struct Move {
    pub x: f32,
    pub y: f32,
    /// Degrees, clockwise.
    pub r: f32,
    pub sx: f32,
    pub sy: f32,
    pub o: f32,
}

impl Move {
    pub(super) const REST: Self = Self {
        x: 0.,
        y: 0.,
        r: 0.,
        sx: 1.,
        sy: 1.,
        o: 1.,
    };
}

/// The move and turn of the whole critter, about its bottom centre: every
/// layer of it follows.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) struct Whole {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

/// Where the critter turns and squashes from.
pub(super) const BASE: [f32; 2] = [270., 360.];

impl Whole {
    fn at(self) -> Affine {
        Affine::translate(self.x, self.y).after(Affine::rotate_about(self.r, BASE))
    }

    /// Where `p`, a point of the critter at rest, is now.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn to_world(self, p: [f32; 2]) -> [f32; 2] {
        self.at().apply(p)
    }

    /// Where a point of the world is on the critter at rest.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn to_local(self, p: [f32; 2]) -> [f32; 2] {
        let (x, y) = (p[0] - self.x - BASE[0], p[1] - self.y - BASE[1]);
        [
            BASE[0] + x * cos_d(-self.r) - y * sin_d(-self.r),
            BASE[1] + x * sin_d(-self.r) + y * cos_d(-self.r),
        ]
    }
}

/// `shapes` as a layer: scaled, turned and moved about `pivot` by `by`, after
/// the critter's own move when it is one of its layers. `None` when it has
/// faded out.
#[must_use]
pub(super) fn put(
    name: &'static str,
    shapes: &'static [Shape],
    paint: Paint,
    pivot: [f32; 2],
    by: Move,
    whole: Option<Whole>,
) -> Option<Layer> {
    if by.o <= 0.004 {
        return None;
    }
    let own = Affine::translate(by.x + pivot[0], by.y + pivot[1])
        .after(Affine::rotate(by.r))
        .after(Affine::scale(by.sx, by.sy))
        .after(Affine::translate(-pivot[0], -pivot[1]));
    Some(Layer {
        name,
        shapes,
        paint,
        at: whole.map_or(own, |whole| whole.at().after(own)),
        opacity: by.o.min(1.),
    })
}

/// The six limbs, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Limb {
    UpperLeft,
    UpperRight,
    Left,
    Right,
    LowerLeft,
    LowerRight,
}

impl Limb {
    pub(super) const ALL: [Self; 6] = [
        Self::UpperLeft,
        Self::UpperRight,
        Self::Left,
        Self::Right,
        Self::LowerLeft,
        Self::LowerRight,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::UpperLeft => "limb:ul",
            Self::UpperRight => "limb:ur",
            Self::Left => "limb:l",
            Self::Right => "limb:r",
            Self::LowerLeft => "limb:ll",
            Self::LowerRight => "limb:lr",
        }
    }

    /// Where the limb leaves the soma, and where it ends at rest.
    const fn ends(self) -> ([f32; 2], [f32; 2]) {
        match self {
            Self::UpperLeft => ([198., 102.], [150., 33.]),
            Self::UpperRight => ([342., 102.], [390., 33.]),
            Self::Left => ([144., 210.], [33., 210.]),
            Self::Right => ([396., 210.], [507., 210.]),
            Self::LowerLeft => ([198., 318.], [150., 387.]),
            Self::LowerRight => ([342., 318.], [390., 387.]),
        }
    }

    const fn shapes(self) -> &'static [Shape] {
        match self {
            Self::UpperLeft => &[Shape::Stroke(&[Seg::M(198., 102.), Seg::L(150., 33.)], 57.)],
            Self::UpperRight => &[Shape::Stroke(&[Seg::M(342., 102.), Seg::L(390., 33.)], 57.)],
            Self::Left => &[Shape::Stroke(&[Seg::M(144., 210.), Seg::L(33., 210.)], 57.)],
            Self::Right => &[Shape::Stroke(
                &[Seg::M(396., 210.), Seg::L(507., 210.)],
                57.,
            )],
            Self::LowerLeft => &[Shape::Stroke(
                &[Seg::M(198., 318.), Seg::L(150., 387.)],
                57.,
            )],
            Self::LowerRight => &[Shape::Stroke(
                &[Seg::M(342., 318.), Seg::L(390., 387.)],
                57.,
            )],
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::UpperLeft => 0,
            Self::UpperRight => 1,
            Self::Left => 2,
            Self::Right => 3,
            Self::LowerLeft => 4,
            Self::LowerRight => 5,
        }
    }
}

/// What one limb does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Reach {
    /// At rest.
    Rest,
    /// Turned by this many degrees from rest.
    Turn(f32),
    /// Reaching so that its end is at this point of the stage.
    To([f32; 2]),
}

/// What the critter does: a move of the whole, a stretch of the soma, where
/// the eyes look, whether they are shut, and what each limb does.
#[derive(Debug, Clone, Copy)]
pub(super) struct Body {
    pub whole: Whole,
    /// The soma's stretch up; it squashes in x by 0.6 of what it stretches
    /// unless `sx` says otherwise.
    pub sy: f32,
    pub sx: Option<f32>,
    pub look: [f32; 2],
    pub shut: bool,
    pub limbs: [Reach; 6],
}

impl Body {
    pub(super) const REST: Self = Self {
        whole: Whole {
            x: 0.,
            y: 0.,
            r: 0.,
        },
        sy: 1.,
        sx: None,
        look: [0., 0.],
        shut: false,
        limbs: [Reach::Rest; 6],
    };

    /// `self` with `limb` doing `reach`.
    #[must_use]
    pub(super) const fn with(mut self, limb: Limb, reach: Reach) -> Self {
        self.limbs[limb.index()] = reach;
        self
    }
}

/// The soma: a rounded square.
const SOMA: &[Shape] = &[Shape::Rect {
    x: 120.,
    y: 60.,
    w: 300.,
    h: 300.,
    r: 114.,
}];

/// The two open eyes, pills, in the soma.
const EYES: &[Shape] = &[
    Shape::Rect {
        x: 184.8,
        y: 123.,
        w: 50.4,
        h: 114.,
        r: 25.2,
    },
    Shape::Rect {
        x: 304.8,
        y: 123.,
        w: 50.4,
        h: 114.,
        r: 25.2,
    },
];

/// The two shut eyes: flat pills on the middle of the open ones.
const LIDS: &[Shape] = &[
    Shape::Rect {
        x: 184.8,
        y: 161.,
        w: 50.4,
        h: 38.,
        r: 19.,
    },
    Shape::Rect {
        x: 304.8,
        y: 161.,
        w: 50.4,
        h: 38.,
        r: 19.,
    },
];

/// A hand: a disc where a limb ends.
const HAND: &[Shape] = &[Shape::Disc {
    cx: 0.,
    cy: 0.,
    r: 28.5,
}];

/// The critter posed: its layers, in the order they are drawn, and where
/// each limb's end is.
#[derive(Debug, Clone)]
pub(super) struct Rigged {
    pub layers: Vec<Layer>,
    pub hands: [[f32; 2]; 6],
}

impl Rigged {
    /// Where `limb` ends.
    #[must_use]
    pub(super) const fn hand(&self, limb: Limb) -> [f32; 2] {
        self.hands[limb.index()]
    }

    /// The hand disc over the end of `limb`.
    #[must_use]
    pub(super) fn disc(&self, name: &'static str, limb: Limb) -> Option<Layer> {
        let at = self.hand(limb);
        put(
            name,
            HAND,
            Paint::Orange,
            [0., 0.],
            Move {
                x: at[0],
                y: at[1],
                ..Move::REST
            },
            None,
        )
    }
}

/// The critter posed as `body` says.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn rig(body: &Body) -> Rigged {
    let sy = body.sy;
    let sx = body.sx.unwrap_or(1. + (1. - sy) * 0.6);
    let whole = body.whole;
    let mut layers = Vec::with_capacity(9);
    let mut hands = [[0.; 2]; 6];
    let mut limbs = Vec::with_capacity(6);
    for limb in Limb::ALL {
        let (a, e) = limb.ends();
        let len = (e[0] - a[0]).hypot(e[1] - a[1]);
        let ang = (e[1] - a[1]).atan2(e[0] - a[0]).to_degrees();
        // Where the limb leaves the soma now that the soma is squashed.
        let shoulder = [
            a[0] + (sx - 1.) * (a[0] - BASE[0]),
            a[1] + (sy - 1.) * (a[1] - BASE[1]),
        ];
        let (dir, ext) = match body.limbs[limb.index()] {
            Reach::Rest => (ang, 0.),
            Reach::Turn(deg) => (ang + deg, 0.),
            Reach::To(target) => {
                let t = whole.to_local(target);
                let (dx, dy) = (t[0] - shoulder[0], t[1] - shoulder[1]);
                (dy.atan2(dx).to_degrees(), dx.hypot(dy) - len)
            }
        };
        let root = [
            shoulder[0] + cos_d(dir) * ext,
            shoulder[1] + sin_d(dir) * ext,
        ];
        limbs.extend(put(
            limb.name(),
            limb.shapes(),
            Paint::Orange,
            a,
            Move {
                x: root[0] - a[0],
                y: root[1] - a[1],
                r: dir - ang,
                ..Move::REST
            },
            Some(whole),
        ));
        hands[limb.index()] =
            whole.to_world([root[0] + cos_d(dir) * len, root[1] + sin_d(dir) * len]);
    }
    layers.extend(limbs);
    let squash = Move {
        sx,
        sy,
        ..Move::REST
    };
    let look = Move {
        x: body.look[0],
        y: body.look[1],
        sx,
        sy,
        ..Move::REST
    };
    layers.extend(put("soma", SOMA, Paint::Orange, BASE, squash, Some(whole)));
    layers.extend(put(
        "eyes",
        EYES,
        Paint::Ground,
        BASE,
        Move {
            o: if body.shut { 0. } else { 1. },
            ..look
        },
        Some(whole),
    ));
    layers.extend(put(
        "lids",
        LIDS,
        Paint::Ground,
        BASE,
        Move {
            o: if body.shut { 1. } else { 0. },
            ..look
        },
        Some(whole),
    ));
    Rigged { layers, hands }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    fn layer<'a>(rigged: &'a Rigged, name: &str) -> Option<&'a Layer> {
        rigged.layers.iter().find(|layer| layer.name == name)
    }

    #[test]
    fn the_critter_at_rest_is_nine_layers_with_the_open_eyes() {
        let rigged = rig(&Body::REST);
        let names: Vec<_> = rigged.layers.iter().map(|layer| layer.name).collect();
        assert_eq!(
            names,
            ["limb:ul", "limb:ur", "limb:l", "limb:r", "limb:ll", "limb:lr", "soma", "eyes"],
            "eight drawn: the shut eyes are faded out"
        );
        for layer in &rigged.layers {
            assert!(layer.at.apply([100., 100.]).iter().all(|v| v.is_finite()));
        }
        // At rest every hand is where its limb ends.
        for limb in Limb::ALL {
            assert!(close(rigged.hand(limb), limb.ends().1), "{limb:?}");
        }
    }

    #[test]
    fn shutting_the_eyes_swaps_the_layer() {
        let rigged = rig(&Body {
            shut: true,
            ..Body::REST
        });
        assert!(layer(&rigged, "eyes").is_none());
        assert!(layer(&rigged, "lids").is_some());
    }

    #[test]
    fn a_limb_sent_to_a_point_ends_on_it_whatever_the_critter_does() {
        let target = [150., 324.];
        for body in [
            Body::REST,
            Body {
                sy: 0.9,
                ..Body::REST
            },
            Body {
                whole: Whole {
                    x: 6.,
                    y: -14.,
                    r: 4.,
                },
                sy: 1.05,
                ..Body::REST
            },
        ] {
            let rigged = rig(&body.with(Limb::Left, Reach::To(target)));
            assert!(
                close(rigged.hand(Limb::Left), target),
                "{:?}",
                rigged.hand(Limb::Left)
            );
            // The limb's drawing ends there too: its tip, moved by its layer.
            let tip = layer(&rigged, "limb:l")
                .unwrap()
                .at
                .apply(Limb::Left.ends().1);
            assert!(close(tip, target), "{tip:?}");
        }
    }

    #[test]
    fn a_turned_limb_keeps_its_root_and_swings_its_end() {
        let rigged = rig(&Body::REST.with(Limb::Right, Reach::Turn(90.)));
        // The right limb leaves at (396, 210) and is 111 long: turned 90
        // degrees clockwise it points down.
        assert!(
            close(rigged.hand(Limb::Right), [396., 321.]),
            "{:?}",
            rigged.hand(Limb::Right)
        );
        let root = layer(&rigged, "limb:r").unwrap().at.apply([396., 210.]);
        assert!(close(root, [396., 210.]), "{root:?}");
    }

    #[test]
    fn squashing_the_soma_scales_it_about_its_base() {
        let rigged = rig(&Body {
            sy: 0.9,
            ..Body::REST
        });
        let soma = layer(&rigged, "soma").unwrap();
        let base = soma.at.apply(BASE);
        assert!(close(base, BASE), "the base stays: {base:?}");
        let top = soma.at.apply([270., 60.]);
        assert!((top[1] - (360. - 300. * 0.9)).abs() < 0.01, "{top:?}");
        // Wider by 0.6 of what it lost in height.
        let side = soma.at.apply([420., 360.]);
        assert!((side[0] - (270. + 150. * 1.06)).abs() < 0.01, "{side:?}");
    }

    #[test]
    fn a_layer_that_has_faded_out_is_not_drawn() {
        assert!(put(
            "x",
            SOMA,
            Paint::Orange,
            [0., 0.],
            Move {
                o: 0.004,
                ..Move::REST
            },
            None
        )
        .is_none());
        assert!(put(
            "x",
            SOMA,
            Paint::Orange,
            [0., 0.],
            Move {
                o: 0.5,
                ..Move::REST
            },
            None
        )
        .is_some());
    }
}
