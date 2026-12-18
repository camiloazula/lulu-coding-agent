//! The map of the session onto the strip's track: each turn's block as wide
//! as its share of the time, the plane's rows joined to the time of their
//! nodes ([`Map`]), the window on the track, a point along it, the span
//! marked and its totals.

use std::collections::HashMap;
use std::rc::Rc;

use agent::turn::trace::{Lanes, NodeId};

use super::{GAP, LEAST_W, SAVED_W, TRACKS, WINDOW_LEAST};
use crate::views::trace::geometry::{self, Pan, Plane, TraceMetrics};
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
    pub(super) points: Vec<(f32, f32)>,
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
    pub(super) chosen: Option<NodeId>,
}

impl Range {
    /// Whether node `id` of turn `turn` ran in the span: one of its bars
    /// meets it, or, for a node with no bar, its turn does.
    pub(super) fn holds(&self, lanes: &[Rc<Lanes>], turn: usize, id: NodeId) -> bool {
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
