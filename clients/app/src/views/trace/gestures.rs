//! The pointer's gestures on the plane: a press held (a pan, or a click on
//! its way), and a `⌘` and wheel or a pinch on their way to a step of zoom;
//! and the flows the pointer starts: a press on a node or a frame, a move, a
//! release, the wheel and a pinch.

use std::time::Instant;

use agent::turn::trace::NodeId;
use gpui_kit::{px, Context, MouseButton, PinchEvent, ScrollWheelEvent, TouchPhase, Window};

use super::geometry::Pan;
use super::zoom::{self, Gesture, Toward};
use super::CaptionTarget;
use crate::views::pane::{Choosing, Showing, StepKey};
use crate::views::transcript::glide::Glide;
use crate::views::SessionView;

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
    /// A mouse wheel's notches on their way (`views::transcript::glide`).
    glide: Glide,
}

impl Gestures {
    /// A press at `at` (window pixels) with the plane at `pan`, on a node or
    /// on the ground.
    pub(super) fn press(&mut self, at: (f32, f32), pan: Pan, on_node: bool) {
        self.glide.stop();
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

    /// The part of a wheel's notch due at a frame drawn `now`, across and
    /// down in whole pixels (the plane is held to them), and whether some is
    /// left after it.
    pub(super) fn glide_step(&mut self, now: Instant) -> ((f32, f32), bool) {
        let step = self.glide.step_whole(now);
        (step, self.glide.is_moving())
    }

    /// The plane was moved some other way, or could move no further: a
    /// wheel's notch under way stops.
    pub(super) fn stop_glide(&mut self) {
        self.glide.stop();
    }
}

impl SessionView {
    /// A press on a node at `at` (window pixels): held, so that a move pans
    /// the plane and a release where it began chooses the node.
    pub(in crate::views) fn press_on_node(&mut self, at: (f32, f32)) {
        self.trace.press(at, true);
    }

    /// The pointer moved with a press on the plane held: past the slop the
    /// plane goes with it.
    pub(in crate::views) fn trace_mouse_move(
        &mut self,
        event: &gpui_kit::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.trace.gestures.is_held() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.trace.gestures.let_go();
            return;
        }
        if self
            .trace
            .drag((event.position.x.as_f32(), event.position.y.as_f32()))
        {
            cx.notify();
        }
    }

    /// The press held is let go: a click on the ground clears the choice.
    pub(in crate::views) fn trace_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.trace.release() {
            cx.notify();
        }
    }

    /// A node was clicked (`clicks` times in a row): it is chosen, and the
    /// pane opens on what it opens (its step, or its page), the keyboard
    /// left on the plane. Where the pane would take the centre column's
    /// place (the pane expanded), a click only chooses (and
    /// the caption shows), and a double click opens the pane, which then has
    /// the keyboard; beside it, the first click opens and the second of a
    /// double click does nothing (the plane narrowed under it). A press that
    /// panned the plane is no click.
    pub fn press_node(
        &mut self,
        id: NodeId,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trace.is_panning() {
            return;
        }
        let replaces = self.pane_replaces_plane();
        if !replaces && clicks >= 2 {
            return;
        }
        let Some(stop) = self.trace.stop_of(id) else {
            return;
        };
        // Whole in view, clear of the controls and the turn rail (and
        // again when the pane opening beside it narrows the plane).
        let only = replaces && clicks < 2;
        let pane = match (only, replaces) {
            (true, _) => Showing::Keep,
            (false, true) => Showing::Open,
            (false, false) => Showing::Show,
        };
        let choosing = Choosing {
            pane,
            caption: only,
            rail: false,
        };
        self.choose_stop(&stop, choosing, Some(window), cx);
    }

    /// A turn's block at Far was clicked (`clicks` times in a row): the
    /// first click chooses the turn and, beside the plane, opens the turn's
    /// facts in the pane (the turn's end is the stop chosen, when it has
    /// ended); a double click fits it. A press that panned the plane is no
    /// click.
    pub fn press_frame(&mut self, turn: usize, clicks: usize, cx: &mut Context<Self>) {
        if self.trace.is_panning() {
            return;
        }
        if clicks >= 2 {
            self.fit_trace(Some(turn), cx);
            return;
        }
        let replaces = self.pane_replaces_plane();
        if let Some(end) = self.stop_of(&StepKey::Turn(turn)) {
            let choosing = Choosing {
                pane: if replaces {
                    Showing::Keep
                } else {
                    Showing::Show
                },
                caption: replaces,
                rail: false,
            };
            self.choose_stop(&end, choosing, None, cx);
            return;
        }
        // A turn that runs has no end yet: the turn alone is chosen.
        self.trace.choose_turn(Some(turn));
        self.trace.hover.hide();
        if replaces {
            self.trace.hover.put(CaptionTarget::Turn(turn), false);
            self.hold_turn_page(turn);
        } else {
            self.show_turn_page(turn, cx);
        }
        cx.notify();
    }

    /// The wheel on the plane: with `⌘` held, a step of zoom for a throw that
    /// goes far enough, about the pointer's turn; without, a pan.
    pub(super) fn trace_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(16.));
        let (dx, dy) = (delta.x.as_f32(), delta.y.as_f32());
        // A trackpad ends its gesture with an event that moves nothing: it
        // is no pan, and the plane keeps following.
        if event.touch_phase == TouchPhase::Started {
            self.trace.gestures.reset_wheel();
        }
        if dx == 0. && dy == 0. {
            return;
        }
        if event.modifiers.platform {
            self.trace.gestures.stop_glide();
            let now = Instant::now();
            if let Some(toward) = self.trace.gestures.wheel(dy, zoom::WHEEL_STEP, now) {
                let at_y = event.position.y.as_f32() - self.trace.placing.origin().1;
                self.zoom_trace(toward, Some(at_y), cx);
            }
            return;
        }
        self.trace.gestures.reset_wheel();
        // A mouse wheel's notch is spread over the next frames (`views::transcript::glide`,
        // stepped as the plane is drawn); a trackpad's pixels move it at once.
        if event.delta.precise() {
            self.trace.gestures.stop_glide();
            self.trace.pan_by(dx, dy);
        } else {
            self.trace.gestures.glide.add((dx, dy));
        }
        cx.notify();
    }

    /// A pinch on the plane: a step of zoom for each threshold crossed,
    /// about the pointer's turn.
    pub(super) fn trace_pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        if event.phase == TouchPhase::Started {
            self.trace.gestures.reset_pinch();
            self.trace.gestures.stop_glide();
        }
        if let Some(toward) = self.trace.gestures.pinch(event.delta, zoom::PINCH_STEP) {
            let at_y = event.position.y.as_f32() - self.trace.placing.origin().1;
            self.zoom_trace(toward, Some(at_y), cx);
        }
    }
}
