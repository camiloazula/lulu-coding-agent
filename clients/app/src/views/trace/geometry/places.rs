//! The plane and its places: a turn's frame, its cards, edges and chips,
//! laid out from the trace's cells at one set of sizes, and the plane the
//! turns are stacked into; what of it is on screen; and the points an edge
//! is drawn through.

use std::collections::HashMap;
use std::ops::Range;

use agent::turn::trace::{Lane, NodeId, NodeKind, NodeStatus, Trace, TraceTurn};

use super::{Pt, Rect, TraceMetrics};
use crate::theme::space;

/// A turn's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePlace {
    /// The turn, by its place in [`Trace::turns`].
    pub turn: usize,
    pub rect: Rect,
    /// What of the plane's lists is this turn's: a frame holds its cards,
    /// edges and small nodes, so what is on screen is found frame by frame.
    pub nodes: Range<usize>,
    pub edges: Range<usize>,
    pub waits: Range<usize>,
    pub asides: Range<usize>,
}

impl FramePlace {
    /// A frame of `turn` at `rect` that holds nothing, for a test.
    #[must_use]
    pub fn bare(turn: usize, rect: Rect) -> Self {
        Self {
            turn,
            rect,
            nodes: 0..0,
            edges: 0..0,
            waits: 0..0,
            asides: 0..0,
        }
    }
}

/// What of a plane meets a view: each list's members by their place in the
/// plane's list, in its order. Only these are built, or painted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisibleNodes {
    pub frames: Vec<usize>,
    pub nodes: Vec<usize>,
    pub edges: Vec<usize>,
    pub waits: Vec<usize>,
    pub asides: Vec<usize>,
    /// The quiet rows over saved turns with no record, by their place in
    /// [`Plane::notices`].
    pub notices: Vec<usize>,
}

/// A node drawn as a card.
#[derive(Debug, Clone, PartialEq)]
pub struct NodePlace {
    pub turn: usize,
    /// The node, by its place in its turn's `nodes`.
    pub node: usize,
    pub id: NodeId,
    pub rect: Rect,
    /// An edge comes into it, or leaves it: its port on that edge is drawn.
    pub has_in: bool,
    pub has_out: bool,
}

/// An edge, from an out port to an in port.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePlace {
    pub turn: usize,
    pub from: NodeId,
    pub to: NodeId,
    pub start: Pt,
    pub end: Pt,
    /// It goes into a node that runs: drawn dashed, the dash moving.
    pub live: bool,
}

/// A small node: the waits on one edge (one chip however many held the
/// node the edge goes into), or a hook or a cut aside its row.
#[derive(Debug, Clone, PartialEq)]
pub struct ChipPlace {
    pub turn: usize,
    /// The nodes it stands for, by their place in their turn's `nodes`,
    /// oldest first; an aside is one.
    pub nodes: Vec<usize>,
    pub ids: Vec<NodeId>,
    /// Its middle: a chip is as wide as its words, centred here.
    pub centre: Pt,
    /// The room it may take; an aside is cut to it.
    pub rect: Rect,
}

/// One turn laid out on its own, its frame's top at `y = 0`: what a reader
/// keeps of a turn that ended and moves down to where the turn stands.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnLayout {
    pub frame: Rect,
    pub nodes: Vec<NodePlace>,
    pub edges: Vec<EdgePlace>,
    pub waits: Vec<ChipPlace>,
    pub asides: Vec<ChipPlace>,
}

/// The whole plane: every frame, card, edge and small node, and what they
/// cover together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plane {
    pub frames: Vec<FramePlace>,
    pub nodes: Vec<NodePlace>,
    pub edges: Vec<EdgePlace>,
    pub waits: Vec<ChipPlace>,
    pub asides: Vec<ChipPlace>,
    /// The quiet row over each run of saved turns that have no record of
    /// their steps (`present::UNRECORDED`).
    pub notices: Vec<Rect>,
    /// The last turn pushed was such a turn: the next one continues its run.
    pub last_saved: bool,
    /// What the plane holds, every frame and the notices: what a pan keeps in
    /// view.
    pub bounds: Rect,
    /// Where each node drawn is, by its id: a card, or in a wait's chip.
    pub index: HashMap<NodeId, NodeSpot>,
}

/// Where a node is drawn: its place in [`Plane::nodes`], [`Plane::waits`] or
/// [`Plane::asides`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeSpot {
    Card(usize),
    Wait(usize),
    Aside(usize),
}

impl Plane {
    /// The card of `id`, if it is drawn.
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&NodePlace> {
        match self.index.get(&id)? {
            NodeSpot::Card(at) => self.nodes.get(*at),
            NodeSpot::Wait(_) | NodeSpot::Aside(_) => None,
        }
    }

    /// Where `id` is drawn, as a card or in a chip: what a choice of it
    /// needs to stay.
    #[must_use]
    pub fn rect_of(&self, id: NodeId) -> Option<Rect> {
        match self.index.get(&id)? {
            NodeSpot::Card(at) => self.nodes.get(*at).map(|node| node.rect),
            NodeSpot::Wait(at) => self.waits.get(*at).map(|chip| chip.rect),
            NodeSpot::Aside(at) => self.asides.get(*at).map(|chip| chip.rect),
        }
    }

    /// The turn (from 0) whose card or chip `id` is.
    #[must_use]
    pub fn turn_of(&self, id: NodeId) -> Option<usize> {
        match self.index.get(&id)? {
            NodeSpot::Card(at) => self.nodes.get(*at).map(|node| node.turn),
            NodeSpot::Wait(at) => self.waits.get(*at).map(|chip| chip.turn),
            NodeSpot::Aside(at) => self.asides.get(*at).map(|chip| chip.turn),
        }
    }

    /// The foot of the newest turn: where the plane's newest node is.
    #[must_use]
    pub fn foot(&self) -> Option<f32> {
        self.frames.last().map(|frame| frame.rect.bottom())
    }

    /// What meets `view` (a rectangle of the plane), grown by `margin`: the
    /// frames found by where they are down the plane (they stack in order),
    /// then each one's cards, edges and small nodes by their own rectangle.
    /// An edge's curve stays inside the box of its two ends (its control
    /// points are), so that box is what it is held against.
    #[must_use]
    pub fn shown(&self, view: Rect, margin: f32) -> VisibleNodes {
        let view = view.grown(margin);
        let mut shown = VisibleNodes {
            notices: (0..self.notices.len())
                .filter(|at| self.notices[*at].meets(&view))
                .collect(),
            ..VisibleNodes::default()
        };
        let first = self
            .frames
            .partition_point(|frame| frame.rect.bottom() < view.y);
        for (at, frame) in self.frames.iter().enumerate().skip(first) {
            if frame.rect.y > view.bottom() {
                break;
            }
            if !frame.rect.meets(&view) {
                continue;
            }
            shown.frames.push(at);
            let meets = |rect: Rect| rect.meets(&view);
            shown
                .nodes
                .extend(frame.nodes.clone().filter(|at| meets(self.nodes[*at].rect)));
            shown.edges.extend(frame.edges.clone().filter(|at| {
                let edge = &self.edges[*at];
                meets(Rect::spanning(edge.start, edge.end))
            }));
            shown
                .waits
                .extend(frame.waits.clone().filter(|at| meets(self.waits[*at].rect)));
            shown.asides.extend(
                frame
                    .asides
                    .clone()
                    .filter(|at| meets(self.asides[*at].rect)),
            );
        }
        shown
    }

    /// The frame (its place in [`Self::frames`]) at `y` down the plane: the
    /// one there, or in a gap between two the nearer; over the first, the
    /// first, and under the last, the last. `None` on a plane of no turn.
    #[must_use]
    pub fn frame_at(&self, y: f32) -> Option<usize> {
        if self.frames.is_empty() {
            return None;
        }
        let at = self
            .frames
            .partition_point(|frame| frame.rect.bottom() < y)
            .min(self.frames.len() - 1);
        // In the gap over frame `at`: the nearer of the two.
        if at > 0 && y < self.frames[at].rect.y {
            let above = self.frames[at - 1].rect.bottom();
            if y - above < self.frames[at].rect.y - y {
                return Some(at - 1);
            }
        }
        Some(at)
    }
}

/// Whether a node is a card of its own when nothing is opened: on the spine
/// or in a fan, and not ridden inside a request or a fold.
fn is_card(node: &agent::turn::trace::TraceNode) -> bool {
    node.inside.is_none() && matches!(node.cell.lane, Lane::Spine | Lane::Fan { .. })
}

/// The middle of a card in a row: the spine, or its place in a fan centred
/// on it.
fn centre_of(lane: Lane, metrics: &TraceMetrics) -> f32 {
    match lane {
        Lane::Fan { at, of } => {
            let pitch = metrics.node_w + metrics.frame.col_gap;
            (at as f32 - (of.saturating_sub(1)) as f32 / 2.) * pitch
        }
        _ => 0.,
    }
}

/// Lay `trace` out at `metrics`: its turns as frames down the plane, oldest first,
/// with the quiet row over the first saved one.
#[must_use]
pub fn lay_out(trace: &Trace, metrics: &TraceMetrics) -> Plane {
    let turns: Vec<(TurnLayout, bool)> = trace
        .turns
        .iter()
        .enumerate()
        .map(|(at, turn)| (lay_out_turn(at, turn, metrics), turn.saved))
        .collect();
    assemble(
        turns.iter().map(|(layout, saved)| (layout, *saved)),
        metrics,
    )
}

/// The turns laid out on their own (each with whether it is a saved one),
/// stacked down the plane a gap apart, with the quiet row over the first
/// saved one.
pub fn assemble<'a>(
    turns: impl IntoIterator<Item = (&'a TurnLayout, bool)>,
    metrics: &TraceMetrics,
) -> Plane {
    let mut plane = Plane::default();
    for (layout, saved) in turns {
        plane.push_turn(layout, saved, metrics);
    }
    plane
}

impl Plane {
    /// Turn `layout` (a saved one when `saved`) stacked under the turns the
    /// plane holds, a gap under the last, with the quiet row over it when it
    /// is the first saved one.
    pub fn push_turn(&mut self, layout: &TurnLayout, saved: bool, metrics: &TraceMetrics) {
        let at = self.frames.len();
        let mut y = self
            .frames
            .last()
            .map_or(0., |frame| frame.rect.bottom() + metrics.frame.gap);
        // The bounds hold nothing yet on a plane of nothing.
        let mut fresh = self.frames.is_empty() && self.notices.is_empty();
        let mut grow = |rect: Rect, bounds: &mut Rect| {
            *bounds = if fresh { rect } else { bounds.union(&rect) };
            fresh = false;
        };
        let opens_run = saved && !self.last_saved;
        self.last_saved = saved;
        if opens_run {
            let width = metrics.frame.notice_w;
            let rect = Rect {
                x: -width / 2.,
                y,
                width,
                height: metrics.frame.notice_h,
            };
            self.notices.push(rect);
            grow(rect, &mut self.bounds);
            y += metrics.frame.notice_h + space::SMALL;
        }
        let frame = layout.frame.down(y);
        grow(frame, &mut self.bounds);
        let from = |len: usize, more: usize| len..len + more;
        self.frames.push(FramePlace {
            turn: at,
            rect: frame,
            nodes: from(self.nodes.len(), layout.nodes.len()),
            edges: from(self.edges.len(), layout.edges.len()),
            waits: from(self.waits.len(), layout.waits.len()),
            asides: from(self.asides.len(), layout.asides.len()),
        });
        for node in &layout.nodes {
            self.index.insert(node.id, NodeSpot::Card(self.nodes.len()));
            self.nodes.push(NodePlace {
                rect: node.rect.down(y),
                ..node.clone()
            });
        }
        self.edges.extend(layout.edges.iter().map(|edge| EdgePlace {
            start: edge.start.down(y),
            end: edge.end.down(y),
            ..edge.clone()
        }));
        for chip in &layout.waits {
            for id in &chip.ids {
                self.index.insert(*id, NodeSpot::Wait(self.waits.len()));
            }
            self.waits.push(ChipPlace {
                centre: chip.centre.down(y),
                rect: chip.rect.down(y),
                ..chip.clone()
            });
        }
        for chip in &layout.asides {
            for id in &chip.ids {
                self.index.insert(*id, NodeSpot::Aside(self.asides.len()));
            }
            self.asides.push(ChipPlace {
                centre: chip.centre.down(y),
                rect: chip.rect.down(y),
                ..chip.clone()
            });
        }
    }

    /// Index every card, wait and aside by its node again: for a plane made
    /// by hand.
    pub fn reindex(&mut self) {
        self.index.clear();
        for (at, node) in self.nodes.iter().enumerate() {
            self.index.insert(node.id, NodeSpot::Card(at));
        }
        for (at, chip) in self.waits.iter().enumerate() {
            for id in &chip.ids {
                self.index.insert(*id, NodeSpot::Wait(at));
            }
        }
        for (at, chip) in self.asides.iter().enumerate() {
            for id in &chip.ids {
                self.index.insert(*id, NodeSpot::Aside(at));
            }
        }
    }
}

/// One turn (number `turn_at` of the trace) on its own: its frame, its top
/// at `y = 0`, with its cards, edges and small nodes.
#[must_use]
pub fn lay_out_turn(turn_at: usize, turn: &TraceTurn, metrics: &TraceMetrics) -> TurnLayout {
    let mut layout = TurnLayout {
        frame: Rect::default(),
        nodes: Vec::new(),
        edges: Vec::new(),
        waits: Vec::new(),
        asides: Vec::new(),
    };
    if !metrics.zoom.draws_nodes() {
        layout.frame = far_frame(metrics);
        return layout;
    }
    let rows = turn
        .nodes
        .iter()
        .filter(|node| is_card(node))
        .map(|node| node.cell.row + 1)
        .max()
        .unwrap_or(1);
    let mut reach = place_cards(&mut layout, turn_at, turn, metrics, rows);
    join_cards(&mut layout, turn_at, turn);
    let sides = place_waits(&mut layout, turn_at, turn, metrics);
    place_asides(&mut layout, turn_at, turn, metrics, &mut reach);
    layout.frame = frame_around(&reach, sides, rows, metrics);
    layout
}

/// From far away a turn is its block of lanes, every one the same size.
fn far_frame(metrics: &TraceMetrics) -> Rect {
    Rect {
        x: -metrics.far.width / 2.,
        y: 0.,
        width: metrics.far.width,
        height: metrics.far.height,
    }
}

/// The top of card row `row`.
fn row_y(row: usize, metrics: &TraceMetrics) -> f32 {
    metrics.frame.top + row as f32 * (metrics.node_h + metrics.frame.row_gap)
}

/// Where the card of `id` is among those placed, if it is one.
fn placed(layout: &TurnLayout, id: NodeId) -> Option<usize> {
    layout.nodes.iter().position(|node| node.id == id)
}

/// The cards, in `rows` rows, and how far right each row reaches.
fn place_cards(
    layout: &mut TurnLayout,
    turn_at: usize,
    turn: &TraceTurn,
    metrics: &TraceMetrics,
    rows: usize,
) -> Vec<f32> {
    let mut reach = vec![metrics.node_w / 2.; rows];
    for (at, node) in turn.nodes.iter().enumerate() {
        if !is_card(node) {
            continue;
        }
        let centre = centre_of(node.cell.lane, metrics);
        let rect = Rect {
            x: (centre - metrics.node_w / 2.).round(),
            y: row_y(node.cell.row, metrics).round(),
            width: metrics.node_w,
            height: metrics.node_h,
        };
        reach[node.cell.row] = reach[node.cell.row].max(rect.right());
        layout.nodes.push(NodePlace {
            turn: turn_at,
            node: at,
            id: node.id,
            rect,
            has_in: false,
            has_out: false,
        });
    }
    reach
}

/// The edges between cards, and the ports they use.
fn join_cards(layout: &mut TurnLayout, turn_at: usize, turn: &TraceTurn) {
    for edge in &turn.edges {
        let (Some(from), Some(to)) = (placed(layout, edge.from), placed(layout, edge.to)) else {
            continue;
        };
        layout.nodes[from].has_out = true;
        layout.nodes[to].has_in = true;
        let live = turn.nodes[layout.nodes[to].node].status == NodeStatus::Running;
        layout.edges.push(EdgePlace {
            turn: turn_at,
            from: edge.from,
            to: edge.to,
            start: layout.nodes[from].rect.out_port(),
            end: layout.nodes[to].rect.in_port(),
            live,
        });
    }
}

/// The waits sit on the edge into the call they held, or into what holds
/// the call when it is folded: one chip to an edge, however many. How far
/// the chips reach either side of the spine.
fn place_waits(
    layout: &mut TurnLayout,
    turn_at: usize,
    turn: &TraceTurn,
    metrics: &TraceMetrics,
) -> f32 {
    let mut sides = 0_f32;
    for (at, node) in turn.nodes.iter().enumerate() {
        let NodeKind::Waiting { held, .. } = node.kind else {
            continue;
        };
        let target = turn
            .nodes
            .iter()
            .find(|other| other.id == held)
            .and_then(|call| {
                placed(layout, call.id)
                    .or_else(|| call.inside.and_then(|fold| placed(layout, fold)))
            });
        let Some(target) = target else {
            continue;
        };
        let into = layout.nodes[target].id;
        let centre = wait_centre(&layout.edges, into, layout.nodes[target].rect, metrics);
        if let Some(chip) = layout.waits.iter_mut().find(|chip| chip.centre == centre) {
            chip.nodes.push(at);
            chip.ids.push(node.id);
            continue;
        }
        let rect = Rect {
            x: centre.x - metrics.wait_w / 2.,
            y: centre.y - metrics.chip_h / 2.,
            width: metrics.wait_w,
            height: metrics.chip_h,
        };
        sides = sides.max(rect.right()).max(-rect.x);
        layout.waits.push(ChipPlace {
            turn: turn_at,
            nodes: vec![at],
            ids: vec![node.id],
            centre,
            rect,
        });
    }
    sides
}

/// A hook or a cut stands aside its row, right of its cards; the row's
/// `reach` grows to take it.
fn place_asides(
    layout: &mut TurnLayout,
    turn_at: usize,
    turn: &TraceTurn,
    metrics: &TraceMetrics,
    reach: &mut [f32],
) {
    let rows = reach.len();
    for (at, node) in turn.nodes.iter().enumerate() {
        let Lane::Aside { at: out } = node.cell.lane else {
            continue;
        };
        let row = node.cell.row.min(rows - 1);
        let x = reach[row] + metrics.frame.col_gap + out as f32 * (metrics.aside_w + space::SMALL);
        let y = (row_y(row, metrics) + (metrics.node_h - metrics.chip_h) / 2.).round();
        let rect = Rect {
            x: x.round(),
            y,
            width: metrics.aside_w,
            height: metrics.chip_h,
        };
        reach[row] = reach[row].max(rect.right());
        layout.asides.push(ChipPlace {
            turn: turn_at,
            nodes: vec![at],
            ids: vec![node.id],
            centre: Pt {
                x: rect.centre_x(),
                y: rect.y + metrics.chip_h / 2.,
            },
            rect,
        });
    }
}

/// The frame holds every row and every chip, centred on the spine.
fn frame_around(reach: &[f32], sides: f32, rows: usize, metrics: &TraceMetrics) -> Rect {
    let half = reach
        .iter()
        .copied()
        .fold(sides.max(metrics.node_w / 2.), f32::max)
        + metrics.frame.pad;
    let height = metrics.frame.top
        + rows as f32 * metrics.node_h
        + (rows - 1) as f32 * metrics.frame.row_gap
        + metrics.frame.pad;
    Rect {
        x: -half.round(),
        y: 0.,
        width: 2. * half.round(),
        height,
    }
}

/// Where the waits on the edge into `into` (drawn at `rect`) stand: the
/// middle of that edge, or over the card when no edge comes into it.
fn wait_centre(edges: &[EdgePlace], into: NodeId, rect: Rect, metrics: &TraceMetrics) -> Pt {
    let mid = edges.iter().find(|edge| edge.to == into).map_or(
        Pt {
            x: rect.centre_x(),
            y: rect.y - metrics.frame.row_gap / 2.,
        },
        |edge| midpoint(edge.start, edge.end),
    );
    Pt {
        x: mid.x.round(),
        y: mid.y.round(),
    }
}

/// The middle of the edge from `start` to `end`: its curve leaves and
/// arrives upright, so at its middle it is half way across and half way
/// down.
#[must_use]
pub fn midpoint(start: Pt, end: Pt) -> Pt {
    Pt {
        x: f32::midpoint(start.x, end.x),
        y: f32::midpoint(start.y, end.y),
    }
}

/// The two control points of the edge from `start` to `end`: straight down
/// out of the port, and straight down into the next, so the edge leaves and
/// arrives upright.
#[must_use]
pub fn controls(start: Pt, end: Pt) -> (Pt, Pt) {
    let mid = f32::midpoint(start.y, end.y);
    (Pt { x: start.x, y: mid }, Pt { x: end.x, y: mid })
}

/// `samples + 1` points along the edge from `start` to `end`.
#[must_use]
pub fn along(start: Pt, end: Pt, samples: usize) -> Vec<Pt> {
    let (first_control, second_control) = controls(start, end);
    (0..=samples)
        .map(|step| {
            let share = step as f32 / samples.max(1) as f32;
            let rest = 1. - share;
            let (w0, w1, w2, w3) = (
                rest * rest * rest,
                3. * rest * rest * share,
                3. * rest * share * share,
                share * share * share,
            );
            Pt {
                x: w0 * start.x + w1 * first_control.x + w2 * second_control.x + w3 * end.x,
                y: w0 * start.y + w1 * first_control.y + w2 * second_control.y + w3 * end.y,
            }
        })
        .collect()
}

/// The dashes of a line through `points`: `on` drawn, `off` left out, the
/// pattern moved `offset` along it (a dash that moves forward with each tick).
#[must_use]
pub fn dashes(points: &[Pt], on: f32, off: f32, offset: f32) -> Vec<Vec<Pt>> {
    let period = on + off;
    if points.len() < 2 || on <= 0. || period <= 0. {
        return Vec::new();
    }
    // Where along the line, from its start, the pattern is: a dash begins at
    // every multiple of the period, shifted by the offset.
    let phase = offset.rem_euclid(period);
    let drawn = |at: f32| (at - phase).rem_euclid(period) < on;
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut current: Vec<Pt> = Vec::new();
    let mut walked = 0.;
    for pair in points.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let length = ((to.x - from.x).powi(2) + (to.y - from.y).powi(2)).sqrt();
        if length <= f32::EPSILON {
            continue;
        }
        // Cut the segment where the pattern turns on or off.
        let mut cuts = vec![0.];
        let mut next = walked - (walked - phase).rem_euclid(period);
        while next < walked + length {
            for edge in [next, next + on] {
                if edge > walked && edge < walked + length {
                    cuts.push(edge - walked);
                }
            }
            next += period;
        }
        cuts.push(length);
        cuts.sort_by(f32::total_cmp);
        for window in cuts.windows(2) {
            let (cut_from, cut_to) = (window[0], window[1]);
            if cut_to - cut_from <= f32::EPSILON {
                continue;
            }
            let point = |distance: f32| Pt {
                x: from.x + (to.x - from.x) * distance / length,
                y: from.y + (to.y - from.y) * distance / length,
            };
            if drawn(walked + f32::midpoint(cut_from, cut_to)) {
                if current.is_empty() {
                    current.push(point(cut_from));
                }
                current.push(point(cut_to));
            } else if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        }
        walked += length;
    }
    if current.len() > 1 {
        out.push(current);
    }
    out
}
