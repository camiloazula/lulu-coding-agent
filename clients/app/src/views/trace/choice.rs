//! What is chosen on the plane: a node and the stop it stands for, or a turn
//! by its frame at Far, and whether the choice comes into view at the next
//! frame. The pane shows the same stop (`pane::walk`).

use std::rc::Rc;

use agent::turn::trace::{NodeId, TraceTurn, WalkStop};

use super::geometry::{Plane, Rect};

/// The node or the turn chosen on the plane.
pub(super) struct Choice {
    chosen: Option<NodeId>,
    /// The stop chosen: the node chosen, or one that rides in it (a call in
    /// its fold, a thought's piece carried on in a request), which its caption names.
    stop: Option<NodeId>,
    /// The turn of the node chosen, kept as it is chosen.
    chosen_in: Option<usize>,
    /// A turn chosen by its frame at Far.
    chosen_turn: Option<usize>,
    /// Bring the node (or the turn) chosen into view at the next frame: a
    /// key or a search hit chose it.
    show: bool,
}

impl Choice {
    /// Nothing chosen.
    pub(super) const fn new() -> Self {
        Self {
            chosen: None,
            stop: None,
            chosen_in: None,
            chosen_turn: None,
            show: false,
        }
    }

    /// The node chosen, if any: the card drawn for the stop chosen.
    pub(super) const fn chosen(&self) -> Option<NodeId> {
        self.chosen
    }

    /// The stop chosen, if any: the node chosen, or one that rides in it.
    pub(super) const fn stop(&self) -> Option<NodeId> {
        self.stop
    }

    /// The turn of the node chosen, as it was chosen.
    pub(super) const fn chosen_in(&self) -> Option<usize> {
        self.chosen_in
    }

    /// The turn marked (from 0): the one of the node chosen, else the turn
    /// chosen by its frame at Far.
    pub(super) const fn marked_turn(&self) -> Option<usize> {
        match (self.chosen, self.chosen_in) {
            (Some(_), Some(turn)) => Some(turn),
            _ => self.chosen_turn,
        }
    }

    /// Whether a node or a turn is chosen.
    pub(super) const fn any(&self) -> bool {
        self.chosen.is_some() || self.chosen_turn.is_some()
    }

    /// Choose `id`, in turn `turn`, or nothing.
    pub(super) const fn choose(&mut self, id: Option<NodeId>, turn: Option<usize>) {
        self.chosen = id;
        self.stop = id;
        self.chosen_in = turn;
        self.chosen_turn = None;
    }

    /// Choose `stop`: its card is the node chosen, and it comes into view at
    /// the next frame.
    pub(super) const fn choose_stop(&mut self, stop: &WalkStop) {
        self.chosen = Some(stop.drawn_as);
        self.stop = Some(stop.node);
        self.chosen_in = Some(stop.turn);
        self.chosen_turn = None;
        self.show = true;
    }

    /// Choose turn `turn` (from 0) by its frame, or nothing.
    pub(super) const fn choose_turn(&mut self, turn: Option<usize>) {
        self.chosen_turn = turn;
        self.chosen = None;
        self.stop = None;
    }

    /// Nothing chosen: a click on the ground.
    pub(super) const fn clear(&mut self) {
        self.chosen = None;
        self.stop = None;
        self.chosen_turn = None;
        self.chosen_in = None;
    }

    /// Coming to the trace: what is chosen comes into view.
    pub(super) const fn show_if_any(&mut self) {
        self.show = self.chosen.is_some() || self.chosen_turn.is_some();
    }

    /// What is chosen comes into view at the next frame.
    pub(super) const fn show(&mut self) {
        self.show = true;
    }

    /// Whether what is chosen comes into view at this frame, asked once.
    pub(super) fn take_show(&mut self) -> bool {
        std::mem::take(&mut self.show)
    }

    /// The card a caption of `id` stands beside on `plane`: its own, or for
    /// the stop chosen that rides in a card (a folded call), the
    /// node chosen.
    pub(super) fn anchor(&self, plane: &Plane, id: NodeId) -> Option<NodeId> {
        if plane.rect_of(id).is_some() {
            return Some(id);
        }
        self.chosen
            .filter(|chosen| self.stop == Some(id) && plane.rect_of(*chosen).is_some())
    }

    /// The trace was read again as `turns`, laid out as `plane`, which draws
    /// nodes: when the card chosen is no longer drawn, the choice moves to the
    /// card the chosen stop now rides in; when the stop rides in no card
    /// drawn, nothing is chosen.
    pub(super) fn keep_drawn(&mut self, plane: &Plane, turns: &[Rc<TraceTurn>]) {
        if self.chosen.is_some_and(|id| plane.rect_of(id).is_none()) {
            let again = self.stop.zip(self.chosen_in).and_then(|(id, turn)| {
                let read = turns.get(turn)?;
                let drawn = read.drawn_as(read.node(id)?);
                plane.rect_of(drawn).map(|_| drawn)
            });
            self.chosen = again;
            if again.is_none() {
                self.stop = None;
                self.chosen_in = None;
            }
        }
    }

    /// Where what is chosen is on `plane`: the node's card, or at Far, where
    /// no card is drawn, its turn's block.
    pub(super) fn rect_on(&self, plane: &Plane) -> Option<Rect> {
        match (self.chosen, self.chosen_turn) {
            // At Far a node chosen is shown by its turn's block.
            (Some(id), _) => plane.rect_of(id).or_else(|| {
                let turn = self.chosen_in?;
                plane
                    .frames
                    .iter()
                    .find(|frame| frame.turn == turn)
                    .map(|frame| frame.rect)
            }),
            (None, Some(turn)) => plane
                .frames
                .iter()
                .find(|frame| frame.turn == turn)
                .map(|frame| frame.rect),
            (None, None) => None,
        }
    }
}
