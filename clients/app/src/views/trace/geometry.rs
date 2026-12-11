//! Where everything of the Trace plane sits (`app.md` §16): the SDK's cells
//! (`agent::turn::trace::Cell`) turned into rectangles on the plane, in the
//! plane's own pixels, with the spine at `x = 0` and the first frame's top at
//! `y = 0`. Nothing here reads a window, so the layout is tested as numbers.
//!
//! A zoom step is one set of [`Metrics`]: every size the layout uses comes
//! from [`Metrics::at`], so a step is an arm there (and a node's design for
//! it), never a size elsewhere. At [`Zoom::Far`] a turn is a block of lanes
//! and holds no node, so its layout is its frame alone.

use std::collections::HashMap;
use std::ops::Range;

use agent::turn::trace::{Lane, NodeId, NodeKind, NodeStatus, Trace, TraceTurn};

use crate::theme::{space, Slot, TextSize};

/// How far the plane is zoomed out: what a node is at each step. Zoom snaps
/// between the three, with no glide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Zoom {
    /// The full card: reading what happened.
    #[default]
    Near,
    /// A chip of the type's icon and one word: the shape of a turn.
    Mid,
    /// A turn is a block of four lanes of time, and holds no node: the
    /// session.
    Far,
}

impl Zoom {
    /// The three, nearest first.
    pub const ALL: [Self; 3] = [Self::Near, Self::Mid, Self::Far];

    /// The step's name, as the zoom control says it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Near => "Near",
            Self::Mid => "Mid",
            Self::Far => "Far",
        }
    }

    /// One step nearer, if there is one.
    #[must_use]
    pub const fn nearer(self) -> Option<Self> {
        match self {
            Self::Near => None,
            Self::Mid => Some(Self::Near),
            Self::Far => Some(Self::Mid),
        }
    }

    /// One step farther, if there is one.
    #[must_use]
    pub const fn farther(self) -> Option<Self> {
        match self {
            Self::Near => Some(Self::Mid),
            Self::Mid => Some(Self::Far),
            Self::Far => None,
        }
    }

    /// Whether a node is drawn at this step (as a card or a chip).
    #[must_use]
    pub const fn draws_nodes(self) -> bool {
        !matches!(self, Self::Far)
    }
}

/// Every size of the layout at one zoom step and one text size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The step these sizes are for.
    pub zoom: Zoom,
    /// A node's card (a chip at Mid).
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
    /// A frame's room over its first row, where its title is.
    pub frame_top: f32,
    /// Between two frames.
    pub frame_gap: f32,
    /// The quiet row that says what a saved turn keeps: as wide as four
    /// cards at Near, at every step.
    pub notice_w: f32,
    pub notice_h: f32,
    /// A small node: a wait on an edge, a hook or a cut aside its row.
    pub chip_h: f32,
    /// The room a wait's chip may take across: its words at Near, the glyph
    /// alone at Mid.
    pub wait_w: f32,
    pub aside_w: f32,
    /// A port's ring, across.
    pub port: f32,
    /// The distance between two dots of the ground.
    pub dot_pitch: f32,
    /// A turn's block at Far: every one is the same size, its lanes against
    /// its own clock.
    pub far_w: f32,
    pub far_h: f32,
    /// A lane at Far: its row, its label's room, its track's thickness.
    pub lane_h: f32,
    pub lane_gap: f32,
    pub lane_label_w: f32,
    pub track_h: f32,
    /// The room the turn rail keeps at the plane's right edge, across
    /// (`views::rail`), when it is drawn.
    pub rail_w: f32,
    /// A control over the plane (the zoom's, Fit, Follow), high.
    pub control_h: f32,
    /// The caption a node shows beside it, across: nineteen of the chrome's
    /// letters, its title wrapped in it.
    pub caption_w: f32,
    /// The row of controls at the plane's top right, `Fit turn` and the zoom
    /// control side by side, across (thirteen of the chrome's letters):
    /// what the `Search nodes` field leaves free.
    pub controls_w: f32,
    /// The least the `Search nodes` field is narrowed to when the plane is
    /// too narrow for it and the controls in one row.
    pub find_least_w: f32,
}

impl Metrics {
    /// The sizes at `zoom` for text of `size`: every one derives from the
    /// type and space scales, so the plane grows with the text.
    #[must_use]
    pub fn at(zoom: Zoom, size: TextSize) -> Self {
        match zoom {
            Zoom::Near => Self::near(size),
            Zoom::Mid => Self::mid(size),
            Zoom::Far => Self::far(size),
        }
    }

    /// A caption's width for text of `size`: nineteen of the chrome's
    /// letters, the plane's and the turn rail's.
    #[must_use]
    pub fn caption_w_at(size: TextSize) -> f32 {
        Self::letters(19., size)
    }

    /// `letters` of the chrome's text across, even, so that a box on the
    /// spine is centred on it to the pixel.
    pub(in crate::views) fn letters(letters: f32, size: TextSize) -> f32 {
        (letters * Slot::Ui.size_at(size) / 2.).round() * 2.
    }

    fn near(size: TextSize) -> Self {
        let line = Slot::Ui.line_at(size);
        let meta = Slot::Meta.line_at(size);
        let tile = space::compact(size);
        let (pad_x, pad_y, line_gap) = (space::M, space::S, space::XS);
        let node_w = Self::letters(17., size);
        let (lane_h, lane_gap) = (meta, space::XS);
        let frame_top = space::S + meta + space::M;
        Self {
            zoom: Zoom::Near,
            // Seventeen of the chrome's letters, 222 px at the default size.
            node_w,
            node_h: 2. * pad_y + tile + line_gap + line,
            pad_x,
            pad_y,
            tile,
            line_gap,
            row_gap: 2. * space::XL,
            col_gap: space::L,
            frame_pad: space::XL,
            // The title inside the frame at its top left, then room.
            frame_top,
            frame_gap: space::XL + space::S,
            notice_w: 4. * node_w,
            notice_h: line + space::S,
            chip_h: tile,
            wait_w: node_w,
            aside_w: Self::letters(9., size),
            port: 6.,
            dot_pitch: space::XL,
            far_w: Self::letters(26., size),
            far_h: space::S + meta + space::S + 4. * lane_h + 3. * lane_gap + space::M,
            lane_h,
            lane_gap,
            lane_label_w: (4. * Slot::Ui.size_at(size)).round(),
            track_h: space::S,
            rail_w: crate::views::rail::Metrics::at(size).room(),
            control_h: space::control(size),
            caption_w: Self::caption_w_at(size),
            controls_w: Self::letters(13., size),
            find_least_w: Self::letters(9., size),
        }
    }

    /// A node is a chip: the tile and one word, one control high.
    fn mid(size: TextSize) -> Self {
        let near = Self::near(size);
        let node_h = space::control(size);
        let tile = node_h - 2. * space::XS;
        Self {
            zoom: Zoom::Mid,
            // Nine of the chrome's letters: the tile and the longest word.
            node_w: Self::letters(9., size),
            node_h,
            pad_x: space::XS,
            pad_y: space::XS,
            tile,
            line_gap: 0.,
            row_gap: space::XL,
            col_gap: space::M,
            frame_pad: space::L,
            frame_top: space::S + Slot::Meta.line_at(size) + space::S,
            chip_h: tile,
            wait_w: tile,
            aside_w: tile,
            ..near
        }
    }

    /// A turn is a block; the node sizes are Mid's, unused.
    fn far(size: TextSize) -> Self {
        Self {
            zoom: Zoom::Far,
            frame_gap: space::L,
            ..Self::mid(size)
        }
    }

    /// How wide a lane's track is at Far, inside a block: the block less
    /// its sides and the lane's label.
    #[must_use]
    pub fn track_w(&self) -> f32 {
        (self.far_w - 2. * space::M - self.lane_label_w - space::S).max(0.)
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// Whether the two overlap, or touch.
    #[must_use]
    pub fn meets(&self, other: &Self) -> bool {
        self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    /// `self` grown by `by` at every side.
    #[must_use]
    pub fn grown(&self, by: f32) -> Self {
        Self {
            x: self.x - by,
            y: self.y - by,
            w: self.w + 2. * by,
            h: self.h + 2. * by,
        }
    }

    /// The smallest rectangle that holds both points.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn spanning(a: Pt, b: Pt) -> Self {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Self {
            x,
            y,
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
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
pub struct Shown {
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
    pub index: HashMap<NodeId, Spot>,
}

/// Where a node is drawn: its place in [`Plane::nodes`], [`Plane::waits`] or
/// [`Plane::asides`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Card(usize),
    Wait(usize),
    Aside(usize),
}

impl Plane {
    /// The card of `id`, if it is drawn.
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&NodePlace> {
        match self.index.get(&id)? {
            Spot::Card(at) => self.nodes.get(*at),
            Spot::Wait(_) | Spot::Aside(_) => None,
        }
    }

    /// Where `id` is drawn, as a card or in a chip: what a choice of it
    /// needs to stay.
    #[must_use]
    pub fn rect_of(&self, id: NodeId) -> Option<Rect> {
        match self.index.get(&id)? {
            Spot::Card(at) => self.nodes.get(*at).map(|node| node.rect),
            Spot::Wait(at) => self.waits.get(*at).map(|chip| chip.rect),
            Spot::Aside(at) => self.asides.get(*at).map(|chip| chip.rect),
        }
    }

    /// The turn (from 0) whose card or chip `id` is.
    #[must_use]
    pub fn turn_of(&self, id: NodeId) -> Option<usize> {
        match self.index.get(&id)? {
            Spot::Card(at) => self.nodes.get(*at).map(|node| node.turn),
            Spot::Wait(at) => self.waits.get(*at).map(|chip| chip.turn),
            Spot::Aside(at) => self.asides.get(*at).map(|chip| chip.turn),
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
    pub fn shown(&self, view: Rect, margin: f32) -> Shown {
        let view = view.grown(margin);
        let mut shown = Shown {
            notices: (0..self.notices.len())
                .filter(|at| self.notices[*at].meets(&view))
                .collect(),
            ..Shown::default()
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn assemble<'a>(turns: impl IntoIterator<Item = (&'a TurnLayout, bool)>, m: &Metrics) -> Plane {
    let mut plane = Plane::default();
    for (layout, saved) in turns {
        plane.push_turn(layout, saved, m);
    }
    plane
}

impl Plane {
    /// Turn `layout` (a saved one when `saved`) stacked under the turns the
    /// plane holds, a gap under the last, with the quiet row over it when it
    /// is the first saved one.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn push_turn(&mut self, layout: &TurnLayout, saved: bool, m: &Metrics) {
        let at = self.frames.len();
        let mut y = self
            .frames
            .last()
            .map_or(0., |frame| frame.rect.bottom() + m.frame_gap);
        // The bounds hold nothing yet on a plane of nothing.
        let mut fresh = self.frames.is_empty() && self.notices.is_empty();
        let mut grow = |rect: Rect, bounds: &mut Rect| {
            *bounds = if fresh { rect } else { bounds.union(&rect) };
            fresh = false;
        };
        let opens_run = saved && !self.last_saved;
        self.last_saved = saved;
        if opens_run {
            let width = m.notice_w;
            let rect = Rect {
                x: -width / 2.,
                y,
                w: width,
                h: m.notice_h,
            };
            self.notices.push(rect);
            grow(rect, &mut self.bounds);
            y += m.notice_h + space::S;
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
            self.index.insert(node.id, Spot::Card(self.nodes.len()));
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
                self.index.insert(*id, Spot::Wait(self.waits.len()));
            }
            self.waits.push(ChipPlace {
                centre: chip.centre.down(y),
                rect: chip.rect.down(y),
                ..chip.clone()
            });
        }
        for chip in &layout.asides {
            for id in &chip.ids {
                self.index.insert(*id, Spot::Aside(self.asides.len()));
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
            self.index.insert(node.id, Spot::Card(at));
        }
        for (at, chip) in self.waits.iter().enumerate() {
            for id in &chip.ids {
                self.index.insert(*id, Spot::Wait(at));
            }
        }
        for (at, chip) in self.asides.iter().enumerate() {
            for id in &chip.ids {
                self.index.insert(*id, Spot::Aside(at));
            }
        }
    }
}

/// One turn (number `turn_at` of the trace) on its own: its frame, its top
/// at `y = 0`, with its cards, edges and small nodes.
#[must_use]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn lay_out_turn(turn_at: usize, turn: &TraceTurn, m: &Metrics) -> TurnLayout {
    let mut layout = TurnLayout {
        frame: Rect::default(),
        nodes: Vec::new(),
        edges: Vec::new(),
        waits: Vec::new(),
        asides: Vec::new(),
    };
    // From far away a turn is its block of lanes, every one the same size.
    if !m.zoom.draws_nodes() {
        layout.frame = Rect {
            x: -m.far_w / 2.,
            y: 0.,
            w: m.far_w,
            h: m.far_h,
        };
        return layout;
    }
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
        let NodeKind::Waiting { held, .. } = node.kind else {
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
            x: centre.x - m.wait_w / 2.,
            y: centre.y - m.chip_h / 2.,
            w: m.wait_w,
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// The room left over a frame's top when it is brought into view: the one row
/// of the plane's controls (the `Search nodes` field at the left, `Fit turn`
/// and the zoom control at the right) and a gap under it, so the frame's
/// border and title are never under any of them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn top_room(m: &Metrics) -> f32 {
    space::M + m.control_h + space::S
}

/// The part of a view that content is placed in, clear of what is drawn over
/// the plane: the row of controls at its top and, when the turn rail is
/// drawn, the rail's room at its right.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Safe {
    /// Kept free at the view's top.
    pub top: f32,
    /// Kept free at the view's right.
    pub right: f32,
}

impl Safe {
    /// The safe area at `m`, the turn rail drawn or not.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn of(m: &Metrics, rail: bool) -> Self {
        Self {
            top: top_room(m),
            right: if rail { m.rail_w } else { 0. },
        }
    }
}

/// The spine in the middle and the last turn's top in view.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn opening(plane: &Plane, m: &Metrics, view: View) -> Pan {
    if plane.bounds.h + top_room(m) + m.frame_pad <= view.h {
        return Pan {
            x: 0.,
            y: (top_room(m) - plane.bounds.y).round(),
        };
    }
    last_top(plane, m)
}

/// Whether the whole session is as tall as a view of `view`, or less, when it
/// is placed from its top.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn fits_tall(plane: &Plane, m: &Metrics, view: View) -> bool {
    plane.bounds.h + top_room(m) + m.frame_pad <= view.h
}

/// Whether the whole session is in a view of `view` when it is placed from
/// its top.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn fits(plane: &Plane, m: &Metrics, view: View) -> bool {
    fits_tall(plane, m, view) && plane.bounds.w <= view.w
}

/// `pan`, moved across just so far that `rect` is inside the view's `safe`
/// part with [`KEEP`] to spare at each side, when it is wide enough for that.
#[must_use]
pub fn keep_in_view(pan: Pan, rect: Rect, view: View, safe: Safe) -> Pan {
    let width = (view.w - safe.right).max(0.);
    let spare = KEEP.min(((width - rect.w) / 2.).max(0.));
    let left = view.w / 2. + rect.x + pan.x;
    let right = left + rect.w;
    let x = if right > width - spare {
        pan.x - (right - (width - spare))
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
/// is already in view, and never takes the turn's top (its title) under the
/// controls while its newest card is whole in view with the turn's top
/// under them: the frame's own room at its foot may go past the view's foot
/// instead.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn follow(pan: Pan, plane: &Plane, m: &Metrics, view: View) -> Pan {
    let Some(frame) = plane.frames.last().map(|frame| frame.rect) else {
        return pan;
    };
    let foot = frame.bottom();
    let room = view.h - m.frame_pad;
    if foot + pan.y <= room {
        return pan;
    }
    let to_foot = room - foot;
    // The turn's top under the controls, its newest card (above the frame's
    // room at its foot) still whole in view.
    let to_top = top_room(m) - frame.y;
    let newest = foot - m.frame_pad;
    let y = if to_top > to_foot && to_top <= pan.y && newest + to_top <= view.h {
        to_top
    } else {
        to_foot
    };
    Pan {
        x: pan.x,
        y: y.round(),
    }
}

/// Whether the newest of the plane (the last turn's foot) is in view at
/// `pan`.
#[must_use]
pub fn newest_in_view(pan: Pan, plane: &Plane, view: View) -> bool {
    plane.foot().is_none_or(|foot| {
        let at = foot + pan.y;
        at >= 0. && at <= view.h
    })
}

/// Where the plane is when it is asked to follow again (the `Follow` chip):
/// the spine in the middle, the newest at the view's foot, or the plane as
/// it was when the newest is in view already.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn follow_now(pan: Pan, plane: &Plane, m: &Metrics, view: View) -> Pan {
    if newest_in_view(pan, plane, view) {
        return pan;
    }
    let Some(foot) = plane.foot() else {
        return pan;
    };
    let room = view.h - m.frame_pad;
    Pan {
        x: 0.,
        y: (room - foot).round().min(top_room(m)),
    }
}

/// The part of the plane a view of `view` shows at `pan`, in the plane's
/// pixels.
#[must_use]
pub fn visible(pan: Pan, view: View) -> Rect {
    Rect {
        x: -view.w / 2. - pan.x,
        y: -pan.y,
        w: view.w,
        h: view.h,
    }
}

/// A place on the plane kept across a step of zoom: turn `turn` (its place
/// in [`Plane::frames`]), `share` of the way down its frame, at `at_y` down
/// the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub turn: usize,
    pub share: f32,
    pub at_y: f32,
}

/// The place under `at_y` down a view at `pan`: the turn there and how far
/// down it.
#[must_use]
pub fn anchor_at(plane: &Plane, pan: Pan, at_y: f32) -> Option<Anchor> {
    let y = at_y - pan.y;
    let turn = plane.frame_at(y)?;
    let frame = plane.frames[turn].rect;
    let share = if frame.h > 0. {
        ((y - frame.y) / frame.h).clamp(0., 1.)
    } else {
        0.
    };
    Some(Anchor { turn, share, at_y })
}

/// Where the plane puts `anchor` back where it was: the same share of the
/// same turn at the same place down the view, the spine in the middle.
#[must_use]
pub fn anchored(plane: &Plane, anchor: Anchor) -> Option<Pan> {
    let frame = plane.frames.get(anchor.turn)?.rect;
    Some(Pan {
        x: 0.,
        y: (anchor.at_y - (frame.y + anchor.share * frame.h)).round(),
    })
}

/// `pan`, moved each way just so far that `rect` is in the view's `safe` part
/// (under its controls, clear of the turn rail) with room to spare, when it is
/// large enough for that.
#[must_use]
pub fn keep_rect_in_view(pan: Pan, rect: Rect, view: View, safe: Safe) -> Pan {
    let pan = keep_in_view(pan, rect, view, safe);
    let spare = space::XL.min(((view.h - safe.top - rect.h) / 2.).max(0.));
    let top = rect.y + pan.y;
    let y = if top + rect.h > view.h - spare {
        pan.y - (top + rect.h - (view.h - spare))
    } else if top < safe.top.max(spare) {
        pan.y + (safe.top.max(spare) - top)
    } else {
        pan.y
    };
    Pan {
        x: pan.x,
        y: y.round(),
    }
}

/// The room a turn is fitted into in a view of `view`: the view less the
/// turn rail's room at its right, kept off both sides so the spine stays in
/// the middle, and the row of controls over and under.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn fit_room(view: View, m: &Metrics) -> View {
    View {
        w: (view.w - 2. * m.rail_w).max(0.),
        h: (view.h - 2. * top_room(m)).max(0.),
    }
}

/// The step Fit puts a turn at: Near when its frame at Near (`near`) fits
/// `room`, else Mid, whether or not it fits there. Far is never fitted to:
/// it draws no node.
#[must_use]
pub fn fit_step(near: Rect, room: View) -> Zoom {
    if near.w <= room.w && near.h <= room.h {
        Zoom::Near
    } else {
        Zoom::Mid
    }
}

/// Where the plane shows the stretch of it from `top` to `foot` down: the
/// spine in the middle, the stretch in the middle of the view when it fits
/// between the rows of controls, else its top under them.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn spanning(m: &Metrics, top: f32, foot: f32, view: View) -> Pan {
    let h = (foot - top).max(0.);
    let y = if h + 2. * top_room(m) <= view.h {
        (view.h - h) / 2. - top
    } else {
        top_room(m) - top
    };
    Pan {
        x: 0.,
        y: y.round(),
    }
}

/// Where the plane shows turn `turn` fitted: the spine in the middle, the
/// frame in the middle of the view when it fits it, else its top in view.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn centring(plane: &Plane, m: &Metrics, turn: usize, view: View) -> Option<Pan> {
    let frame = plane.frames.get(turn)?.rect;
    let y = if frame.h + 2. * top_room(m) <= view.h {
        (view.h - frame.h) / 2. - frame.y
    } else {
        top_room(m) - frame.y
    };
    Some(Pan {
        x: 0.,
        y: y.round(),
    })
}

/// A way an arrow key moves the choice on the plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// A place an arrow key stops at: a card, an aside or a wait, by its turn,
/// its row in it and its middle across; a wait with the card its chip sits
/// over (the call it held, or the fold that holds that call).
#[derive(Debug, Clone, Copy)]
struct Stop {
    id: NodeId,
    turn: usize,
    row: usize,
    x: f32,
    aside: bool,
    over: Option<NodeId>,
}

/// Every card and aside of the plane as an arrow key's stops, and the
/// waits, each over its card: `↑` from a card goes onto the wait on the edge
/// into it, and `↓` from a wait back onto its card.
fn stops(plane: &Plane, turns: &[std::rc::Rc<TraceTurn>]) -> (Vec<Stop>, Vec<Stop>) {
    let row = |turn: usize, node: usize| {
        turns
            .get(turn)
            .and_then(|read| read.nodes.get(node))
            .map_or(0, |node| node.cell.row)
    };
    let cards = plane.nodes.iter().map(|card| Stop {
        id: card.id,
        turn: card.turn,
        row: row(card.turn, card.node),
        x: card.rect.centre_x(),
        aside: false,
        over: None,
    });
    let asides = plane.asides.iter().map(|chip| Stop {
        id: chip.ids[0],
        turn: chip.turn,
        row: row(chip.turn, chip.nodes[0]),
        x: chip.rect.centre_x(),
        aside: true,
        over: None,
    });
    // The card a wait's chip sits over: the call it held, or its fold.
    let over = |turn: usize, node: usize| {
        let wait = turns.get(turn)?.nodes.get(node)?;
        let NodeKind::Waiting { held, .. } = wait.kind else {
            return None;
        };
        plane
            .node(held)
            .map(|card| card.id)
            .or_else(|| wait.inside.filter(|fold| plane.node(*fold).is_some()))
    };
    let waits = plane.waits.iter().flat_map(|chip| {
        chip.ids
            .iter()
            .zip(&chip.nodes)
            .enumerate()
            .map(move |(at, (id, node))| Stop {
                id: *id,
                turn: chip.turn,
                row: row(chip.turn, *node),
                // The waits of one chip one after the other across.
                x: chip.centre.x + at as f32 * 0.01,
                aside: true,
                over: over(chip.turn, *node),
            })
    });
    (cards.chain(asides).collect(), waits.collect())
}

/// Where an arrow key `dir` takes the choice from `from` on `plane` (whose
/// turns, as read, are `turns`): `←→` to the next card or aside along its
/// row (from a wait, the next wait along); `↑↓` to the row above or under it
/// in its turn (past the turn's end, the first row of the next turn; before
/// its start, the last of the one before), to the card there nearest across,
/// the left one of two as near (so from the spine into a fan of three, the
/// middle call; of four, the left of the two in the middle). A wait sits
/// between two rows on the edge into its card: `↑` from that card goes onto
/// it, `↓` from it back onto the card, `↑` on up to the row above. `None`
/// where there is nothing that way.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn step_to(
    plane: &Plane,
    turns: &[std::rc::Rc<TraceTurn>],
    from: NodeId,
    dir: Dir,
) -> Option<NodeId> {
    let (all, waits) = stops(plane, turns);
    let here = all
        .iter()
        .chain(&waits)
        .find(|stop| stop.id == from)
        .copied()?;
    let nearest = |row: &[&Stop]| {
        row.iter()
            .min_by(|a, b| {
                let (da, db) = ((a.x - here.x).abs(), (b.x - here.x).abs());
                da.total_cmp(&db).then(a.x.total_cmp(&b.x))
            })
            .map(|stop| stop.id)
    };
    let on_edge = here.over.is_some();
    match dir {
        // Up from a card onto the wait on the edge into it.
        Dir::Up if !on_edge => {
            if let Some(wait) = waits.iter().find(|wait| wait.over == Some(here.id)) {
                return Some(wait.id);
            }
        }
        Dir::Down if on_edge => return here.over,
        _ => {}
    }
    match dir {
        Dir::Left | Dir::Right => {
            let row = if on_edge { &waits } else { &all };
            let along = row.iter().filter(|stop| {
                stop.turn == here.turn && stop.row == here.row && stop.id != here.id
            });
            if dir == Dir::Right {
                along
                    .filter(|stop| stop.x > here.x)
                    .min_by(|a, b| a.x.total_cmp(&b.x))
                    .map(|stop| stop.id)
            } else {
                along
                    .filter(|stop| stop.x < here.x)
                    .max_by(|a, b| a.x.total_cmp(&b.x))
                    .map(|stop| stop.id)
            }
        }
        Dir::Up | Dir::Down => {
            let cards_of = |turn: usize| -> Vec<&Stop> {
                all.iter()
                    .filter(|stop| stop.turn == turn && !stop.aside)
                    .collect()
            };
            let down = dir == Dir::Down;
            let mine = cards_of(here.turn);
            let next_row = mine
                .iter()
                .map(|stop| stop.row)
                .filter(|row| {
                    if down {
                        *row > here.row
                    } else {
                        *row < here.row
                    }
                })
                .reduce(|a, b| if down { a.min(b) } else { a.max(b) });
            let row: Vec<&Stop> = if let Some(row) = next_row {
                mine.into_iter().filter(|stop| stop.row == row).collect()
            } else {
                // On into the next turn's first row, or the last row of
                // the one before.
                let at = plane
                    .frames
                    .iter()
                    .position(|frame| frame.turn == here.turn)?;
                let other = if down { at + 1 } else { at.checked_sub(1)? };
                let turn = plane.frames.get(other)?.turn;
                let theirs = cards_of(turn);
                let edge = if down {
                    theirs.iter().map(|stop| stop.row).min()
                } else {
                    theirs.iter().map(|stop| stop.row).max()
                }?;
                theirs.into_iter().filter(|stop| stop.row == edge).collect()
            };
            nearest(&row)
        }
    }
}

/// The card nearest `at` (a point of the plane): where an arrow key starts
/// when nothing is chosen.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn nearest_card(plane: &Plane, at: Pt) -> Option<NodeId> {
    plane
        .nodes
        .iter()
        .min_by(|a, b| {
            let gap = |rect: Rect| {
                let (dx, dy) = (rect.centre_x() - at.x, rect.y + rect.h / 2. - at.y);
                dx * dx + dy * dy
            };
            gap(a.rect).total_cmp(&gap(b.rect))
        })
        .map(|card| card.id)
}

/// The room a caption keeps from the plane's edges, and from its node.
pub const CAPTION_GAP: f32 = space::M;

/// Where a caption `w` by `h` sits for a node drawn at `node` (in the
/// view's own pixels, its top left at 0, 0) in a view of `view` whose `safe`
/// part is clear of the controls and the turn rail: to the node's right, its top
/// level with the node's; to its left when there is no room on the right;
/// under it when there is room at neither side (a narrow plane), and over it
/// when there is no room under it either, so it never covers its node. It
/// is held inside the safe part, [`CAPTION_GAP`] from its edges.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn caption_at(node: Rect, w: f32, h: f32, view: View, safe: Safe) -> Pt {
    let right_edge = view.w - safe.right.max(0.) - CAPTION_GAP;
    let (top_edge, foot) = (safe.top.max(CAPTION_GAP), view.h - CAPTION_GAP);
    let right = node.right() + CAPTION_GAP;
    let left = node.x - CAPTION_GAP - w;
    let (x, y) = if right + w <= right_edge {
        (right, node.y)
    } else if left >= CAPTION_GAP {
        (left, node.y)
    } else {
        let under = node.bottom() + CAPTION_GAP;
        if under + h <= foot {
            (node.x, under)
        } else {
            (node.x, node.y - CAPTION_GAP - h)
        }
    };
    Pt {
        x: x.min(right_edge - w).max(CAPTION_GAP).round(),
        y: y.min(foot - h).max(top_edge).round(),
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    use agent::turn::trace::{
        Cell, ContextAside, EdgeKind, NodeId, NodeKind, NodeStatus, Outcome, TraceEdge, TraceNode,
        TraceTurn,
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
            unreported: 0,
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
        let mut wait = node(
            20,
            NodeKind::Waiting {
                held: NodeId(12),
                asked: agent::turn::trace::Asked::default(),
            },
            1,
            Lane::OnEdge,
        );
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
                    asked: agent::turn::trace::Asked::default(),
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
                node(
                    4,
                    NodeKind::Waiting {
                        held: NodeId(3),
                        asked: agent::turn::trace::Asked::default(),
                    },
                    1,
                    Lane::OnEdge,
                ),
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
        assert_eq!(plane.notices.len(), 1, "one row over a run of saved turns");
        let notice = plane.notices[0];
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
        assert!(lay_out(&of(vec![turn(vec![], &[])]), &m).notices.is_empty());
        // A saved turn after a recorded one opens a run of its own.
        let live = turn(vec![node(98, NodeKind::You, 0, Lane::Spine)], &[]);
        let again = lay_out(&of(vec![saved(1), live, saved(3)]), &m);
        assert_eq!(again.notices.len(), 2);
    }

    /// A hook stands aside its row, right of the row's cards, inside the
    /// frame.
    #[test]
    fn an_aside_stands_right_of_its_row() {
        let trace = of(vec![turn(
            vec![
                node(1, NodeKind::You, 0, Lane::Spine),
                node(2, NodeKind::Hook, 0, Lane::Aside { at: 0 }),
                node(
                    3,
                    NodeKind::Context(ContextAside::Cut),
                    0,
                    Lane::Aside { at: 1 },
                ),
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
            Safe::of(&m, false).top,
            "its top in view, under the controls"
        );
        let tall = View { w: 800., h: 2_000. };
        assert_eq!(
            opening(&plane, &m, tall).y,
            Safe::of(&m, false).top,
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
        // A turn only a little too tall for the view under the controls:
        // following shows its newest card whole and keeps its top (its
        // title) clear of the controls; the frame's own room at its foot
        // goes past the view's foot.
        let snug = View {
            w: 800.,
            h: Safe::of(&m, false).top + last.h,
        };
        let open = Pan {
            x: 0.,
            y: Safe::of(&m, false).top - last.y + 40.,
        };
        let kept = follow(open, &plane, &m, snug);
        assert_eq!(last.y + kept.y, Safe::of(&m, false).top, "its top in view");
        assert!(
            last.bottom() - m.frame_pad + kept.y <= snug.h,
            "its newest card whole"
        );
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

    /// A turn of `rows` spine nodes, ids from `n * 100`, each joined to the
    /// next.
    fn column(n: u64, rows: usize) -> TraceTurn {
        let nodes = (0..rows)
            .map(|row| node(n * 100 + row as u64, NodeKind::Thinking, row, Lane::Spine))
            .collect();
        let edges: Vec<(u64, u64)> = (1..rows)
            .map(|row| (n * 100 + row as u64 - 1, n * 100 + row as u64))
            .collect();
        turn(nodes, &edges)
    }

    /// Every step's sizes follow the text size, at its smallest and its
    /// largest: a chip at Mid is a control high (28 px at the default) and
    /// smaller than a card, its rows closer; a block at Far is wider than a
    /// card and holds its four lanes.
    #[test]
    fn each_step_follows_the_text_size() {
        let default = Metrics::at(Zoom::Mid, TextSize::DEFAULT);
        assert_eq!(default.node_h, 28.);
        for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
            let (near, mid, far) = (
                Metrics::at(Zoom::Near, size),
                Metrics::at(Zoom::Mid, size),
                Metrics::at(Zoom::Far, size),
            );
            assert_eq!(
                (near.zoom, mid.zoom, far.zoom),
                (Zoom::Near, Zoom::Mid, Zoom::Far)
            );
            assert_eq!(mid.node_h, space::control(size), "{size:?}");
            assert!(mid.node_w < near.node_w && mid.node_h < near.node_h);
            assert!(mid.row_gap < near.row_gap);
            assert!(mid.tile + 2. * mid.pad_y <= mid.node_h);
            assert!(mid.wait_w <= mid.chip_h + 0.01, "a wait is its glyph");
            assert!(far.far_w > near.node_w);
            assert!(far.frame_top + 4. * far.lane_h + 3. * far.lane_gap < far.far_h);
        }
        let (small, large) = (
            Metrics::at(Zoom::Far, TextSize::MIN),
            Metrics::at(Zoom::Far, TextSize::MAX),
        );
        assert!(small.far_w < large.far_w && small.far_h < large.far_h);
        assert!(small.rail_w < large.rail_w);
        let (small, large) = (
            Metrics::at(Zoom::Mid, TextSize::MIN),
            Metrics::at(Zoom::Mid, TextSize::MAX),
        );
        assert!(small.node_w < large.node_w && small.node_h < large.node_h);
    }

    /// At Mid a turn is much shorter than at Near; at Far every turn is the
    /// same block and holds no node, edge or small node.
    #[test]
    fn a_turn_at_far_is_one_block_and_at_mid_a_short_one() {
        let trace = of(vec![column(1, 12), column(2, 3)]);
        let size = TextSize::DEFAULT;
        let near = lay_out(&trace, &Metrics::at(Zoom::Near, size));
        let mid = lay_out(&trace, &Metrics::at(Zoom::Mid, size));
        let far_m = Metrics::at(Zoom::Far, size);
        let far = lay_out(&trace, &far_m);
        assert!(mid.frames[0].rect.h < near.frames[0].rect.h / 2.);
        assert_eq!(mid.nodes.len(), near.nodes.len(), "every node a chip");
        assert!(far.nodes.is_empty() && far.edges.is_empty() && far.waits.is_empty());
        for frame in &far.frames {
            assert_eq!((frame.rect.w, frame.rect.h), (far_m.far_w, far_m.far_h));
        }
        assert_eq!(
            far.frames[1].rect.y - far.frames[0].rect.bottom(),
            far_m.frame_gap
        );
    }

    /// Only what meets the view is shown: the frames there, and in them the
    /// cards and edges there; a view off the plane shows nothing, and the
    /// lists say each one by its place in the plane's.
    #[test]
    fn only_what_meets_the_view_is_shown() {
        let trace = of((1..=10).map(|n| column(n, 6)).collect());
        let m = m();
        let plane = lay_out(&trace, &m);
        let view = View { w: 800., h: 600. };
        let third = plane.frames[3].rect;
        let pan = Pan {
            x: 0.,
            y: -(third.y + m.frame_top),
        };
        let shown = plane.shown(visible(pan, view), 0.);
        assert!(shown.frames.contains(&3), "{shown:?}");
        assert!(shown.frames.len() <= 2, "the frames there: {shown:?}");
        let seen = visible(pan, view);
        for at in &shown.nodes {
            assert!(plane.nodes[*at].rect.meets(&seen));
        }
        let missed = (0..plane.nodes.len())
            .filter(|at| !shown.nodes.contains(at))
            .filter(|at| plane.nodes[*at].rect.meets(&seen))
            .count();
        assert_eq!(missed, 0, "everything there is shown");
        assert!(shown.nodes.len() < plane.nodes.len() / 4);
        for at in &shown.edges {
            let edge = &plane.edges[*at];
            assert!(Rect::spanning(edge.start, edge.end).meets(&seen));
        }
        assert!(!shown.edges.is_empty());
        // A margin builds a little past the view.
        let more = plane.shown(visible(pan, view), 200.);
        assert!(more.nodes.len() > shown.nodes.len());
        // Off the plane: nothing.
        let away = plane.shown(visible(Pan { x: 0., y: 100_000. }, view), 0.);
        assert_eq!(away, Shown::default());
        let wide = plane.shown(visible(Pan { x: 5_000., y: 0. }, view), 0.);
        assert!(wide.frames.is_empty() && wide.nodes.is_empty());
    }

    /// The frame at a place down the plane: the one there, or in a gap the
    /// nearer of the two; over the first, the first; under the last, the
    /// last.
    #[test]
    fn the_frame_at_a_place_is_the_nearest() {
        let m = m();
        let plane = lay_out(&of(vec![column(1, 2), column(2, 2)]), &m);
        let (first, second) = (plane.frames[0].rect, plane.frames[1].rect);
        assert_eq!(plane.frame_at(first.y + 10.), Some(0));
        assert_eq!(plane.frame_at(first.bottom() + 2.), Some(0));
        assert_eq!(plane.frame_at(second.y - 2.), Some(1));
        assert_eq!(plane.frame_at(-500.), Some(0));
        assert_eq!(plane.frame_at(second.bottom() + 500.), Some(1));
        assert_eq!(Plane::default().frame_at(0.), None);
    }

    /// A step of zoom keeps the reader's place: the turn at the view's
    /// middle stays there, at the same share of its height, at every step;
    /// and about a point (a pinch's), that point's turn stays under it.
    #[test]
    fn a_step_of_zoom_keeps_the_turn_at_the_middle() {
        let trace = of((1..=6).map(|n| column(n, 5)).collect());
        let size = TextSize::DEFAULT;
        let view = View { w: 1_000., h: 700. };
        let near = lay_out(&trace, &Metrics::at(Zoom::Near, size));
        let third = near.frames[2].rect;
        // The view's middle 40 % of the way down the third turn.
        let pan = Pan {
            x: 30.,
            y: view.h / 2. - (third.y + 0.4 * third.h),
        };
        let anchor = anchor_at(&near, pan, view.h / 2.).unwrap();
        assert_eq!(anchor.turn, 2);
        assert!((anchor.share - 0.4).abs() < 0.01);
        for zoom in [Zoom::Mid, Zoom::Far] {
            let other = lay_out(&trace, &Metrics::at(zoom, size));
            let kept = anchored(&other, anchor).unwrap();
            let frame = other.frames[2].rect;
            let at = frame.y + 0.4 * frame.h + kept.y;
            assert!((at - view.h / 2.).abs() <= 1., "{zoom:?}: {at}");
            assert_eq!(kept.x, 0., "the spine in the middle");
            assert_eq!(anchor_at(&other, kept, view.h / 2.).unwrap().turn, 2);
        }
        // About a point near the top: that point's turn stays under it.
        let at_y = 80.;
        let anchor = anchor_at(&near, pan, at_y).unwrap();
        let mid = lay_out(&trace, &Metrics::at(Zoom::Mid, size));
        let kept = anchored(&mid, anchor).unwrap();
        assert_eq!(anchor_at(&mid, kept, at_y).unwrap().turn, anchor.turn);
    }

    /// A node kept in view comes just inside, each way, and one in view
    /// stays where it is.
    #[test]
    fn a_rect_is_kept_in_view_each_way() {
        let view = View { w: 800., h: 600. };
        let rect = Rect {
            x: -50.,
            y: 1_000.,
            w: 100.,
            h: 40.,
        };
        let kept = keep_rect_in_view(Pan { x: 0., y: 0. }, rect, view, Safe::default());
        assert_eq!(rect.bottom() + kept.y, view.h - space::XL);
        let up = keep_rect_in_view(Pan { x: 0., y: -1_500. }, rect, view, Safe::default());
        assert_eq!(rect.y + up.y, space::XL);
        let fine = Pan { x: 0., y: -800. };
        assert_eq!(keep_rect_in_view(fine, rect, view, Safe::default()), fine);
    }

    /// Fit takes Near when the turn fits the room at Near, and Mid when it
    /// does not, however long; it centres a turn that fits and shows the top
    /// of one that does not. The room leaves the turn rail's at each side.
    #[test]
    fn fit_takes_near_when_the_turn_fits_else_mid() {
        let size = TextSize::DEFAULT;
        let near_m = Metrics::at(Zoom::Near, size);
        let view = View { w: 1_200., h: 800. };
        let room = fit_room(view, &near_m);
        assert!(room.w <= view.w - 2. * near_m.rail_w && room.h < view.h);
        let short = lay_out_turn(0, &column(1, 3), &near_m).frame;
        let long = lay_out_turn(0, &column(1, 30), &near_m).frame;
        assert_eq!(fit_step(short, room), Zoom::Near);
        assert_eq!(fit_step(long, room), Zoom::Mid);
        let wide = Rect {
            w: room.w + 1.,
            ..short
        };
        assert_eq!(fit_step(wide, room), Zoom::Mid, "too wide");
        // Centred when it fits; its top in view when not.
        let plane = lay_out(&of(vec![column(1, 30), column(2, 3)]), &near_m);
        let pan = centring(&plane, &near_m, 1, view).unwrap();
        let frame = plane.frames[1].rect;
        let top = frame.y + pan.y;
        assert!((top - (view.h - frame.h - top)).abs() <= 1., "centred");
        let pan = centring(&plane, &near_m, 0, view).unwrap();
        assert_eq!(plane.frames[0].rect.y + pan.y, Safe::of(&near_m, false).top);
        assert!(centring(&plane, &near_m, 5, view).is_none());
    }

    /// The `Follow` chip's place: the newest at the view's foot when it was
    /// out of view either way, and nothing moved when it is in view.
    #[test]
    fn following_now_brings_the_newest_into_view() {
        let m = m();
        let plane = lay_out(&of(vec![column(1, 12)]), &m);
        let view = View { w: 800., h: 600. };
        let foot = plane.foot().unwrap();
        let at_top = Pan { x: 40., y: 0. };
        assert!(!newest_in_view(at_top, &plane, view));
        let now = follow_now(at_top, &plane, &m, view);
        assert!(newest_in_view(now, &plane, view));
        assert_eq!(foot + now.y, view.h - m.frame_pad);
        assert_eq!(now.x, 0.);
        let past = Pan {
            x: 0.,
            y: -foot - 300.,
        };
        assert!(newest_in_view(
            follow_now(past, &plane, &m, view),
            &plane,
            view
        ));
        assert_eq!(follow_now(now, &plane, &m, view), now);
    }

    /// A turn of rows: You on the spine, a fan of `fan` calls, a node on the
    /// spine, a fan of four, the end; and an aside in the first fan's row.
    fn rows(first: u64, fan: usize) -> TraceTurn {
        let mut nodes = vec![node(first, NodeKind::You, 0, Lane::Spine)];
        for at in 0..fan {
            nodes.push(node(
                first + 1 + at as u64,
                NodeKind::Hook,
                1,
                Lane::Fan { at, of: fan },
            ));
        }
        nodes.push(node(first + 10, NodeKind::You, 2, Lane::Spine));
        for at in 0..4 {
            nodes.push(node(
                first + 20 + at as u64,
                NodeKind::Hook,
                3,
                Lane::Fan { at, of: 4 },
            ));
        }
        nodes.push(node(
            first + 30,
            NodeKind::End(Outcome::Done),
            4,
            Lane::Spine,
        ));
        nodes.push(node(
            first + 40,
            NodeKind::Context(ContextAside::Cut),
            1,
            Lane::Aside { at: 0 },
        ));
        turn(nodes, &[])
    }

    /// `↓` from the spine into a fan of three goes to its middle call, into
    /// a fan of four to the left of the two in the middle; `←→` go along the
    /// row, its aside last; `↑↓` keep the column nearest across; past the
    /// end of a turn they go on into the next and back.
    #[test]
    fn arrow_keys_walk_the_spine_the_fans_and_the_turns() {
        let turns = vec![
            std::rc::Rc::new(rows(100, 3)),
            std::rc::Rc::new(rows(200, 3)),
        ];
        let plane = lay_out(
            &of(turns.iter().map(|turn| (**turn).clone()).collect()),
            &m(),
        );
        let go = |from: u64, dir: Dir| step_to(&plane, &turns, NodeId(from), dir).map(|id| id.0);
        assert_eq!(go(100, Dir::Down), Some(102), "the middle of three");
        assert_eq!(go(102, Dir::Right), Some(103));
        assert_eq!(go(103, Dir::Right), Some(140), "the aside last");
        assert_eq!(go(140, Dir::Right), None);
        assert_eq!(go(102, Dir::Left), Some(101));
        assert_eq!(go(101, Dir::Left), None);
        assert_eq!(go(103, Dir::Down), Some(110), "the spine under the fan");
        assert_eq!(go(110, Dir::Down), Some(121), "the left of the middle two");
        assert_eq!(go(123, Dir::Up), Some(110));
        assert_eq!(go(120, Dir::Down), Some(130), "the end");
        assert_eq!(go(130, Dir::Down), Some(200), "on into the next turn");
        assert_eq!(go(200, Dir::Up), Some(130), "and back");
        assert_eq!(go(100, Dir::Up), None, "nothing before the first turn");
        assert_eq!(go(230, Dir::Down), None, "nor after the last");
        assert_eq!(
            go(140, Dir::Down),
            Some(110),
            "from an aside, the nearest card"
        );
        assert_eq!(go(999, Dir::Down), None, "not drawn");
        // With nothing chosen, the card nearest a point.
        let you = at(&plane, 110);
        assert_eq!(
            nearest_card(
                &plane,
                Pt {
                    x: you.centre_x(),
                    y: you.y + 1.
                }
            ),
            Some(NodeId(110))
        );
    }

    /// A wait sits between two rows on the edge into its card: `↑` from the
    /// card goes onto it (the first of a chip of two), `←→` along the chip's
    /// waits, `↓` back onto the card, `↑` on up to the row above; a card
    /// with no wait over it goes straight up. A wait on a folded call is
    /// over its fold.
    #[test]
    fn arrow_keys_reach_the_waits() {
        let mut folded = node(9, NodeKind::Hook, 2, Lane::Fan { at: 0, of: 6 });
        folded.inside = Some(NodeId(8));
        let mut on_folded = node(
            10,
            NodeKind::Waiting {
                held: NodeId(9),
                asked: agent::turn::trace::Asked::default(),
            },
            2,
            Lane::OnEdge,
        );
        on_folded.inside = Some(NodeId(8));
        let nodes = vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(2, NodeKind::Hook, 1, Lane::Fan { at: 0, of: 2 }),
            node(3, NodeKind::Hook, 1, Lane::Fan { at: 1, of: 2 }),
            node(
                4,
                NodeKind::Waiting {
                    held: NodeId(3),
                    asked: agent::turn::trace::Asked::default(),
                },
                1,
                Lane::OnEdge,
            ),
            node(
                5,
                NodeKind::Waiting {
                    held: NodeId(3),
                    asked: agent::turn::trace::Asked::default(),
                },
                1,
                Lane::OnEdge,
            ),
            node(
                8,
                NodeKind::Fold {
                    calls: vec![NodeId(9)],
                },
                2,
                Lane::Spine,
            ),
            folded,
            on_folded,
        ];
        let turns = vec![std::rc::Rc::new(turn(nodes, &[]))];
        let plane = lay_out(
            &of(turns.iter().map(|turn| (**turn).clone()).collect()),
            &m(),
        );
        let go = |from: u64, dir: Dir| step_to(&plane, &turns, NodeId(from), dir).map(|id| id.0);
        assert_eq!(go(3, Dir::Up), Some(4), "onto the wait over it");
        assert_eq!(go(4, Dir::Right), Some(5), "along its chip");
        assert_eq!(go(5, Dir::Right), None);
        assert_eq!(go(5, Dir::Left), Some(4));
        assert_eq!(go(4, Dir::Down), Some(3), "back onto its card");
        assert_eq!(go(5, Dir::Down), Some(3));
        assert_eq!(go(4, Dir::Up), Some(1), "on up to the row above");
        assert_eq!(go(2, Dir::Up), Some(1), "no wait over it");
        assert_eq!(go(2, Dir::Down), Some(8), "past the waits, to the cards");
        assert_eq!(go(8, Dir::Up), Some(10), "the wait on a folded call");
        assert_eq!(go(10, Dir::Down), Some(8));
    }

    /// A caption sits to its node's right, to its left when there is no
    /// room (the rail's room kept), under it when there is room at neither
    /// side, over it at the plane's foot, and never leaves the safe part of
    /// the plane.
    #[test]
    fn a_caption_sits_right_else_left_else_under_and_inside() {
        let view = View { w: 1_000., h: 600. };
        let card = |x: f32, y: f32| Rect {
            x,
            y,
            w: 222.,
            h: 56.,
        };
        let open = Safe::default();
        let rail = |right: f32| Safe { top: 0., right };
        let (w, h) = (248., 120.);
        let right = caption_at(card(100., 100.), w, h, view, open);
        assert_eq!(right, Pt { x: 334., y: 100. }, "to its right, level");
        let left = caption_at(card(600., 100.), w, h, view, rail(100.));
        assert_eq!(
            left,
            Pt { x: 340., y: 100. },
            "the rail's room kept: to its left"
        );
        let narrow = View { w: 400., h: 600. };
        let under = caption_at(card(90., 100.), w, h, narrow, open);
        assert_eq!(under, Pt { x: 90., y: 168. }, "under it");
        // A node at a narrow plane's foot: the caption goes over it, never
        // over the node.
        let foot = card(90., 500.);
        let over = caption_at(foot, w, h, narrow, open);
        assert_eq!(
            over,
            Pt {
                x: 90.,
                y: 500. - CAPTION_GAP - h
            }
        );
        assert!(over.y + h <= foot.y, "clear of its node");
        // A node at the foot of a wide plane, beside: held inside.
        let low = caption_at(card(100., 560.), w, h, view, open);
        assert_eq!(low.y, 600. - CAPTION_GAP - h);
        // A node at the right edge of a narrow plane with the rail: under
        // it, clear of the rail.
        let edge = caption_at(card(300., 100.), w, h, narrow, rail(90.));
        assert!(edge.x + w <= narrow.w - 90. - CAPTION_GAP && edge.x >= CAPTION_GAP);
        // Under the controls at the top.
        let top = caption_at(
            card(100., 10.),
            w,
            h,
            view,
            Safe {
                top: 48.,
                right: 0.,
            },
        );
        assert_eq!(top.y, 48.);
        for node in [card(-50., -40.), card(900., 700.), card(400., 300.)] {
            for view in [view, narrow] {
                let at = caption_at(node, w, h, view, rail(80.));
                assert!(at.x >= CAPTION_GAP && at.x + w <= view.w - 80. - CAPTION_GAP + 0.5);
                assert!(at.y >= CAPTION_GAP && at.y + h <= view.h - CAPTION_GAP + 0.5);
            }
        }
    }

    /// The safe part: under the controls' row at the top, clear of the turn
    /// rail at the right when it is drawn; a chosen card is kept whole inside it,
    /// and the plane opens with the first frame's top under the controls.
    #[test]
    fn the_safe_part_is_under_the_controls_and_clear_of_the_rail() {
        let m = m();
        let without = Safe::of(&m, false);
        let with = Safe::of(&m, true);
        assert_eq!(without.top, space::M + m.control_h + space::S);
        assert_eq!(without.right, 0.);
        assert_eq!(with.right, m.rail_w);
        let view = View { w: 800., h: 600. };
        // A card under the rail: it comes left, whole and clear of it.
        let rect = Rect {
            x: 250.,
            y: 100.,
            w: 222.,
            h: 56.,
        };
        let kept = keep_rect_in_view(Pan::default(), rect, view, with);
        let right = view.w / 2. + rect.right() + kept.x;
        assert!(right <= view.w - with.right, "{kept:?}");
        // A card under the controls: it comes down under them.
        let high = Rect { y: -20., ..rect };
        let kept = keep_rect_in_view(Pan::default(), high, view, with);
        assert!(high.y + kept.y >= with.top, "{kept:?}");
        // The plane opens with its first frame under the controls.
        let plane = lay_out(
            &of(vec![turn(
                vec![node(1, NodeKind::You, 0, Lane::Spine)],
                &[],
            )]),
            &m,
        );
        let pan = opening(&plane, &m, view);
        assert!(plane.frames[0].rect.y + pan.y >= without.top);
        // A session only too wide for the view is as tall as it, not in it.
        let narrow = View { w: 100., h: 600. };
        assert!(fits_tall(&plane, &m, narrow) && !fits(&plane, &m, narrow));
    }
}
