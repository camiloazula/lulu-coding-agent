//! The walk and the one selection (`app.md` §14, §16): the pane's previous
//! and next, the place it says (`7 of 27 · turn 2`) and the Steps tab's
//! count go through the trace's one reading order (`TraceTurn::walk`, the
//! SDK's), and whatever chooses a stop (a press on the plane, its arrows, a
//! search hit, a row of the conversation or of a page, the pane's previous
//! and next) chooses it in the pane and on the plane together, here.
//!
//! The walk is read a turn at a time: a turn that ended is read once and
//! kept, the one that runs again when the conversation moves on, never per
//! frame.

use std::rc::Rc;

use agent::turn::trace::{stop_place, Opens, Outcome, StepRef, Stop};
use gpui_kit::{Context, ScrollHandle, Window};

use super::{StepKey, Tab};
use crate::views::Workspace;

/// The conversation's stops, a turn at a time.
pub(in crate::views) struct Walk {
    turns: Vec<Rc<Vec<Stop>>>,
    /// Where each turn's first stop is in the walk.
    starts: Vec<usize>,
    count: usize,
}

impl Walk {
    fn of(turns: Vec<Rc<Vec<Stop>>>) -> Self {
        let mut starts = Vec::with_capacity(turns.len());
        let mut count = 0;
        for stops in &turns {
            starts.push(count);
            count += stops.len();
        }
        Self {
            turns,
            starts,
            count,
        }
    }

    /// How many stops there are.
    pub(in crate::views) const fn len(&self) -> usize {
        self.count
    }

    /// Stop `at` of the walk.
    pub(in crate::views) fn get(&self, at: usize) -> Option<&Stop> {
        let turn = self
            .starts
            .partition_point(|start| *start <= at)
            .checked_sub(1)?;
        self.turns.get(turn)?.get(at - self.starts[turn])
    }

    /// Where the stop `key` opens is in the walk, when it is one.
    pub(in crate::views) fn position(&self, key: &StepKey) -> Option<usize> {
        let find = |turn: usize| {
            self.turns
                .get(turn)?
                .iter()
                .position(|stop| key.is(stop))
                .map(|at| self.starts[turn] + at)
        };
        match key.turn() {
            Some(turn) => find(turn),
            None => (0..self.turns.len()).find_map(find),
        }
    }

    /// Where turn `turn`'s stops begin in the walk (the end, past the last
    /// turn read).
    fn start_of(&self, turn: usize) -> usize {
        self.starts.get(turn).copied().unwrap_or(self.count)
    }

    /// Where turn `turn`'s stops end: the next turn's first stop.
    fn end_of(&self, turn: usize) -> usize {
        self.starts.get(turn + 1).copied().unwrap_or(self.count)
    }

    /// The last stop: what the pane opens on in a conversation with no
    /// step (a saved one).
    fn last(&self) -> Option<usize> {
        self.count.checked_sub(1)
    }
}

/// The walk as last read: the turns that ended, kept, and the walk at the
/// conversation's revision.
#[derive(Default)]
pub(super) struct Walked {
    kept: Vec<Rc<Vec<Stop>>>,
    made: Option<(u64, Rc<Walk>)>,
    /// Where the last stop asked for is in the walk made: a frame asks
    /// for the pane's a few times.
    found: Option<(StepKey, Option<usize>)>,
}

impl StepKey {
    /// What the pane shows for `stop`.
    #[must_use]
    pub fn of_stop(stop: &Stop) -> Self {
        match &stop.opens {
            Opens::Step(StepRef::Call(id)) => Self::Call(id.clone()),
            Opens::Step(StepRef::Block { turn, at }) => Self::Block(*turn, *at),
            Opens::Page => Self::Node {
                turn: stop.turn,
                id: stop.node,
            },
            Opens::Turn => Self::Turn(stop.turn),
        }
    }

    /// Whether this is what `stop` opens.
    fn is(&self, stop: &Stop) -> bool {
        match (self, &stop.opens) {
            (Self::Call(id), Opens::Step(StepRef::Call(other))) => id == other,
            (Self::Block(turn, at), Opens::Step(StepRef::Block { turn: of, at: was })) => {
                turn == of && at == was
            }
            (Self::Node { turn, id }, Opens::Page) => *turn == stop.turn && *id == stop.node,
            (Self::Turn(turn), Opens::Turn) => *turn == stop.turn,
            _ => false,
        }
    }

    /// The turn it is of, when the key says it (a call does not).
    const fn turn(&self) -> Option<usize> {
        match self {
            Self::Block(turn, _) | Self::Node { turn, .. } | Self::Turn(turn) => Some(*turn),
            Self::Call(_) => None,
        }
    }
}

/// What a choice does with the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Showing {
    /// It opens on the stop, with the keyboard.
    Open,
    /// It opens on the stop, the keyboard left where it is (a node opened
    /// from the plane beside it).
    Show,
    /// It goes on to the stop, its search kept: previous and next.
    Walk,
    /// The stop is what it shows when it opens; it stays as it is.
    Keep,
}

/// How a choice is made, beyond the pane.
#[derive(Debug, Clone, Copy)]
pub(in crate::views) struct Choosing {
    pub pane: Showing,
    /// The plane captions the stop. A stop with no card of its own (a
    /// thought, a folded call) is captioned whatever this says, so the
    /// reader sees which part of its card the pane is on.
    pub caption: bool,
    /// The turn rail marks the stop's turn as current.
    pub rail: bool,
}

impl Choosing {
    /// The pane opens on the stop with the keyboard: a row of the
    /// conversation or of a page.
    pub(in crate::views) const OPEN: Self = Self {
        pane: Showing::Open,
        caption: false,
        rail: false,
    };
    /// The stop is what the pane shows when it opens.
    pub(in crate::views) const KEEP: Self = Self {
        pane: Showing::Keep,
        caption: false,
        rail: false,
    };
}

impl Workspace {
    /// The conversation's walk, read again only when it moved on.
    pub(in crate::views) fn walk(&mut self) -> Rc<Walk> {
        let revision = self.transcript.revision();
        if let Some((at, walk)) = &self.pane.walked.made {
            if *at == revision {
                return walk.clone();
            }
        }
        let count = self.conversation.turn_count();
        if self.pane.walked.kept.len() > count {
            self.pane.walked.kept.clear();
        }
        let mut turns = self.pane.walked.kept.clone();
        for at in turns.len()..count {
            let Some(read) = self.pane_trace_turn(at) else {
                break;
            };
            let stops = Rc::new(read.walk());
            if read.outcome != Outcome::Running && self.pane.walked.kept.len() == at {
                self.pane.walked.kept.push(stops.clone());
            }
            turns.push(stops);
        }
        let walk = Rc::new(Walk::of(turns));
        self.pane.walked.made = Some((revision, walk.clone()));
        self.pane.walked.found = None;
        walk
    }

    /// The walk, and where `key` is in it.
    fn walk_at(&mut self, key: &StepKey) -> (Rc<Walk>, Option<usize>) {
        let walk = self.walk();
        if let Some((found, at)) = &self.pane.walked.found {
            if found == key {
                return (walk, *at);
            }
        }
        let at = walk.position(key);
        self.pane.walked.found = Some((key.clone(), at));
        (walk, at)
    }

    /// The stop `key` opens, when it is one.
    pub(in crate::views) fn stop_of(&mut self, key: &StepKey) -> Option<Stop> {
        let (walk, at) = self.walk_at(key);
        at.and_then(|at| walk.get(at)).cloned()
    }

    /// Where the pane's stop is: `7 of 27 · turn 2`; for a step that is no
    /// stop (your own `!cmd`), its turn; nothing when it is neither.
    pub(super) fn place_of(&mut self, key: &StepKey, turn: Option<usize>) -> String {
        let (walk, at) = self.walk_at(key);
        match at {
            Some(at) => walk
                .get(at)
                .map_or_else(String::new, |stop| stop_place(at, walk.len(), stop.turn)),
            None => turn.map(agent::present::turn_place).unwrap_or_default(),
        }
    }

    /// The stops before and after the pane's (`key`): whether previous and
    /// next have somewhere to go, and where.
    pub(super) fn neighbours(&mut self, key: &StepKey) -> (Option<Stop>, Option<Stop>) {
        let (walk, at) = self.walk_at(key);
        let (before, after) = if let Some(at) = at {
            (at.checked_sub(1), Some(at + 1))
        } else {
            // Where it would stand among the stops.
            let at = self.place_unwalked(&walk, key);
            (
                at.and_then(|at| at.checked_sub(1)),
                at.filter(|at| *at < walk.len()),
            )
        };
        let stop = |at: Option<usize>| at.and_then(|at| walk.get(at)).cloned();
        (stop(before), stop(after))
    }

    /// Where something the walk does not hold would stand in it: the stop
    /// that would come after it. A page of a turn that runs (a block at Far)
    /// or of a node that is gone stands after its turn's stops; a step the
    /// trace has no node for (your own `!cmd`, a thought before any request)
    /// right after the nearest stop of a step before it in its turn, else
    /// after the turn's message, so the pages around it are not passed over.
    fn place_unwalked(&self, walk: &Walk, key: &StepKey) -> Option<usize> {
        if key.is_page() {
            return key.turn().map(|turn| walk.end_of(turn));
        }
        let steps = self.transcript.steps_by_turn();
        let here = steps.iter().position(|(_, step, _)| step == key)?;
        let turn = steps[here].0;
        let after_step = steps[..here]
            .iter()
            .rev()
            .take_while(|(of, _, _)| *of == turn)
            .find_map(|(_, step, _)| walk.position(step));
        Some(after_step.map_or_else(
            || {
                let start = walk.start_of(turn);
                let message = self.conversation.message_of(turn).is_some();
                start + usize::from(message && walk.end_of(turn) > start)
            },
            |at| at + 1,
        ))
    }

    /// The stop the pane opens on: the one it shows, chosen on the plane
    /// again (the choice may have been cleared since); else the last step
    /// (your own `!cmd` too), else the last stop. A page whose node is gone
    /// stays, and says so.
    pub(super) fn show_last_step_unless_shown(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.pane.shown.clone() {
            if let Some(stop) = self.stop_of(&key) {
                let state = self.trace_state();
                if state.chosen() != Some(stop.drawn_as) || state.stop() != Some(stop.node) {
                    self.choose_stop(&stop, Choosing::KEEP, None, cx);
                }
                return;
            }
            if key.is_page() || self.transcript.steps().iter().any(|(step, _)| *step == key) {
                return;
            }
        }
        let last = self.transcript.steps().last().map(|(key, _)| key.clone());
        let walk = self.walk();
        // A step there is: the last, as it is, walked or not.
        if let Some(key) = last {
            if let Some(stop) = walk.position(&key).and_then(|at| walk.get(at)).cloned() {
                self.choose_stop(&stop, Choosing::KEEP, None, cx);
            } else {
                self.trace.choose(None);
                self.pane.shown = Some(key);
                self.pane.scroll = ScrollHandle::new();
            }
        } else if let Some(stop) = walk.last().and_then(|at| walk.get(at)).cloned() {
            self.choose_stop(&stop, Choosing::KEEP, None, cx);
        }
    }

    /// `←` `→` and the toolbar's previous and next: the stop before or after
    /// the pane's, from anything to anything, across turns; nothing at the
    /// first or the last.
    pub(super) fn step_by(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(key) = self.pane.shown.clone() else {
            return;
        };
        let (before, after) = self.neighbours(&key);
        let Some(stop) = (if next { after } else { before }) else {
            return;
        };
        let walking = Choosing {
            pane: Showing::Walk,
            caption: false,
            rail: true,
        };
        self.choose_stop(&stop, walking, None, cx);
    }

    /// The page of turn `turn`, which has no end yet (a block at Far): the
    /// pane shows it beside the plane.
    pub(in crate::views) fn show_turn_page(&mut self, turn: usize, cx: &mut Context<Self>) {
        self.choose_step(StepKey::Turn(turn));
        self.show_pane(Tab::Steps, cx);
    }

    /// The page of turn `turn`, which has no end yet, is what the pane
    /// shows when it opens: the turn chosen alone, the pane left as it is.
    pub(in crate::views) fn hold_turn_page(&mut self, turn: usize) {
        let key = StepKey::Turn(turn);
        if self.pane.shown.as_ref() != Some(&key) {
            self.pane.shown = Some(key);
            self.pane.scroll = ScrollHandle::new();
        }
    }

    /// Open `key` in the pane, from a row of the conversation or of a page:
    /// the plane chooses it too when it is a stop of the trace; a step that
    /// is none (your own `!cmd`) leaves nothing chosen there.
    pub(in crate::views) fn open_key(
        &mut self,
        key: StepKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(stop) = self.stop_of(&key) {
            self.choose_stop(&stop, Choosing::OPEN, Some(window), cx);
        } else {
            self.trace.choose(None);
            self.choose_step(key);
            self.open_pane(Tab::Steps, window, cx);
        }
    }

    /// The one place a stop is chosen: the pane's stop and the plane's
    /// choice (the stop's drawn node, the stop itself for its caption, its
    /// turn) are set together, the node brought into the plane's safe part,
    /// and the pane shown as `how` says; `window` gives the pane the
    /// keyboard when it opens with it.
    pub(in crate::views) fn choose_stop(
        &mut self,
        stop: &Stop,
        how: Choosing,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let key = StepKey::of_stop(stop);
        self.trace.choose_stop(stop, how.caption || stop.rides());
        if how.rail {
            self.rail_marks(stop.turn);
        }
        match how.pane {
            Showing::Open | Showing::Show => {
                self.choose_step(key);
                match window.filter(|_| how.pane == Showing::Open) {
                    Some(window) => self.open_pane(Tab::Steps, window, cx),
                    None => self.show_pane(Tab::Steps, cx),
                }
            }
            Showing::Walk => {
                self.pane.back_to_steps();
                self.pane.shown = Some(key);
                self.pane.scroll = ScrollHandle::new();
                self.pane.notice = None;
            }
            Showing::Keep => {
                if self.pane.shown.as_ref() != Some(&key) {
                    self.pane.shown = Some(key);
                    self.pane.scroll = ScrollHandle::new();
                }
            }
        }
        cx.notify();
    }
}
