//! The small functions every scene is made of: where a loop is, an eased
//! keyframe track, a bump, a wave, and a 2D move. All pure, all in `f32`,
//! angles in degrees.

use std::f32::consts::{PI, TAU};

/// `v` held to 0 to 1.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn c01(v: f32) -> f32 {
    v.clamp(0., 1.)
}

/// `a` to `b` as `t` goes 0 to 1.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How far `p` is from `a` to `b`, held to 0 to 1.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn seg(p: f32, a: f32, b: f32) -> f32 {
    c01((p - a) / (b - a))
}

/// Smoothstep.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn ss(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

/// 0, up to 1 and back to 0 over `a` to `b`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn bump(p: f32, a: f32, b: f32) -> f32 {
    (PI * seg(p, a, b)).sin()
}

/// `n` sine waves over the loop, `ph` of a wave late.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn wave(p: f32, n: f32, ph: f32) -> f32 {
    (TAU * (n * p + ph)).sin()
}

/// One sine wave over the loop.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn wave1(p: f32) -> f32 {
    wave(p, 1., 0.)
}

pub(super) fn sin_d(deg: f32) -> f32 {
    deg.to_radians().sin()
}

pub(super) fn cos_d(deg: f32) -> f32 {
    deg.to_radians().cos()
}

/// How a track eases into a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) enum Ease {
    /// Smoothstep.
    S,
    /// Linear.
    L,
    /// In: slow, then quick.
    I,
    /// Out: quick, then slow.
    O,
    /// Overshoots, then settles.
    B,
}

impl Ease {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn at(self, t: f32) -> f32 {
        match self {
            Self::S => ss(t),
            Self::L => t,
            Self::I => t * t,
            Self::O => 1. - (1. - t) * (1. - t),
            Self::B => {
                let c = 1.701_58;
                let u = t - 1.;
                1. + (c + 1.) * u * u * u + c * u * u
            }
        }
    }
}

/// A key of a track: at the loop position `.0` the value is `.1`, eased into
/// from the key before with `.2`.
pub(super) type Key = (f32, f32, Ease);

/// A key eased with smoothstep.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) const fn k(at: f32, value: f32) -> Key {
    (at, value, Ease::S)
}

/// A key eased linearly.
pub(super) const fn kl(at: f32, value: f32) -> Key {
    (at, value, Ease::L)
}

/// A key eased in.
pub(super) const fn ki(at: f32, value: f32) -> Key {
    (at, value, Ease::I)
}

/// A key eased out.
pub(super) const fn ko(at: f32, value: f32) -> Key {
    (at, value, Ease::O)
}

/// A key that overshoots.
pub(super) const fn kb(at: f32, value: f32) -> Key {
    (at, value, Ease::B)
}

/// The track's value at `p`: the first key's before it, the last's after it,
/// and between two keys the eased way from one to the other.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn kf(p: f32, keys: &[Key]) -> f32 {
    let (first, last) = (keys[0], keys[keys.len() - 1]);
    if p <= first.0 {
        return first.1;
    }
    for pair in keys.windows(2) {
        let ((t0, v0, _), (t1, v1, ease)) = (pair[0], pair[1]);
        if p <= t1 {
            let u = if t1 > t0 { (p - t0) / (t1 - t0) } else { 1. };
            return v0 + (v1 - v0) * ease.at(u);
        }
    }
    last.1
}

/// A 2D move: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    /// Moves nothing.
    pub const IDENTITY: Self = Self {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        e: 0.,
        f: 0.,
    };

    /// Moves by `(x, y)`.
    #[must_use]
    pub const fn translate(x: f32, y: f32) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    /// Turns by `deg` degrees about the origin (clockwise on a screen whose
    /// y runs down).
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn rotate(deg: f32) -> Self {
        let (s, c) = (sin_d(deg), cos_d(deg));
        Self {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.,
            f: 0.,
        }
    }

    /// Scales by `(sx, sy)` about the origin.
    #[must_use]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            d: sy,
            ..Self::IDENTITY
        }
    }

    /// `self` after `first`: the move that does `first` and then `self`.
    #[must_use]
    pub fn after(self, first: Self) -> Self {
        Self {
            a: self.a * first.a + self.c * first.b,
            b: self.b * first.a + self.d * first.b,
            c: self.a * first.c + self.c * first.d,
            d: self.b * first.c + self.d * first.d,
            e: self.a * first.e + self.c * first.f + self.e,
            f: self.b * first.e + self.d * first.f + self.f,
        }
    }

    /// Where the move takes `p`.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn apply(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.c * p[1] + self.e,
            self.b * p[0] + self.d * p[1] + self.f,
        ]
    }

    /// Turns by `deg` about `pivot`.
    #[must_use]
    pub fn rotate_about(deg: f32, pivot: [f32; 2]) -> Self {
        Self::translate(pivot[0], pivot[1])
            .after(Self::rotate(deg))
            .after(Self::translate(-pivot[0], -pivot[1]))
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_track_holds_its_ends_and_eases_between_keys() {
        let keys = [k(0.2, 10.), kl(0.4, 20.), ki(0.6, 40.)];
        assert!(close(kf(0., &keys), 10.), "before the first key");
        assert!(close(kf(1., &keys), 40.), "after the last");
        assert!(close(kf(0.3, &keys), 15.), "linear half way");
        // In: a quarter of the way in is a sixteenth of the way up.
        assert!(close(kf(0.5, &keys), 20. + 20. * 0.25), "in, half way");
        assert!(close(kf(0.4, &keys), 20.));
    }

    #[test]
    fn a_bump_rises_to_one_and_back() {
        assert!(close(bump(0.5, 0.4, 0.6), 1.));
        assert!(close(bump(0.4, 0.4, 0.6), 0.));
        assert!(close(bump(0.2, 0.4, 0.6), 0.));
        assert!(close(bump(0.9, 0.4, 0.6), 0.));
    }

    #[test]
    fn the_overshooting_ease_goes_past_one_and_settles() {
        let peak = (1..100)
            .map(|n| Ease::B.at(n as f32 / 100.))
            .fold(0., f32::max);
        assert!(peak > 1.05, "{peak}");
        assert!(close(Ease::B.at(1.), 1.));
        assert!(close(Ease::B.at(0.), 0.));
    }

    #[test]
    fn a_turn_about_a_pivot_leaves_the_pivot_where_it_is() {
        let pivot = [270., 360.];
        let m = Affine::rotate_about(30., pivot);
        let at = m.apply(pivot);
        assert!(close(at[0], 270.) && close(at[1], 360.), "{at:?}");
        // A point 100 to the right turns 30 degrees clockwise (y down).
        let at = m.apply([370., 360.]);
        assert!(close(at[0], 270. + 100. * cos_d(30.)), "{at:?}");
        assert!(close(at[1], 360. + 100. * sin_d(30.)), "{at:?}");
    }

    #[test]
    fn a_move_after_another_does_the_other_first() {
        let m = Affine::translate(10., 0.).after(Affine::scale(2., 2.));
        assert_eq!(m.apply([1., 1.]), [12., 2.]);
    }
}
