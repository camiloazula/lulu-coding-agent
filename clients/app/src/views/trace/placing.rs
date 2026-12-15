//! Where the plane was last drawn and placed: the size and the place in the
//! window it was drawn at (measured while it paints), the trace as it was
//! laid out, and how it was placed, which a new size places it by again.

use std::cell::Cell;
use std::rc::Rc;

use super::geometry;
use super::LaidOutTrace;

/// How the plane was last placed: what a new size places it by again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Placed {
    /// Where it opens.
    Opened,
    /// Following the turn.
    Followed,
    /// Where the reader moved it, or a turn it was asked to show: it stays,
    /// held in view.
    Moved,
}

/// What the plane was last drawn and placed at.
pub(super) struct Placing {
    /// The size the plane was last drawn at: what a pan keeps the session
    /// in, and what following measures against.
    seen: Rc<Cell<Option<geometry::Viewport>>>,
    /// Where the plane's top left was in the window when it was last drawn:
    /// what a pointer's place is read from.
    origin: Rc<Cell<(f32, f32)>>,
    /// The size the plane was last placed in.
    placed_in: Option<geometry::Viewport>,
    /// How the plane was last placed.
    placed: Placed,
    /// Where the newest turn's foot was when the plane was last placed: a
    /// foot that moved down is a node that came.
    foot_seen: Option<f32>,
    drawn: Option<LaidOutTrace>,
}

impl Placing {
    /// Never drawn.
    pub(super) fn new() -> Self {
        Self {
            seen: Rc::new(Cell::new(None)),
            origin: Rc::new(Cell::new((0., 0.))),
            placed_in: None,
            placed: Placed::Opened,
            foot_seen: None,
            drawn: None,
        }
    }

    /// Nothing drawn, measured into the same cells: the plane that paints
    /// now writes there.
    pub(super) fn again(&self) -> Self {
        Self {
            seen: self.seen.clone(),
            origin: self.origin.clone(),
            ..Self::new()
        }
    }

    /// The size the plane was last drawn at, once it was.
    pub(super) fn seen(&self) -> Option<geometry::Viewport> {
        self.seen.get()
    }

    /// Where the plane's size is written as it paints.
    pub(super) fn seen_cell(&self) -> Rc<Cell<Option<geometry::Viewport>>> {
        self.seen.clone()
    }

    /// Where the plane's top left was in the window when it was last drawn.
    pub(super) fn origin(&self) -> (f32, f32) {
        self.origin.get()
    }

    /// Where the plane's top left is written as it paints.
    pub(super) fn origin_cell(&self) -> Rc<Cell<(f32, f32)>> {
        self.origin.clone()
    }

    /// The trace as last read, laid out.
    pub(super) const fn drawn(&self) -> Option<&LaidOutTrace> {
        self.drawn.as_ref()
    }

    /// The trace was read and laid out again.
    pub(super) fn set_drawn(&mut self, drawn: LaidOutTrace) {
        self.drawn = Some(drawn);
    }

    /// How the plane was last placed.
    pub(super) const fn placed(&self) -> Placed {
        self.placed
    }

    /// The plane is placed by `placed`.
    pub(super) const fn set_placed(&mut self, placed: Placed) {
        self.placed = placed;
    }

    /// The plane is placed in a view of `view`: the size it was placed in
    /// before, if it was.
    pub(super) const fn place_in(
        &mut self,
        view: geometry::Viewport,
    ) -> Option<geometry::Viewport> {
        self.placed_in.replace(view)
    }

    /// The newest turn's foot is at `foot` as the plane is placed.
    pub(super) const fn see_foot(&mut self, foot: Option<f32>) {
        self.foot_seen = foot;
    }

    /// Whether a node came: the newest turn's foot, at `foot`, moved down
    /// since the plane was last placed.
    pub(super) fn came(&self, foot: Option<f32>) -> bool {
        match (foot, self.foot_seen) {
            (Some(foot), Some(seen)) => foot > seen + 0.5,
            (Some(_), None) => true,
            _ => false,
        }
    }
}
