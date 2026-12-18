//! Where everything of the Trace plane sits (`app.md` §16): the SDK's cells
//! (`agent::turn::trace::NodeCell`) turned into rectangles on the plane, in the
//! plane's own pixels, with the spine at `x = 0` and the first frame's top at
//! `y = 0`. Nothing here reads a window, so the layout is tested as numbers.
//!
//! A zoom step is one set of [`TraceMetrics`]: every size the layout uses comes
//! from [`TraceMetrics::at`], so a step is an arm there (and a node's design for
//! it), never a size elsewhere. At [`Zoom::Far`] a turn is a block of lanes
//! and holds no node, so its layout is its frame alone.
//!
//! This file holds the zoom, the sizes and the points and rectangles; its
//! parts, each re-exported here by name: [`places`], the plane and its
//! layout; [`viewport`], the pan and the view; [`stops`], the arrows' stops
//! and the caption's place.

mod places;
mod stops;
mod viewport;

pub use self::places::{
    along, assemble, controls, dashes, lay_out, lay_out_turn, midpoint, ChipPlace, EdgePlace,
    FramePlace, NodePlace, NodeSpot, Plane, TurnLayout, VisibleNodes,
};
pub use self::stops::{caption_at, nearest_card, step_to, Dir, CAPTION_GAP};
pub use self::viewport::{
    anchor_at, anchored, centring, clamp, fit_room, fit_step, fits, fits_tall, follow, follow_now,
    keep_in_view, keep_rect_in_view, newest_in_view, opening, revealing, spanning, visible, Anchor,
    Pan, Safe, Viewport,
};
use crate::theme::{space, TextRole, TextSize};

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
pub struct TraceMetrics {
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

impl TraceMetrics {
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
        (letters * TextRole::Ui.size_at(size) / 2.).round() * 2.
    }

    fn near(size: TextSize) -> Self {
        let line = TextRole::Ui.line_at(size);
        let meta = TextRole::Meta.line_at(size);
        let tile = space::compact(size);
        let (pad_x, pad_y, line_gap) = (space::MEDIUM, space::SMALL, space::XS);
        let node_w = Self::letters(17., size);
        let (lane_h, lane_gap) = (meta, space::XS);
        let frame_top = space::SMALL + meta + space::MEDIUM;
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
            col_gap: space::LARGE,
            frame_pad: space::XL,
            // The title inside the frame at its top left, then room.
            frame_top,
            frame_gap: space::XL + space::SMALL,
            notice_w: 4. * node_w,
            notice_h: line + space::SMALL,
            chip_h: tile,
            wait_w: node_w,
            aside_w: Self::letters(9., size),
            port: 6.,
            dot_pitch: space::XL,
            far_w: Self::letters(26., size),
            far_h: space::SMALL + meta + space::SMALL + 4. * lane_h + 3. * lane_gap + space::MEDIUM,
            lane_h,
            lane_gap,
            lane_label_w: (4. * TextRole::Ui.size_at(size)).round(),
            track_h: space::SMALL,
            rail_w: crate::views::rail::RailMetrics::at(size).room(),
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
            col_gap: space::MEDIUM,
            frame_pad: space::LARGE,
            frame_top: space::SMALL + TextRole::Meta.line_at(size) + space::SMALL,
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
            frame_gap: space::LARGE,
            ..Self::mid(size)
        }
    }

    /// How wide a lane's track is at Far, inside a block: the block less
    /// its sides and the lane's label.
    #[must_use]
    pub fn track_w(&self) -> f32 {
        (self.far_w - 2. * space::MEDIUM - self.lane_label_w - space::SMALL).max(0.)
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
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[must_use]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    #[must_use]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    #[must_use]
    pub fn centre_x(&self) -> f32 {
        self.x + self.width / 2.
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
            width: self.width + 2. * by,
            height: self.height + 2. * by,
        }
    }

    /// The smallest rectangle that holds both points.
    #[must_use]
    pub fn spanning(start: Pt, end: Pt) -> Self {
        let (x, y) = (start.x.min(end.x), start.y.min(end.y));
        Self {
            x,
            y,
            width: (start.x - end.x).abs(),
            height: (start.y - end.y).abs(),
        }
    }

    /// The smallest rectangle that holds both.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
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

#[cfg(test)]
mod tests;
