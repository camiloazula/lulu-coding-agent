//! The walk (`docs/design/app.md` §14, §16): one reading order over the
//! trace, every place a reader can land on, so the detail view's previous and
//! next, a canvas's arrows and the place it says (`7 of 27 · turn 2`) all go
//! through the same sequence.
//!
//! A turn is read in the order things happened and are drawn, row by row:
//!
//! - your message;
//! - what a request was sent, where it changed (a Prompt node), just before
//!   the request;
//! - each request, then its thoughts with words and its rejected drafts
//!   (each a card under it and a step of the detail view), in the order it
//!   streamed them; its text is read on the request's own page, and is no
//!   stop of its own;
//! - the calls of one reply, left to right, a wait on you just before the
//!   call it held;
//! - a fold, then each call it holds (a wait just before its call): the fold
//!   is a stop of its own, its page the list of what it holds, and each call
//!   its step, so nothing is landed on twice;
//! - lulu's own message to the model (a nudge), where it is drawn: on the
//!   spine, after the request (or the calls) that prompted it;
//! - a slow hook, what was cut, shed or compacted, a change to the session
//!   and your own `!cmd` while the turn ran, after the cards of the row
//!   they happened in;
//! - the end, whose page is the turn's;
//! - what happened after the turn ended, before the next began (a change to
//!   the session, a `/compact`, your own `!cmd`), in the order it happened,
//!   then what the turn could not place. Before the conversation's first
//!   turn, what happened is read first, before your message.
//!
//! A saved turn is its two nodes, your message and the answer. A thought
//! carried on into the next request is one block: it is a stop once, where
//! it began. A node that opens nothing (a thought with no words, a request's
//! text) is no stop.
//!
//! Each stop says which drawn node carries it ([`TraceTurn::drawn_as`]: a
//! folded call its fold, a thought's piece carried on its request) and what the detail view
//! opens for it ([`Opens`]). A node kind added to the trace joins the walk by
//! being given its place here and what it opens.

use std::collections::{HashMap, HashSet};

use super::{Lane, NodeId, NodeKind, StepRef, Trace, TraceNode, TraceTurn};
use crate::present;

/// What the detail view opens for a stop.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Opens {
    /// A step of the conversation: a call, a thought, a rejected draft.
    Step(StepRef),
    /// The node's own page: your message, what a request was sent, a
    /// request, a fold, a wait, a hook or a cut, a saved answer.
    Page,
    /// The turn's page: what its end opens.
    Turn,
}

/// One place of the walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its turn, from 0.
    pub turn: usize,
    /// The node it is.
    pub node: NodeId,
    /// The node drawn for it when nothing is opened: itself, or what it
    /// rides in ([`TraceTurn::drawn_as`]).
    pub drawn_as: NodeId,
    pub opens: Opens,
}

impl Stop {
    /// It has no card of its own: a call in its fold, a thought's piece
    /// carried on into the next request.
    #[must_use]
    pub fn rides(&self) -> bool {
        self.node != self.drawn_as
    }
}

/// Where a stop is in the walk, in words: `7 of 27 · turn 2` for the
/// zero-based stop 6 of 27, in the zero-based turn 1.
#[must_use]
pub fn stop_place(at: usize, count: usize, turn: usize) -> String {
    format!(
        "{} of {count}{}{}",
        at + 1,
        present::FACT_SEPARATOR,
        present::turn_place(turn)
    )
}

impl Trace {
    /// Every stop of the conversation, oldest turn first.
    #[must_use]
    pub fn walk(&self) -> Vec<Stop> {
        self.turns.iter().flat_map(TraceTurn::walk).collect()
    }
}

/// Where a card stands across its row, from the left.
const fn across(lane: Lane) -> usize {
    match lane {
        Lane::Fan { at, .. } | Lane::Beside { at } | Lane::Aside { at } => at,
        Lane::Spine | Lane::OnEdge => 0,
    }
}

impl TraceTurn {
    /// What the detail view opens for `node`, one of this turn's: a call,
    /// a thought or a draft its step (none for a thought with no words), the
    /// end the turn's page, a request's text nothing (its request's page
    /// holds it), anything else a page of its own.
    #[must_use]
    pub fn opens(&self, node: &TraceNode) -> Option<Opens> {
        match &node.kind {
            NodeKind::End(_) => Some(Opens::Turn),
            // Your own run whose row is not in the conversation (it waits
            // in its card, or was skipped) has a page of its own.
            NodeKind::Tool(call) if call.yours => {
                Some(node.step.clone().map_or(Opens::Page, Opens::Step))
            }
            NodeKind::Tool(_) | NodeKind::Thinking | NodeKind::Draft { .. } => {
                node.step.clone().map(Opens::Step)
            }
            NodeKind::Text { .. } => node.inside.is_none().then_some(Opens::Page),
            NodeKind::You
            | NodeKind::Prompt(_)
            | NodeKind::Request(_)
            | NodeKind::Fold { .. }
            | NodeKind::Waiting { .. }
            | NodeKind::Hook
            | NodeKind::Context(_)
            | NodeKind::Nudge(_)
            | NodeKind::Setting(_)
            | NodeKind::Unplaced(_) => Some(Opens::Page),
        }
    }

    /// The stop `node` (one of this turn's) is, when it is one.
    #[must_use]
    pub fn stop(&self, node: &TraceNode) -> Option<Stop> {
        Some(Stop {
            turn: self.n - 1,
            node: node.id,
            drawn_as: self.drawn_as(node),
            opens: self.opens(node)?,
        })
    }

    /// The turn's stops, in the order they are read (the module's head says
    /// it).
    #[must_use]
    pub fn walk(&self) -> Vec<Stop> {
        let mut cards: Vec<&TraceNode> = Vec::new();
        let mut asides: Vec<&TraceNode> = Vec::new();
        let mut riders: HashMap<NodeId, Vec<&TraceNode>> = HashMap::new();
        let mut waits: HashMap<NodeId, Vec<&TraceNode>> = HashMap::new();
        for node in &self.nodes {
            match (&node.kind, node.cell.lane, node.inside) {
                (NodeKind::Waiting { held, .. }, _, _) => {
                    waits.entry(*held).or_default().push(node);
                }
                (_, Lane::Aside { .. }, _) => asides.push(node),
                (_, _, Some(container)) => riders.entry(container).or_default().push(node),
                (_, _, None) => cards.push(node),
            }
        }
        let place = |node: &&TraceNode| (node.cell.row, across(node.cell.lane));
        cards.sort_by_key(place);
        asides.sort_by_key(place);
        for parts in riders.values_mut() {
            parts.sort_by_key(|node| across(node.cell.lane));
        }

        let mut walk = Walker {
            turn: self,
            stops: Vec::with_capacity(self.nodes.len()),
            blocks: HashSet::new(),
        };
        let mut asides = asides.into_iter().peekable();
        for card in cards {
            // What happened aside the rows above comes before this one.
            while let Some(aside) = asides.next_if(|aside| aside.cell.row < card.cell.row) {
                walk.push(aside);
            }
            let held_by = |call: &TraceNode, walk: &mut Walker<'_>| {
                for wait in waits.get(&call.id).into_iter().flatten() {
                    walk.push(wait);
                }
                walk.push(call);
            };
            match &card.kind {
                NodeKind::Tool(_) => held_by(card, &mut walk),
                // Its calls ride in it, in their order across.
                NodeKind::Fold { .. } => {
                    walk.push(card);
                    for call in riders.get(&card.id).into_iter().flatten() {
                        held_by(call, &mut walk);
                    }
                }
                _ => {
                    walk.push(card);
                    for part in riders.get(&card.id).into_iter().flatten() {
                        walk.push(part);
                    }
                }
            }
        }
        for aside in asides {
            walk.push(aside);
        }
        walk.stops
    }
}

/// A turn's walk as it is made: the stops so far, and the blocks they open,
/// so that a thought carried on into the next request is landed on once (a
/// call is one node).
struct Walker<'a> {
    turn: &'a TraceTurn,
    stops: Vec<Stop>,
    blocks: HashSet<(usize, usize)>,
}

impl Walker<'_> {
    fn push(&mut self, node: &TraceNode) {
        let Some(stop) = self.turn.stop(node) else {
            return;
        };
        if let Opens::Step(StepRef::Block { turn, at }) = stop.opens {
            if !self.blocks.insert((turn, at)) {
                return;
            }
        }
        self.stops.push(stop);
    }
}
