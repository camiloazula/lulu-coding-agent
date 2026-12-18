//! The turn rail (`app.md` §7, §15, §16): a quiet column of dots at the
//! centre column's right edge, one a turn, that says where the reader is
//! in the session and walks its turns. It is the column's, not a view's: the
//! conversation and the Trace plane mount the same rail in the same place, so
//! it stays put when the switch is flipped, and each view only says which
//! turn is at the middle of what it shows and which are on screen
//! ([`Seen`]).
//!
//! - It is the dots alone, never on a ground: round, all one size (6 px at
//!   the default text size), on one vertical line, evenly spaced and centred
//!   down the content. The current turn's is in `text`, the others on screen
//!   in `muted`, the rest in `hint`; a turn that runs, waits on you or failed
//!   in its colour (the SDK says which, `agent::turn::trace::TurnStanding`).
//! - A long session tightens the spacing down to a floor, then shows a
//!   window of dots round the current turn, its open ends fading in steps.
//! - Under the pointer nothing grows and nothing is painted behind the
//!   dots: the dot under it takes `text`, and a short caption card beside it
//!   gives your message (up to two lines) over `2 of 7` and a fact of the
//!   turn, in the SDK's words (`Transcript::turn_summary`).
//! - A press on a dot goes to its turn (the plane reveals its frame, the
//!   list scrolls to its first row) and stops following; a drag scrubs. The
//!   rail never pans the plane, chooses a node, starts a window drag or
//!   takes the keyboard.
//!
//! Everything it places is a pure function of a few numbers ([`Layout`],
//! [`Seen::of`], [`ink`], [`caption_at`]); the rest draws them. Nothing here
//! animates: hover snaps, and the fade is stepped.

mod layout;
mod rail_shown;

use std::cell::Cell;
use std::rc::Rc;

use agent::turn::trace::TurnSummary;
use gpui_kit::{Context, MouseButton, MouseDownEvent, MouseMoveEvent, Window};

use super::trace::geometry::Rect;
use super::trace::CentreColumn as Shown;
use super::SessionView;
use crate::conversation::Conversation;
use crate::theme::space;
pub use layout::{
    caption_across, caption_at, caption_h, caption_hold, ink, CaptionEdge, Ink, Layout,
    RailMetrics, ReadingSpot, Recheck, Seen, Sight,
};
pub use rail_shown::said_of;
pub(super) use rail_shown::RailShown;

/// The fewest turns the rail is drawn for: one turn has nowhere to go.
pub const LEAST: usize = 2;

/// How many lines of a turn's message its caption shows, cut with `…`.
pub const CAPTION_LINES: usize = 2;

/// How many dots at an open end of the window fade, the end's the faintest.
pub const FADE: usize = 3;

/// The most dots the rail shows: odd, so the current turn sits in the
/// middle of the window. The rail is never taller than this many dots at
/// the floor, however long the session.
pub const WINDOW: usize = 41;

/// How far a transcript row's hover tint, and the rule of an opened work,
/// reach past the row's words: what the rail's zone at rest keeps clear of.
pub const ROW_REACH: f32 = space::SMALL;

/// A turn gone to by the rail, and where the view was once it got there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RailAim {
    turn: usize,
    at: Option<ReadingSpot>,
}

/// The rail as last drawn: what a pointer on it is read against.
#[derive(Debug, Clone, PartialEq)]
struct DrawnRail {
    layout: Layout,
    seen: Seen,
}

/// The session's rail: the turns summed up, and what the pointer does on it.
/// Everything here goes with the session ([`Self::reset`]).
pub struct RailState {
    /// Each turn in one line, the SDK's; those that ended are kept, the
    /// others read again when the conversation moves on.
    summaries: Rc<Vec<TurnSummary>>,
    /// The transcript's revision they were read at.
    read_at: Option<u64>,
    /// The pointer is on the rail.
    hovered: bool,
    /// The turn under the pointer.
    pointer: Option<usize>,
    /// A press on the rail is held: the pointer scrubs.
    scrubbing: bool,
    /// A turn the rail went to: the current one while the view stays.
    aim: Rc<Cell<Option<RailAim>>>,
    /// Where the content area is in the window, as last laid out.
    area: Rc<Cell<Option<Rect>>>,
    drawn: Option<DrawnRail>,
}

impl Default for RailState {
    fn default() -> Self {
        Self::new()
    }
}

impl RailState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            summaries: Rc::new(Vec::new()),
            read_at: None,
            hovered: false,
            pointer: None,
            scrubbing: false,
            aim: Rc::new(Cell::new(None)),
            area: Rc::new(Cell::new(None)),
            drawn: None,
        }
    }

    /// A new conversation: nothing read, nothing held.
    pub fn reset(&mut self) {
        *self = Self {
            area: self.area.clone(),
            ..Self::new()
        };
    }

    /// The turns as last read.
    #[must_use]
    pub fn summaries(&self) -> &[TurnSummary] {
        &self.summaries
    }

    /// The turn the rail marks as current, and the turns on screen, as last
    /// drawn; `None` when it was not drawn.
    #[must_use]
    pub fn seen(&self) -> Option<Seen> {
        self.drawn.as_ref().map(|drawn| drawn.seen.clone())
    }

    /// Where the dots were last drawn.
    #[must_use]
    pub fn layout(&self) -> Option<Layout> {
        self.drawn.as_ref().map(|drawn| drawn.layout.clone())
    }

    /// Whether the pointer is on the rail.
    #[must_use]
    pub const fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// The turn under the pointer; for a pin of what a frame writes.
    #[cfg(test)]
    pub(crate) const fn pointer(&self) -> Option<usize> {
        self.pointer
    }

    /// Whether a press on the rail is held: a scrub.
    #[must_use]
    pub const fn is_scrubbing(&self) -> bool {
        self.scrubbing
    }

    /// Read the turns again when the conversation moved on (`revision`):
    /// those that ended are kept, the others read again; nothing is read
    /// for a session too short for a rail.
    fn refresh(&mut self, conversation: &Conversation, revision: u64) {
        let count = conversation.turn_count();
        if count < LEAST {
            if !self.summaries.is_empty() {
                self.summaries = Rc::new(Vec::new());
            }
            self.read_at = None;
            return;
        }
        if self.read_at == Some(revision) && self.summaries.len() == count {
            return;
        }
        let mut summaries = (*self.summaries).clone();
        if summaries.len() > count {
            summaries.clear();
        }
        let kept = summaries
            .iter()
            .position(|summary| !summary.ended())
            .unwrap_or(summaries.len());
        summaries.truncate(kept);
        summaries.extend((kept..count).filter_map(|turn| conversation.turn_summary(turn)));
        self.summaries = Rc::new(summaries);
        self.read_at = Some(revision);
    }

    /// The turn the rail marks as current: the one it went to, while the
    /// view has not moved since and the turn is on screen; else the one at
    /// the middle. Where the view is now is `spot`.
    fn current(&self, seen: &Seen, spot: ReadingSpot) -> usize {
        match self.aim.get() {
            Some(aim) if aim.at.is_some_and(|at| at != spot) => {
                self.aim.set(None);
                seen.current
            }
            Some(aim) if seen.on_screen.contains(&aim.turn) => aim.turn,
            _ => seen.current,
        }
    }

    /// The rail marks turn `turn` (from 0) as current while it is on screen
    /// and the view has not moved since: it was gone to, or a stop of it was
    /// walked to.
    pub(super) fn mark(&self, turn: usize) {
        self.aim.set(Some(RailAim { turn, at: None }));
    }

    /// The turn under the pointer at `y` down the window, on the rail as it
    /// was last drawn.
    fn turn_at(&self, y: f32) -> Option<usize> {
        let (drawn, area) = (self.drawn.as_ref()?, self.area.get()?);
        Some(drawn.layout.turn_at(y - area.y))
    }

    /// The pointer came onto the rail (`on`), or left it; whether that
    /// changed what is drawn.
    fn hover(&mut self, on: bool) -> bool {
        if self.hovered != on {
            self.hovered = on;
            if !on {
                self.pointer = None;
            }
            return true;
        }
        false
    }

    /// The pointer passes over the rail on another drag's way: the rail is
    /// at rest. Whether that changed what is drawn.
    fn pass(&mut self) -> bool {
        if self.hovered || self.pointer.is_some() {
            self.hovered = false;
            self.pointer = None;
            return true;
        }
        false
    }

    /// The pointer is on the rail at `y`, its turn captioned: whether the
    /// rail came to be hovered, and whether the turn under it changed.
    fn point_at(&mut self, y: f32) -> (bool, bool) {
        let turn = self.turn_at(y);
        let came = !self.hovered;
        if came {
            self.hovered = true;
        }
        let moved = turn != self.pointer;
        if moved {
            self.pointer = turn;
        }
        (came, moved)
    }

    /// A press on the rail at `y`: its turn, held for a scrub; none off the
    /// dots.
    fn press(&mut self, y: f32) -> Option<usize> {
        let turn = self.turn_at(y)?;
        self.scrubbing = true;
        self.pointer = Some(turn);
        Some(turn)
    }

    /// The pointer moved to `y` with a press on the rail held (`left`, the
    /// button still down): the turn level with it, to be shown, when it is
    /// not the one gone to already. A move with nothing held ends the scrub.
    fn scrub(&mut self, y: f32, left: bool) -> Option<usize> {
        if !self.scrubbing {
            return None;
        }
        if !left {
            self.scrubbing = false;
            return None;
        }
        let turn = self.turn_at(y)?;
        (self.aim.get().map(|aim| aim.turn) != Some(turn)).then_some(turn)
    }

    /// The press is let go: the scrub is over.
    pub(super) const fn release(&mut self) {
        self.scrubbing = false;
    }

    /// The rail is not drawn (the pane or the room is in the centre
    /// column's place): what the pointer did on it is over, and it is at
    /// rest when it comes back.
    pub(super) fn put_away(&mut self) {
        self.hovered = false;
        self.pointer = None;
        self.scrubbing = false;
        self.drawn = None;
    }
}

impl SessionView {
    /// The session's turn rail, as it stands.
    #[must_use]
    pub fn rail_state(&self) -> &RailState {
        &self.rail
    }

    /// Go to turn `turn` (from 0) in the view that is on, as a press on its
    /// dot does: the plane brings the turn's frame into view, its top under
    /// the controls; the conversation scrolls to its first row. Either stops
    /// following, and the rail marks the turn as current until the view
    /// moves; for a scripted window too.
    pub fn go_to_turn(&mut self, turn: usize, cx: &mut Context<Self>) {
        self.rail.mark(turn);
        match self.view() {
            Shown::Trace => self.trace.reveal(turn),
            Shown::Chat => self.transcript.go_to_turn(turn, cx),
        }
        cx.notify();
    }

    /// A drag that did not begin on the rail is under way: a pan of the
    /// plane, the pane's edge. The rail shows no hover for it.
    fn other_drag(&self) -> bool {
        self.trace.is_held() || self.pane_resizing()
    }

    /// The pointer came onto the rail, or left it. A pointer that comes
    /// with another drag held is passing over it.
    fn rail_hover(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && self.other_drag() {
            return;
        }
        if self.rail.hover(on) {
            cx.notify();
        }
    }

    /// The pointer moved on the rail: the turn under it is captioned, and
    /// with the press held it is shown (a scrub). A move of another drag
    /// (a pan of the plane, the pane's edge) is that drag's, as if the rail
    /// were not there, and the rail stays at rest.
    fn rail_pointer(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trace_mouse_move(event, cx);
        self.drag_pane_edge(event, window, cx);
        let passing = self.other_drag() || (event.pressed_button.is_some() && !self.rail.scrubbing);
        if passing {
            if self.rail.pass() {
                cx.notify();
            }
            return;
        }
        let (came, moved) = self.rail.point_at(event.position.y.as_f32());
        if came {
            cx.notify();
        }
        if moved {
            cx.notify();
        }
        self.rail_scrub(event, cx);
    }

    /// A press on the rail at `event`: its turn is shown, and the press is
    /// held for a scrub. Never a press on the plane or the list (no pan, no
    /// choice, no keyboard), never a window drag.
    fn rail_press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(turn) = self.rail.press(event.position.y.as_f32()) else {
            return;
        };
        self.go_to_turn(turn, cx);
    }

    /// The pointer moved with a press on the rail held, on the rail or
    /// past it: the turn level with it is shown. A move with nothing held
    /// ends the scrub.
    pub(super) fn rail_scrub(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let left = event.pressed_button == Some(MouseButton::Left);
        if let Some(turn) = self.rail.scrub(event.position.y.as_f32(), left) {
            self.go_to_turn(turn, cx);
        }
    }
}

#[cfg(test)]
mod tests;
