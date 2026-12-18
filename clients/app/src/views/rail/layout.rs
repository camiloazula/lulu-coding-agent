//! Where the rail puts things: its sizes at a text size ([`RailMetrics`]),
//! what the view shows ([`Seen`], [`ReadingSpot`]), where each dot sits and
//! which fade ([`Layout`]), the ink a dot takes ([`ink`]), and where a
//! caption card stands beside its dot ([`caption_at`]). Pure functions of a
//! few numbers; `rail_shown.rs` draws them.

use std::ops::Range;

use agent::turn::trace::TurnStanding;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::App;

use super::{CAPTION_LINES, FADE, LEAST, ROW_REACH, WINDOW};
use crate::theme::{space, Colour, TextRole, TextSize, Tokens};
use crate::views::trace::geometry::{self, Pt, Rect, Viewport, CAPTION_GAP};

/// The rail's sizes at one text size: each from the chrome's letter (13 px
/// at the default size) or the space scale, so the rail grows with the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailMetrics {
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

impl RailMetrics {
    /// The sizes for text of `size`.
    #[must_use]
    pub fn at(size: TextSize) -> Self {
        let letter = TextRole::Ui.size_at(size) / TextRole::Ui.size_at(TextSize::DEFAULT);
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
            pad: space::SMALL,
            reserve: space::MEDIUM + space::control(size) + space::SMALL,
            right: Scrollbar::width().as_f32() + space::XS,
            caption_w: geometry::TraceMetrics::letters(21., size),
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
        self.right + self.ground_w() + space::SMALL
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
pub enum ReadingSpot {
    List(usize, f32),
}

/// What a view says again once it is laid out, for the rail's check:
/// [`Seen`] and [`ReadingSpot`] as the frame placed them.
pub type Recheck = Box<dyn FnOnce(&App) -> (Option<Seen>, ReadingSpot)>;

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
    /// gutter ([`RailMetrics::rest_zone_w`]).
    pub zone: Rect,
    /// The zone that hears the pointer while it is on the rail, wider than
    /// the one at rest. It is never painted.
    pub ground: Rect,
}

impl Layout {
    /// The dots of `count` turns in `area`, round `current`: as far apart
    /// as fits in the area and in [`RailMetrics::tallest`], at most the pitch and
    /// at least the floor; past the floor a window of at most [`WINDOW`]
    /// round `current`, or held where it starts at `keep` (while the pointer
    /// is on the rail, so the dots do not move under it). `None` for fewer
    /// than [`LEAST`] turns, or an area with no room for two.
    #[must_use]
    pub fn of(
        count: usize,
        current: usize,
        keep: Option<usize>,
        area: Viewport,
        metrics: &RailMetrics,
    ) -> Option<Self> {
        if count < LEAST {
            return None;
        }
        let room = area.height - 2. * (metrics.reserve + metrics.pad) - metrics.thick;
        let ground_x = area.width - metrics.right - metrics.ground_w();
        if room < metrics.floor || ground_x < 0. {
            return None;
        }
        let room = room.min(metrics.tallest() - metrics.thick);
        let even = (room / (count - 1) as f32).floor();
        let (pitch, dots) = if even >= metrics.floor {
            (even.min(metrics.pitch), count)
        } else {
            // Truncation: whole dots that fit.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small count of dots, from a positive room"
            )]
            let fit = (room / metrics.floor).floor() as usize + 1;
            (metrics.floor, fit.min(count))
        };
        let most = count - dots;
        let start = keep
            .unwrap_or_else(|| current.saturating_sub(dots / 2))
            .min(most);
        let span = (dots - 1) as f32 * pitch + metrics.thick;
        let top = ((area.height - span) / 2.).round();
        let column = ground_x + metrics.ground_w() / 2.;
        let (y, height) = (top - metrics.pad, span + 2. * metrics.pad);
        Some(Self {
            count,
            shown: start..start + dots,
            top,
            pitch,
            thick: metrics.thick,
            column,
            current,
            zone: Rect {
                x: area.width - metrics.right - metrics.rest_zone_w(),
                y,
                width: metrics.rest_zone_w(),
                height,
            },
            ground: Rect {
                x: ground_x,
                y,
                width: metrics.ground_w(),
                height,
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
    pub fn fade(&self, turn: usize) -> Option<usize> {
        if !self.shown.contains(&turn) || turn == self.current {
            return None;
        }
        let from_start = turn - self.shown.start;
        let from_end = self.shown.end - 1 - turn;
        let start = (self.shown.start > 0 && from_start < FADE).then_some(from_start);
        let end = (self.shown.end < self.count && from_end < FADE).then_some(from_end);
        match (start, end) {
            (Some(first), Some(second)) => Some(first.min(second)),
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

/// Where a turn is to the reader: the current turn, and whether it is on
/// screen. The default is neither, a turn off screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sight {
    /// The turn the reader is at.
    pub current: bool,
    /// A turn the transcript shows now.
    pub on_screen: bool,
}

/// How a turn standing as `standing` is inked, where `sight` says it is.
#[must_use]
pub const fn ink(standing: TurnStanding, sight: Sight) -> Ink {
    match standing {
        TurnStanding::Running => Ink::Running,
        TurnStanding::Waiting => Ink::Waiting,
        TurnStanding::Failed => Ink::Failed,
        TurnStanding::Quiet if sight.current => Ink::Current,
        TurnStanding::Quiet if sight.on_screen => Ink::Seen,
        TurnStanding::Quiet => Ink::Rest,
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
    pub const fn colour(self, tokens: &Tokens) -> Colour {
        match self {
            Self::Current => tokens.text,
            Self::Seen => tokens.muted,
            Self::Rest => tokens.hint,
            Self::Running => tokens.accent,
            Self::Waiting => tokens.warn,
            Self::Failed => tokens.err,
        }
    }
}

/// How tall the caption of a turn is at most: its message at two lines (a
/// turn with none says `Turn N` on one) over its footer line.
#[must_use]
pub fn caption_h(message: bool, size: TextSize) -> f32 {
    let lines = if message { CAPTION_LINES } else { 1 };
    2. * space::MEDIUM
        + 2.
        + lines as f32 * TextRole::Ui.line_at(size)
        + space::XS
        + TextRole::Meta.line_at(size)
}

/// How wide a caption is, in a rail whose ground is `ground`: as wide as it
/// is, or as the room left of the ground less a gap each side, so it never
/// covers the rail or leaves the column. `None` when that room is under
/// [`RailMetrics::caption_least`].
#[must_use]
pub fn caption_across(ground: Rect, metrics: &RailMetrics) -> Option<f32> {
    let across = metrics.caption_w.min(ground.x - 2. * CAPTION_GAP);
    (across >= metrics.caption_least()).then_some(across)
}

/// Which edge of its box a caption holds to, when its words are shorter than
/// the tallest it can be ([`caption_h`]): the box's top when the box was held
/// at the area's top, its foot when held at the foot, else level with the dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionEdge {
    Top,
    Middle,
    Foot,
}

/// Where a caption's box `high` tall has its top for the dot whose row is at
/// `y` in an area of `area`: its middle level with the dot, held between the
/// rows kept free at the area's top and foot (never over the controls there),
/// and which edge that held it to.
fn caption_top(y: f32, high: f32, area: Viewport, metrics: &RailMetrics) -> (f32, CaptionEdge) {
    let foot = (area.height - metrics.reserve - high).max(metrics.reserve);
    let top = y + metrics.thick / 2. - high / 2.;
    if top < metrics.reserve {
        (metrics.reserve, CaptionEdge::Top)
    } else if top > foot {
        (foot, CaptionEdge::Foot)
    } else {
        (top, CaptionEdge::Middle)
    }
}

/// Where a caption's box `high` tall sits for the dot whose row is at `y` of a
/// rail whose ground is `ground`, in an area of `area`, and how wide it is: to
/// the rail's left, its middle level with the dot, between the rows kept free
/// at the area's top and foot (never over the controls there), `CAPTION_GAP`
/// clear of the ground. `None` when there is no room ([`caption_across`]).
#[must_use]
pub fn caption_at(
    y: f32,
    ground: Rect,
    high: f32,
    area: Viewport,
    metrics: &RailMetrics,
) -> Option<(Pt, f32)> {
    let across = caption_across(ground, metrics)?;
    let left = ground.x - CAPTION_GAP - across;
    let (top, _) = caption_top(y, high, area, metrics);
    Some((
        Pt {
            x: left.round(),
            y: top.round(),
        },
        across.round(),
    ))
}

/// How a card shorter than its box holds in it: see [`CaptionEdge`].
#[must_use]
pub fn caption_hold(y: f32, high: f32, area: Viewport, metrics: &RailMetrics) -> CaptionEdge {
    caption_top(y, high, area, metrics).1
}
