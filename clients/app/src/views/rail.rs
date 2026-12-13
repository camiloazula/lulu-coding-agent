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
//!   in its colour (the SDK says which, `agent::turn::trace::Standing`).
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

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use agent::turn::trace::{Standing, TurnSummary};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, AnchoredPositionMode, AnyElement, App, Context,
    InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::trace::geometry::{self, Pt, Rect, View, CAPTION_GAP};
use super::trace::View as Shown;
use super::SessionView;
use crate::conversation::Conversation;
use crate::theme::{space, tokens, Colour, Slot, TextSize, Tokens, Type as _};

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
pub const ROW_REACH: f32 = space::S;

/// The rail's sizes at one text size: each from the chrome's letter (13 px
/// at the default size) or the space scale, so the rail grows with the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// A dot's row, the height a dot is centred in.
    pub thick: f32,
    /// A dot's diameter, every dot's: always even.
    pub dot: f32,
    /// What the rail's old ticks reached at rest, and what the hovered hit
    /// area is counted from: the widths the zone at rest, the gutter and the
    /// room are still counted from, so nothing outside the rail re-flows.
    pub reach: f32,
    pub reach_hover: f32,
    /// The most from one dot to the next, and the least before the rail
    /// shows a window of its turns.
    pub pitch: f32,
    pub floor: f32,
    /// The hit area's room round the dots.
    pub pad: f32,
    /// Kept free at the content's top and foot: a row of controls (the
    /// plane's zoom and Fit at its top, its `Follow` chip and the list's
    /// `Latest` at its foot).
    pub reserve: f32,
    /// From the column's right edge to the hit area's: clear of the list's
    /// scrollbar and of the pane's resize edge.
    pub right: f32,
    /// The caption, across: twenty-one of the chrome's letters.
    pub caption_w: f32,
}

impl Metrics {
    /// The sizes for text of `size`.
    #[must_use]
    pub fn at(size: TextSize) -> Self {
        let letter = Slot::Ui.size_at(size) / Slot::Ui.size_at(TextSize::DEFAULT);
        let scaled = |at_default: f32| (at_default * letter).round();
        // A dot's diameter is even, so its centre is on a whole pixel and
        // its edge stays crisp.
        let dot = |at_default: f32| (at_default * letter / 2.).round() * 2.;
        Self {
            thick: 2.,
            dot: dot(6.),
            reach: scaled(26.),
            reach_hover: scaled(32.),
            pitch: scaled(12.),
            floor: scaled(8.),
            pad: space::S,
            reserve: space::M + space::control(size) + space::S,
            right: Scrollbar::width().as_f32() + space::XS,
            caption_w: geometry::Metrics::letters(21., size),
        }
    }

    /// How wide the hit area under the pointer is (the ground, never
    /// painted): the [`reach_hover`](Self::reach_hover) and its room each
    /// side, the dots in its middle.
    #[must_use]
    pub fn ground_w(&self) -> f32 {
        self.reach_hover + 2. * self.pad
    }

    /// The zone that hears the pointer while it is not on the rail, across:
    /// the [`reach`](Self::reach) of the old current tick, 4 px before it
    /// and the room after it. Under the pointer the zone is the whole
    /// ground.
    #[must_use]
    pub fn rest_zone_w(&self) -> f32 {
        self.reach + space::XS + self.pad
    }

    /// The room the rail keeps at the column's right edge, across: what the
    /// plane places its content clear of when the rail is drawn.
    #[must_use]
    pub fn room(&self) -> f32 {
        self.right + self.ground_w() + space::S
    }

    /// The transcript's rows' right margin, from the column's right edge:
    /// the rail's zone at rest, from the scrollbar's clearance to 4 px
    /// before the old current tick, and the [`ROW_REACH`] of a row's hover
    /// tint past its words, so no dot lands on a row's words and the zone
    /// takes no row's pointer. It is kept in every session, with a rail or
    /// not, so nothing re-flows when a second turn begins.
    #[must_use]
    pub fn gutter(&self) -> f32 {
        self.right + self.rest_zone_w() + ROW_REACH
    }

    /// The narrowest caption worth showing: half its width.
    #[must_use]
    pub fn caption_least(&self) -> f32 {
        (self.caption_w / 2.).round()
    }

    /// The tallest the rail is: [`WINDOW`] dots at the floor.
    #[must_use]
    pub fn tallest(&self) -> f32 {
        (WINDOW - 1) as f32 * self.floor + self.thick
    }
}

/// Which turn holds the middle of what a view shows, and which turns are
/// (partly) on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub current: usize,
    pub on_screen: Range<usize>,
}

impl Seen {
    /// From what a view shows between `top` and `bottom`: each span a turn
    /// (from 0) and where it is down the view, in any order, several to a
    /// turn. The current turn is the one whose span holds the middle, else
    /// the one nearest it (the middle in a gap between two); `None` when no
    /// span is in view.
    #[must_use]
    pub fn of(
        spans: impl IntoIterator<Item = (usize, f32, f32)>,
        top: f32,
        bottom: f32,
    ) -> Option<Self> {
        let middle = f32::midpoint(top, bottom);
        let mut nearest: Option<(f32, usize)> = None;
        let mut on_screen: Option<Range<usize>> = None;
        for (turn, from, to) in spans {
            if to <= top || from >= bottom {
                continue;
            }
            on_screen = Some(match on_screen {
                Some(range) => range.start.min(turn)..range.end.max(turn + 1),
                None => turn..turn + 1,
            });
            let away = if middle < from {
                from - middle
            } else if middle > to {
                middle - to
            } else {
                0.
            };
            if nearest.is_none_or(|(best, _)| away < best) {
                nearest = Some((away, turn));
            }
        }
        Some(Self {
            current: nearest?.1,
            on_screen: on_screen?,
        })
    }

    /// Nothing measured yet: the last turn, alone.
    #[must_use]
    pub const fn last_of(count: usize) -> Self {
        let last = count.saturating_sub(1);
        Self {
            current: last,
            on_screen: last..last + 1,
        }
    }
}

/// Where the reader is in a view: the plane's pan, or the list's top row and
/// how far into it. A turn gone to by the rail stays the current one until
/// this moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spot {
    List(usize, f32),
}

/// What a view says again once it is laid out, for the rail's check:
/// [`Seen`] and [`Spot`] as the frame placed them.
pub type Recheck = Box<dyn FnOnce(&App) -> (Option<Seen>, Spot)>;

/// Where the dots are in the content, `area` (from its top left).
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// How many turns the session has.
    pub count: usize,
    /// The turns with a dot: all of them, or a window of a long session.
    pub shown: Range<usize>,
    /// The first dot's row's top.
    pub top: f32,
    /// From one dot's row's top to the next's.
    pub pitch: f32,
    /// A dot's row's height: a dot is centred on its row's middle.
    pub thick: f32,
    /// The line the dots' centres are on, across, in the middle of the
    /// ground.
    pub column: f32,
    /// The turn at the middle of the view: its dot never fades.
    pub current: usize,
    /// The zone that hears the pointer at rest, inside the transcript's
    /// gutter ([`Metrics::rest_zone_w`]).
    pub zone: Rect,
    /// The zone that hears the pointer while it is on the rail, wider than
    /// the one at rest. It is never painted.
    pub ground: Rect,
}

impl Layout {
    /// The dots of `count` turns in `area`, round `current`: as far apart
    /// as fits in the area and in [`Metrics::tallest`], at most the pitch and
    /// at least the floor; past the floor a window of at most [`WINDOW`]
    /// round `current`, or held where it starts at `keep` (while the pointer
    /// is on the rail, so the dots do not move under it). `None` for fewer
    /// than [`LEAST`] turns, or an area with no room for two.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn of(
        count: usize,
        current: usize,
        keep: Option<usize>,
        area: View,
        m: &Metrics,
    ) -> Option<Self> {
        if count < LEAST {
            return None;
        }
        let room = area.h - 2. * (m.reserve + m.pad) - m.thick;
        let ground_x = area.w - m.right - m.ground_w();
        if room < m.floor || ground_x < 0. {
            return None;
        }
        let room = room.min(m.tallest() - m.thick);
        let even = (room / (count - 1) as f32).floor();
        let (pitch, dots) = if even >= m.floor {
            (even.min(m.pitch), count)
        } else {
            // Truncation: whole dots that fit.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small count of dots, from a positive room"
            )]
            let fit = (room / m.floor).floor() as usize + 1;
            (m.floor, fit.min(count))
        };
        let most = count - dots;
        let start = keep
            .unwrap_or_else(|| current.saturating_sub(dots / 2))
            .min(most);
        let span = (dots - 1) as f32 * pitch + m.thick;
        let top = ((area.h - span) / 2.).round();
        let column = ground_x + m.ground_w() / 2.;
        let (y, h) = (top - m.pad, span + 2. * m.pad);
        Some(Self {
            count,
            shown: start..start + dots,
            top,
            pitch,
            thick: m.thick,
            column,
            current,
            zone: Rect {
                x: area.w - m.right - m.rest_zone_w(),
                y,
                w: m.rest_zone_w(),
                h,
            },
            ground: Rect {
                x: ground_x,
                y,
                w: m.ground_w(),
                h,
            },
        })
    }

    /// The top of turn `turn`'s dot's row, when it has a dot.
    #[must_use]
    pub fn y_of(&self, turn: usize) -> Option<f32> {
        self.shown
            .contains(&turn)
            .then(|| self.top + (turn - self.shown.start) as f32 * self.pitch)
    }

    /// The turn whose dot is nearest `y` down the area: between two dots
    /// the nearer, past either end of the rail its end's.
    #[must_use]
    pub fn turn_at(&self, y: f32) -> usize {
        let last = self.shown.len() - 1;
        let steps = ((y - self.top - self.thick / 2.) / self.pitch).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the dots shown first"
        )]
        let at = steps.clamp(0., last as f32) as usize;
        self.shown.start + at
    }

    /// How far turn `turn`'s dot fades: `Some(step)` within [`FADE`] dots
    /// of an open end of the window (0 at the end itself), `None` otherwise
    /// and in a rail that shows every turn. The current turn's dot never
    /// fades, even at an end of a window held under the pointer.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn fade(&self, turn: usize) -> Option<usize> {
        if !self.shown.contains(&turn) || turn == self.current {
            return None;
        }
        let from_start = turn - self.shown.start;
        let from_end = self.shown.end - 1 - turn;
        let start = (self.shown.start > 0 && from_start < FADE).then_some(from_start);
        let end = (self.shown.end < self.count && from_end < FADE).then_some(from_end);
        match (start, end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (one, other) => one.or(other),
        }
    }
}

/// What a dot is inked as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// The turn at the middle of the view.
    Current,
    /// Another turn on screen.
    Seen,
    /// A turn off screen.
    Rest,
    /// A turn that runs, waits on you, or failed: the colour wins over the
    /// greys, and over `text` under the pointer.
    Running,
    Waiting,
    Failed,
}

/// How a turn standing as `standing` is inked, `current` or `on_screen`.
#[must_use]
pub const fn ink(standing: Standing, current: bool, on_screen: bool) -> Ink {
    match standing {
        Standing::Running => Ink::Running,
        Standing::Waiting => Ink::Waiting,
        Standing::Failed => Ink::Failed,
        Standing::Quiet if current => Ink::Current,
        Standing::Quiet if on_screen => Ink::Seen,
        Standing::Quiet => Ink::Rest,
    }
}

impl Ink {
    /// Whether it is one of the greys, which the pointer's `text` replaces,
    /// and not a turn's own colour.
    #[must_use]
    pub const fn is_grey(self) -> bool {
        matches!(self, Self::Current | Self::Seen | Self::Rest)
    }

    /// Its colour.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub const fn colour(self, t: &Tokens) -> Colour {
        match self {
            Self::Current => t.text,
            Self::Seen => t.muted,
            Self::Rest => t.hint,
            Self::Running => t.accent,
            Self::Waiting => t.warn,
            Self::Failed => t.err,
        }
    }
}

/// How tall the caption of a turn is at most: its message at two lines (a
/// turn with none says `Turn N` on one) over its footer line.
#[must_use]
pub fn caption_h(message: bool, size: TextSize) -> f32 {
    let lines = if message { CAPTION_LINES } else { 1 };
    2. * space::M
        + 2.
        + lines as f32 * Slot::Ui.line_at(size)
        + space::XS
        + Slot::Meta.line_at(size)
}

/// How wide a caption is, in a rail whose ground is `ground`: as wide as it
/// is, or as the room left of the ground less a gap each side, so it never
/// covers the rail or leaves the column. `None` when that room is under
/// [`Metrics::caption_least`].
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn caption_across(ground: Rect, m: &Metrics) -> Option<f32> {
    let across = m.caption_w.min(ground.x - 2. * CAPTION_GAP);
    (across >= m.caption_least()).then_some(across)
}

/// Which edge of its box a caption holds to, when its words are shorter than
/// the tallest it can be ([`caption_h`]): the box's top when the box was held
/// at the area's top, its foot when held at the foot, else level with the dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Top,
    Middle,
    Foot,
}

/// Where a caption's box `high` tall has its top for the dot whose row is at
/// `y` in an area of `area`: its middle level with the dot, held between the
/// rows kept free at the area's top and foot (never over the controls there),
/// and which edge that held it to.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn caption_top(y: f32, high: f32, area: View, m: &Metrics) -> (f32, Hold) {
    let foot = (area.h - m.reserve - high).max(m.reserve);
    let top = y + m.thick / 2. - high / 2.;
    if top < m.reserve {
        (m.reserve, Hold::Top)
    } else if top > foot {
        (foot, Hold::Foot)
    } else {
        (top, Hold::Middle)
    }
}

/// Where a caption's box `high` tall sits for the dot whose row is at `y` of a
/// rail whose ground is `ground`, in an area of `area`, and how wide it is: to
/// the rail's left, its middle level with the dot, between the rows kept free
/// at the area's top and foot (never over the controls there), `CAPTION_GAP`
/// clear of the ground. `None` when there is no room ([`caption_across`]).
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn caption_at(y: f32, ground: Rect, high: f32, area: View, m: &Metrics) -> Option<(Pt, f32)> {
    let across = caption_across(ground, m)?;
    let left = ground.x - CAPTION_GAP - across;
    let (top, _) = caption_top(y, high, area, m);
    Some((
        Pt {
            x: left.round(),
            y: top.round(),
        },
        across.round(),
    ))
}

/// How a card shorter than its box holds in it: see [`Hold`].
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn caption_hold(y: f32, high: f32, area: View, m: &Metrics) -> Hold {
    caption_top(y, high, area, m).1
}

/// A turn gone to by the rail, and where the view was once it got there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Aim {
    turn: usize,
    at: Option<Spot>,
}

/// The rail as last drawn: what a pointer on it is read against.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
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
    aim: Rc<Cell<Option<Aim>>>,
    /// Where the content area is in the window, as last laid out.
    area: Rc<Cell<Option<Rect>>>,
    drawn: Option<Drawn>,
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
    fn current(&self, seen: &Seen, spot: Spot) -> usize {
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
        self.aim.set(Some(Aim { turn, at: None }));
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

/// The turn rail over a content area of the centre column, the conversation's
/// or the plane's (its parent, which it fills): `seen` is what the view
/// shows (`None` before it is laid out), `spot` where the reader is in it,
/// and `recheck` says both again once the frame is laid out, so the rail is
/// drawn once more when they changed. `None` for a session of fewer than
/// [`LEAST`] turns.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    ws: &mut SessionView,
    seen: Option<Seen>,
    spot: Spot,
    recheck: Option<Recheck>,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    // Not drawn at the frame before: no pointer is on it, whatever it
    // last heard.
    if ws.rail.drawn.is_none() {
        ws.rail.hovered = false;
        ws.rail.pointer = None;
    }
    let revision = ws.transcript.revision();
    ws.rail.refresh(&ws.conversation, revision);
    let summaries = ws.rail.summaries.clone();
    let count = summaries.len();
    if count < LEAST {
        ws.rail.drawn = None;
        ws.rail.hovered = false;
        ws.rail.pointer = None;
        return None;
    }
    let t = *tokens(cx);
    let m = Metrics::at(t.size);
    let raw = seen.unwrap_or_else(|| Seen::last_of(count));
    let seen = Seen {
        current: ws.rail.current(&raw, spot).min(count - 1),
        on_screen: raw.on_screen.start.min(count)..raw.on_screen.end.min(count),
    };
    // The dots hold still under a pointer on the rail.
    let held = ws.rail.hovered || ws.rail.scrubbing;
    let keep = ws
        .rail
        .drawn
        .as_ref()
        .filter(|_| held)
        .map(|drawn| drawn.layout.shown.start);
    let area = ws.rail.area.get();
    let layout = area.and_then(|area| {
        Layout::of(
            count,
            seen.current,
            keep,
            View {
                w: area.w,
                h: area.h,
            },
            &m,
        )
    });
    ws.rail.drawn = layout.clone().map(|layout| Drawn {
        layout,
        seen: seen.clone(),
    });
    if layout.is_none() {
        ws.rail.hovered = false;
        ws.rail.pointer = None;
    }
    let measure = measure(ws, raw, spot, recheck);
    let rail = layout.map(|layout| {
        let pointer = ws.rail.pointer.filter(|turn| layout.shown.contains(turn));
        let caption = pointer.zip(area).and_then(|(turn, area)| {
            let summary = summaries.get(turn)?;
            let y = layout.y_of(turn)?;
            caption(summary, count, y, &layout, area, &m, &t)
        });
        (
            dots(
                &summaries,
                &layout,
                &seen,
                pointer,
                ws.rail.hovered,
                &m,
                &t,
                cx,
            ),
            caption,
        )
    });
    let (zone, caption) = match rail {
        Some((zone, caption)) => (Some(zone), caption),
        None => (None, None),
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .child(measure)
            .children(zone)
            .children(caption)
            .into_any_element(),
    )
}

/// What learns where the content area is, once it is laid out, and checks
/// what the view shows against what the rail was drawn from: a change of
/// either draws the rail once more. A turn the rail just went to takes the
/// place the view came to as its own (`spot`, or what `recheck` says).
fn measure(ws: &SessionView, drawn: Seen, spot: Spot, recheck: Option<Recheck>) -> AnyElement {
    let (area, aim) = (ws.rail.area.clone(), ws.rail.aim.clone());
    canvas(
        move |bounds, window, cx| {
            let now = Rect {
                x: bounds.origin.x.as_f32(),
                y: bounds.origin.y.as_f32(),
                w: bounds.size.width.as_f32(),
                h: bounds.size.height.as_f32(),
            };
            let mut again = area.get() != Some(now);
            area.set(Some(now));
            let (seen, spot) = match recheck {
                Some(recheck) => recheck(cx),
                None => (None, spot),
            };
            if let Some(mut gone) = aim.get().filter(|aim| aim.at.is_none()) {
                gone.at = Some(spot);
                aim.set(Some(gone));
            }
            again |= seen.is_some_and(|seen| seen != drawn);
            if again {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// The dots on their zone, which is never painted: the wider ground's while
/// the pointer is on the rail, else the rest zone. A dot a turn shown, all
/// one size, each its turn's ink, faded near an open end; the one under the
/// pointer (`under`) in `text` unless its turn has a colour of its own.
#[expect(clippy::too_many_arguments, reason = "the rail's one drawing")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn dots(
    summaries: &[TurnSummary],
    layout: &Layout,
    seen: &Seen,
    under: Option<usize>,
    hovered: bool,
    m: &Metrics,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let zone = if hovered { layout.ground } else { layout.zone };
    let dots = layout.shown.clone().filter_map(|turn| {
        let summary = summaries.get(turn)?;
        let y = layout.y_of(turn)?;
        let current = turn == seen.current;
        let ink = ink(summary.standing, current, seen.on_screen.contains(&turn));
        let colour = match layout.fade(turn) {
            Some(step) => t.rail_fade(ink.colour(t), step),
            None => ink.colour(t),
        };
        let colour = if under == Some(turn) && ink.is_grey() {
            t.text
        } else {
            colour
        };
        // Centred on its row.
        Some(
            div()
                .id(("rail-tick", turn))
                .test_support()
                .aria_label(SharedString::from(summary.title.clone()))
                .aria_value(SharedString::from(summary.standing.words()))
                .aria_selected(current)
                .absolute()
                .left(px(layout.column - m.dot / 2. - zone.x))
                .top(px(y + layout.thick / 2. - m.dot / 2. - zone.y))
                .size(px(m.dot))
                .rounded_full()
                .bg(colour),
        )
    });
    div()
        .id("turn-rail")
        .test_support()
        .aria_label("Turns")
        .absolute()
        .left(px(zone.x))
        .top(px(zone.y))
        .w(px(zone.w))
        .h(px(zone.h))
        .cursor_pointer()
        // What is under it neither hovers nor takes a press; the wheel still
        // reaches the plane or the list.
        .block_mouse_except_scroll()
        .on_hover(cx.listener(|ws, on: &bool, _, cx| ws.rail_hover(*on, cx)))
        .on_mouse_move(cx.listener(|ws, event: &MouseMoveEvent, window, cx| {
            ws.rail_pointer(event, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, event: &MouseDownEvent, window, cx| {
                // Not the plane's or the list's: no pan, no choice, and
                // nothing under it takes the keyboard.
                cx.stop_propagation();
                window.prevent_default();
                ws.rail_press(event, cx);
            }),
        )
        // A release over it ends whatever was held: the scrub, the pane's
        // edge, a pan of the plane (none of their own listeners hear it
        // here); a release anywhere else ends the scrub.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _, _, cx| {
                ws.rail.release();
                ws.drop_pane_edge(cx);
                ws.trace_mouse_up(cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|ws, _, _, _| ws.rail.release()),
        )
        .children(dots)
        .into_any_element()
}

/// The caption of `summary`'s turn (the `count`th is the last) beside its
/// dot at `y`: a short card, to the dot's left and level with it, with your
/// message in `text` (the first line, two lines at most, cut with `…`; a
/// turn nobody asked for says `Turn N` in `muted`) over a footer in `muted`:
/// `N of M` at the left and, at the right, the SDK's word for a turn that
/// failed or waits on you in its colour, else the facts of its title after
/// `Turn N` (`1.2s · 19k → 140`). It takes no press and no hover; a column
/// too narrow for it shows none.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn caption(
    summary: &TurnSummary,
    count: usize,
    y: f32,
    layout: &Layout,
    area: Rect,
    m: &Metrics,
    t: &Tokens,
) -> Option<AnyElement> {
    let message = !summary.message.is_empty();
    let h = caption_h(message, t.size);
    let (at, across) = caption_at(
        y,
        layout.ground,
        h,
        View {
            w: area.w,
            h: area.h,
        },
        m,
    )?;
    let said = said_of(summary.standing);
    let label = match said {
        Some(words) => format!("{}{}{words}", summary.title, agent::present::FACT_SEPARATOR),
        None => summary.title.clone(),
    };
    let words = if message {
        message_words(&summary.message, t)
    } else {
        div()
            .slot(Slot::Ui, t)
            .text_color(t.muted)
            .truncate()
            .child(SharedString::from(format!("Turn {}", summary.n)))
    };
    let right: Option<(&str, Colour)> = match said {
        Some(words) => Some((words, ink(summary.standing, false, false).colour(t))),
        None => facts_of(&summary.title).map(|facts| (facts, t.muted)),
    };
    let foot = h_flex()
        .min_w_0()
        .justify_between()
        .gap(px(space::M))
        .slot(Slot::Meta, t)
        .text_color(t.muted)
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .child(SharedString::from(format!("{} of {count}", summary.n))),
        )
        .when_some(right, |foot, (words, colour)| {
            foot.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colour)
                    .child(SharedString::from(words.to_string())),
            )
        });
    let card = super::trace::card_look(v_flex(), t)
        .id("rail-caption")
        .test_support()
        .aria_label(SharedString::from(label))
        .aria_value(SharedString::from(summary.message.clone()))
        .w(px(across))
        .gap(px(space::XS))
        .child(words)
        .child(foot);
    // The card is as tall as its words, in a box the tallest it can be: level
    // with the dot whether its message takes one line or two, and at the
    // edge the box was held to when it was held (so never below its dot).
    let held = v_flex().w(px(across)).h(px(h));
    let held = match caption_hold(
        y,
        h,
        View {
            w: area.w,
            h: area.h,
        },
        m,
    ) {
        Hold::Top => held,
        Hold::Middle => held.justify_center(),
        Hold::Foot => held.justify_end(),
    }
    .child(card);
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .position(point(px(at.x), px(at.y)))
                .child(held),
        )
        .into_any_element(),
    )
}

/// A turn's message in a caption: `text`, at most [`CAPTION_LINES`] lines,
/// the last cut with `…` (`line_clamp` alone cuts with none).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn message_words(message: &str, t: &Tokens) -> gpui_kit::Div {
    div()
        .slot(Slot::Ui, t)
        .text_color(t.text)
        .line_clamp(CAPTION_LINES)
        .text_ellipsis()
        .child(SharedString::from(message.to_string()))
}

/// The facts of a turn's title after its `Turn N`: `1.2s · 19k → 140`; none
/// for a title that is only that.
fn facts_of(title: &str) -> Option<&str> {
    title
        .split_once(agent::present::FACT_SEPARATOR)
        .map(|(_, facts)| facts)
        .filter(|facts| !facts.is_empty())
}

/// What a caption's footer says of a turn standing as `standing`, in place
/// of its facts: the SDK's words for a turn that waits on you or failed;
/// nothing for a quiet turn, or one that runs (its title says `running`).
#[must_use]
pub const fn said_of(standing: Standing) -> Option<&'static str> {
    match standing {
        Standing::Waiting | Standing::Failed => Some(standing.words()),
        Standing::Running | Standing::Quiet => None,
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// A table of the pointer's steps on a rail not drawn, and what changed.
    #[test]
    fn the_pointer_on_the_rail_changes_it_once() {
        let mut rail = RailState::new();
        assert!(rail.hover(true) && !rail.hover(true));
        assert!(rail.is_hovered());
        assert!(rail.pass() && !rail.pass());
        assert!(rail.scrub(0., true).is_none(), "nothing is held");
        assert!(rail.press(0.).is_none(), "not drawn: no dot");
        assert!(rail.hover(true));
        rail.put_away();
        assert!(!rail.is_hovered() && !rail.is_scrubbing());
        rail.release();
        assert!(!rail.is_scrubbing());
    }

    fn m() -> Metrics {
        Metrics::at(TextSize::DEFAULT)
    }

    const AREA: View = View { w: 900., h: 600. };

    /// At the default size: every dot is 6 px, 12 px apart with an 8 px
    /// floor; every size grows with the text, and the floor always clears
    /// the dot, so dots never touch. The gutter and the room are what the
    /// old ticks took, at every size.
    #[test]
    fn the_sizes_follow_the_text() {
        let m = m();
        assert_eq!((m.dot, m.pitch, m.floor), (6., 12., 8.));
        assert_eq!(m.gutter(), 66., "the transcript's right margin");
        assert_eq!(m.room(), 76., "the plane's room");
        assert_eq!(m.ground_w(), 48.);
        assert_eq!(m.caption_w, 274.);
        assert!(Metrics::at(TextSize::MAX).gutter() > m.gutter());
        let (small, large) = (Metrics::at(TextSize::MIN), Metrics::at(TextSize::MAX));
        assert!(small.dot <= m.dot && m.dot <= large.dot);
        assert!(small.pitch <= m.pitch && m.pitch < large.pitch);
        assert!(small.caption_w < m.caption_w && m.caption_w < large.caption_w);
        for m in [small, m, large] {
            assert!(m.dot < m.floor && m.floor <= m.pitch, "{m:?}: no overlap");
            assert!(
                m.right >= Scrollbar::width().as_f32(),
                "clear of the scrollbar"
            );
        }
    }

    /// Nothing outside the rail reflows: the gutter and the room are what
    /// the old ticks' reach, 26 px and 32 px grown at the default size, made
    /// them, at every text size.
    #[test]
    fn the_gutter_and_the_room_are_what_they_were() {
        for px in TextSize::RANGE {
            let size = TextSize::new(px).expect("in range");
            let m = Metrics::at(size);
            let letter = Slot::Ui.size_at(size) / Slot::Ui.size_at(TextSize::DEFAULT);
            let right = Scrollbar::width().as_f32() + space::XS;
            let reach = (26. * letter).round();
            let grown = (32. * letter).round();
            assert_eq!(
                m.gutter(),
                right + reach + space::XS + space::S + ROW_REACH,
                "{px} px text: the gutter"
            );
            assert_eq!(
                m.room(),
                right + grown + 2. * space::S + space::S,
                "{px} px: the room"
            );
        }
    }

    /// Every dot's diameter is an even number of pixels at every text size,
    /// so its centre is on a whole pixel and it draws crisp.
    #[test]
    fn the_diameter_is_even_at_every_size() {
        for px in TextSize::RANGE {
            let m = Metrics::at(TextSize::new(px).expect("in range"));
            assert!(m.dot > 0. && m.dot % 2. == 0., "{px} px text: {}", m.dot);
            assert!(m.caption_w % 2. == 0., "{px} px text: {}", m.caption_w);
            assert!(m.dot < m.floor, "{px} px text: dots clear each other");
        }
    }

    /// At every text size the rail at rest lies wholly inside the rows'
    /// gutter, its zone too, and clear of the rows' hover boxes (which
    /// reach 8 px past the words); its zone is clear of the scrollbar.
    #[test]
    fn the_rail_at_rest_lies_inside_the_gutter() {
        for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
            let m = Metrics::at(size);
            let layout = Layout::of(5, 2, None, AREA, &m).unwrap();
            let rows_reach = AREA.w - m.gutter() + ROW_REACH;
            assert!(
                layout.zone.x >= rows_reach,
                "{size:?}: the zone at {}",
                layout.zone.x
            );
            assert!(
                layout.column - m.dot / 2. > layout.zone.x,
                "{size:?}: the dot in its zone"
            );
            assert!(
                layout.column + m.dot / 2. < layout.zone.right(),
                "{size:?}: the dot in its zone's right"
            );
            assert!(layout.zone.right() <= AREA.w - Scrollbar::width().as_f32());
            assert!(layout.ground.right() <= AREA.w - Scrollbar::width().as_f32());
            assert!(
                layout.ground.x < layout.zone.x,
                "{size:?}: under the pointer the hit area is wider"
            );
        }
    }

    /// A few turns are 12 px apart, centred down the area, their centres on
    /// one line clear of the scrollbar; one turn has no rail.
    #[test]
    fn a_few_turns_are_evenly_spaced_and_centred() {
        let m = m();
        assert!(Layout::of(1, 0, None, AREA, &m).is_none(), "one turn");
        let layout = Layout::of(5, 2, None, AREA, &m).unwrap();
        assert_eq!(layout.shown, 0..5);
        assert_eq!(layout.pitch, 12.);
        let span = 4. * 12. + 2.;
        assert_eq!(layout.top, ((AREA.h - span) / 2.).round());
        assert_eq!(layout.y_of(1), Some(layout.top + 12.));
        assert!(layout.zone.right() <= AREA.w - Scrollbar::width().as_f32());
        assert_eq!(layout.column, layout.ground.x + layout.ground.w / 2.);
        assert!(layout.zone.y >= m.reserve, "under the controls");
        assert!(layout.zone.bottom() <= AREA.h - m.reserve, "over the foot");
        assert_eq!(layout.fade(0), None, "nothing fades in a whole rail");
    }

    /// The current turn's dot never fades, even at the open end of a
    /// window held under the pointer, or in a very short area.
    #[test]
    fn the_current_dot_never_fades() {
        let m = m();
        let held = Layout::of(400, 10, Some(10), AREA, &m).unwrap();
        assert_eq!(held.shown.start, 10, "held where it starts");
        assert_eq!(held.fade(10), None, "current, at the open end");
        assert_eq!(held.fade(11), Some(1));
        let short = Layout::of(400, 50, None, View { w: 900., h: 140. }, &m).unwrap();
        assert!(short.shown.len() < 2 * FADE, "{:?}", short.shown);
        assert_eq!(short.fade(50), None);
    }

    /// The spacing tightens as turns come, down to the floor; past it the
    /// rail is a window round the current turn, which it follows, its open
    /// ends fading in three steps.
    #[test]
    fn a_long_session_tightens_then_shows_a_window() {
        let m = m();
        let short = Layout::of(12, 0, None, AREA, &m).unwrap();
        assert_eq!(short.pitch, m.pitch, "a few turns keep their spacing");
        let tight = Layout::of(30, 0, None, AREA, &m).unwrap();
        assert!(tight.pitch < m.pitch && tight.pitch >= m.floor);
        assert_eq!(tight.shown, 0..30);
        assert!(29. * tight.pitch + m.thick <= m.tallest());

        let long = Layout::of(400, 200, None, AREA, &m).unwrap();
        assert_eq!(long.pitch, m.floor);
        assert_eq!(
            long.shown,
            180..221,
            "a window of 41, the current turn in its middle"
        );
        // Never taller than the window, however long the session or tall
        // the area.
        for count in [2, 30, 41, 42, 400] {
            let tall = View { w: 900., h: 2_000. };
            let layout = Layout::of(count, count / 2, None, tall, &m).unwrap();
            let span = (layout.shown.len() - 1) as f32 * layout.pitch + m.thick;
            assert!(
                span <= m.tallest() && layout.shown.len() <= WINDOW,
                "{count}"
            );
        }
        assert!(long.shown.start > 0 && long.shown.end < 400);
        assert_eq!(long.fade(long.shown.start), Some(0), "the end faintest");
        assert_eq!(long.fade(long.shown.start + 2), Some(2));
        assert_eq!(long.fade(long.shown.start + 3), None);
        assert_eq!(long.fade(long.shown.end - 1), Some(0));
        assert_eq!(long.fade(200), None);
        // At the session's start the window starts there: no fade at the
        // top, which is not open.
        let first = Layout::of(400, 0, None, AREA, &m).unwrap();
        assert_eq!(first.shown.start, 0);
        assert_eq!(first.fade(0), None);
        assert_eq!(first.fade(first.shown.end - 1), Some(0));
        // And at its end, the window ends there.
        let last = Layout::of(400, 399, None, AREA, &m).unwrap();
        assert_eq!(last.shown.end, 400);
        // Held where it starts while the pointer is on it.
        let held = Layout::of(400, 399, Some(10), AREA, &m).unwrap();
        assert_eq!(held.shown.start, 10);
    }

    /// A pointer's place is the nearest dot's turn: between two the
    /// nearer, past either end the end's, in a window from its start.
    #[test]
    fn a_pointer_finds_the_nearest_dot() {
        let m = m();
        let layout = Layout::of(5, 0, None, AREA, &m).unwrap();
        let at = |turn: usize| layout.y_of(turn).unwrap() + 1.;
        assert_eq!(layout.turn_at(at(3)), 3);
        assert_eq!(layout.turn_at(at(1) + 5.), 1, "nearer the first");
        assert_eq!(layout.turn_at(at(1) + 7.), 2, "nearer the second");
        assert_eq!(layout.turn_at(-100.), 0, "over the rail");
        assert_eq!(layout.turn_at(5_000.), 4, "under it");
        let long = Layout::of(400, 200, None, AREA, &m).unwrap();
        assert_eq!(long.turn_at(0.), long.shown.start);
        assert_eq!(long.turn_at(AREA.h), long.shown.end - 1);
        let mid = long.y_of(200).unwrap() + 1.;
        assert_eq!(long.turn_at(mid), 200);
    }

    /// The current turn is the one at the view's middle (the nearer across
    /// a gap), and every turn met by the view is on screen.
    #[test]
    fn the_middle_turn_is_current_and_the_met_ones_on_screen() {
        // Turn 2's rows hold the middle of a view from 0 to 600.
        let spans = [
            (1, -80., 120.),
            (2, 130., 200.),
            (2, 200., 380.),
            (3, 390., 700.),
        ];
        let seen = Seen::of(spans, 0., 600.).unwrap();
        assert_eq!(seen.current, 2);
        assert_eq!(seen.on_screen, 1..4);
        // A gap at the middle: the nearer.
        let gap = [(0, 0., 280.), (1, 330., 600.)];
        assert_eq!(Seen::of(gap, 0., 600.).unwrap().current, 0);
        let gap = [(0, 0., 260.), (1, 310., 600.)];
        assert_eq!(Seen::of(gap, 0., 600.).unwrap().current, 1);
        // What is out of view does not count; nothing in view is nothing.
        let out = [(0, -300., -10.), (4, 0., 600.), (5, 610., 900.)];
        assert_eq!(
            Seen::of(out, 0., 600.),
            Some(Seen {
                current: 4,
                on_screen: 4..5
            })
        );
        assert_eq!(Seen::of([(0, -300., -10.)], 0., 600.), None);
    }

    /// The SDK's standing inks a dot and wins over the greys: the current
    /// turn is `text`, the others on screen `muted`, the rest `hint`.
    #[test]
    fn a_dot_is_inked_by_its_standing_then_by_where_it_is() {
        let t = Tokens::dark();
        assert_eq!(ink(Standing::Quiet, true, true).colour(&t), t.text);
        assert_eq!(ink(Standing::Quiet, false, true).colour(&t), t.muted);
        assert_eq!(ink(Standing::Quiet, false, false).colour(&t), t.hint);
        for current in [true, false] {
            assert_eq!(ink(Standing::Running, current, true).colour(&t), t.accent);
            assert_eq!(ink(Standing::Waiting, current, false).colour(&t), t.warn);
            assert_eq!(ink(Standing::Failed, current, true).colour(&t), t.err);
        }
    }

    /// The caption sits to the rail's left, level with its dot, inside the
    /// column and between the rows kept free at the top and foot.
    #[test]
    fn the_caption_sits_left_of_the_rail_and_inside() {
        let m = m();
        let layout = Layout::of(5, 0, None, AREA, &m).unwrap();
        let h = caption_h(true, TextSize::DEFAULT);
        let y = layout.y_of(2).unwrap();
        let (at, w) = caption_at(y, layout.ground, h, AREA, &m).unwrap();
        assert_eq!(w, m.caption_w, "its own width where there is room");
        assert_eq!(at.x + w + CAPTION_GAP, layout.ground.x, "to its left");
        assert!((at.y + h / 2. - (y + 1.)).abs() <= 1., "level with the dot");
        // At the top and the foot of a short area: held between the rows
        // kept free.
        let short = View { w: 900., h: 200. };
        let (top, _) = caption_at(-50., layout.ground, h, short, &m).unwrap();
        assert_eq!(top.y, m.reserve);
        let tall = View { w: 900., h: 400. };
        let (foot, _) = caption_at(500., layout.ground, h, tall, &m).unwrap();
        assert_eq!(foot.y + h, 400. - m.reserve);
    }

    /// In the narrowest column at the largest text size the caption gives
    /// up width, never covering the rail or leaving the column; with less
    /// room than half its width it is not shown.
    #[test]
    fn a_narrow_column_narrows_the_caption_or_drops_it() {
        let m = Metrics::at(TextSize::MAX);
        let least = View { w: 360., h: 600. };
        let layout = Layout::of(5, 0, None, least, &m).unwrap();
        let h = caption_h(true, TextSize::MAX);
        let y = layout.y_of(1).unwrap();
        let (at, w) = caption_at(y, layout.ground, h, least, &m).unwrap();
        assert!(w < m.caption_w, "narrowed: {w} of {}", m.caption_w);
        assert!(at.x >= CAPTION_GAP, "inside the column");
        assert!(
            at.x + w + CAPTION_GAP <= layout.ground.x,
            "clear of the rail"
        );
        let narrower = View { w: 220., h: 600. };
        let layout = Layout::of(5, 0, None, narrower, &m).unwrap();
        let y = layout.y_of(1).unwrap();
        assert_eq!(caption_at(y, layout.ground, h, narrower, &m), None);
    }

    /// A message that runs past its two lines is cut with `…`: GPUI draws the
    /// mark only for an element that has a text overflow, and `line_clamp`
    /// alone sets none.
    #[test]
    fn a_long_message_is_cut_with_an_ellipsis() {
        let t = Tokens::dark();
        let mut words = message_words("a long message", &t);
        let style = words.text_style();
        assert_eq!(style.line_clamp, Some(CAPTION_LINES));
        let overflow = format!("{:?}", style.text_overflow);
        assert!(
            overflow.contains("Truncate") && overflow.contains('…'),
            "cut with an ellipsis: {overflow}"
        );
    }

    /// A card shorter than its box holds to the box's top when the box was
    /// held at the area's top (a dot near it), to its foot when held at the
    /// foot, and is level with the dot otherwise: never below its dot.
    #[test]
    fn a_short_card_holds_to_the_edge_its_box_was_held_at() {
        let m = m();
        let h = caption_h(true, TextSize::DEFAULT);
        let layout = Layout::of(5, 0, None, AREA, &m).unwrap();
        let hold = |y: f32, area: View| caption_hold(y, h, area, &m);
        let mid = layout.y_of(2).unwrap();
        assert_eq!(hold(mid, AREA), Hold::Middle);
        // A dot whose level box would reach into the rows kept free at the top.
        let near = m.reserve + 2.;
        assert_eq!(hold(near, AREA), Hold::Top);
        let (top, _) = caption_at(near, layout.ground, h, AREA, &m).unwrap();
        assert_eq!(top.y, m.reserve, "the box is held at the top");
        // A one-line card is a line shorter than its box: centred it would
        // start half a line below the box's top, under its dot; held to the
        // top it starts at the box's top, level with or above the dot.
        let line = Slot::Ui.line_at(TextSize::DEFAULT);
        assert!(top.y + line / 2. > near, "a centred card starts too low");
        assert!(top.y <= near, "held to the top it does not");
        let tall = View { w: 900., h: 400. };
        assert_eq!(hold(500., tall), Hold::Foot);
        assert_eq!(hold(200., tall), Hold::Middle);
    }

    /// A caption's footer says a turn failed or waits on you, in the SDK's
    /// words; a running turn's title says it, and a quiet turn says nothing
    /// there but its facts.
    #[test]
    fn a_caption_says_a_failed_or_waiting_turn() {
        assert_eq!(said_of(Standing::Failed), Some("failed"));
        assert_eq!(said_of(Standing::Waiting), Some("waiting on you"));
        assert_eq!(said_of(Standing::Running), None);
        assert_eq!(said_of(Standing::Quiet), None);
        let t = Tokens::dark();
        assert_eq!(ink(Standing::Failed, false, false).colour(&t), t.err);
        assert_eq!(ink(Standing::Waiting, false, false).colour(&t), t.warn);
    }

    /// The footer's facts are the title's after `Turn N`, whole; a title that
    /// is only the number has none.
    #[test]
    fn the_facts_follow_the_turns_number() {
        assert_eq!(
            facts_of("Turn 3 · 1.2s · 19k → 140"),
            Some("1.2s · 19k → 140")
        );
        assert_eq!(facts_of("Turn 5 · running"), Some("running"));
        assert_eq!(facts_of("Turn 2"), None);
        assert_eq!(facts_of("Turn 2 · "), None);
    }

    /// Only the greys give way to `text` under the pointer: a turn's own
    /// colour (running, waiting, failed) stays.
    #[test]
    fn only_a_grey_dot_takes_text_under_the_pointer() {
        for (standing, current, on_screen, grey) in [
            (Standing::Quiet, true, true, true),
            (Standing::Quiet, false, true, true),
            (Standing::Quiet, false, false, true),
            (Standing::Running, false, true, false),
            (Standing::Waiting, true, true, false),
            (Standing::Failed, false, false, false),
        ] {
            assert_eq!(ink(standing, current, on_screen).is_grey(), grey);
        }
    }

    /// The caption is short: its message takes at most two lines over one
    /// footer line, a turn with no message one line less; about 270 px wide
    /// at the default size, and never wider than the room left of the rail.
    #[test]
    fn the_caption_is_short() {
        let size = TextSize::DEFAULT;
        let (long, none) = (caption_h(true, size), caption_h(false, size));
        assert_eq!(
            long - none,
            Slot::Ui.line_at(size),
            "a second line of the message"
        );
        assert!(long < 100., "two lines and a footer, in a card: {long} px");
        assert!((260. ..=280.).contains(&m().caption_w));
        let layout = Layout::of(5, 0, None, AREA, &m()).unwrap();
        assert_eq!(caption_across(layout.ground, &m()), Some(m().caption_w));
    }

    /// A turn the rail went to is current while the view stays where it
    /// came to and the turn is on screen; a move gives the middle back.
    #[test]
    fn a_turn_gone_to_stays_current_until_the_view_moves() {
        let state = RailState::new();
        let seen = Seen {
            current: 5,
            on_screen: 2..7,
        };
        let here = Spot::List(10, 0.);
        assert_eq!(state.current(&seen, here), 5);
        state.aim.set(Some(Aim { turn: 3, at: None }));
        assert_eq!(state.current(&seen, here), 3, "on its way");
        state.aim.set(Some(Aim {
            turn: 3,
            at: Some(here),
        }));
        assert_eq!(state.current(&seen, here), 3, "the view stayed");
        let off = Seen {
            current: 5,
            on_screen: 4..7,
        };
        assert_eq!(state.current(&off, here), 5, "no longer on screen");
        assert_eq!(state.current(&seen, Spot::List(11, 0.)), 5, "it moved");
        assert_eq!(state.aim.get(), None);
        assert_eq!(state.current(&seen, here), 5);
    }
}
