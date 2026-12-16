//! The trace's turns that ended, read once, and their layouts at each of the
//! last few steps of zoom, kept so that only the turn that runs is read and
//! laid out again; and whether the conversation moved on since it was read.

use std::rc::Rc;

use agent::turn::trace::{TraceTurn, TurnStatus};

use super::geometry::{self, Plane, TraceMetrics, TurnLayout};
use crate::conversation::Conversation;

/// How many steps' layouts of the turns that ended are kept: every step,
/// at one text size.
const KEPT_STEPS: usize = 3;

/// The turns that ended and their layouts, kept across frames.
pub(super) struct PlaneCache {
    /// The turns that ended, from the first: read once.
    kept: Vec<Rc<TraceTurn>>,
    /// Their layouts at each of the last few sizes, the latest first.
    layouts: Vec<(TraceMetrics, Vec<Rc<TurnLayout>>)>,
    /// The turns that ended stacked down the plane, at a size and for how
    /// many turns: the plane is these and the turns that run under them.
    prefix: Option<(TraceMetrics, usize, Rc<Plane>)>,
    /// The conversation moved on: read the trace again.
    stale: bool,
}

impl PlaneCache {
    /// Nothing read.
    pub(super) const fn new() -> Self {
        Self {
            kept: Vec::new(),
            layouts: Vec::new(),
            prefix: None,
            stale: true,
        }
    }

    /// Whether the conversation moved on since the trace was read.
    pub(super) const fn is_stale(&self) -> bool {
        self.stale
    }

    /// The conversation moved on: read it again.
    pub(super) const fn touch(&mut self) {
        self.stale = true;
    }

    /// The trace was read: it is the conversation's as it is now.
    pub(super) const fn caught_up(&mut self) {
        self.stale = false;
    }

    /// The turns that ended, from the first.
    pub(super) fn kept(&self) -> &[Rc<TraceTurn>] {
        &self.kept
    }

    /// How many steps' layouts are kept.
    #[cfg(test)]
    pub(super) fn steps_kept(&self) -> usize {
        self.layouts.len()
    }

    /// The layouts kept at `metrics`, made the latest.
    pub(super) fn layouts_at(&mut self, metrics: TraceMetrics) -> &mut Vec<Rc<TurnLayout>> {
        match self.layouts.iter().position(|(at, _)| *at == metrics) {
            Some(0) => {}
            Some(found) => {
                let entry = self.layouts.remove(found);
                self.layouts.insert(0, entry);
            }
            None => {
                self.layouts.insert(0, (metrics, Vec::new()));
                self.layouts.truncate(KEPT_STEPS);
            }
        }
        &mut self.layouts[0].1
    }

    /// The turns of `conversation` and the plane they stack into at
    /// `metrics`: a turn that ended is read once and kept, and laid out once
    /// at each step and kept; only the others are read and laid out again.
    pub(super) fn lay_out(
        &mut self,
        conversation: &Conversation,
        metrics: TraceMetrics,
    ) -> (Vec<Rc<TraceTurn>>, Rc<Plane>) {
        let count = conversation.turn_count();
        if self.kept.len() > count {
            self.kept.clear();
            self.layouts.clear();
            self.prefix = None;
        }
        let mut turns = Vec::with_capacity(count);
        let mut layouts = Vec::with_capacity(count);
        for at in 0..count {
            let turn = if let Some(kept) = self.kept.get(at) {
                kept.clone()
            } else {
                let Some(turn) = conversation.trace_turn(at) else {
                    break;
                };
                let turn = Rc::new(turn);
                if turn.outcome != TurnStatus::Running && self.kept.len() == at {
                    self.kept.push(turn.clone());
                }
                turn
            };
            let ended = at < self.kept.len();
            let cache = self.layouts_at(metrics);
            let layout = match cache.get(at) {
                Some(layout) if ended => layout.clone(),
                _ => {
                    let layout = Rc::new(geometry::lay_out_turn(at, &turn, &metrics));
                    if ended && cache.len() == at {
                        cache.push(layout.clone());
                    }
                    layout
                }
            };
            turns.push(turn);
            layouts.push(layout);
        }
        // The turns that ended stacked once and kept; the others under them.
        let ended = self.kept.len().min(layouts.len());
        let prefix = match &self.prefix {
            Some((at, count, plane)) if *at == metrics && *count == ended => plane.clone(),
            _ => {
                let plane = Rc::new(geometry::assemble(
                    layouts[..ended]
                        .iter()
                        .zip(&turns)
                        .map(|(layout, turn)| (layout.as_ref(), turn.saved)),
                    &metrics,
                ));
                self.prefix = Some((metrics, ended, plane.clone()));
                plane
            }
        };
        let plane = if ended == layouts.len() {
            prefix
        } else {
            let mut plane = (*prefix).clone();
            for (layout, turn) in layouts[ended..].iter().zip(&turns[ended..]) {
                plane.push_turn(layout, turn.saved, &metrics);
            }
            Rc::new(plane)
        };
        (turns, plane)
    }
}
