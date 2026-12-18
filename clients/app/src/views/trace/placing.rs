//! Where the plane was last drawn and placed: the size and the place in the
//! window it was drawn at (measured while it paints), the trace as it was
//! laid out, and how it was placed, which a new size places it by again;
//! and how the trace state places it: where it goes at the next frame, the
//! trace read again (`sync`) and the pan settled for the view (`settle`).

use std::cell::Cell;
use std::rc::Rc;

use super::geometry::{self, Anchor, Pan, Plane, TraceMetrics, Zoom};
use super::{CaptionTarget, LaidOutTrace, TraceState};
use crate::conversation::Conversation;
use crate::theme::TextSize;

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

/// Where the plane goes at the next frame, once it is laid out at the step
/// just taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PendingPan {
    /// The same place of the same turn where it was in the view.
    Keep(Anchor),
    /// Turn `0` fitted: in the middle of the view.
    Fit(usize),
    /// A span of the plane at the step it was laid out at, from its top to
    /// its foot: in the middle of the view when it fits, else its top in view.
    Span(f32, f32),
}

impl TraceState {
    /// The plane as it would be laid out at `metrics`: the turns read, from
    /// the layouts kept at that size (the turns that ended), the others laid
    /// out now.
    fn plane_at(&mut self, metrics: TraceMetrics) -> Rc<Plane> {
        let Some(drawn) = self.placing.drawn() else {
            return Rc::default();
        };
        if drawn.metrics == metrics {
            return drawn.plane.clone();
        }
        let turns = drawn.turns.clone();
        let ended = self.cache.kept().len();
        let cache = self.cache.layouts_at(metrics);
        let mut plane = Plane::default();
        for (at, turn) in turns.iter().enumerate() {
            let layout = match cache.get(at) {
                Some(layout) if at < ended => layout.clone(),
                _ => {
                    let layout = Rc::new(geometry::lay_out_turn(at, turn, &metrics));
                    if at < ended && cache.len() == at {
                        cache.push(layout.clone());
                    }
                    layout
                }
            };
            plane.push_turn(&layout, turn.saved, &metrics);
        }
        Rc::new(plane)
    }

    /// Bring a span of the session into view: at the nearest step of zoom
    /// it fits at (Near, Mid, then Far, which takes it whatever its size),
    /// in the middle of the view, or its top under the controls where it is
    /// taller. The text is `size`; `span` reads where it is down a plane,
    /// from its top to its foot.
    pub(super) fn show_span(&mut self, size: TextSize, span: impl Fn(&Plane) -> (f32, f32)) {
        let Some(view) = self.placing.seen() else {
            return;
        };
        let mut chosen = None;
        for zoom in Zoom::ALL {
            let metrics = TraceMetrics::at(zoom, size);
            let plane = self.plane_at(metrics);
            let (top, foot) = span(&plane);
            let room = geometry::fit_room(view, &metrics).height;
            chosen = Some((zoom, top, foot));
            if foot - top <= room {
                break;
            }
        }
        let Some((zoom, top, foot)) = chosen else {
            return;
        };
        self.zoom = zoom;
        self.pending = Some(PendingPan::Span(top, foot));
        self.following = false;
        self.placing.set_placed(Placed::Moved);
        self.gestures.let_go();
        self.hover.hide();
    }

    /// Read the trace again when it changed, or while a turn runs (its
    /// times move), and lay it out at the zoom step for text of `size`. A
    /// turn that ended is read once and kept, and laid out once at each step
    /// and kept; only the others are read and laid out again.
    pub(super) fn sync(&mut self, conversation: &Conversation, running: bool, size: TextSize) {
        let metrics = TraceMetrics::at(self.zoom, size);
        let current = self
            .placing
            .drawn()
            .is_some_and(|drawn| drawn.metrics == metrics);
        if current && !self.cache.is_stale() && !running {
            return;
        }
        let (turns, plane) = self.cache.lay_out(conversation, metrics);
        // A node chosen that is no longer drawn is no longer chosen: the
        // stop goes with it when it is taken back, and is chosen by the card
        // it now rides in when that is drawn (a call folded when a sixth
        // came). At Far no node is drawn, and the choice stays with its turn
        // marked.
        if self.zoom.draws_nodes() {
            self.choice.keep_drawn(&plane, &turns);
        }
        // So is a caption on it: the node, or its turn's block, is gone.
        let gone = match self.hover.caption() {
            Some(CaptionTarget::Node(id)) => {
                !self.zoom.draws_nodes() || self.choice.anchor(&plane, id).is_none()
            }
            Some(CaptionTarget::Turn(turn)) => {
                self.zoom.draws_nodes() || turn >= plane.frames.len()
            }
            None => false,
        };
        if gone {
            self.hover.hide();
        }
        self.placing.set_drawn(LaidOutTrace {
            turns,
            plane,
            metrics,
        });
        // The search finds its hits again in what was read.
        if let Some(find) = self.find.as_mut() {
            find.hits = None;
        }
        self.cache.caught_up();
    }

    /// Where the plane is drawn this frame, in a view of `view`. It opens on
    /// the last turn; at a new size it is placed again as it was placed,
    /// keeping a chosen node where it was on screen; after a step of zoom it
    /// keeps the reader's place (or shows the whole session, when it all
    /// fits), or shows the turn fitted; it shows a turn
    /// asked for; and while it follows it moves only when a node came out of
    /// view, just far enough to show it. It always stays in view.
    pub(super) fn settle(&mut self, view: geometry::Viewport) -> Pan {
        let Some(drawn) = self.placing.drawn() else {
            return Pan::default();
        };
        let (plane, metrics) = (drawn.plane.clone(), drawn.metrics);
        // Content is placed clear of the controls at the top.
        let safe = geometry::Safe::of(&metrics, false);
        let before = self.placing.place_in(view);
        let resized = before.is_some_and(|before| before != view);
        let foot = plane.foot();
        let mut pan = match self.pan {
            None => {
                self.placing.set_placed(Placed::Opened);
                self.placing.see_foot(foot);
                geometry::opening(&plane, &metrics, view)
            }
            Some(pan) if resized => {
                let chosen = self.choice.chosen().and_then(|id| plane.rect_of(id));
                match (before, chosen) {
                    // The column narrowed or widened (the pane opened or
                    // closed): the spine moved, the node chosen does not,
                    // unless where it was is not whole in the safe part of
                    // the column now (past its edge, under the rail); then
                    // it comes just inside.
                    (Some(before), Some(rect)) => geometry::keep_rect_in_view(
                        Pan {
                            x: pan.x + (before.width - view.width) / 2.,
                            y: pan.y,
                        },
                        rect,
                        view,
                        safe,
                    ),
                    _ if self.placing.placed() == Placed::Opened => {
                        geometry::opening(&plane, &metrics, view)
                    }
                    _ => pan,
                }
            }
            Some(pan) => pan,
        };
        // A step of zoom moved every foot: no node came by it.
        if let Some(pending) = self.pending.take() {
            let placed = match pending {
                // The whole session in view: all of it, from its top.
                PendingPan::Keep(_) if geometry::fits(&plane, &metrics, view) => {
                    Some(geometry::opening(&plane, &metrics, view))
                }
                PendingPan::Keep(anchor) => {
                    let chosen = self.choice.chosen().and_then(|id| plane.rect_of(id));
                    geometry::anchored(&plane, anchor).map(|kept| match chosen {
                        Some(rect) => geometry::keep_rect_in_view(kept, rect, view, safe),
                        None => kept,
                    })
                }
                PendingPan::Fit(turn) => geometry::centring(&plane, &metrics, turn, view),
                PendingPan::Span(top, foot) => Some(geometry::spanning(&metrics, top, foot, view)),
            };
            if let Some(placed) = placed {
                pan = placed;
                if self.placing.placed() == Placed::Opened {
                    self.placing.set_placed(Placed::Moved);
                }
                // Kept where the newest is out of view: the reader is
                // looking elsewhere, and a node that comes must not take
                // them away (the `Follow` chip brings them back).
                if !geometry::newest_in_view(geometry::clamp(pan, plane.bounds, view), &plane, view)
                {
                    self.following = false;
                    self.placing.set_placed(Placed::Moved);
                }
            }
            self.placing.see_foot(foot);
        }
        if let Some(turn) = self.reveal.take() {
            if let Some(shown) = geometry::revealing(&plane, &metrics, turn) {
                pan = shown;
                self.following = false;
                self.placing.set_placed(Placed::Moved);
            }
        }
        // A key or a search hit chose a node (or a turn at Far): it comes
        // just inside the view.
        if self.choice.take_show() {
            let rect = self.choice.rect_on(&plane);
            if let Some(rect) = rect {
                let kept = geometry::keep_rect_in_view(pan, rect, view, safe);
                if kept != pan {
                    pan = kept;
                    self.following = false;
                    self.placing.set_placed(Placed::Moved);
                }
            }
        }
        if std::mem::take(&mut self.follow_now) {
            pan = geometry::follow_now(pan, &plane, &metrics, view);
            self.following = true;
            self.placing.set_placed(Placed::Followed);
        }
        let came = self.placing.came(foot);
        let replace = resized && self.placing.placed() == Placed::Followed;
        if self.following && !self.gestures.is_held() && (came || replace) {
            let moved = geometry::follow(pan, &plane, &metrics, view);
            if moved != pan {
                pan = moved;
                self.placing.set_placed(Placed::Followed);
            }
        }
        self.placing.see_foot(foot);
        let pan = geometry::clamp(pan, plane.bounds, view);
        self.pan = Some(pan);
        pan
    }
}
