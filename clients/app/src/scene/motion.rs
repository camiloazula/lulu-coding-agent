//! The small functions every scene is made of: where a loop is, an eased
//! keyframe track, a bump, a wave, and a 2D move. All pure, all in `f32`,
//! angles in degrees.

use std::f32::consts::{PI, TAU};

/// `value` held to 0 to 1.
pub(super) fn c01(value: f32) -> f32 {
    value.clamp(0., 1.)
}

/// `from` to `to` as `amount` goes 0 to 1.
pub(super) fn lerp(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

/// How far `position` is from `from` to `to`, held to 0 to 1.
pub(super) fn seg(position: f32, from: f32, to: f32) -> f32 {
    c01((position - from) / (to - from))
}

/// Smoothstep.
pub(super) fn ss(amount: f32) -> f32 {
    amount * amount * (3. - 2. * amount)
}

/// 0, up to 1 and back to 0 over `from` to `to`.
pub(super) fn bump(position: f32, from: f32, to: f32) -> f32 {
    (PI * seg(position, from, to)).sin()
}

/// `n` sine waves over the loop, `ph` of a wave late.
pub(super) fn wave(position: f32, n: f32, ph: f32) -> f32 {
    (TAU * (n * position + ph)).sin()
}

/// One sine wave over the loop.
pub(super) fn wave1(position: f32) -> f32 {
    wave(position, 1., 0.)
}

pub(super) fn sin_d(deg: f32) -> f32 {
    deg.to_radians().sin()
}

pub(super) fn cos_d(deg: f32) -> f32 {
    deg.to_radians().cos()
}

/// How a track eases into a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ease {
    /// Smoothstep.
    Smooth,
    /// Linear.
    Linear,
    /// In: slow, then quick.
    In,
    /// Out: quick, then slow.
    Out,
    /// Overshoots, then settles: Penner's "back".
    Overshoot,
}

impl Ease {
    pub(super) fn at(self, amount: f32) -> f32 {
        match self {
            Self::Smooth => ss(amount),
            Self::Linear => amount,
            Self::In => amount * amount,
            Self::Out => 1. - (1. - amount) * (1. - amount),
            Self::Overshoot => {
                let overshoot = 1.701_58;
                let to_end = amount - 1.;
                1. + (overshoot + 1.) * to_end * to_end * to_end + overshoot * to_end * to_end
            }
        }
    }
}

/// A key of a track: at the loop position `.0` the value is `.1`, eased into
/// from the key before with `.2`.
pub(super) type Key = (f32, f32, Ease);

/// A key eased with smoothstep.
pub(super) const fn key(at: f32, value: f32) -> Key {
    (at, value, Ease::Smooth)
}

/// A key eased linearly.
pub(super) const fn key_linear(at: f32, value: f32) -> Key {
    (at, value, Ease::Linear)
}

/// A key eased in.
pub(super) const fn key_in(at: f32, value: f32) -> Key {
    (at, value, Ease::In)
}

/// A key eased out.
pub(super) const fn key_out(at: f32, value: f32) -> Key {
    (at, value, Ease::Out)
}

/// A key that overshoots.
pub(super) const fn key_overshoot(at: f32, value: f32) -> Key {
    (at, value, Ease::Overshoot)
}

/// The track's value at `position`: the first key's before it, the last's
/// after it, and between two keys the eased way from one to the other.
pub(super) fn kf(position: f32, keys: &[Key]) -> f32 {
    let (first, last) = (keys[0], keys[keys.len() - 1]);
    if position <= first.0 {
        return first.1;
    }
    for pair in keys.windows(2) {
        let ((t0, v0, _), (t1, v1, ease)) = (pair[0], pair[1]);
        if position <= t1 {
            let amount = if t1 > t0 {
                (position - t0) / (t1 - t0)
            } else {
                1.
            };
            return v0 + (v1 - v0) * ease.at(amount);
        }
    }
    last.1
}

/// A 2D move: `x' = x_from_x x + x_from_y y + x_offset`,
/// `y' = y_from_x x + y_from_y y + y_offset`. The fields are in the order of
/// CSS's `matrix(a, b, c, d, e, f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub x_from_x: f32,
    pub y_from_x: f32,
    pub x_from_y: f32,
    pub y_from_y: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

impl Affine {
    /// Moves nothing.
    pub const IDENTITY: Self = Self {
        x_from_x: 1.,
        y_from_x: 0.,
        x_from_y: 0.,
        y_from_y: 1.,
        x_offset: 0.,
        y_offset: 0.,
    };

    /// Moves by `(x, y)`.
    #[must_use]
    pub const fn translate(x: f32, y: f32) -> Self {
        Self {
            x_offset: x,
            y_offset: y,
            ..Self::IDENTITY
        }
    }

    /// Turns by `deg` degrees about the origin (clockwise on a screen whose
    /// y runs down).
    #[must_use]
    pub fn rotate(deg: f32) -> Self {
        let (sin, cos) = (sin_d(deg), cos_d(deg));
        Self {
            x_from_x: cos,
            y_from_x: sin,
            x_from_y: -sin,
            y_from_y: cos,
            x_offset: 0.,
            y_offset: 0.,
        }
    }

    /// Scales by `(sx, sy)` about the origin.
    #[must_use]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            x_from_x: sx,
            y_from_y: sy,
            ..Self::IDENTITY
        }
    }

    /// `self` after `first`: the move that does `first` and then `self`.
    #[must_use]
    pub fn after(self, first: Self) -> Self {
        Self {
            x_from_x: self.x_from_x * first.x_from_x + self.x_from_y * first.y_from_x,
            y_from_x: self.y_from_x * first.x_from_x + self.y_from_y * first.y_from_x,
            x_from_y: self.x_from_x * first.x_from_y + self.x_from_y * first.y_from_y,
            y_from_y: self.y_from_x * first.x_from_y + self.y_from_y * first.y_from_y,
            x_offset: self.x_from_x * first.x_offset
                + self.x_from_y * first.y_offset
                + self.x_offset,
            y_offset: self.y_from_x * first.x_offset
                + self.y_from_y * first.y_offset
                + self.y_offset,
        }
    }

    /// Where the move takes `point`.
    #[must_use]
    pub fn apply(self, point: [f32; 2]) -> [f32; 2] {
        [
            self.x_from_x * point[0] + self.x_from_y * point[1] + self.x_offset,
            self.y_from_x * point[0] + self.y_from_y * point[1] + self.y_offset,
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
    use super::*;

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 1e-3
    }

    #[test]
    fn a_track_holds_its_ends_and_eases_between_keys() {
        let keys = [key(0.2, 10.), key_linear(0.4, 20.), key_in(0.6, 40.)];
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
            .map(|n| Ease::Overshoot.at(n as f32 / 100.))
            .fold(0., f32::max);
        assert!(peak > 1.05, "{peak}");
        assert!(close(Ease::Overshoot.at(1.), 1.));
        assert!(close(Ease::Overshoot.at(0.), 0.));
    }

    #[test]
    fn a_turn_about_a_pivot_leaves_the_pivot_where_it_is() {
        let pivot = [270., 360.];
        let turn = Affine::rotate_about(30., pivot);
        let at = turn.apply(pivot);
        assert!(close(at[0], 270.) && close(at[1], 360.), "{at:?}");
        // A point 100 to the right turns 30 degrees clockwise (y down).
        let at = turn.apply([370., 360.]);
        assert!(close(at[0], 270. + 100. * cos_d(30.)), "{at:?}");
        assert!(close(at[1], 360. + 100. * sin_d(30.)), "{at:?}");
    }

    #[test]
    fn a_move_after_another_does_the_other_first() {
        let moved = Affine::translate(10., 0.).after(Affine::scale(2., 2.));
        assert_eq!(moved.apply([1., 1.]), [12., 2.]);
    }
}
