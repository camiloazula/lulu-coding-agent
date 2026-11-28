//! The colour picker of Settings › Appearance (`app.md` §10): the popover that
//! hangs under a colour's pill when its dot is pressed, a saturation and value
//! square over a hue strip, each with a round handle at the colour it shows.
//!
//! This file is layout and events; it names no colour. What a place on the
//! square or the strip means is `theme::picker`'s (`Hsv`, `square`, `strip`,
//! `ring`, `pure`), and the colours of the panel are the tokens.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, Anchor, AnyElement, App, BoxShadow, Context, FocusHandle,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Point,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::appearance::Which;
use super::SettingsSheet;
use crate::theme::picker::{self, Hsv};
use crate::theme::{Hex, Tokens};

/// The panel's width, and the room round what it holds.
const PANEL_WIDTH: f32 = 240.;
const PADDING: f32 = 12.;
/// The square's size, and the strip's.
const SQUARE: (f32, f32) = (216., 144.);
const STRIP: (f32, f32) = (216., 12.);
/// The gap between the square and the strip.
const GAP: f32 = 12.;
/// A handle's size, and how much a surface that has the keyboard grows it.
const HANDLE: f32 = 14.;
const HUE_HANDLE: f32 = 16.;
const FOCUSED_GROWTH: f32 = 2.;
/// How many of the strip's ramps there are, each a sixth of it.
const SIXTH: f32 = STRIP.0 / 6.;

/// The picker while it is open: for which colour, in which mode, where its
/// handles are, and what the keyboard can reach.
pub(super) struct Open {
    pub(super) which: Which,
    /// The mode on show when it opened; the picker is for that mode's colour,
    /// and goes when the mode changes.
    pub(super) dark: bool,
    pub(super) hsv: Hsv,
    /// The page's scroll when it opened; the panel hangs from a place on the
    /// page, so a page that scrolls takes it away.
    pub(super) offset: Point<Pixels>,
    pub(super) square: FocusHandle,
    pub(super) hue: FocusHandle,
}

impl Open {
    /// The picker for `which` in `dark` mode, its handles on `hex`.
    pub(super) fn new(
        which: Which,
        dark: bool,
        hex: Hex,
        offset: Point<Pixels>,
        cx: &mut App,
    ) -> Self {
        Self {
            which,
            dark,
            hsv: Hsv::of(hex),
            offset,
            square: cx.focus_handle().tab_stop(true),
            hue: cx.focus_handle().tab_stop(true),
        }
    }

    /// Whether the keyboard is on the square or the strip.
    fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.square.contains_focused(window, cx) || self.hue.contains_focused(window, cx)
    }
}

impl SettingsSheet {
    /// The dot of `which` was pressed: its picker opens under its pill, or
    /// closes if it is the one that is open. Another colour's dot moves the
    /// picker to that colour.
    pub(super) fn toggle_picker(
        &mut self,
        which: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .appearance
            .picker
            .as_ref()
            .is_some_and(|open| open.which == which)
        {
            self.close_picker(window, cx);
            return;
        }
        let dark = crate::theme::tokens(cx).dark;
        let look = crate::theme::look(cx).clone();
        let Ok(hex) = Hex::read(&which.shown(&look, dark)) else {
            return;
        };
        let open = Open::new(which, dark, hex, self.scroll.offset(), cx);
        window.focus(&open.square, cx);
        self.appearance.picker = Some(open);
        cx.notify();
    }

    /// Close the picker, if one is open: the keyboard goes back to the sheet
    /// when it was on the picker. `true` when there was one.
    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.appearance.picker.take() else {
            return false;
        };
        if open.has_keyboard(window, cx) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        true
    }

    /// The picker goes when what it was opened on has gone: the mode it was for
    /// is not the one on show, or the page has scrolled.
    pub(super) fn keep_picker(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        if self
            .appearance
            .picker
            .as_ref()
            .is_some_and(|open| open.dark != dark || open.offset != offset)
        {
            self.close_picker(window, cx);
        }
    }

    /// What the picker is open on, for a test: the colour's name and the colour
    /// its handles show.
    #[must_use]
    pub fn picker_shown(&self) -> Option<(&'static str, Hex)> {
        let open = self.appearance.picker.as_ref()?;
        Some((open.which.label(), open.hsv.hex()))
    }

    /// The panel for `which`, when the picker is open on it.
    pub(super) fn picker_panel(
        &self,
        which: Which,
        t: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self
            .appearance
            .picker
            .as_ref()
            .filter(|open| open.which == which)?;
        Some(panel(open, t, window, cx))
    }
}

/// The panel: a raised, rounded surface under the pill, its right edge on the
/// pill's, with the square, then the strip.
fn panel(open: &Open, t: &Tokens, window: &Window, cx: &mut Context<SettingsSheet>) -> AnyElement {
    let body = v_flex()
        .id("colour-picker")
        .test_support()
        .w(px(PANEL_WIDTH))
        .p(px(PADDING))
        .gap(px(GAP))
        .rounded(px(10.))
        .border_1()
        .border_color(t.hint)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .child(square(open, window))
        .child(strip(open, window))
        .on_mouse_down_out(cx.listener(
            |settings, event: &gpui_kit::MouseDownEvent, window, cx| {
                // A press on a dot is the dot's: it closes this picker or moves
                // it, and a press elsewhere closing it first would only have
                // the dot's click open it again.
                if !settings.appearance.on_a_dot(event.position) {
                    settings.close_picker(window, cx);
                }
            },
        ));
    // Its top right corner 4 px under the pill's bottom right one.
    deferred(
        anchored()
            .anchor(Anchor::TopRight)
            .position_mode(gpui_kit::AnchoredPositionMode::Local)
            .position(point(px(0.), px(4.)))
            .child(body),
    )
    .with_priority(1)
    .into_any_element()
}

/// The saturation and value square at the picker's hue, its handle where the
/// colour is.
fn square(open: &Open, window: &Window) -> AnyElement {
    let Hsv { h, s, v } = open.hsv;
    let [under, over] = picker::square(h);
    let size = HANDLE
        + if open.square.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let colour = open.hsv.hex();
    div()
        .id("colour-picker-square")
        .test_support()
        .relative()
        .flex_none()
        .w(px(SQUARE.0))
        .h(px(SQUARE.1))
        .track_focus(&open.square)
        .tab_stop(true)
        .aria_label("Saturation and brightness")
        .aria_value(format!(
            "Saturation {}%, brightness {}%",
            percent(s),
            percent(v)
        ))
        .child(div().absolute().size_full().rounded(px(6.)).bg(under))
        .child(div().absolute().size_full().rounded(px(6.)).bg(over))
        .child(
            div()
                .id("colour-picker-ring")
                .test_support()
                .absolute()
                .left(px(s * SQUARE.0 - size / 2.))
                .top(px((1. - v) * SQUARE.1 - size / 2.))
                .size(px(size))
                .rounded_full()
                .border_2()
                .border_color(picker::ring(colour))
                .bg(colour.colour()),
        )
        .into_any_element()
}

/// The hue strip, its handle at the picker's hue, filled with that hue.
fn strip(open: &Open, window: &Window) -> AnyElement {
    let h = open.hsv.h;
    let size = HUE_HANDLE
        + if open.hue.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let pure = picker::pure(h);
    h_flex()
        .id("colour-picker-hue")
        .test_support()
        .relative()
        .flex_none()
        .w(px(STRIP.0))
        .h(px(STRIP.1))
        .track_focus(&open.hue)
        .tab_stop(true)
        .aria_label("Hue")
        .aria_value(format!("{}°", (h * 360.).round()))
        .children(picker::strip().into_iter().enumerate().map(|(at, paint)| {
            div()
                .flex_none()
                .w(px(SIXTH))
                .h_full()
                .bg(paint)
                .when(at == 0, |ramp| ramp.rounded_l(px(STRIP.1 / 2.)))
                .when(at == 5, |ramp| ramp.rounded_r(px(STRIP.1 / 2.)))
        }))
        .child(
            div()
                .id("colour-picker-hue-handle")
                .test_support()
                .absolute()
                .left(px(h * STRIP.0 - size / 2.))
                .top(px((STRIP.1 - size) / 2.))
                .size(px(size))
                .rounded_full()
                .border_2()
                .border_color(picker::ring(Hex::of(pure)))
                .bg(pure),
        )
        .into_any_element()
}

/// A part from 0 to 1 as a whole percent.
fn percent(part: f32) -> u32 {
    (part * 100.).round() as u32
}
