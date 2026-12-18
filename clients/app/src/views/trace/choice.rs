//! What is chosen on the plane: a node and the stop it stands for, or a turn
//! by its frame at Far, and whether the choice comes into view at the next
//! frame. The pane shows the same stop (`pane::walk`). Here too, the
//! plane's keys: the arrows, a turn by its number, `esc`, and the rest.

use std::rc::Rc;

use agent::turn::trace::{NodeId, TraceTurn, WalkStop};
use gpui_kit::{Context, KeyDownEvent, Window};

use super::geometry::{self, Dir, Plane, Rect, Zoom};
use super::zoom::Toward;
use super::{CaptionTarget, CentreColumn};
use crate::keymap::{self, TraceKey};
use crate::views::pane::{Choosing, Showing, StepKey};
use crate::views::SessionView;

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

impl SessionView {
    /// An arrow key on the plane: the choice moves `dir` (at Far, `↑↓`
    /// between turns), its caption shows, and it comes into view; with the
    /// pane open beside the plane, the pane shows the new stop at once
    /// (where it would take the plane's place, `enter` opens it). With
    /// nothing chosen, the card nearest the view's middle is chosen (at
    /// Far, the turn there).
    fn trace_move(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let (Some(drawn), Some(view)) = (self.trace.placing.drawn(), self.trace.placing.seen())
        else {
            return;
        };
        let pan = self.trace.pan.unwrap_or_default();
        let shown = geometry::visible(pan, view);
        let middle = geometry::Pt {
            x: shown.centre_x(),
            y: shown.y + shown.height / 2.,
        };
        if self.trace.zoom == Zoom::Far {
            if matches!(dir, Dir::Left | Dir::Right) {
                return;
            }
            let last = drawn.turns.len().checked_sub(1);
            let to = match self.trace.marked_turn() {
                Some(at) if dir == Dir::Down => last.map(|last| (at + 1).min(last)),
                Some(at) => Some(at.saturating_sub(1)),
                None => drawn.plane.frame_at(middle.y).or(last),
            };
            if let Some(turn) = to {
                self.choose_turn_by_key(turn, cx);
            }
            return;
        }
        let from = self
            .trace
            .chosen()
            .filter(|id| drawn.plane.rect_of(*id).is_some());
        let to = match from {
            Some(from) => geometry::step_to(&drawn.plane, &drawn.turns, from, dir),
            None => geometry::nearest_card(&drawn.plane, middle),
        };
        if let Some(stop) = to.and_then(|id| self.trace.stop_of(id)) {
            let choosing = Choosing {
                pane: self.beside_or_keep(),
                caption: true,
                rail: true,
            };
            self.choose_stop(&stop, choosing, None, cx);
        }
    }

    /// `↑↓` at Far onto turn `turn`: as a press on its block, the turn's end
    /// is the stop chosen (shown in the pane beside the plane on its Steps
    /// tab) when it has ended; a turn that runs is chosen alone, its page
    /// shown the same way. Its caption shows.
    fn choose_turn_by_key(&mut self, turn: usize, cx: &mut Context<Self>) {
        let pane = self.beside_or_keep();
        if let Some(end) = self.stop_of(&StepKey::Turn(turn)) {
            let choosing = Choosing {
                pane,
                caption: true,
                rail: true,
            };
            self.choose_stop(&end, choosing, None, cx);
            return;
        }
        self.trace.choose_turn(Some(turn));
        self.trace.hover.put(CaptionTarget::Turn(turn), false);
        self.trace.choice.show();
        if pane == Showing::Show {
            self.show_turn_page(turn, cx);
        } else {
            self.hold_turn_page(turn);
        }
        cx.notify();
    }

    /// `esc` on the plane (`agent::ladder::canvas`): the pane closes (the
    /// keyboard stays on the plane), else the choice is cleared, else the
    /// conversation's ladder answers (a question with its safe choice, a
    /// turn that runs stops), else the chat comes back. Whether it did
    /// anything.
    fn trace_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use agent::ladder::{canvas, Canvas, CanvasRung};
        let rung = canvas(Canvas {
            marked: self.trace.strip.range().is_some(),
            detail: self.pane_open() && !self.pane_run_waits(),
            chosen: self.trace.choice.any(),
            conversation: self.ladder_escape(false, cx),
        });
        match rung {
            // The span marked on the timeline; the plane stays where it is.
            CanvasRung::Unmark => self.trace.strip.unmark(),
            // One level of the pane, as the composer's `esc` closes it (a
            // dialog, a question or a menu in it, its search, then the pane),
            // and the plane keeps the keyboard.
            CanvasRung::Detail => {
                self.close_pane_top(window, cx);
                self.trace_takes_keys(window, cx);
            }
            // The choice alone: the pane, closed by the rung before, keeps
            // the stop it shows.
            CanvasRung::Unchoose => {
                self.trace.choose(None);
                self.trace.choose_turn(None);
                self.trace.hover.hide();
            }
            // A confirmation waiting is answered by its own card: the key
            // is spent on the plane and leaves nothing, as in the composer.
            CanvasRung::Conversation(agent::ladder::Rung::Keep) => {}
            CanvasRung::Conversation(_) => {
                self.escape(window, cx);
            }
            CanvasRung::Leave => {
                self.set_view(CentreColumn::Chat, cx);
                self.composer_takes_keyboard(window, cx);
            }
        }
        cx.notify();
        true
    }

    /// A key on the plane while it has the keyboard: `=` (or `+`) a step
    /// nearer, `-` a step farther, `0` Fit; the arrows move the choice;
    /// `enter` opens the node chosen in the pane (at Far it fits the turn
    /// chosen); `/` is the `Search nodes` field; `esc` walks the plane's
    /// ladder. A key with `⌘`, `⌃` or `⌥` is the window's (`⌘=` is the
    /// text's size), never the plane's; while the search field has the
    /// keyboard, every key is its.
    pub(in crate::views) fn trace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control
            || modifiers.alt
            || modifiers.platform
            || self.trace_find_focused(window, cx)
        {
            return;
        }
        let Some(key) = keymap::trace_key(keystroke) else {
            return;
        };
        match key {
            TraceKey::Nearer => self.zoom_trace(Toward::Nearer, None, cx),
            TraceKey::Farther => self.zoom_trace(Toward::Farther, None, cx),
            TraceKey::Fit => self.fit_trace(None, cx),
            TraceKey::Up => self.trace_move(Dir::Up, cx),
            TraceKey::Down => self.trace_move(Dir::Down, cx),
            TraceKey::Left => self.trace_move(Dir::Left, cx),
            TraceKey::Right => self.trace_move(Dir::Right, cx),
            TraceKey::Enter
                if self.trace.zoom == Zoom::Far && self.trace.marked_turn().is_some() =>
            {
                let turn = self.trace.marked_turn();
                self.fit_trace(turn, cx);
            }
            TraceKey::Enter => {
                // Nothing chosen: nothing to open, and the key is still the
                // plane's.
                let replaces = self.pane_replaces_plane();
                self.open_chosen_stop(replaces, window, cx);
            }
            TraceKey::Find => self.focus_trace_find(window, cx),
            TraceKey::Escape => {
                if !self.trace_escape(window, cx) {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }
}
