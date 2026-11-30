//! The controls over the Trace plane (`app.md` §16): the zoom control and
//! Fit at its top right, over the map, and the `Follow` chip at its foot;
//! and how a pinch or `⌘` with the wheel becomes steps of zoom, one step for
//! each threshold crossed.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity,
};

use super::geometry::{Metrics, Zoom};
use crate::theme::{space, Slot, Tokens, Type as _};
use crate::views::Workspace;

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

/// How far the wheel goes, with `⌘` held, for one step of zoom.
pub const WHEEL_STEP: f32 = 60.;
/// How far a pinch goes for one step (a fifth larger or smaller).
pub const PINCH_STEP: f32 = 0.2;

/// A gesture that zooms in steps: what it has gone since its last step, in
/// the one direction it is going.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gesture {
    gone: f32,
}

impl Gesture {
    /// The gesture went `by` (more than zero nearer, less farther): a step
    /// each time `threshold` is crossed, the rest kept for the next. A turn
    /// back the other way starts again from nothing.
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

    /// The gesture ended, or began again.
    pub fn reset(&mut self) {
        self.gone = 0.;
    }
}

/// One button of the zoom control: `−` or `+`, inert at its end of the
/// steps, its tooltip its name.
fn step_button(
    (id, glyph, name, toward): (&'static str, &'static str, &'static str, Toward),
    zoom: Zoom,
    m: &Metrics,
    t: &Tokens,
    view: &WeakEntity<Workspace>,
) -> AnyElement {
    let live = toward.from(zoom).is_some();
    let (text, raised) = (t.text, t.raised);
    let view = view.clone();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(m.control_h))
        .h_full()
        .slot(Slot::Ui, t)
        .text_color(if live { t.muted } else { t.line })
        .aria_label(name)
        .when(live, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised).text_color(text))
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = view.update(cx, |ws, cx| ws.zoom_trace(toward, None, cx));
                })
        })
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx)
        })
        .test_support()
        .child(glyph)
        .into_any_element()
}

/// The zoom control and Fit, top right of the plane over the map: `−`, the
/// step's name, `+`, and under them `Fit turn`. A press on them is never a
/// press on the plane.
pub(super) fn control(
    zoom: Zoom,
    m: &Metrics,
    t: &Tokens,
    view: &WeakEntity<Workspace>,
) -> AnyElement {
    let (text, raised) = (t.text, t.raised);
    let fit_view = view.clone();
    let steps = h_flex()
        .id("trace-zoom")
        .test_support()
        .h(px(m.control_h))
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .overflow_hidden()
        .child(step_button(
            ("trace-zoom-out", "−", "Zoom out", Toward::Farther),
            zoom,
            m,
            t,
            view,
        ))
        .child(
            div()
                .id("trace-zoom-step")
                .test_support()
                .aria_label("Zoom")
                .aria_value(SharedString::from(zoom.name()))
                .px(px(space::XS))
                .slot(Slot::Meta, t)
                .text_color(t.text)
                .whitespace_nowrap()
                .child(zoom.name()),
        )
        .child(step_button(
            ("trace-zoom-in", "+", "Zoom in", Toward::Nearer),
            zoom,
            m,
            t,
            view,
        ));
    let fit = div()
        .id("trace-fit")
        .flex()
        .items_center()
        .justify_center()
        .h(px(m.control_h))
        .px(px(space::S))
        .rounded(px(8.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .slot(Slot::Meta, t)
        .text_color(t.muted)
        .whitespace_nowrap()
        .aria_label("Fit turn")
        .cursor_pointer()
        .hover(move |button| button.bg(raised).text_color(text))
        .on_click(move |_: &ClickEvent, _, cx| {
            let _ = fit_view.update(cx, |ws, cx| ws.fit_trace(None, cx));
        })
        .test_support()
        .child("Fit turn");
    v_flex()
        .absolute()
        .top(px(space::M))
        .right(px(space::M))
        .items_end()
        .gap(px(space::XS))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(steps)
        .child(fit)
        .into_any_element()
}

/// The `Follow` chip at the plane's foot, while a turn runs and the plane
/// does not follow it with its newest out of view: a press brings the newest
/// into view and the plane follows again.
pub(super) fn follow_chip(m: &Metrics, t: &Tokens, view: &WeakEntity<Workspace>) -> AnyElement {
    let (text, raised) = (t.text, t.raised);
    let view = view.clone();
    h_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(space::M))
        .justify_center()
        .child(
            div()
                .id("trace-follow")
                .flex()
                .items_center()
                .h(px(m.control_h))
                .px(px(space::M))
                .rounded_full()
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .slot(Slot::Ui, t)
                .text_color(t.muted)
                .aria_label("Follow")
                .cursor_pointer()
                .hover(move |chip| chip.bg(raised).text_color(text))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = view.update(cx, Workspace::follow_trace_now);
                })
                .test_support()
                .child("Follow"),
        )
        .into_any_element()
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
