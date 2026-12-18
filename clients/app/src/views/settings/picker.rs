//! The colour picker of Settings › Appearance (`app.md` §10): the popover that
//! hangs under a colour's pill when its dot is pressed, a saturation and value
//! square over a hue strip, each with a round handle at the colour it shows.
//!
//! This file is layout and events; it names no colour. What a place on the
//! square or the strip means is `theme::colour_model`'s (`Hsv`, `square`, `strip`,
//! `ring`, `pure`), and the colours of the panel are the tokens.

mod surfaces;

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, Window,
};

use self::surfaces::panel;
use super::appearance::{preview_look, AdjustedColour};
use super::kit::Tone;
use super::SettingsSheet;
use crate::keymap::{self, PickerKey};
use crate::theme::colour_model::Hsv;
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
        if self.picker.as_ref().is_some_and(|open| open.which == which) {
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
        self.picker = Some(open);
        cx.notify();
    }

    /// Close the picker, if one is open: a colour put in force and not yet
    /// saved is saved, and the keyboard goes back to the sheet when it was on
    /// the picker. `true` when there was one.
    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.picker.take() else {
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
        let Some(open) = self.picker.as_mut() else {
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
        let Some(open) = self.picker.as_mut() else {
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
        if self.picker.as_ref().map(|open| open.drag) != Some(Some(surface)) {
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
        if self.picker.as_ref().map(|open| open.drag) != Some(Some(surface)) {
            return;
        }
        self.pick_at(surface, at, window, cx);
        self.end_drag(window, cx);
    }

    /// The drag is over: the colour is the one that was shown (a background
    /// that was asked for beyond what its mode serves is the nearest that it
    /// does), and it is saved.
    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.picker.as_mut() {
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
        let Some(open) = self.picker.as_mut() else {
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
        let Some(open) = self.picker.as_mut() else {
            return;
        };
        let shown = open.shown();
        let hex = shown.hex();
        if shown != open.hsv && !open.told {
            open.told = true;
            let refusal = Refusal::Background { dark: open.dark };
            self.say(Tone::Err, refusal.to_string(), cx);
        }
        let Some(open) = self.picker.as_mut() else {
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
        let Some(key) = keymap::picker_key(&event.keystroke) else {
            return;
        };
        let (ds, dv, dh) = match (surface, key) {
            (_, PickerKey::Enter) => {
                cx.stop_propagation();
                self.close_picker(window, cx);
                return;
            }
            (Surface::Square, PickerKey::Left) => (-step * SQUARE_STEP, 0., 0.),
            (Surface::Square, PickerKey::Right) => (step * SQUARE_STEP, 0., 0.),
            (Surface::Square, PickerKey::Up) => (0., step * SQUARE_STEP, 0.),
            (Surface::Square, PickerKey::Down) => (0., -step * SQUARE_STEP, 0.),
            (Surface::Hue, PickerKey::Left) => (0., 0., -step / DEGREES),
            (Surface::Hue, PickerKey::Right) => (0., 0., step / DEGREES),
            _ => return,
        };
        cx.stop_propagation();
        let Some(open) = self.picker.as_mut() else {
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
        if let Some(open) = self.picker.as_mut() {
            if open.drag.is_none() {
                open.told = false;
                self.commit_pick(window, cx);
            }
        }
    }

    /// Save the colour the picker put in force, if it has not been saved: what
    /// the end of a drag and the close of the picker do.
    pub(super) fn commit_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.picker.as_mut() else {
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
        let open = self.picker.as_ref()?;
        Some((open.which.label(), open.shown().hex()))
    }

    /// The panel for `which`, when the picker is open on it.
    pub(super) fn picker_panel(
        &self,
        which: AdjustedColour,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.picker.as_ref().filter(|open| open.which == which)?;
        // The pill was drawn before its dot could be pressed.
        let pill = self.appearance.pill_of(which)?;
        Some(panel(open, pill, tokens, window, cx))
    }
}
