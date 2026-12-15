//! The colour picker of Settings › Appearance (`app.md` §10): the popover that
//! hangs under a colour's pill when its dot is pressed, a saturation and value
//! square over a hue strip, each with a round handle at the colour it shows.
//!
//! This file is layout and events; it names no colour. What a place on the
//! square or the strip means is `theme::colour_model`'s (`Hsv`, `square`, `strip`,
//! `ring`, `pure`), and the colours of the panel are the tokens.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, size, Anchor, AnyElement, App, Bounds, BoxShadow,
    Context, FocusHandle, HitboxBehavior, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window,
};

use super::appearance::{preview_look, AdjustedColour};
use super::kit::Tone;
use super::SettingsSheet;
use crate::theme::colour_model::{self, Hsv};
use crate::theme::{self, Hex, Refusal, Tokens};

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
/// The panel's height: its padding, the square, the gap, the strip, and the
/// border on each side.
const PANEL_HEIGHT: f32 = 2. * PADDING + SQUARE.1 + GAP + STRIP.1 + 2.;
/// The gap between the pill and the panel.
const PILL_GAP: f32 = 4.;
/// How far outside a surface a press still lands on it: a handle at an edge is
/// half outside it, and a hand is not exact. Towards the other surface it
/// stops half way across the gap between them ([`reach`]).
const REACH: f32 = 8.;
/// What an arrow moves the square's colour by, in saturation or in value; the
/// strip's is a degree of the turn it is.
const SQUARE_STEP: f32 = 0.01;
const DEGREES: f32 = 360.;

/// One of the picker's two surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Surface {
    Square,
    Hue,
}

/// The picker while it is open: for which colour, in which mode, where its
/// handles are, and what the keyboard can reach.
pub(super) struct OpenPicker {
    pub(super) which: AdjustedColour,
    /// The mode on show when it opened; the picker is for that mode's colour,
    /// and goes when the mode changes.
    pub(super) dark: bool,
    /// Where the pointer or the keys took the colour. A background can only
    /// be the nearest colour its mode serves ([`OpenPicker::shown`]); this keeps the
    /// place that was asked for, so that a hue that serves it again gives it
    /// back, and is that colour once the drag is over.
    pub(super) hsv: Hsv,
    /// The refusal was said since the last press or key: once is enough.
    told: bool,
    /// The colour the picker last put in force, or found in force: when the
    /// row shows another, someone else changed it and the handles follow.
    pub(super) applied: Hex,
    /// The surface the pointer is held down on.
    pub(super) drag: Option<Surface>,
    /// A colour was put in force that is not saved yet.
    pub(super) dirty: bool,
    /// The page's scroll when it opened; the panel hangs from a place on the
    /// page, so a page that scrolls takes it away.
    pub(super) offset: Point<Pixels>,
    pub(super) square: FocusHandle,
    pub(super) hue: FocusHandle,
}

impl OpenPicker {
    /// The picker for `which` in `dark` mode, its handles on `hex`.
    pub(super) fn new(
        which: AdjustedColour,
        dark: bool,
        hex: Hex,
        offset: Point<Pixels>,
        cx: &mut App,
    ) -> Self {
        Self {
            which,
            dark,
            hsv: Hsv::of(hex),
            told: false,
            applied: hex,
            drag: None,
            dirty: false,
            offset,
            square: cx.focus_handle().tab_stop(true),
            hue: cx.focus_handle().tab_stop(true),
        }
    }

    /// Where the handles are, and what is put in force: the picked place, or
    /// for a background the nearest place its mode serves.
    fn shown(&self) -> Hsv {
        if self.which == AdjustedColour::Background {
            self.hsv.served(self.dark)
        } else {
            self.hsv
        }
    }

    /// The keyboard's place on `surface`.
    fn focus_of(&self, surface: Surface) -> &FocusHandle {
        match surface {
            Surface::Square => &self.square,
            Surface::Hue => &self.hue,
        }
    }

    /// Whether the keyboard is on the square or the strip.
    fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.square.contains_focused(window, cx) || self.hue.contains_focused(window, cx)
    }
}

impl SettingsSheet {
    /// The dot of `which` was pressed: its picker opens under its pill (over
    /// it where the window has no room under), or closes if it is the one
    /// that is open. Another colour's dot moves the picker to that colour,
    /// and what the one it leaves put in force is saved.
    pub(super) fn toggle_picker(
        &mut self,
        which: AdjustedColour,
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
        let dark = theme::tokens(cx).dark;
        let look = theme::look(cx).clone();
        let Ok(hex) = Hex::read(&which.shown(&look, dark)) else {
            return;
        };
        // The picker that was open goes first, with what it put in force
        // saved, not dropped.
        self.close_picker(window, cx);
        let open = OpenPicker::new(which, dark, hex, self.scroll.offset(), cx);
        window.focus(&open.square, cx);
        self.appearance.picker = Some(open);
        cx.notify();
    }

    /// Close the picker, if one is open: a colour put in force and not yet
    /// saved is saved, and the keyboard goes back to the sheet when it was on
    /// the picker. `true` when there was one.
    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.appearance.picker.take() else {
            return false;
        };
        if open.has_keyboard(window, cx) {
            window.focus(&self.focus, cx);
        }
        if open.dirty {
            self.take_colour(open.which, open.dark, Some(open.applied), window, cx);
        }
        cx.notify();
        true
    }

    /// The picker goes when what it was opened on has gone: the mode it was for
    /// is not the one on show, or the page has scrolled. While it stays, its
    /// handles follow the colour in the row, when that was changed by anything
    /// but the picker (typed, reset, imported).
    pub(super) fn keep_picker(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        if open.dark != dark || open.offset != offset {
            self.close_picker(window, cx);
            return;
        }
        if let Ok(shown) = Hex::read(&open.which.shown(theme::look(cx), dark)) {
            if shown != open.applied {
                open.hsv = open.hsv.following(shown);
                open.applied = shown;
            }
        }
    }

    /// The pointer went down on `surface`, `at` the place it is on, from 0 to 1
    /// across and down it: the picker's colour jumps there and follows the
    /// pointer until it is let go. The surface has the keyboard.
    pub(super) fn picker_press(
        &mut self,
        surface: Surface,
        at: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        open.drag = Some(surface);
        open.told = false;
        window.focus(open.focus_of(surface), cx);
        self.pick_at(surface, at, window, cx);
    }

    /// The pointer moved, with `held` the button down while it did. Only a
    /// drag that began on `surface` follows it, and it follows it outside the
    /// surface too, stopping at its edge. A move with the button not down
    /// means the release went unseen: the drag ends.
    pub(super) fn picker_drag(
        &mut self,
        surface: Surface,
        held: Option<MouseButton>,
        at: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance.picker.as_ref().map(|open| open.drag) != Some(Some(surface)) {
            return;
        }
        if held == Some(MouseButton::Left) {
            self.pick_at(surface, at, window, cx);
        } else {
            self.end_drag(window, cx);
        }
    }

    /// The pointer was let go, `at` its place: the drag that began on `surface`
    /// ends there, and what it picked is saved.
    pub(super) fn picker_release(
        &mut self,
        surface: Surface,
        at: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance.picker.as_ref().map(|open| open.drag) != Some(Some(surface)) {
            return;
        }
        self.pick_at(surface, at, window, cx);
        self.end_drag(window, cx);
    }

    /// The drag is over: the colour is the one that was shown (a background
    /// that was asked for beyond what its mode serves is the nearest that it
    /// does), and it is saved.
    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.appearance.picker.as_mut() {
            open.drag = None;
            open.hsv = open.shown();
            open.told = false;
        }
        self.commit_pick(window, cx);
    }

    /// The picker's colour moved to `at` on `surface`, and is shown.
    fn pick_at(
        &mut self,
        surface: Surface,
        (x, y): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        open.hsv = match surface {
            Surface::Square => open.hsv.at_square(x, y),
            Surface::Hue => open.hsv.at_strip(x),
        };
        self.preview_pick(window, cx);
    }

    /// Show the picker's colour: put in force in every window, unsaved, when it
    /// is not the one in force already. A background the mode cannot serve is
    /// put in force as the nearest one it can, and the first time that happens
    /// the status line says why, in the words typing it would get.
    fn preview_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        let shown = open.shown();
        let hex = shown.hex();
        if shown != open.hsv && !open.told {
            open.told = true;
            let refusal = Refusal::Background { dark: open.dark };
            self.say(Tone::Err, refusal.to_string(), cx);
        }
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        if hex == open.applied {
            return;
        }
        match open
            .which
            .put(theme::look(cx).clone(), open.dark, Some(hex))
        {
            Ok(look) => {
                open.applied = hex;
                open.dirty = true;
                preview_look(look, window, cx);
            }
            Err(refusal) => self.say(Tone::Err, refusal.to_string(), cx),
        }
    }

    /// A key went down on `surface`, which has the keyboard. The arrows move
    /// the colour by a hundredth of the square (a hue by a degree), ten times
    /// that with `shift`, and stop at the edge; `enter` closes the picker.
    /// Other keys, and keys with another modifier held, are not the picker's.
    /// A held key repeats, and is put in force each time and saved once, when
    /// it goes up ([`Self::picker_key_up`]).
    pub(super) fn picker_key(
        &mut self,
        surface: Surface,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = event.keystroke.modifiers;
        if keys.platform || keys.control || keys.alt || keys.function {
            return;
        }
        let step = if keys.shift { 10. } else { 1. };
        let (ds, dv, dh) = match (surface, event.keystroke.key.as_str()) {
            (_, "enter") => {
                cx.stop_propagation();
                self.close_picker(window, cx);
                return;
            }
            (Surface::Square, "left") => (-step * SQUARE_STEP, 0., 0.),
            (Surface::Square, "right") => (step * SQUARE_STEP, 0., 0.),
            (Surface::Square, "up") => (0., step * SQUARE_STEP, 0.),
            (Surface::Square, "down") => (0., -step * SQUARE_STEP, 0.),
            (Surface::Hue, "left") => (0., 0., -step / DEGREES),
            (Surface::Hue, "right") => (0., 0., step / DEGREES),
            _ => return,
        };
        cx.stop_propagation();
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        // From where the handle is: a key does not pile up beyond what a
        // background's mode serves.
        open.hsv = open.shown().nudged(ds, dv, dh);
        self.preview_pick(window, cx);
    }

    /// A key went up on a surface: what its key presses put in force is saved,
    /// unless the pointer is still dragging, which saves when it is let go.
    pub(super) fn picker_key_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.appearance.picker.as_mut() {
            if open.drag.is_none() {
                open.told = false;
                self.commit_pick(window, cx);
            }
        }
    }

    /// Save the colour the picker put in force, if it has not been saved: what
    /// the end of a drag and the close of the picker do.
    pub(super) fn commit_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.appearance.picker.as_mut() else {
            return;
        };
        if !std::mem::take(&mut open.dirty) {
            return;
        }
        let (which, dark, hex) = (open.which, open.dark, open.applied);
        self.take_colour(which, dark, Some(hex), window, cx);
    }

    /// What the picker is open on, for a test: the colour's name and the colour
    /// its handles show.
    #[must_use]
    pub fn picker_shown(&self) -> Option<(&'static str, Hex)> {
        let open = self.appearance.picker.as_ref()?;
        Some((open.which.label(), open.shown().hex()))
    }

    /// The panel for `which`, when the picker is open on it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn picker_panel(
        &self,
        which: AdjustedColour,
        t: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self
            .appearance
            .picker
            .as_ref()
            .filter(|open| open.which == which)?;
        // The pill was drawn before its dot could be pressed.
        let pill = self.appearance.pill_of(which)?;
        Some(panel(open, pill, t, window, cx))
    }
}

/// Whether the panel hangs under `pill` in a window `view` tall: when it fits
/// there; otherwise above it when it fits there; and when it fits in neither,
/// on the side with more room.
fn hangs_below(pill: Bounds<Pixels>, view: f32) -> bool {
    let below = view - pill.bottom().as_f32();
    let above = pill.top().as_f32();
    let need = PANEL_HEIGHT + PILL_GAP;
    below >= need || (above < need && below >= above)
}

/// The panel: a raised, rounded surface with the square, then the strip. Its
/// right edge is on the pill's, and it hangs 4 px under it, or 4 px over it
/// where the window has no room under (it never covers the pill).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn panel(
    open: &OpenPicker,
    pill: Bounds<Pixels>,
    t: &Tokens,
    window: &Window,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let this = cx.entity().downgrade();
    let which = open.which;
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
        .child(square(open, window, &this, cx))
        .child(strip(open, window, &this, cx))
        .on_mouse_down_out(
            cx.listener(move |settings, event: &MouseDownEvent, window, cx| {
                // A press on a dot is the dot's: it closes this picker or moves
                // it, and a press elsewhere closing it first would only have
                // the dot's click open it again. A press on this colour's own
                // pill is its box's (the colour is typed there, and the handles
                // follow it).
                let at = event.position;
                if !settings.appearance.on_a_dot(at) && !settings.appearance.on_its_pill(which, at)
                {
                    settings.close_picker(window, cx);
                }
            }),
        );
    let (anchor, at) = if hangs_below(pill, window.viewport_size().height.as_f32()) {
        (
            Anchor::TopRight,
            point(pill.right(), pill.bottom() + px(PILL_GAP)),
        )
    } else {
        (
            Anchor::BottomRight,
            point(pill.right(), pill.top() - px(PILL_GAP)),
        )
    };
    // The side is chosen here, from the pill and the window, so the panel
    // never flips over the pill it hangs from; it only snaps into the window.
    deferred(
        anchored()
            .anchor(anchor)
            .position(at)
            .snap_to_window()
            .child(body),
    )
    .with_priority(1)
    .into_any_element()
}

/// The saturation and value square at the picker's hue, its handle where the
/// colour is.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn square(
    open: &OpenPicker,
    window: &Window,
    this: &WeakEntity<SettingsSheet>,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let shown = open.shown();
    let Hsv { h, s, v } = shown;
    let [under, over] = colour_model::square(h);
    let size = HANDLE
        + if open.square.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let colour = shown.hex();
    div()
        .id("colour-picker-square")
        .test_support()
        .relative()
        .flex_none()
        .w(px(SQUARE.0))
        .h(px(SQUARE.1))
        .track_focus(&open.square)
        .tab_stop(true)
        .on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| {
            settings.picker_key(Surface::Square, event, window, cx);
        }))
        .on_key_up(cx.listener(|settings, _: &KeyUpEvent, window, cx| {
            settings.picker_key_up(window, cx);
        }))
        .role(Role::Slider)
        .aria_label("Saturation and brightness")
        .aria_value(format!(
            "Saturation {}%, brightness {}%",
            percent(s),
            percent(v)
        ))
        .child(div().absolute().size_full().rounded(px(6.)).bg(under))
        .child(div().absolute().size_full().rounded(px(6.)).bg(over))
        .child(tracker(Surface::Square, this))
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
                .border_color(colour_model::ring(colour))
                .bg(colour.colour()),
        )
        .into_any_element()
}

/// The hue strip, its handle at the picker's hue, filled with that hue.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn strip(
    open: &OpenPicker,
    window: &Window,
    this: &WeakEntity<SettingsSheet>,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let h = open.hsv.h;
    let size = HUE_HANDLE
        + if open.hue.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let pure = colour_model::pure(h);
    h_flex()
        .id("colour-picker-hue")
        .test_support()
        .relative()
        .flex_none()
        .w(px(STRIP.0))
        .h(px(STRIP.1))
        .track_focus(&open.hue)
        .tab_stop(true)
        .on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| {
            settings.picker_key(Surface::Hue, event, window, cx);
        }))
        .on_key_up(cx.listener(|settings, _: &KeyUpEvent, window, cx| {
            settings.picker_key_up(window, cx);
        }))
        .role(Role::Slider)
        .aria_label("Hue")
        .aria_value(format!("{}°", (h * 360.).round()))
        .children(
            colour_model::strip()
                .into_iter()
                .enumerate()
                .map(|(at, paint)| {
                    div()
                        .flex_none()
                        .w(px(SIXTH))
                        .h_full()
                        .bg(paint)
                        .when(at == 0, |ramp| ramp.rounded_l(px(STRIP.1 / 2.)))
                        .when(at == 5, |ramp| ramp.rounded_r(px(STRIP.1 / 2.)))
                }),
        )
        .child(tracker(Surface::Hue, this))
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
                .border_color(colour_model::ring(Hex::of(pure)))
                .bg(pure),
        )
        .into_any_element()
}

/// A part from 0 to 1 as a whole percent.
fn percent(part: f32) -> u32 {
    (part * 100.).round() as u32
}

/// Where the pointer is on `bounds`, from 0 to 1 across and down it: outside
/// it, below 0 or above 1.
fn place(at: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    (
        (at.x - bounds.origin.x).as_f32() / bounds.size.width.as_f32(),
        (at.y - bounds.origin.y).as_f32() / bounds.size.height.as_f32(),
    )
}

/// Where a press lands on `surface`, whose bounds are `bounds`: [`REACH`]
/// beyond each edge, except the edge towards the other surface, where it stops
/// half way across the gap between them, so that a press is the surface's that
/// it is nearer to and the two never share one.
fn reach(surface: Surface, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let (over, under) = match surface {
        Surface::Square => (REACH, GAP / 2.),
        Surface::Hue => (GAP / 2., REACH),
    };
    Bounds {
        origin: point(bounds.origin.x - px(REACH), bounds.origin.y - px(over)),
        size: size(
            bounds.size.width + px(2. * REACH),
            bounds.size.height + px(over + under),
        ),
    }
}

/// What hears the pointer for `surface`: a canvas as big as it, which makes a
/// hitbox [`reach`] larger for a press to land on, and listens to the window
/// for the rest of a drag, which goes on outside the surface and outside the
/// panel. The listeners are always there and a drag that is not this surface's
/// is ignored at the other end, so a press and a release that come before the
/// next frame are not lost.
fn tracker(
    surface: Surface,
    this: &WeakEntity<SettingsSheet>,
) -> gpui_kit::Canvas<gpui_kit::Hitbox> {
    let this = this.clone();
    canvas(
        move |bounds, window, _| {
            window.insert_hitbox(reach(surface, bounds), HitboxBehavior::Normal)
        },
        move |bounds, hitbox, window, _| {
            let down = this.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase.bubble()
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered_at(event.position, window)
                {
                    let at = place(event.position, bounds);
                    down.update(cx, |settings, cx| {
                        settings.picker_press(surface, at, window, cx);
                    })
                    .ok();
                    // The other surface's reach may overlap this one's.
                    cx.stop_propagation();
                }
            });
            let moved = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    let at = place(event.position, bounds);
                    moved
                        .update(cx, |settings, cx| {
                            settings.picker_drag(surface, event.pressed_button, at, window, cx);
                        })
                        .ok();
                }
            });
            let up = this;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    let at = place(event.position, bounds);
                    up.update(cx, |settings, cx| {
                        settings.picker_release(surface, at, window, cx);
                    })
                    .ok();
                }
            });
        },
    )
    .absolute()
    .size_full()
}
