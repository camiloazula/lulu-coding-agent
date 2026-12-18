//! The controls over the Trace plane (`app.md` §16): the zoom control and
//! Fit at its top right, and the `Follow` chip at its foot;
//! and how a pinch or `⌘` with the wheel becomes steps of zoom: a step each
//! time a pinch has gone a threshold, nothing carried past it, and one step
//! for each throw of the wheel; and the steps the trace state takes: one
//! step of zoom about a place, and Fit.

use std::time::{Duration, Instant};

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity,
};

use super::geometry::{self, TraceMetrics, Zoom};
use super::placing::{PendingPan, Placed};
use super::TraceState;
use crate::theme::{space, TextRole, TextSize, Tokens, Type as _};
use crate::views::SessionView;

/// Which way a step of zoom goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Nearer,
    Farther,
}

impl Toward {
    /// The step one along from `zoom` this way, if there is one.
    #[must_use]
    pub const fn from(self, zoom: Zoom) -> Option<Zoom> {
        match self {
            Self::Nearer => zoom.nearer(),
            Self::Farther => zoom.farther(),
        }
    }
}

/// How far the wheel goes, with `⌘` held, for its step of zoom.
pub const WHEEL_STEP: f32 = 60.;
/// How far a pinch goes for a step (a fifth larger or smaller).
pub const PINCH_STEP: f32 = 0.2;

/// How long a gesture may pause and still be the same gesture: past this, a
/// wheel's events are a new one. A trackpad's momentum, which the system does
/// not mark apart from a wheel's, comes far closer together than this.
pub const PAUSE: Duration = Duration::from_millis(250);

/// A gesture that zooms in steps: what it has gone since it began or last
/// stepped, in the one direction it is going.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gesture {
    gone: f32,
    /// It stepped, and steps no more until it ends: the rest of a wheel's
    /// throw, and its momentum, are not more steps.
    spent: bool,
    /// When it last went anywhere.
    last: Option<Instant>,
}

impl Gesture {
    /// The gesture went `by` (more than zero nearer, less farther): one step
    /// when it has gone `threshold` since it began or last stepped, and
    /// what was past the threshold is not carried. A turn back the other way
    /// starts again from nothing.
    pub fn add(&mut self, by: f32, threshold: f32) -> Option<Toward> {
        if by == 0. || threshold <= 0. {
            return None;
        }
        if self.gone != 0. && self.gone.signum() != by.signum() {
            self.gone = 0.;
        }
        self.gone += by;
        if self.gone.abs() < threshold {
            return None;
        }
        let toward = if self.gone > 0. {
            Toward::Nearer
        } else {
            Toward::Farther
        };
        self.gone = 0.;
        Some(toward)
    }

    /// The wheel went `by` at `now`, with `⌘` held: as [`Self::add`], but
    /// one step a gesture. A gesture ends when it pauses longer than
    /// [`PAUSE`] or a new one begins ([`Self::reset`]); until then what
    /// comes after its step (the rest of the throw, the momentum) is
    /// nothing.
    pub fn add_once(&mut self, by: f32, threshold: f32, now: Instant) -> Option<Toward> {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > PAUSE)
        {
            self.reset();
        }
        self.last = Some(now);
        if self.spent {
            return None;
        }
        let step = self.add(by, threshold);
        self.spent = step.is_some();
        step
    }

    /// The gesture ended, a new one began, or `⌘` was let go: what it had
    /// gone is forgotten.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// A press on a control over the plane: never a press on the plane (no pan,
/// no choice cleared), and the plane takes the keyboard.
fn press_control(
    view: &WeakEntity<SessionView>,
) -> impl Fn(&gpui_kit::MouseDownEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let view = view.clone();
    move |_, window, cx| {
        cx.stop_propagation();
        let _ = view.update(cx, |session_view, cx| {
            session_view.trace_takes_keys(window, cx);
        });
    }
}

/// One button of the zoom control: `−` or `+`, inert at its end of the
/// steps, its tooltip its name.
fn step_button(
    (id, glyph, name, toward): (&'static str, &'static str, &'static str, Toward),
    zoom: Zoom,
    metrics: &TraceMetrics,
    tokens: &Tokens,
    view: &WeakEntity<SessionView>,
) -> AnyElement {
    let live = toward.from(zoom).is_some();
    let (text, raised) = (tokens.text, tokens.raised);
    let view = view.clone();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(metrics.chrome.control_h))
        .h_full()
        .slot(TextRole::Ui, tokens)
        .text_color(if live { tokens.muted } else { tokens.line })
        .aria_label(name)
        .when(live, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised).text_color(text))
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = view.update(cx, |session_view, cx| {
                        session_view.zoom_trace(toward, None, cx);
                    });
                })
        })
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx)
        })
        .test_support()
        .child(glyph)
        .into_any_element()
}

/// The zoom control and Fit, one row at the top right of the plane: `Fit
/// turn`, then `−`, the step's name and `+`. A press on them is
/// never a press on the plane.
pub(super) fn control(
    zoom: Zoom,
    metrics: &TraceMetrics,
    tokens: &Tokens,
    view: &WeakEntity<SessionView>,
) -> AnyElement {
    let (text, raised) = (tokens.text, tokens.raised);
    let fit_view = view.clone();
    let steps = h_flex()
        .id("trace-zoom")
        .test_support()
        .h(px(metrics.chrome.control_h))
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .overflow_hidden()
        .child(step_button(
            ("trace-zoom-out", "−", "Zoom out", Toward::Farther),
            zoom,
            metrics,
            tokens,
            view,
        ))
        .child(
            div()
                .id("trace-zoom-step")
                .test_support()
                .aria_label("Zoom")
                .aria_value(SharedString::from(zoom.name()))
                .px(px(space::XS))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.text)
                .whitespace_nowrap()
                .child(zoom.name()),
        )
        .child(step_button(
            ("trace-zoom-in", "+", "Zoom in", Toward::Nearer),
            zoom,
            metrics,
            tokens,
            view,
        ));
    let fit = div()
        .id("trace-fit")
        .flex()
        .items_center()
        .justify_center()
        .h(px(metrics.chrome.control_h))
        .px(px(space::SMALL))
        .rounded(px(8.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .slot(TextRole::Meta, tokens)
        .text_color(tokens.muted)
        .whitespace_nowrap()
        .aria_label("Fit turn")
        .cursor_pointer()
        .hover(move |button| button.bg(raised).text_color(text))
        .on_click(move |_: &ClickEvent, _, cx| {
            let _ = fit_view.update(cx, |session_view, cx| session_view.fit_trace(None, cx));
        })
        .test_support()
        .child("Fit turn");
    // One row, `Fit turn` left of the zoom control: the row of controls the
    // safe part of the plane keeps clear of.
    h_flex()
        .absolute()
        .top(px(space::MEDIUM))
        .right(px(space::MEDIUM))
        .items_center()
        .gap(px(space::SMALL))
        // The cards under it neither hover nor take a press.
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, press_control(view))
        .child(fit)
        .child(steps)
        .into_any_element()
}

/// The `Follow` chip at the plane's foot, while a turn runs and the plane
/// does not follow it with its newest out of view: a press brings the newest
/// into view and the plane follows again.
pub(super) fn follow_chip(
    metrics: &TraceMetrics,
    tokens: &Tokens,
    view: &WeakEntity<SessionView>,
) -> AnyElement {
    let (text, raised) = (tokens.text, tokens.raised);
    let view = view.clone();
    h_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(space::MEDIUM))
        .justify_center()
        .child(
            div()
                .id("trace-follow")
                .flex()
                .items_center()
                .h(px(metrics.chrome.control_h))
                .px(px(space::MEDIUM))
                .rounded_full()
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.surface)
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.muted)
                .aria_label("Follow")
                .cursor_pointer()
                .hover(move |chip| chip.bg(raised).text_color(text))
                .block_mouse_except_scroll()
                .on_mouse_down(MouseButton::Left, press_control(&view))
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = view.update(cx, SessionView::follow_trace_now);
                })
                .test_support()
                .child("Follow"),
        )
        .into_any_element()
}

impl TraceState {
    /// One step of zoom `toward`, keeping the place `at_y` down the view
    /// (its middle when `None`): the turn there stays there, at the same
    /// share of its height. Nothing at an end of the steps. Whether it
    /// stepped.
    pub fn step_zoom(&mut self, toward: Toward, at_y: Option<f32>) -> bool {
        let Some(next) = toward.from(self.zoom) else {
            return false;
        };
        let anchor = match (self.placing.drawn(), self.pan, self.placing.seen()) {
            (Some(drawn), Some(pan), Some(view)) => {
                geometry::anchor_at(&drawn.plane, pan, at_y.unwrap_or(view.height / 2.))
            }
            _ => None,
        };
        self.zoom = next;
        self.pending = anchor.map(PendingPan::Keep);
        self.gestures.let_go();
        self.hover.hide();
        true
    }

    /// Fit turn `turn` (from 0), else the turn marked, else the one in the
    /// middle of the view: at Near when it fits there, else at Mid, in the
    /// middle of the view. The text is `size`.
    pub fn fit(&mut self, turn: Option<usize>, size: TextSize) {
        let (Some(drawn), Some(view)) = (self.placing.drawn(), self.placing.seen()) else {
            return;
        };
        let middle = self
            .pan
            .and_then(|pan| drawn.plane.frame_at(view.height / 2. - pan.y));
        let Some(turn) = turn.or_else(|| self.marked_turn()).or(middle) else {
            return;
        };
        let Some(read) = drawn.turns.get(turn) else {
            return;
        };
        let near = TraceMetrics::at(Zoom::Near, size);
        let frame = geometry::lay_out_turn(turn, read, &near).frame;
        self.zoom = geometry::fit_step(frame, geometry::fit_room(view, &near));
        self.pending = Some(PendingPan::Fit(turn));
        self.following = false;
        self.placing.set_placed(Placed::Moved);
        self.gestures.let_go();
        self.hover.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each threshold crossed is one step, the rest kept; a turn back the
    /// other way starts from nothing; nothing is no step.
    #[test]
    fn a_gesture_steps_once_for_each_threshold_crossed() {
        let mut gesture = Gesture::default();
        assert_eq!(gesture.add(40., WHEEL_STEP), None);
        assert_eq!(gesture.add(30., WHEEL_STEP), Some(Toward::Nearer));
        assert_eq!(gesture.add(30., WHEEL_STEP), None, "it starts again");
        assert_eq!(gesture.add(-20., WHEEL_STEP), None, "a turn back");
        assert_eq!(gesture.add(-45., WHEEL_STEP), Some(Toward::Farther));
        assert_eq!(gesture.add(0., WHEEL_STEP), None);
        gesture.add(-50., WHEEL_STEP);
        gesture.reset();
        assert_eq!(gesture.add(-20., WHEEL_STEP), None, "reset");
        let mut pinch = Gesture::default();
        assert_eq!(pinch.add(0.25, PINCH_STEP), Some(Toward::Nearer));
    }

    /// With `⌘` the wheel steps once a gesture: what comes after the step
    /// (the rest of the throw, the momentum) is nothing until the gesture
    /// pauses or a new one begins; a pause forgets what a gesture had gone.
    #[test]
    fn the_wheel_steps_once_a_gesture() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut wheel = Gesture::default();
        assert_eq!(wheel.add_once(40., WHEEL_STEP, at(0)), None);
        assert_eq!(
            wheel.add_once(30., WHEEL_STEP, at(16)),
            Some(Toward::Nearer)
        );
        for ms in [32, 48, 64, 200, 400] {
            assert_eq!(
                wheel.add_once(90., WHEEL_STEP, at(ms)),
                None,
                "momentum at {ms}"
            );
        }
        // A pause, then a new throw: a step again.
        assert_eq!(
            wheel.add_once(-70., WHEEL_STEP, at(800)),
            Some(Toward::Farther)
        );
        // A short throw left over, and another after a pause: no step.
        let mut wheel = Gesture::default();
        assert_eq!(wheel.add_once(50., WHEEL_STEP, at(0)), None);
        assert_eq!(wheel.add_once(10., WHEEL_STEP, at(2_000)), None);
        // A new gesture begun (or `⌘` let go) forgets the step.
        let mut wheel = Gesture::default();
        assert!(wheel.add_once(70., WHEEL_STEP, at(0)).is_some());
        wheel.reset();
        assert!(wheel.add_once(70., WHEEL_STEP, at(10)).is_some());
    }

    /// A step goes one along and stops at the ends.
    #[test]
    fn a_step_goes_one_along_and_stops_at_the_ends() {
        assert_eq!(Toward::Farther.from(Zoom::Near), Some(Zoom::Mid));
        assert_eq!(Toward::Farther.from(Zoom::Mid), Some(Zoom::Far));
        assert_eq!(Toward::Farther.from(Zoom::Far), None);
        assert_eq!(Toward::Nearer.from(Zoom::Far), Some(Zoom::Mid));
        assert_eq!(Toward::Nearer.from(Zoom::Near), None);
        assert_eq!(Zoom::ALL.map(Zoom::name), ["Near", "Mid", "Far"]);
    }
}
