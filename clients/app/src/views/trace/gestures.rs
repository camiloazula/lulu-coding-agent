//! The pointer's gestures on the plane: a press held (a pan, or a click on
//! its way), and a `⌘` and wheel or a pinch on their way to a step of zoom.

use std::time::Instant;

use super::geometry::Pan;
use super::zoom::{Gesture, Toward};

/// How far a press may move and still be a click, not a pan.
const CLICK_SLOP: f32 = 4.;

/// A press on the plane, held: where it was, where the plane was, and
/// whether it began on a node (a press there that does not move chooses the
/// node; one that moves pans, as on the ground).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlanePress {
    from: (f32, f32),
    pan: Pan,
    moved: bool,
    on_node: bool,
}

/// A press held on the plane, and the gestures that zoom it.
#[derive(Default)]
pub(super) struct Gestures {
    /// A `⌘` and wheel, and a pinch, on their way to a step.
    wheel: Gesture,
    pinch: Gesture,
    hold: Option<PlanePress>,
}

impl Gestures {
    /// A press at `at` (window pixels) with the plane at `pan`, on a node or
    /// on the ground.
    pub(super) const fn press(&mut self, at: (f32, f32), pan: Pan, on_node: bool) {
        self.hold = Some(PlanePress {
            from: at,
            pan,
            moved: false,
            on_node,
        });
    }

    /// Whether a press on the plane is held (a pan, or a click on its way).
    pub(super) const fn is_held(&self) -> bool {
        self.hold.is_some()
    }

    /// Whether the press held has moved the plane: its release is no click.
    pub(super) fn is_panning(&self) -> bool {
        self.hold.is_some_and(|hold| hold.moved)
    }

    /// The pointer moved to `at` with the press held: past the slop, where
    /// the plane goes with it.
    pub(super) fn drag(&mut self, at: (f32, f32)) -> Option<Pan> {
        let mut hold = self.hold?;
        let (dx, dy) = (at.0 - hold.from.0, at.1 - hold.from.1);
        if !hold.moved && dx.abs() + dy.abs() <= CLICK_SLOP {
            return None;
        }
        hold.moved = true;
        self.hold = Some(hold);
        Some(Pan {
            x: hold.pan.x + dx,
            y: hold.pan.y + dy,
        })
    }

    /// The press is let go: whether it was a press on the ground that did
    /// not move, a click there.
    pub(super) fn release(&mut self) -> bool {
        matches!(self.hold.take(), Some(hold) if !hold.moved && !hold.on_node)
    }

    /// The press held is forgotten: a step of zoom, a Fit, the button let go
    /// out of the plane.
    pub(super) const fn let_go(&mut self) {
        self.hold = None;
    }

    /// The wheel went `by` at `now`, with `⌘` held: a step of zoom once a
    /// throw (`Gesture::add_once`).
    pub(super) fn wheel(&mut self, by: f32, threshold: f32, now: Instant) -> Option<Toward> {
        self.wheel.add_once(by, threshold, now)
    }

    /// A throw of the wheel is over.
    pub(super) fn reset_wheel(&mut self) {
        self.wheel.reset();
    }

    /// A pinch went `by`: a step of zoom for each threshold crossed.
    pub(super) fn pinch(&mut self, by: f32, threshold: f32) -> Option<Toward> {
        self.pinch.add(by, threshold)
    }

    /// A pinch began.
    pub(super) fn reset_pinch(&mut self) {
        self.pinch.reset();
    }
}
