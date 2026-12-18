//! The session's timeline over the plane (`app.md` §16, "The timeline"): a
//! strip across the top of the Trace view with three lanes, Model, Tools and
//! Waiting, and every turn a block along them as wide as its share of the
//! time lulu worked. The time between turns is not drawn: a gap stands for
//! it. Its bars are the SDK's (`TraceTurn::lanes`), as at Far.
//!
//! It is how the plane is browsed by time. A window on the strip marks the
//! part of the plane in view: a drag of it pans the plane, a pan of the plane
//! moves it, a press on the strip away from it takes the plane there, a press
//! on a bar chooses its node as a press on its card does, and a press on a
//! turn's name brings the turn into view. Where the plane is and where the
//! strip is are joined by [`Map`]: the rows of the plane down, the time of
//! their nodes across.

mod strip_map;
mod timeline_shown;

use std::cell::Cell;
use std::rc::Rc;

use agent::turn::trace::{Lanes, NodeId, TraceTurn, Track};
use gpui_kit::{Context, Window};

pub use self::strip_map::{
    blocks, pan_for, point_at, totals, window, x_of, Block, Map, Point, Range, Totals, MARK_SLOP,
};
pub(super) use self::timeline_shown::TimelineShown;
use crate::views::SessionView;

/// The strip's lanes, top to bottom: your message is where a turn's block
/// begins, so it has none.
pub const TRACKS: [Track; 3] = [Track::Model, Track::Tools, Track::Waiting];

/// A lane's bar height; each lane sits in a row as tall as its label's line
/// (never less than this), so the names never crowd each other.
pub const LANE_H: f32 = 8.;
/// How far over the lanes a search hit's tick stands.
pub const LANE_GAP: f32 = 4.;

/// The room between two turns' blocks, at most: less on a session of many.
pub const GAP: f32 = 6.;
/// A saved turn has no clock: a narrow block, as wide as this at most.
pub const SAVED_W: f32 = 12.;
/// A turn's block is never narrower than this (less on a session too long
/// for it), however short the turn: it stays a place to press.
pub const LEAST_W: f32 = 28.;
/// The window is never narrower than this, however far the plane is zoomed
/// in on a long session.
pub const WINDOW_LEAST: f32 = 6.;
/// Under this width a turn's name is its number alone.
const NAME_LEAST: f32 = 64.;
/// How far the ring around the node chosen stands out from its bars: its
/// 2 px border and 1 px clear of them.
const RING_OUT: f32 = 3.;

/// The strip is whole from this many turns; under it, it is a ghost.
pub const LEAST_TURNS: usize = 2;

/// The totals in words: `41s · Model 30s · Tools 9.0s · Waiting 2.2s`, a
/// lane that was not busy left out.
#[must_use]
pub fn summary(totals: Totals) -> String {
    if totals.ms == 0 {
        return "No clock".to_string();
    }
    let mut words = vec![agent::present::duration(totals.ms)];
    for (track, ms) in TRACKS.iter().zip(totals.lanes) {
        if ms > 0 {
            words.push(format!(
                "{} {}",
                track.words(),
                agent::present::duration(ms)
            ));
        }
    }
    words.join(agent::present::FACT_SEPARATOR)
}

/// What a press on the strip holds until it is let go: where along the track
/// it was pressed, on a bar's node or on the ground, and, pressed inside the
/// window where the plane can pan, how far from the window's left. Let go
/// within [`MARK_SLOP`] of where it was pressed it is a click; dragged, it
/// pans the plane when it began in the window, else it marks a span.
#[derive(Debug, Clone, Copy, PartialEq)]
struct StripPress {
    from: f32,
    on: Option<NodeId>,
    window: Option<f32>,
    moved: bool,
}

/// The strip's state, the session's: its turns' lanes as last read, where its
/// track was drawn in the window, a press held on it, the span marked and
/// where the pointer is over it.
#[derive(Default)]
pub struct TimelineStrip {
    /// Each turn's lanes, read again only for a turn that changed.
    lanes: Vec<(Rc<TraceTurn>, Rc<Lanes>)>,
    /// The track's left in the window and its width, as last drawn.
    track: Rc<Cell<Option<(f32, f32)>>>,
    hold: Option<StripPress>,
    range: Option<Range>,
    /// Where the pointer is along the track, while it is over it.
    hover: Option<f32>,
}

#[cfg(test)]
impl TimelineStrip {
    /// The lanes as last read, each by its address.
    pub(super) fn lanes_read(&self) -> Vec<usize> {
        self.lanes
            .iter()
            .map(|(_, lanes)| Rc::as_ptr(lanes).addr())
            .collect()
    }

    /// The span from `from` to `to` is marked, with `chosen` the node
    /// chosen as it was.
    pub(super) const fn mark(&mut self, from: Point, to: Point, chosen: Option<NodeId>) {
        self.range = Some(Range { from, to, chosen });
    }
}

impl TimelineStrip {
    /// The lanes of `turns`, kept for the turns that did not change.
    fn lanes(&mut self, turns: &[Rc<TraceTurn>]) -> Vec<Rc<Lanes>> {
        let kept = std::mem::take(&mut self.lanes);
        self.lanes = turns
            .iter()
            .enumerate()
            .map(|(at, turn)| match kept.get(at) {
                Some((seen, lanes)) if Rc::ptr_eq(seen, turn) => (seen.clone(), lanes.clone()),
                _ => (turn.clone(), Rc::new(turn.lanes())),
            })
            .collect();
        self.lanes.iter().map(|(_, lanes)| lanes.clone()).collect()
    }

    /// Whether a press on the strip is held.
    #[must_use]
    pub const fn is_held(&self) -> bool {
        self.hold.is_some()
    }

    /// The span marked, if any.
    #[must_use]
    pub const fn range(&self) -> Option<Range> {
        self.range
    }

    /// The span marked is cleared; the plane stays where it is.
    pub fn unmark(&mut self) {
        self.range = None;
    }
}

/// What the strip is drawn from at a frame: the blocks, the map and the
/// window, for the track `track_w` wide.
struct Laid {
    lanes: Vec<Rc<Lanes>>,
    blocks: Vec<Block>,
    map: Map,
    window: Block,
}

fn lay(session_view: &mut SessionView, track_w: f32) -> Option<Laid> {
    let drawn = session_view.trace.placing.drawn()?;
    let (pan, view) = (session_view.trace.pan?, session_view.trace.placing.seen()?);
    let turns = drawn.turns.clone();
    let plane = drawn.plane.clone();
    let metrics = drawn.metrics;
    let lanes = session_view.trace.strip.lanes(&turns);
    let clocks: Vec<(u64, bool)> = lanes
        .iter()
        .map(|lane| (lane.span_ms, lane.saved))
        .collect();
    let blocks = blocks(&clocks, track_w);
    let map = Map::of(&plane, &lanes, &blocks);
    let window = window(&map, pan, view, &metrics, track_w);
    Some(Laid {
        lanes,
        blocks,
        map,
        window,
    })
}

impl SessionView {
    /// A press on the strip's track at `x` (window pixels), on the node `on`
    /// of a bar or on the ground. What it is waits for the pointer: let go
    /// where it was pressed, a click (on a bar it chooses the node; on the
    /// ground outside the window it takes the plane there); dragged inside
    /// the window, where the plane can pan, it pans it; dragged anywhere
    /// else, it marks a span.
    fn press_strip(&mut self, x: f32, on: Option<NodeId>) {
        let Some((left, track_w)) = self.trace.strip.track.get() else {
            return;
        };
        let Some(laid) = lay(self, track_w) else {
            return;
        };
        let x = x - left;
        let window = laid.window;
        let pans = window.width < track_w - 0.5;
        let in_window = (window.x..=window.x + window.width).contains(&x);
        self.trace.strip.hold = Some(StripPress {
            from: x,
            on,
            window: (pans && in_window).then_some(x - window.x),
            moved: false,
        });
    }

    /// The pointer moved to `x` (window pixels) with a press on the strip
    /// held: past [`MARK_SLOP`], the window goes with it, or the span from
    /// where it was pressed to here is marked.
    pub(super) fn drag_strip(&mut self, x: f32, cx: &mut Context<Self>) {
        let (Some(hold), Some((left, track_w))) =
            (self.trace.strip.hold, self.trace.strip.track.get())
        else {
            return;
        };
        let x = x - left;
        if !hold.moved && (x - hold.from).abs() <= MARK_SLOP {
            return;
        }
        self.trace.strip.hold = Some(StripPress {
            moved: true,
            ..hold
        });
        let Some(laid) = lay(self, track_w) else {
            return;
        };
        if let Some(offset) = hold.window {
            self.strip_to(&laid.map, x - offset, cx);
            return;
        }
        let (from_x, to_x) = (hold.from.min(x).max(0.), hold.from.max(x).min(track_w));
        let (Some(start), Some(end)) =
            (point_at(&laid.blocks, from_x), point_at(&laid.blocks, to_x))
        else {
            return;
        };
        self.trace.strip.range = Some(Range {
            from: start,
            to: end,
            chosen: self.trace.chosen(),
        });
        self.trace.hover.hide();
        cx.notify();
    }

    /// The press on the strip is let go: a click on a bar chooses its node
    /// as a press on its card does; a click on the ground outside the window
    /// clears the span marked and takes the plane there, the window centred
    /// on it; a span dragged out is brought into view.
    pub(super) fn release_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hold) = self.trace.strip.hold.take() else {
            return;
        };
        match (hold.moved, hold.on, hold.window) {
            (false, Some(id), _) => self.press_node(id, 1, window, cx),
            (false, None, None) => {
                self.trace.strip.range = None;
                if let Some((_, track_w)) = self.trace.strip.track.get() {
                    if let Some(laid) = lay(self, track_w) {
                        self.strip_to(&laid.map, hold.from - laid.window.width / 2., cx);
                    }
                }
                cx.notify();
            }
            (true, _, None) => self.show_range(cx),
            (false, None, Some(_)) | (true, _, Some(_)) => {}
        }
    }

    /// Bring the span marked into view, at the nearest step of zoom it fits.
    fn show_range(&mut self, cx: &mut Context<Self>) {
        let (Some(range), Some((_, track_w))) =
            (self.trace.strip.range, self.trace.strip.track.get())
        else {
            return;
        };
        let Some(laid) = lay(self, track_w) else {
            return;
        };
        let (from, to) = (x_of(&laid.blocks, range.from), x_of(&laid.blocks, range.to));
        let size = crate::theme::tokens(cx).size;
        self.trace.show_span(size, |plane| {
            let map = Map::of(plane, &laid.lanes, &laid.blocks);
            (map.y_at(from), map.y_at(to))
        });
        cx.notify();
    }

    /// The plane moved so that the window's left is at `x` along the track:
    /// the reader moved it, so it no longer follows.
    fn strip_to(&mut self, map: &Map, x: f32, cx: &mut Context<Self>) {
        let (Some(pan), Some(drawn)) = (self.trace.pan, self.trace.placing.drawn()) else {
            return;
        };
        let to = pan_for(map, x, pan, &drawn.metrics);
        if (to.y - pan.y).abs() >= 0.5 {
            self.trace.pan_by(0., to.y - pan.y);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
