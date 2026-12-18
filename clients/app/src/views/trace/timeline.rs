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

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use agent::turn::trace::{BarTone, Lanes, NodeId, TraceTurn, Track, TurnStatus};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::geometry::{self, Pan, Plane, TraceMetrics, Zoom};
use super::lanes::{tone, BAR_FLOOR};
use super::LaidOutTrace;
use crate::theme::{space, TextRole, Type as _};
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

/// A turn's block along the track: its left and its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub x: f32,
    pub width: f32,
}

impl Block {
    /// Where `share` of the turn's clock (0 to 1) is along the track.
    #[must_use]
    pub fn at(&self, share: f32) -> f32 {
        self.x + share.clamp(0., 1.) * self.width
    }
}

/// The turns' blocks along a track `width` wide, from each turn's clock
/// (`span_ms`) and whether it was saved without one: a saved turn
/// [`SAVED_W`], every other one its share of the time the session's clocked
/// turns ran, never narrower than [`LEAST_W`], with [`GAP`] between. A
/// session too long for those sizes gets less of each, so it always fits.
#[must_use]
pub fn blocks(turns: &[(u64, bool)], width: f32) -> Vec<Block> {
    let n = turns.len();
    if n == 0 {
        return Vec::new();
    }
    let width = width.max(0.);
    let gap = if n > 1 {
        GAP.min(width * 0.25 / (n - 1) as f32)
    } else {
        0.
    };
    let room = (width - gap * (n - 1) as f32).max(0.);
    let saved = turns.iter().filter(|(_, saved)| *saved).count();
    let saved_w = SAVED_W.min(room / n as f32);
    let free = (room - saved_w * saved as f32).max(0.);
    let clocked = n - saved;
    let least = LEAST_W.min(free / clocked.max(1) as f32);
    // Every turn its share; one that would be narrower than `least` is
    // `least`, and the others share what is left, until none is.
    let mut floored = vec![false; n];
    let mut scale = 0.;
    loop {
        let open = (0..n).filter(|at| !turns[*at].1 && !floored[*at]);
        let weight: f64 = open.clone().map(|at| turns[at].0.max(1) as f64).sum();
        if weight == 0. {
            break;
        }
        let fixed = floored.iter().filter(|floored| **floored).count() as f32;
        scale = f64::from((free - least * fixed).max(0.)) / weight;
        let narrow: Vec<usize> = open
            .filter(|at| (turns[*at].0.max(1) as f64 * scale) < f64::from(least))
            .collect();
        if narrow.is_empty() {
            break;
        }
        for at in narrow {
            floored[at] = true;
        }
    }
    let mut x = 0.;
    turns
        .iter()
        .enumerate()
        .map(|(at, (span, saved))| {
            let block_width = if *saved {
                saved_w
            } else if floored[at] {
                least
            } else {
                ((*span).max(1) as f64 * scale) as f32
            };
            let block = Block {
                x,
                width: block_width,
            };
            x += block_width + gap;
            block
        })
        .collect()
}

/// Where the plane and the strip meet: points of the plane down (`y`) and
/// the strip across (`x`), each further down and no further back than the
/// one before, so one is read from the other along the line through them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Map {
    points: Vec<(f32, f32)>,
}

impl Map {
    /// Join `plane` to the strip: each frame's top at its block's start and
    /// its foot at its end, and in between each row of cards (and each
    /// wait's chip) at the time of its nodes, from the first to begin to the
    /// last to end. At Far, where no card is drawn, the frames alone.
    #[must_use]
    pub fn of(plane: &Plane, lanes: &[Rc<Lanes>], blocks: &[Block]) -> Self {
        let mut points = Vec::new();
        for frame in &plane.frames {
            let (Some(lanes), Some(block)) = (lanes.get(frame.turn), blocks.get(frame.turn)) else {
                continue;
            };
            points.push((frame.rect.y, block.x));
            if !lanes.saved && lanes.span_ms > 0 {
                let spans = spans(lanes);
                let cards = plane.nodes[frame.nodes.clone()]
                    .iter()
                    .map(|node| (node.rect, vec![node.id]));
                let waits = plane.waits[frame.waits.clone()]
                    .iter()
                    .map(|chip| (chip.rect, chip.ids.clone()));
                let mut rows: Vec<(f32, f32, f32, f32)> = Vec::new();
                for (rect, ids) in cards.chain(waits) {
                    let Some((from, to)) = ids
                        .iter()
                        .filter_map(|id| spans.get(id))
                        .copied()
                        .reduce(|first, second| (first.0.min(second.0), first.1.max(second.1)))
                    else {
                        continue;
                    };
                    match rows.iter_mut().find(|row| (row.0 - rect.y).abs() < 0.5) {
                        Some(row) => {
                            row.1 = row.1.max(rect.bottom());
                            row.2 = row.2.min(from);
                            row.3 = row.3.max(to);
                        }
                        None => rows.push((rect.y, rect.bottom(), from, to)),
                    }
                }
                for (top, foot, from, to) in rows {
                    points.push((top, block.at(from)));
                    points.push((foot, block.at(to)));
                }
            }
            points.push((frame.rect.bottom(), block.x + block.width));
        }
        points.sort_by(|first, second| first.0.total_cmp(&second.0));
        // Time only goes on, down the plane.
        let mut most = f32::MIN;
        for point in &mut points {
            most = most.max(point.1);
            point.1 = most;
        }
        Self { points }
    }

    /// Where `y` down the plane is along the strip.
    #[must_use]
    pub fn x_at(&self, y: f32) -> f32 {
        along(&self.points, y, |point| point.0, |point| point.1)
    }

    /// Where `x` along the strip is down the plane.
    #[must_use]
    pub fn y_at(&self, x: f32) -> f32 {
        along(&self.points, x, |point| point.1, |point| point.0)
    }
}

/// `coordinate`, read along `points` (ordered by `from`) as `to`: on the line between
/// the two points either side of it, held at the ends.
fn along(
    points: &[(f32, f32)],
    coordinate: f32,
    from: impl Fn(&(f32, f32)) -> f32,
    to: impl Fn(&(f32, f32)) -> f32,
) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.;
    };
    if coordinate <= from(first) {
        return to(first);
    }
    if coordinate >= from(last) {
        return to(last);
    }
    let at = points.partition_point(|point| from(point) < coordinate);
    let (before, after) = (&points[at - 1], &points[at]);
    let run = from(after) - from(before);
    if run <= f32::EPSILON {
        return to(after);
    }
    to(before) + (to(after) - to(before)) * (coordinate - from(before)) / run
}

/// Each node's time in `lanes`, from the first of its bars to the last of
/// them, as shares of the turn's clock.
fn spans(lanes: &Lanes) -> HashMap<NodeId, (f32, f32)> {
    let mut spans: HashMap<NodeId, (f32, f32)> = HashMap::new();
    for bar in &lanes.bars {
        let (from, to) = lanes.share(bar);
        spans
            .entry(bar.node)
            .and_modify(|span| *span = (span.0.min(from), span.1.max(to)))
            .or_insert((from, to));
    }
    spans
}

/// Where the window lies along the strip: from the plane's top in view (under
/// its controls) to its foot in view, never narrower than [`WINDOW_LEAST`].
#[must_use]
pub fn window(
    map: &Map,
    pan: Pan,
    view: geometry::Viewport,
    metrics: &TraceMetrics,
    track_w: f32,
) -> Block {
    let shown = geometry::visible(pan, view);
    let top = shown.y + geometry::Safe::of(metrics, false).top;
    let (from, to) = (map.x_at(top), map.x_at(shown.bottom()));
    let width = (to - from).max(WINDOW_LEAST).min(track_w.max(WINDOW_LEAST));
    let x = (f32::midpoint(from, to) - width / 2.).clamp(0., (track_w - width).max(0.));
    Block { x, width }
}

/// The pan that puts the window's left at `x`: the plane at `y_at(x)` just
/// under its controls.
#[must_use]
pub fn pan_for(map: &Map, x: f32, pan: Pan, metrics: &TraceMetrics) -> Pan {
    Pan {
        x: pan.x,
        y: geometry::Safe::of(metrics, false).top - map.y_at(x),
    }
}

/// How far a press on the track goes before it marks a span: less is a
/// click.
pub const MARK_SLOP: f32 = 3.;

/// A place along the strip by time: a turn, and how far through its clock.
/// Kept as time, not pixels, so a span marked stays on the same moments as
/// the strip is drawn at another width.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Point {
    pub turn: usize,
    pub share: f32,
}

/// Where `x` along the track is in time: in a turn's block, that far through
/// it; in the gap after a turn, its end; before the first, its start; past
/// the last, its end.
#[must_use]
pub fn point_at(blocks: &[Block], x: f32) -> Option<Point> {
    let last = blocks.len().checked_sub(1)?;
    let at = blocks.partition_point(|block| block.x + block.width < x);
    let Some(block) = blocks.get(at) else {
        return Some(Point {
            turn: last,
            share: 1.,
        });
    };
    if x < block.x {
        return Some(match at.checked_sub(1) {
            Some(before) => Point {
                turn: before,
                share: 1.,
            },
            None => Point { turn: 0, share: 0. },
        });
    }
    let share = if block.width > 0. {
        ((x - block.x) / block.width).clamp(0., 1.)
    } else {
        0.
    };
    Some(Point { turn: at, share })
}

/// Where `point` is along the track.
#[must_use]
pub fn x_of(blocks: &[Block], point: Point) -> f32 {
    blocks
        .get(point.turn)
        .map_or(0., |block| block.at(point.share))
}

/// A span marked on the strip by a drag along its track, from its earlier
/// moment to its later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub from: Point,
    pub to: Point,
    /// The node chosen as it was marked: choosing another one outside it
    /// clears it.
    chosen: Option<NodeId>,
}

impl Range {
    /// Whether node `id` of turn `turn` ran in the span: one of its bars
    /// meets it, or, for a node with no bar, its turn does.
    fn holds(&self, lanes: &[Rc<Lanes>], turn: usize, id: NodeId) -> bool {
        let Some(read) = lanes.get(turn) else {
            return false;
        };
        let mut bars = read.bars.iter().filter(|bar| bar.node == id).peekable();
        if bars.peek().is_none() {
            return (self.from.turn..=self.to.turn).contains(&turn);
        }
        bars.any(|bar| {
            let (from, to) = read.share(bar);
            Point { turn, share: to } >= self.from && Point { turn, share: from } <= self.to
        })
    }
}

/// What a span holds: how long lulu worked in it, and how long each lane
/// ([`TRACKS`]) was busy in it, calls side by side counted once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub ms: u64,
    pub lanes: [u64; 3],
}

/// The totals of the span from `from` to `to` over the turns' `lanes`. A
/// saved turn has no clock and adds nothing.
#[must_use]
pub fn totals(lanes: &[Rc<Lanes>], from: Point, to: Point) -> Totals {
    let mut totals = Totals::default();
    for turn in from.turn..=to.turn {
        let Some(read) = lanes.get(turn) else {
            break;
        };
        if read.saved || read.span_ms == 0 {
            continue;
        }
        let begin = if turn == from.turn { from.share } else { 0. };
        let end = if turn == to.turn { to.share } else { 1. };
        if end <= begin {
            continue;
        }
        let ms = |share: f32| (f64::from(share) * read.span_ms as f64).round() as u64;
        let (begin_ms, end_ms) = (ms(begin), ms(end));
        totals.ms += end_ms - begin_ms;
        for (lane, track) in TRACKS.iter().enumerate() {
            let mut spans: Vec<(u64, u64)> = read
                .bars
                .iter()
                .filter(|bar| bar.track == *track)
                .map(|bar| (bar.began_ms.max(begin_ms), bar.ended_ms().min(end_ms)))
                .filter(|(began, ended)| ended > began)
                .collect();
            spans.sort_unstable();
            let mut reach = 0;
            for (began, ended) in spans {
                let began = began.max(reach);
                if ended > began {
                    totals.lanes[lane] += ended - began;
                    reach = ended;
                }
            }
        }
    }
    totals
}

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

/// The turn's name on the strip: `Turn 3 · 48s`, `Turn 4 · running`, its
/// number alone where its block is narrow.
fn name(turn: &TraceTurn, width: f32) -> String {
    if width < NAME_LEAST {
        return turn.n.to_string();
    }
    match (turn.saved, turn.outcome) {
        (true, _) => format!("Turn {}", turn.n),
        (false, TurnStatus::Running) => format!("Turn {} · running", turn.n),
        (false, _) => format!(
            "Turn {} · {}",
            turn.n,
            agent::present::duration(turn.elapsed_ms)
        ),
    }
}

/// The strip: the names of the turns over a track of three lanes, each lane
/// named at its left. Under [`LEAST_TURNS`] turns it is a ghost
/// ([`crate::theme::ghost`]) with no window (the session is in view), whole again under
/// the pointer, so the reader learns it is there before it is needed.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(super) fn render(
    session_view: &mut SessionView,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let tokens = *crate::theme::tokens(cx);
    let drawn: &LaidOutTrace = session_view.trace.placing.drawn()?;
    let ghost = drawn.turns.len() < LEAST_TURNS;
    let turns = drawn.turns.clone();
    let plane = drawn.plane.clone();
    let far = TraceMetrics::at(Zoom::Far, tokens.size);
    let label_w = far.far.lane_label_w;
    // The track's width as last drawn; before that, the plane's less the
    // labels and the strip's sides.
    let track_w = session_view.trace.strip.track.get().map_or_else(
        || {
            session_view
                .trace
                .placing
                .seen()
                .map_or(0., |view| view.width - label_w - 3. * space::MEDIUM)
        },
        |(_, width)| width,
    );
    let laid = lay(session_view, track_w)?;
    let current = session_view
        .trace
        .pan
        .zip(session_view.trace.placing.seen())
        .and_then(|(pan, view)| {
            let shown = geometry::visible(pan, view);
            plane.frame_at(shown.y + shown.height / 2.)
        })
        .map(|at| plane.frames[at].turn);
    let chosen = session_view.trace.chosen();
    let stop = session_view.trace.stop();
    // A node chosen since the span was marked, and outside it, clears it.
    if let (Some(range), Some(id), Some(turn)) = (
        session_view.trace.strip.range,
        chosen,
        session_view.trace.choice.chosen_in(),
    ) {
        if range.chosen != Some(id) && !range.holds(&laid.lanes, turn, id) {
            session_view.trace.strip.range = None;
        }
    }
    let range = session_view.trace.strip.range;
    let hover = session_view.trace.strip.hover;
    let hits: HashSet<NodeId> = session_view
        .trace
        .find
        .as_ref()
        .and_then(|find| find.hits.as_ref())
        .map(|(_, hits)| hits.iter().copied().collect())
        .unwrap_or_default();
    let offset = session_view.conversation.clock().offset();

    let names = turns
        .iter()
        .zip(&laid.blocks)
        .enumerate()
        .map(|(at, (turn, block))| {
            let colour = if turn.outcome == TurnStatus::Running {
                tokens.accent
            } else if current == Some(at) {
                tokens.text
            } else {
                tokens.muted
            };
            div()
                .id(("timeline-turn", at))
                .test_support()
                .aria_label(SharedString::from(turn.title()))
                .aria_selected(current == Some(at))
                .absolute()
                .top_0()
                .left(px(block.x))
                .max_w(px(block.width.max(1.)))
                .truncate()
                .cursor_pointer()
                .text_color(colour)
                .hover(|name| name.text_color(tokens.text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |session_view, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        session_view.trace.reveal(at);
                        session_view.trace.following = false;
                        cx.notify();
                    }),
                )
                .child(SharedString::from(name(turn, block.width)))
        });

    // Each lane a row as tall as its label's line, its bar in the middle.
    let row_h = TextRole::Meta.line_at(tokens.size).max(LANE_H);
    let lane_top = |track: Track| {
        TRACKS.iter().position(|each| *each == track).unwrap_or(0) as f32 * row_h
            + (row_h - LANE_H) / 2.
    };
    let track_h = TRACKS.len() as f32 * row_h;

    let mut grounds: Vec<AnyElement> = Vec::new();
    let mut bars: Vec<AnyElement> = Vec::new();
    let mut marks: Vec<AnyElement> = Vec::new();
    // The node chosen's extent on each lane it has bars on: one ring each.
    let mut picked_at: Vec<(Track, f32, f32)> = Vec::new();
    // No turn yet: the lanes alone, across the track.
    if laid.blocks.is_empty() {
        for track in TRACKS {
            grounds.push(
                div()
                    .absolute()
                    .top(px(lane_top(track)))
                    .left_0()
                    .w_full()
                    .h(px(LANE_H))
                    .rounded(px(BAR_FLOOR))
                    .bg(tokens.raised)
                    .into_any_element(),
            );
        }
    }
    for (at, (lanes, block)) in laid.lanes.iter().zip(&laid.blocks).enumerate() {
        if lanes.saved {
            grounds.push(
                div()
                    .absolute()
                    .top_0()
                    .left(px(block.x))
                    .w(px(block.width))
                    .h(px(track_h))
                    .border_1()
                    .border_dashed()
                    .border_color(tokens.hint)
                    .rounded(px(BAR_FLOOR))
                    .into_any_element(),
            );
            continue;
        }
        for track in TRACKS {
            grounds.push(
                div()
                    .absolute()
                    .top(px(lane_top(track)))
                    .left(px(block.x))
                    .w(px(block.width))
                    .h(px(LANE_H))
                    .rounded(px(BAR_FLOOR))
                    .bg(tokens.raised)
                    .into_any_element(),
            );
        }
        let turn = turns[at].clone();
        // Bars that would land on the same pixels as one already drawn, in
        // the same tone, are that one: a long session stays as many
        // elements as the strip has pixels.
        let mut seen: HashSet<(Track, i32, i32, u8)> = HashSet::new();
        for track in TRACKS {
            for bar in super::lanes::painting_order(&lanes.bars, track) {
                let (from, to) = lanes.share(bar);
                let x = block.at(from);
                let width = (block.at(to) - x).max(BAR_FLOOR);
                let picked = chosen == Some(bar.node) || stop == Some(bar.node);
                let key = (
                    track,
                    x.round() as i32,
                    width.round() as i32,
                    bar.tone as u8,
                );
                if !picked && !seen.insert(key) {
                    continue;
                }
                let id = bar.node;
                let caption_turn = turn.clone();
                let mark = matches!(bar.tone, BarTone::Nudge | BarTone::Machinery);
                if picked {
                    let drawn_w = if mark { BAR_FLOOR } else { width };
                    match picked_at.iter_mut().find(|(on, ..)| *on == track) {
                        Some(extent) => {
                            extent.1 = extent.1.min(x);
                            extent.2 = extent.2.max(x + drawn_w);
                        }
                        None => picked_at.push((track, x, x + drawn_w)),
                    }
                }
                bars.push(
                    div()
                        .id(SharedString::from(format!(
                            "timeline-bar-{}-{}",
                            id.0, bar.began_ms
                        )))
                        .test_support()
                        .absolute()
                        .top(px(lane_top(track)))
                        .left(px(x))
                        .w(px(if mark { BAR_FLOOR } else { width }))
                        .h(px(LANE_H))
                        .rounded(px(BAR_FLOOR))
                        .bg(tone(bar.tone, &tokens))
                        .cursor_pointer()
                        .tooltip(move |window, cx| {
                            let words = caption_turn
                                .node(id)
                                .map(|node| {
                                    let caption = caption_turn.caption(node, offset);
                                    let facts = caption
                                        .facts
                                        .iter()
                                        .map(|fact| format!("{} {}", fact.name, fact.value))
                                        .collect::<Vec<_>>()
                                        .join(agent::present::FACT_SEPARATOR);
                                    if facts.is_empty() {
                                        format!("{} · {}", caption.word, caption.title)
                                    } else {
                                        format!("{} · {}\n{facts}", caption.word, caption.title)
                                    }
                                })
                                .unwrap_or_default();
                            Tooltip::new(words).build(window, cx)
                        })
                        // Chosen when let go where it was pressed; dragged,
                        // it marks a span like the ground does.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |session_view, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                session_view.trace_takes_keys(window, cx);
                                session_view.press_strip(event.position.x.as_f32(), Some(id));
                            }),
                        )
                        .into_any_element(),
                );
                if hits.contains(&id) {
                    marks.push(
                        div()
                            .absolute()
                            .top(px(lane_top(TRACKS[0]) - LANE_GAP))
                            .left(px(x))
                            .w(px(BAR_FLOOR))
                            .h(px(LANE_GAP - 1.))
                            .bg(tokens.warn)
                            .into_any_element(),
                    );
                }
            }
        }
    }

    // The node chosen: a ring around its bars on each lane, 1 px clear of
    // them, so it is found at a glance on a long session.
    let rings = picked_at.into_iter().map(|(track, from, to)| {
        div()
            .id((
                "timeline-chosen",
                TRACKS.iter().position(|each| *each == track).unwrap_or(0),
            ))
            .test_support()
            .absolute()
            .top(px(lane_top(track) - RING_OUT))
            .left(px(from - RING_OUT))
            .w(px(to - from + 2. * RING_OUT))
            .h(px(LANE_H + 2. * RING_OUT))
            .border_2()
            .border_color(tokens.text)
            .rounded(px(BAR_FLOOR + RING_OUT))
    });
    // The span marked: a band in `accent` over the lanes, edged at its two
    // ends, and its totals over it in the row of names.
    let marked = range.map(|range| {
        let (from, to) = (x_of(&laid.blocks, range.from), x_of(&laid.blocks, range.to));
        (range, from, (to - from).max(2.))
    });
    let band = marked.map(|(_, from, width)| {
        div()
            .id("timeline-range")
            .test_support()
            .aria_label("Span marked")
            .absolute()
            .top(px(-3.))
            .h(px(track_h + 6.))
            .left(px(from))
            .w(px(width))
            .bg(tokens.accent_soft)
            .border_l_2()
            .border_r_2()
            .border_color(tokens.accent)
    });
    let line = hover.filter(|_| !ghost).map(|x| {
        div()
            .id("timeline-hover")
            .test_support()
            .absolute()
            .top(px(-3.))
            .h(px(track_h + 6.))
            .left(px(x.round()))
            .w(px(1.))
            .bg(tokens.muted)
    });
    let window = laid.window;
    let measured = session_view.trace.strip.track.clone();
    let track = div()
        .id("timeline-track")
        .test_support()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(track_h))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|session_view, event: &MouseDownEvent, window, cx| {
                session_view.trace_takes_keys(window, cx);
                session_view.press_strip(event.position.x.as_f32(), None);
            }),
        )
        // A line across the lanes where the pointer is, so a call lines up
        // with the request above it.
        .on_mouse_move(cx.listener(|session_view, event: &MouseMoveEvent, _, cx| {
            let Some((left, _)) = session_view.trace.strip.track.get() else {
                return;
            };
            let x = event.position.x.as_f32() - left;
            if session_view
                .trace
                .strip
                .hover
                .is_none_or(|at| (at - x).abs() >= 1.)
            {
                session_view.trace.strip.hover = Some(x);
                cx.notify();
            }
        }))
        .on_hover(cx.listener(|session_view, over: &bool, _, cx| {
            if !*over && session_view.trace.strip.hover.take().is_some() {
                cx.notify();
            }
        }))
        .child(
            canvas(
                move |bounds, window, _| {
                    let at = (bounds.origin.x.as_f32(), bounds.size.width.as_f32());
                    if measured.get() != Some(at) {
                        measured.set(Some(at));
                        window.request_animation_frame();
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .children(grounds)
        .when(!ghost, |track| {
            track.child(
                div()
                    .id("timeline-window")
                    .test_support()
                    .aria_label("In view")
                    .absolute()
                    .top(px(-3.))
                    .h(px(track_h + 6.))
                    .left(px(window.x))
                    .w(px(window.width))
                    .border_1()
                    .border_color(tokens.text)
                    .rounded(px(4.))
                    .bg(tokens.raised)
                    .cursor_grab(),
            )
        })
        .children(band)
        .children(bars)
        .children(marks)
        .children(rings)
        .children(line)
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|session_view, _, window, cx| session_view.release_strip(window, cx)),
        );
    // The span's totals over it, in the row of names: from its left, or to
    // its right when it lies in the right half, so they stay on the strip;
    // `×` clears it.
    let totals_label = marked.map(|(range, from, width)| {
        let words = summary(totals(&laid.lanes, range.from, range.to));
        let right_half = from + width / 2. > track_w / 2.;
        h_flex()
            .id("timeline-range-totals")
            .test_support()
            .aria_label(SharedString::from(words.clone()))
            .absolute()
            .top_0()
            .when(right_half, |label| {
                label.right(px((track_w - from - width).max(0.)))
            })
            .when(!right_half, |label| label.left(px(from)))
            .gap(px(space::XS))
            .px(px(space::XS))
            .bg(tokens.bg)
            .text_color(tokens.text)
            .whitespace_nowrap()
            .child(SharedString::from(words))
            .child(
                div()
                    .id("timeline-range-clear")
                    .test_support()
                    .aria_label("Clear span")
                    .cursor_pointer()
                    .text_color(tokens.muted)
                    .hover(|clear| clear.text_color(tokens.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|session_view, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            session_view.trace.strip.unmark();
                            cx.notify();
                        }),
                    )
                    .child("×"),
            )
    });

    let labels = v_flex()
        .flex_none()
        .w(px(label_w))
        .children(TRACKS.map(|track| {
            div()
                .h(px(row_h))
                .flex()
                .items_center()
                .justify_end()
                .text_color(tokens.muted)
                .child(track.words())
        }));

    let names_h = TextRole::Meta.line_at(tokens.size);
    Some(
        v_flex()
            .id("timeline")
            .test_support()
            .aria_label("Timeline")
            .when(ghost, |strip| {
                crate::theme::ghost(strip.aria_value("ghost"))
            })
            .flex_none()
            .w_full()
            .px(px(space::MEDIUM))
            .pt(px(space::SMALL))
            .pb(px(space::MEDIUM))
            .gap(px(space::XS))
            .bg(tokens.bg)
            .border_b_1()
            .border_color(tokens.line)
            .slot(TextRole::Meta, &tokens)
            .child(
                h_flex()
                    .gap(px(space::MEDIUM))
                    .child(div().flex_none().w(px(label_w)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(px(names_h))
                            .children(names)
                            .children(totals_label),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(space::MEDIUM))
                    .items_start()
                    .child(labels)
                    .child(track),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests;
