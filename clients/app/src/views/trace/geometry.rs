//! Where everything of the Trace plane sits (`app.md` §16): the SDK's cells
//! (`agent::turn::trace::Cell`) turned into rectangles on the plane, in the
//! plane's own pixels, with the spine at `x = 0` and the first frame's top at
//! `y = 0`. Nothing here reads a window, so the layout is tested as numbers.
//!
//! A zoom step is one set of [`Metrics`]: every size the layout uses comes
//! from [`Metrics::at`], so a step adds an arm there (and a node's design for
//! it), never a size elsewhere. This build draws [`Zoom::Near`] alone.

use agent::turn::trace::{Lane, NodeId, NodeKind, NodeStatus, Trace, TraceTurn};

use crate::theme::{space, Slot, TextSize};

/// How far the plane is zoomed out: what a node is at each step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Zoom {
    /// The full card: reading what happened.
    #[default]
    Near,
}

/// Every size of the layout at one zoom step and one text size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// A node's card.
    pub node_w: f32,
    pub node_h: f32,
    /// The space inside a card, across and down.
    pub pad_x: f32,
    pub pad_y: f32,
    /// The tile that holds the kind's icon, square.
    pub tile: f32,
    /// Between a card's two rows.
    pub line_gap: f32,
    /// The room between two rows, which an edge curves through.
    pub row_gap: f32,
    /// Between two cards side by side, and before a row's asides.
    pub col_gap: f32,
    /// A frame's room around its cards, at its sides and its foot.
    pub frame_pad: f32,
    /// A frame's room over its first row: its title sits on the top edge.
    pub frame_top: f32,
    /// Between two frames.
    pub frame_gap: f32,
    /// The quiet row that says what a saved turn keeps.
    pub notice_h: f32,
    /// A small node: a wait on an edge, a hook or a cut aside its row.
    pub chip_h: f32,
    pub aside_w: f32,
    /// A port's ring, across.
    pub port: f32,
    /// The distance between two dots of the ground.
    pub dot_pitch: f32,
}

impl Metrics {
    /// The sizes at `zoom` for text of `size`: every one derives from the
    /// type and space scales, so the cards grow with the text.
    #[must_use]
    pub fn at(zoom: Zoom, size: TextSize) -> Self {
        match zoom {
            Zoom::Near => Self::near(size),
        }
    }

    fn near(size: TextSize) -> Self {
        let ui = Slot::Ui.size_at(size);
        let line = Slot::Ui.line_at(size);
        let tile = space::compact(size);
        let (pad_x, pad_y, line_gap) = (space::M, space::S, space::XS);
        Self {
            // Seventeen of the chrome's letters, 222 px at the default size;
            // even, so a card on the spine is centred on it to the pixel.
            node_w: (17. * ui / 2.).round() * 2.,
            node_h: 2. * pad_y + tile + line_gap + line,
            pad_x,
            pad_y,
            tile,
            line_gap,
            row_gap: 2. * space::XL,
            col_gap: space::L,
            frame_pad: space::XL,
            // The title inside the frame at its top left, then room.
            frame_top: space::S + Slot::Meta.line_at(size) + space::M,
            frame_gap: space::XL + space::S,
            notice_h: line + space::S,
            chip_h: tile,
            aside_w: (9. * ui / 2.).round() * 2.,
            port: 6.,
            dot_pitch: space::XL,
        }
    }
}

/// A point on the plane.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

/// A rectangle on the plane.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    #[must_use]
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    #[must_use]
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    #[must_use]
    pub fn centre_x(&self) -> f32 {
        self.x + self.w / 2.
    }

    /// Where an edge comes in: the middle of the top edge.
    #[must_use]
    pub fn in_port(&self) -> Pt {
        Pt {
            x: self.centre_x(),
            y: self.y,
        }
    }

    /// Where an edge leaves: the middle of the bottom edge.
    #[must_use]
    pub fn out_port(&self) -> Pt {
        Pt {
            x: self.centre_x(),
            y: self.bottom(),
        }
    }

    /// The smallest rectangle that holds both.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// A turn's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePlace {
    /// The turn, by its place in [`Trace::turns`].
    pub turn: usize,
    pub rect: Rect,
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
    /// The quiet row over the first saved turn (`present::SAVED_KEEPS`).
    pub notice: Option<Rect>,
    /// What the plane holds, every frame and the notice: what a pan keeps in
    /// view.
    pub bounds: Rect,
}

impl Plane {
    /// The card of `id`, if it is drawn.
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&NodePlace> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Where `id` is drawn, as a card or in a chip: what a choice of it
    /// needs to stay.
    #[must_use]
    pub fn rect_of(&self, id: NodeId) -> Option<Rect> {
        self.node(id).map(|node| node.rect).or_else(|| {
            self.waits
                .iter()
                .find(|chip| chip.ids.contains(&id))
                .map(|chip| chip.rect)
        })
    }

    /// The foot of the newest turn: where the plane's newest node is.
    #[must_use]
    pub fn foot(&self) -> Option<f32> {
        self.frames.last().map(|frame| frame.rect.bottom())
    }
}

impl Pt {
    fn down(self, by: f32) -> Self {
        Self {
            x: self.x,
            y: self.y + by,
        }
    }
}

impl Rect {
    fn down(self, by: f32) -> Self {
        Self {
            y: self.y + by,
            ..self
        }
    }
}

/// Whether a node is a card of its own when nothing is opened: on the spine
/// or in a fan, and not ridden inside a request or a fold.
fn is_card(node: &agent::turn::trace::TraceNode) -> bool {
    node.inside.is_none() && matches!(node.cell.lane, Lane::Spine | Lane::Fan { .. })
}

/// The middle of a card in a row: the spine, or its place in a fan centred
/// on it.
fn centre_of(lane: Lane, m: &Metrics) -> f32 {
    match lane {
        Lane::Fan { at, of } => {
            let pitch = m.node_w + m.col_gap;
            (at as f32 - (of.saturating_sub(1)) as f32 / 2.) * pitch
        }
        _ => 0.,
    }
}

/// Lay `trace` out at `m`: its turns as frames down the plane, oldest first,
/// with the quiet row over the first saved one.
#[must_use]
pub fn lay_out(trace: &Trace, m: &Metrics) -> Plane {
    let turns: Vec<(TurnLayout, bool)> = trace
        .turns
        .iter()
        .enumerate()
        .map(|(at, turn)| (lay_out_turn(at, turn, m), turn.saved))
        .collect();
    assemble(turns.iter().map(|(layout, saved)| (layout, *saved)), m)
}

/// The turns laid out on their own (each with whether it is a saved one),
/// stacked down the plane a gap apart, with the quiet row over the first
/// saved one.
pub fn assemble<'a>(turns: impl IntoIterator<Item = (&'a TurnLayout, bool)>, m: &Metrics) -> Plane {
    let mut plane = Plane::default();
    let mut y = 0.;
    let mut bounds: Option<Rect> = None;
    let grow = |rect: Rect, bounds: &mut Option<Rect>| {
        *bounds = Some(bounds.map_or(rect, |held| held.union(&rect)));
    };
    for (at, (layout, saved)) in turns.into_iter().enumerate() {
        if saved && plane.notice.is_none() {
            let width = 4. * m.node_w;
            let rect = Rect {
                x: -width / 2.,
                y,
                w: width,
                h: m.notice_h,
            };
            plane.notice = Some(rect);
            grow(rect, &mut bounds);
            y += m.notice_h + space::S;
        }
        let frame = layout.frame.down(y);
        grow(frame, &mut bounds);
        plane.frames.push(FramePlace {
            turn: at,
            rect: frame,
        });
        plane
            .nodes
            .extend(layout.nodes.iter().map(|node| NodePlace {
                rect: node.rect.down(y),
                ..node.clone()
            }));
        plane
            .edges
            .extend(layout.edges.iter().map(|edge| EdgePlace {
                start: edge.start.down(y),
                end: edge.end.down(y),
                ..edge.clone()
            }));
        for (into, from) in [
            (&mut plane.waits, &layout.waits),
            (&mut plane.asides, &layout.asides),
        ] {
            into.extend(from.iter().map(|chip| ChipPlace {
                centre: chip.centre.down(y),
                rect: chip.rect.down(y),
                ..chip.clone()
            }));
        }
        y = frame.bottom() + m.frame_gap;
    }
    plane.bounds = bounds.unwrap_or_default();
    plane
}

/// One turn (number `turn_at` of the trace) on its own: its frame, its top
/// at `y = 0`, with its cards, edges and small nodes.
#[must_use]
pub fn lay_out_turn(turn_at: usize, turn: &TraceTurn, m: &Metrics) -> TurnLayout {
    let mut layout = TurnLayout {
        frame: Rect::default(),
        nodes: Vec::new(),
        edges: Vec::new(),
        waits: Vec::new(),
        asides: Vec::new(),
    };
    let rows = turn
        .nodes
        .iter()
        .filter(|node| is_card(node))
        .map(|node| node.cell.row + 1)
        .max()
        .unwrap_or(1);
    let row_y = |row: usize| m.frame_top + row as f32 * (m.node_h + m.row_gap);
    // The cards, and how far right each row reaches.
    let mut reach = vec![m.node_w / 2.; rows];
    for (at, node) in turn.nodes.iter().enumerate() {
        if !is_card(node) {
            continue;
        }
        let centre = centre_of(node.cell.lane, m);
        let rect = Rect {
            x: (centre - m.node_w / 2.).round(),
            y: row_y(node.cell.row).round(),
            w: m.node_w,
            h: m.node_h,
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
    // The edges between cards, and the ports they use.
    let placed = |layout: &TurnLayout, id: NodeId| -> Option<usize> {
        layout.nodes.iter().position(|node| node.id == id)
    };
    for edge in &turn.edges {
        let (Some(from), Some(to)) = (placed(&layout, edge.from), placed(&layout, edge.to)) else {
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
    // The waits sit on the edge into the call they held, or into what holds
    // the call when it is folded: one chip to an edge, however many.
    let mut sides = 0_f32;
    for (at, node) in turn.nodes.iter().enumerate() {
        let NodeKind::Waiting { held } = node.kind else {
            continue;
        };
        let target = turn
            .nodes
            .iter()
            .find(|other| other.id == held)
            .and_then(|call| {
                placed(&layout, call.id)
                    .or_else(|| call.inside.and_then(|fold| placed(&layout, fold)))
            });
        let Some(target) = target else {
            continue;
        };
        let into = layout.nodes[target].id;
        let centre = wait_centre(&layout.edges, into, layout.nodes[target].rect, m);
        if let Some(chip) = layout.waits.iter_mut().find(|chip| chip.centre == centre) {
            chip.nodes.push(at);
            chip.ids.push(node.id);
            continue;
        }
        let rect = Rect {
            x: centre.x - m.node_w / 2.,
            y: centre.y - m.chip_h / 2.,
            w: m.node_w,
            h: m.chip_h,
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
    // A hook or a cut stands aside its row, right of its cards.
    for (at, node) in turn.nodes.iter().enumerate() {
        let Lane::Aside { at: out } = node.cell.lane else {
            continue;
        };
        let row = node.cell.row.min(rows - 1);
        let x = reach[row] + m.col_gap + out as f32 * (m.aside_w + space::S);
        let y = (row_y(row) + (m.node_h - m.chip_h) / 2.).round();
        let rect = Rect {
            x: x.round(),
            y,
            w: m.aside_w,
            h: m.chip_h,
        };
        reach[row] = reach[row].max(rect.right());
        layout.asides.push(ChipPlace {
            turn: turn_at,
            nodes: vec![at],
            ids: vec![node.id],
            centre: Pt {
                x: rect.centre_x(),
                y: rect.y + m.chip_h / 2.,
            },
            rect,
        });
    }
    // The frame holds every row and every chip, centred on the spine.
    let half = reach
        .iter()
        .copied()
        .fold(sides.max(m.node_w / 2.), f32::max)
        + m.frame_pad;
    let height = m.frame_top + rows as f32 * m.node_h + (rows - 1) as f32 * m.row_gap + m.frame_pad;
    layout.frame = Rect {
        x: -half.round(),
        y: 0.,
        w: 2. * half.round(),
        h: height,
    };
    layout
}

/// Where the waits on the edge into `into` (drawn at `rect`) stand: the
/// middle of that edge, or over the card when no edge comes into it.
fn wait_centre(edges: &[EdgePlace], into: NodeId, rect: Rect, m: &Metrics) -> Pt {
    let mid = edges.iter().find(|edge| edge.to == into).map_or(
        Pt {
            x: rect.centre_x(),
            y: rect.y - m.row_gap / 2.,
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
    let (a, b) = controls(start, end);
    (0..=samples)
        .map(|step| {
            let t = step as f32 / samples.max(1) as f32;
            let u = 1. - t;
            let (w0, w1, w2, w3) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
            Pt {
                x: w0 * start.x + w1 * a.x + w2 * b.x + w3 * end.x,
                y: w0 * start.y + w1 * a.y + w2 * b.y + w3 * end.y,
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
            let (a, b) = (window[0], window[1]);
            if b - a <= f32::EPSILON {
                continue;
            }
            let point = |d: f32| Pt {
                x: from.x + (to.x - from.x) * d / length,
                y: from.y + (to.y - from.y) * d / length,
            };
            if drawn(walked + f32::midpoint(a, b)) {
                if current.is_empty() {
                    current.push(point(a));
                }
                current.push(point(b));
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

/// How far the plane is moved: the spine's offset from the middle of the
/// view, across, and the plane's top's offset from the view's top, down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pan {
    pub x: f32,
    pub y: f32,
}

/// The size of the part of the window the plane is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub w: f32,
    pub h: f32,
}

/// The least of the plane that stays in view at any pan, each way.
const KEEP: f32 = 80.;

/// `pan` held so that some of what the plane holds stays in view: the
/// session is never lost off screen.
#[must_use]
pub fn clamp(pan: Pan, bounds: Rect, view: View) -> Pan {
    let keep_x = KEEP.min(view.w / 4.);
    let keep_y = KEEP.min(view.h / 4.);
    // Across, the spine is at the view's middle with no pan.
    let half = view.w / 2.;
    let (least_x, most_x) = (-half + keep_x - bounds.right(), half - keep_x - bounds.x);
    let (least_y, most_y) = (keep_y - bounds.bottom(), view.h - keep_y - bounds.y);
    Pan {
        x: pan
            .x
            .clamp(least_x.min(most_x), most_x.max(least_x))
            .round(),
        y: pan
            .y
            .clamp(least_y.min(most_y), most_y.max(least_y))
            .round(),
    }
}

/// The room left over a frame's top when it is brought into view, for its
/// title.
fn top_room(m: &Metrics) -> f32 {
    m.frame_gap
}

/// The spine in the middle and the last turn's top in view.
fn last_top(plane: &Plane, m: &Metrics) -> Pan {
    let top = plane.frames.last().map_or(0., |frame| frame.rect.y);
    Pan {
        x: 0.,
        y: (top_room(m) - top).round(),
    }
}

/// Where the plane opens in a view of `view`: the spine in the middle and
/// the last turn's top in view; the whole session from its top when it all
/// fits.
#[must_use]
pub fn opening(plane: &Plane, m: &Metrics, view: View) -> Pan {
    let room = top_room(m) + m.frame_pad;
    if plane.bounds.h + room <= view.h {
        return Pan {
            x: 0.,
            y: (top_room(m) - plane.bounds.y).round(),
        };
    }
    last_top(plane, m)
}

/// `pan`, moved across just so far that `rect` is inside the view with
/// [`KEEP`] to spare at each side, when the view is wide enough for that.
#[must_use]
pub fn keep_in_view(pan: Pan, rect: Rect, view: View) -> Pan {
    let spare = KEEP.min(((view.w - rect.w) / 2.).max(0.));
    let left = view.w / 2. + rect.x + pan.x;
    let right = left + rect.w;
    let x = if right > view.w - spare {
        pan.x - (right - (view.w - spare))
    } else if left < spare {
        pan.x + (spare - left)
    } else {
        pan.x
    };
    Pan {
        x: x.round(),
        y: pan.y,
    }
}

/// Where the plane shows turn `turn` (from 0): the spine in the middle, the
/// turn's top in view. `None` for a turn it does not hold.
#[must_use]
pub fn revealing(plane: &Plane, m: &Metrics, turn: usize) -> Option<Pan> {
    let frame = plane.frames.get(turn)?;
    Some(Pan {
        x: 0.,
        y: (top_room(m) - frame.rect.y).round(),
    })
}

/// Where the plane is while it follows the turn, from `pan`: where it was
/// while the newest of the last turn (its foot) is in view; else moved up
/// just as far as puts that foot at the view's foot. It never moves for what
/// is already in view.
#[must_use]
pub fn follow(pan: Pan, plane: &Plane, m: &Metrics, view: View) -> Pan {
    let Some(foot) = plane.foot() else {
        return pan;
    };
    let room = view.h - m.frame_pad;
    if foot + pan.y <= room {
        return pan;
    }
    Pan {
        x: pan.x,
        y: (room - foot).round(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use agent::turn::trace::{
        Cell, EdgeKind, NodeId, NodeKind, NodeStatus, Outcome, TraceEdge, TraceNode, TraceTurn,
    };

    fn m() -> Metrics {
        Metrics::at(Zoom::Near, TextSize::DEFAULT)
    }

    fn node(id: u64, kind: NodeKind, row: usize, lane: Lane) -> TraceNode {
        TraceNode {
            id: NodeId(id),
            kind,
            label: format!("node {id}"),
            began_ms: 0,
            elapsed_ms: 0,
            status: NodeStatus::Done,
            request: None,
            cell: Cell { row, lane },
            inside: None,
            step: None,
        }
    }

    fn turn(nodes: Vec<TraceNode>, edges: &[(u64, u64)]) -> TraceTurn {
        TraceTurn {
            n: 1,
            began: std::time::SystemTime::UNIX_EPOCH,
            elapsed_ms: 0,
            tokens_in: 0,
            tokens_out: 0,
            outcome: Outcome::Done,
            saved: false,
            nodes,
            edges: edges
                .iter()
                .map(|(from, to)| TraceEdge {
                    from: NodeId(*from),
                    to: NodeId(*to),
                    kind: EdgeKind::Next,
                })
                .collect(),
        }
    }

    fn of(turns: Vec<TraceTurn>) -> Trace {
        Trace { turns }
    }

    fn at(plane: &Plane, id: u64) -> Rect {
        plane.node(NodeId(id)).expect("drawn").rect
    }

    /// Sizes follow the text size: a card at the default is 220 px wide,
    /// and every size grows, never shrinks, as the text does.
    #[test]
    fn the_cards_follow_the_text_size() {
        let small = Metrics::at(Zoom::Near, TextSize::MIN);
        let default = m();
        let large = Metrics::at(Zoom::Near, TextSize::MAX);
        assert_eq!(default.node_w, 222.);
        for (a, b) in [(small, default), (default, large)] {
            assert!(a.node_w <= b.node_w && a.node_h <= b.node_h && a.tile <= b.tile);
            assert!(a.chip_h <= b.chip_h && a.aside_w <= b.aside_w);
        }
        assert!(large.node_w > default.node_w && large.node_h > default.node_h);
        // The two rows fit the card at every size.
        for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
            let at = Metrics::at(Zoom::Near, size);
            assert!(
                at.pad_y * 2. + at.tile + at.line_gap + Slot::Ui.line_at(size) <= at.node_h + 0.01
            );
        }
    }

    /// The spine: your message, a request and the end one under another in
    /// the middle column, joined at their ports.
    #[test]
    fn the_spine_runs_down_the_middle() {
        let trace = of(vec![turn(
            vec![
                node(1, NodeKind::You, 0, Lane::Spine),
                node(2, NodeKind::Thinking, 1, Lane::Spine),
                node(3, NodeKind::End(Outcome::Done), 2, Lane::Spine),
            ],
            &[(1, 2), (2, 3)],
        )]);
        let m = m();
        let plane = lay_out(&trace, &m);
        let (you, model, end) = (at(&plane, 1), at(&plane, 2), at(&plane, 3));
        for card in [you, model, end] {
            assert!((card.centre_x()).abs() < 1., "on the spine: {card:?}");
            assert_eq!((card.w, card.h), (m.node_w, m.node_h));
        }
        assert_eq!(
            model.y - you.bottom(),
            m.row_gap,
            "a row's room for the edge"
        );
        assert_eq!(end.y - model.bottom(), m.row_gap);
        assert_eq!(plane.edges.len(), 2);
        assert_eq!(plane.edges[0].start, you.out_port());
        assert_eq!(plane.edges[0].end, model.in_port());
        let ports = |id| {
            let found = plane.node(NodeId(id)).unwrap();
            (found.has_in, found.has_out)
        };
        assert_eq!(ports(1), (false, true), "your message has no way in");
        assert_eq!(ports(2), (true, true));
        assert_eq!(ports(3), (true, false), "the end, no way out");
        let frame = plane.frames[0].rect;
        assert_eq!(frame.y, 0.);
        assert_eq!(you.y, m.frame_top);
        assert_eq!(frame.bottom(), end.bottom() + m.frame_pad);
        assert!((frame.centre_x()).abs() < 1., "centred on the spine");
    }

    /// A fan's calls stand side by side, centred on the spine, a card and a
    /// gap apart; the frame is wide enough for them.
    #[test]
    fn a_fan_is_centred_on_the_spine() {
        let fan = |id, at| node(id, NodeKind::Thinking, 1, Lane::Fan { at, of: 3 });
        let trace = of(vec![turn(
            vec![
                node(1, NodeKind::You, 0, Lane::Spine),
                fan(2, 0),
                fan(3, 1),
                fan(4, 2),
            ],
            &[(1, 2), (1, 3), (1, 4)],
        )]);
        let m = m();
        let plane = lay_out(&trace, &m);
        let (left, middle, right) = (at(&plane, 2), at(&plane, 3), at(&plane, 4));
        assert!(middle.centre_x().abs() < 1.);
        assert_eq!(left.y, middle.y);
        assert_eq!(right.y, middle.y);
        assert!((middle.x - left.right() - m.col_gap).abs() < 1.);
        assert!((left.centre_x() + right.centre_x()).abs() < 1., "symmetric");
        let frame = plane.frames[0].rect;
        assert!(
            frame.x <= left.x - m.frame_pad + 1.
                && frame.right() >= right.right() + m.frame_pad - 1.
        );
        // Each call's edge leaves the one port and comes in at its own.
        let ends: Vec<Pt> = plane.edges.iter().map(|edge| edge.end).collect();
        assert_eq!(ends, [left.in_port(), middle.in_port(), right.in_port()]);
    }

    /// A fold is one card on the spine; the calls inside it are not drawn,
    /// and a wait on one of them sits on the edge into the fold.
    #[test]
    fn a_fold_is_one_card_and_its_calls_are_inside_it() {
        let mut calls: Vec<TraceNode> = (0..6)
            .map(|at| {
                let mut call = node(
                    10 + at,
                    NodeKind::Thinking,
                    1,
                    Lane::Fan {
                        at: at as usize,
                        of: 6,
                    },
                );
                call.inside = Some(NodeId(9));
                call
            })
            .collect();
        let mut wait = node(20, NodeKind::Waiting { held: NodeId(12) }, 1, Lane::OnEdge);
        wait.inside = Some(NodeId(9));
        let mut nodes = vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(
                9,
                NodeKind::Fold {
                    calls: (10..16).map(NodeId).collect(),
                },
                1,
                Lane::Spine,
            ),
        ];
        nodes.append(&mut calls);
        nodes.push(wait);
        let trace = of(vec![turn(nodes, &[(1, 9)])]);
        let plane = lay_out(&trace, &m());
        assert_eq!(plane.nodes.len(), 2, "your message and the fold");
        assert!(at(&plane, 9).centre_x().abs() < 1.);
        assert_eq!(plane.waits.len(), 1);
        let mid = midpoint(at(&plane, 1).out_port(), at(&plane, 9).in_port());
        assert_eq!(
            plane.waits[0].centre,
            Pt {
                x: mid.x.round(),
                y: mid.y.round()
            },
            "on the edge into the fold"
        );
    }

    /// Six gated calls folded into one card, each waited on: one chip on the
    /// edge into the fold says them all, and the frame and the plane hold it.
    #[test]
    fn the_waits_on_one_edge_are_one_chip() {
        let mut nodes = vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(
                9,
                NodeKind::Fold {
                    calls: (10..16).map(NodeId).collect(),
                },
                1,
                Lane::Spine,
            ),
        ];
        for at in 0..6_u64 {
            let mut call = node(
                10 + at,
                NodeKind::Thinking,
                1,
                Lane::Fan {
                    at: at as usize,
                    of: 6,
                },
            );
            call.inside = Some(NodeId(9));
            nodes.push(call);
            let mut wait = node(
                20 + at,
                NodeKind::Waiting {
                    held: NodeId(10 + at),
                },
                1,
                Lane::OnEdge,
            );
            wait.inside = Some(NodeId(9));
            nodes.push(wait);
        }
        let trace = of(vec![turn(nodes, &[(1, 9)])]);
        let m = m();
        let plane = lay_out(&trace, &m);
        assert_eq!(plane.waits.len(), 1, "one chip: {:?}", plane.waits);
        let chip = &plane.waits[0];
        assert_eq!(chip.ids, (20..26).map(NodeId).collect::<Vec<_>>());
        let frame = plane.frames[0].rect;
        assert!(frame.x <= chip.rect.x && frame.right() >= chip.rect.right());
        assert!(plane.bounds.right() >= chip.rect.right());
        assert_eq!(
            plane.rect_of(NodeId(23)),
            Some(chip.rect),
            "a wait in it is drawn"
        );
    }

    /// A wait sits at the middle of the edge into the call it held.
    #[test]
    fn a_wait_sits_on_the_edge_into_its_call() {
        let fan = |id, at| node(id, NodeKind::Thinking, 1, Lane::Fan { at, of: 2 });
        let trace = of(vec![turn(
            vec![
                node(1, NodeKind::You, 0, Lane::Spine),
                fan(2, 0),
                fan(3, 1),
                node(4, NodeKind::Waiting { held: NodeId(3) }, 1, Lane::OnEdge),
            ],
            &[(1, 2), (1, 3)],
        )]);
        let m = m();
        let plane = lay_out(&trace, &m);
        let (you, held) = (at(&plane, 1), at(&plane, 3));
        let wait = &plane.waits[0];
        assert_eq!(wait.ids, [NodeId(4)]);
        let mid = midpoint(you.out_port(), held.in_port());
        assert_eq!(
            wait.centre,
            Pt {
                x: mid.x.round(),
                y: mid.y.round()
            }
        );
        assert!(
            wait.centre.y > you.bottom() && wait.centre.y < held.y,
            "between the rows"
        );
        assert!(wait.centre.x > 0., "on the way to the right-hand call");
        assert!(plane.node(NodeId(4)).is_none(), "a wait is no card");
    }

    /// Frames stack down the plane, a gap apart, and a saved turn has the
    /// quiet row over the first of them.
    #[test]
    fn frames_stack_down_the_plane_with_the_saved_row_over_the_first_saved() {
        let saved = |n: u64| {
            let mut kept = turn(
                vec![
                    node(n * 10, NodeKind::You, 0, Lane::Spine),
                    node(n * 10 + 1, NodeKind::Text { answer: true }, 1, Lane::Spine),
                ],
                &[(n * 10, n * 10 + 1)],
            );
            kept.saved = true;
            kept
        };
        let live = turn(vec![node(99, NodeKind::You, 0, Lane::Spine)], &[]);
        let trace = of(vec![saved(1), saved(2), live]);
        let m = m();
        let plane = lay_out(&trace, &m);
        let notice = plane.notice.expect("the saved row");
        let frames: Vec<Rect> = plane.frames.iter().map(|frame| frame.rect).collect();
        assert_eq!(frames.len(), 3);
        assert!(notice.bottom() <= frames[0].y, "over the first saved turn");
        for pair in frames.windows(2) {
            assert_eq!(pair[1].y - pair[0].bottom(), m.frame_gap);
        }
        assert_eq!(plane.bounds.y, notice.y);
        assert_eq!(plane.bounds.bottom(), frames[2].bottom());
        // A turn of one card is one row tall.
        assert_eq!(frames[2].h, m.frame_top + m.node_h + m.frame_pad);
        assert!(lay_out(&of(vec![turn(vec![], &[])]), &m).notice.is_none());
    }

    /// A hook stands aside its row, right of the row's cards, inside the
    /// frame.
    #[test]
    fn an_aside_stands_right_of_its_row() {
        let trace = of(vec![turn(
            vec![
                node(1, NodeKind::You, 0, Lane::Spine),
                node(2, NodeKind::Hook, 0, Lane::Aside { at: 0 }),
                node(3, NodeKind::Context, 0, Lane::Aside { at: 1 }),
            ],
            &[],
        )]);
        let m = m();
        let plane = lay_out(&trace, &m);
        let you = at(&plane, 1);
        let (hook, cut) = (plane.asides[0].rect, plane.asides[1].rect);
        assert!((hook.x - you.right() - m.col_gap).abs() < 1.);
        assert!(cut.x > hook.right());
        assert!(
            hook.y > you.y && hook.bottom() < you.bottom(),
            "in the row's middle"
        );
        assert!(plane.frames[0].rect.right() >= cut.right() + m.frame_pad - 1.);
    }

    /// The edge into a node that runs is the live one.
    #[test]
    fn the_edge_into_a_running_node_is_live() {
        let mut running = node(2, NodeKind::Thinking, 1, Lane::Spine);
        running.status = NodeStatus::Running;
        let trace = of(vec![turn(
            vec![node(1, NodeKind::You, 0, Lane::Spine), running],
            &[(1, 2)],
        )]);
        let plane = lay_out(&trace, &m());
        assert!(plane.edges[0].live);
    }

    /// A pan keeps some of the plane in view: dragged far off any way, the
    /// session stays on screen, and a pan inside the room is kept.
    #[test]
    fn a_pan_never_loses_the_session() {
        let bounds = Rect {
            x: -150.,
            y: 0.,
            w: 300.,
            h: 2_000.,
        };
        let view = View { w: 800., h: 600. };
        let kept = clamp(Pan { x: 20., y: -400. }, bounds, view);
        assert_eq!(kept, Pan { x: 20., y: -400. });
        let up = clamp(Pan { x: 0., y: -10_000. }, bounds, view);
        assert_eq!(up.y, KEEP - bounds.bottom(), "the foot stays in view");
        let down = clamp(Pan { x: 0., y: 10_000. }, bounds, view);
        assert_eq!(down.y, view.h - KEEP - bounds.y, "the top stays in view");
        let left = clamp(Pan { x: -10_000., y: 0. }, bounds, view);
        assert_eq!(left.x, -view.w / 2. + KEEP - bounds.right());
        let right = clamp(Pan { x: 10_000., y: 0. }, bounds, view);
        assert_eq!(right.x, view.w / 2. - KEEP - bounds.x);
        // On a tiny view the room shrinks with it and still holds.
        let tiny = clamp(Pan { x: 0., y: 10_000. }, bounds, View { w: 100., h: 100. });
        assert_eq!(tiny.y, 75.);
    }

    /// The plane opens on the last turn's top (on the whole session when it
    /// fits); following moves it only when the newest is out of view, and
    /// then just so far that it is in view. While it follows a turn
    /// taller than the view it keeps the turn's foot in view.
    #[test]
    fn the_plane_opens_on_the_last_turn_and_follows_its_foot() {
        let long = |n: u64, rows: usize| {
            turn(
                (0..rows)
                    .map(|row| node(n * 100 + row as u64, NodeKind::Thinking, row, Lane::Spine))
                    .collect(),
                &[],
            )
        };
        let m = m();
        let plane = lay_out(&of(vec![long(1, 2), long(2, 3)]), &m);
        let last = plane.frames[1].rect;
        let short = View { w: 800., h: 300. };
        let open = opening(&plane, &m, short);
        assert_eq!(open.x, 0.);
        assert_eq!(
            last.y + open.y,
            m.frame_gap,
            "its top in view, room for its title"
        );
        let tall = View { w: 800., h: 2_000. };
        assert_eq!(
            opening(&plane, &m, tall).y,
            m.frame_gap,
            "it all fits: the session from its top"
        );
        // Everything in view: following moves nothing.
        let fits = opening(&plane, &m, tall);
        assert_eq!(follow(fits, &plane, &m, tall), fits, "it stays put");
        // The foot below the view: it comes up just far enough.
        let moved = follow(open, &plane, &m, short);
        assert_eq!(moved.x, open.x);
        assert_eq!(
            last.bottom() + moved.y,
            short.h - m.frame_pad,
            "its foot at the view's foot"
        );
        assert_eq!(follow(moved, &plane, &m, short), moved, "and stays there");
    }

    /// A dash pattern moved along: the dashes are `on` long, `off` apart,
    /// and moving the pattern moves where the first one starts.
    #[test]
    fn dashes_are_on_and_off_and_move_with_the_offset() {
        let line = [Pt { x: 0., y: 0. }, Pt { x: 0., y: 20. }];
        let still = dashes(&line, 4., 4., 0.);
        assert_eq!(still.len(), 3, "{still:?}");
        assert_eq!(still[0].first().unwrap().y, 0.);
        assert!((still[0].last().unwrap().y - 4.).abs() < 0.01);
        assert!((still[1].first().unwrap().y - 8.).abs() < 0.01);
        let moved = dashes(&line, 4., 4., 2.);
        assert!((moved[0].first().unwrap().y - 2.).abs() < 0.01, "moved on");
        assert!((moved[1].first().unwrap().y - 10.).abs() < 0.01);
        let further = dashes(&line, 4., 4., 6.);
        assert!((further[0].first().unwrap().y - 0.).abs() < 0.01);
        assert!(
            (further[0].last().unwrap().y - 2.).abs() < 0.01,
            "the tail of a dash that began before the line"
        );
        // A whole period on is the same as none.
        assert_eq!(dashes(&line, 4., 4., 8.), still);
        assert!(dashes(&line[..1], 4., 4., 0.).is_empty());
    }

    /// An edge leaves and arrives upright, and runs through its middle.
    #[test]
    fn an_edge_is_upright_at_both_ends() {
        let (start, end) = (Pt { x: 0., y: 0. }, Pt { x: 200., y: 100. });
        let points = along(start, end, 16);
        assert_eq!(points.first(), Some(&start));
        assert_eq!(points.last(), Some(&end));
        let (first, last) = (points[1], points[15]);
        assert!(
            first.x - start.x < (first.y - start.y) / 3.,
            "it leaves straight down: {first:?}"
        );
        assert!(
            end.x - last.x < (end.y - last.y) / 3.,
            "it arrives straight down: {last:?}"
        );
        let middle = points[8];
        let mid = midpoint(start, end);
        assert!((middle.x - mid.x).abs() < 0.01 && (middle.y - mid.y).abs() < 0.01);
    }
}
