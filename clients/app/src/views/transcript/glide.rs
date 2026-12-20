//! A mouse wheel's notch spread over the next few frames. A wheel reports
//! whole lines (`ScrollDelta::Lines`), several at once when it spins fast,
//! and a view that moves by all of them in one frame jumps: the transcript
//! and the Trace plane take each notch here instead and move by a part of
//! what is left at each frame, fast at first and slowing to a stop. A
//! trackpad's pixels are already spread by the system and are not glided.

use std::time::{Duration, Instant};

/// How long what is left of a notch takes to shrink to about a third.
const EASE: Duration = Duration::from_millis(40);
/// The shortest step a frame takes, a frame at 120 Hz: the first frame
/// after a notch moves at once, and a frame drawn again soon after for some
/// other reason still moves the list on.
const SHORTEST_FRAME: Duration = Duration::from_micros(8_333);
/// The longest step one frame may take: after a stall the move goes on
/// from where it was rather than jump to its end.
const LONGEST_FRAME: Duration = Duration::from_millis(34);
/// Less than this is left, in pixels: the move ends there.
const SETTLED: f32 = 0.5;

/// What is left to move, across and down, and when the last step was taken.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(in crate::views) struct Glide {
    left: (f32, f32),
    last: Option<Instant>,
}

impl Glide {
    /// A notch of `by` pixels, across and down: added to what is left, or in
    /// place of it on an axis it turns back on, so a wheel turned back moves
    /// back at once.
    pub(in crate::views) fn add(&mut self, by: (f32, f32)) {
        self.left = (onto(self.left.0, by.0), onto(self.left.1, by.1));
    }

    /// Whether a move is under way.
    pub(in crate::views) fn is_moving(&self) -> bool {
        self.left != (0., 0.)
    }

    /// The part to move by at a frame drawn `now`: all that is left once
    /// it is less than a pixel, the move then over.
    pub(in crate::views) fn step(&mut self, now: Instant) -> (f32, f32) {
        if !self.is_moving() {
            return (0., 0.);
        }
        let since = self
            .last
            .map_or(SHORTEST_FRAME, |last| now.saturating_duration_since(last))
            .clamp(SHORTEST_FRAME, LONGEST_FRAME);
        let part = 1. - (-since.as_secs_f32() / EASE.as_secs_f32()).exp();
        let step = (self.left.0 * part, self.left.1 * part);
        let rest = (self.left.0 - step.0, self.left.1 - step.1);
        if rest.0.abs() < SETTLED && rest.1.abs() < SETTLED {
            let all = self.left;
            self.stop();
            return all;
        }
        self.left = rest;
        self.last = Some(now);
        step
    }

    /// [`Self::step`] in whole pixels, for a view held to them (the Trace
    /// plane): what a step is rounded by is kept for the next, so the move
    /// adds up to the notch.
    pub(in crate::views) fn step_whole(&mut self, now: Instant) -> (f32, f32) {
        let step = self.step(now);
        // At least a pixel while one is due, so the tail of the move ends.
        let at_least_one = |step: f32, left: f32| {
            if step.round() == 0. && (step + left).abs() >= 0.5 {
                (step + left).signum()
            } else {
                step.round()
            }
        };
        let whole = (
            at_least_one(step.0, self.left.0),
            at_least_one(step.1, self.left.1),
        );
        if self.is_moving() {
            self.left.0 += step.0 - whole.0;
            self.left.1 += step.1 - whole.1;
        }
        whole
    }

    /// The move is dropped where it is: the view was moved some other way.
    pub(in crate::views) fn stop(&mut self) {
        *self = Self::default();
    }
}

/// `by` added to `left`, or in its place where the two point opposite ways.
fn onto(left: f32, by: f32) -> f32 {
    if left * by < 0. {
        by
    } else {
        left + by
    }
}

#[cfg(test)]
mod tests;
