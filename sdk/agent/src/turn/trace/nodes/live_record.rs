//! What every row of a turn this launch ran reads, and the rows it draws:
//! a request's, the waits on its calls and the asides beside it.

use std::collections::BTreeMap;

use super::super::layout::{Clock, Layout};
use super::super::record::{self, PartKind, Placed, TraceLog};
use super::super::record_parts::RequestLog;
use super::super::{
    first_line_of, is_own_card, Asked, Lane, NodeCell, NodeId, NodeKind, NodeStatus, RequestFacts,
    StepRef, TraceNode, TurnStatus, TurnView, Unplaced,
};
use super::{beside, call_node, plain};
use crate::RequestEnding;

/// What every row of a turn this launch ran reads: the turn, its record,
/// its clock, the step each of its parts opens and how the turn ended.
pub(super) struct LiveRecord<'a> {
    pub(super) turn: usize,
    pub(super) log: &'a TraceLog,
    pub(super) clock: Clock,
    pub(super) refs: Vec<(NodeId, StepRef)>,
    pub(super) outcome: TurnStatus,
}

impl LiveRecord<'_> {
    /// The calls of `request` (`None`: made before any request).
    pub(super) fn calls_of(&self, request: Option<u32>) -> Vec<TraceNode> {
        let (turn, log, clock) = (self.turn, self.log, self.clock);
        log.calls
            .iter()
            .filter(|call| call.request == request)
            .map(|call| call_node(turn, log, call, clock))
            .collect()
    }

    /// When a reply's row of calls was first under way: its first call
    /// started or was asked about.
    pub(super) fn opened(&self, request: Option<u32>) -> u64 {
        let (log, clock) = (self.log, self.clock);
        let calls = || log.calls.iter().filter(move |call| call.request == request);
        let asked = log
            .waits
            .iter()
            .filter(|wait| calls().any(|call| call.id == wait.call))
            .map(|wait| wait.began);
        calls()
            .map(|call| call.began)
            .chain(asked)
            .min()
            .map_or(0, |at| clock.at(at))
    }

    /// Lulu's own messages to the model after `request`, on the spine
    /// between it (or its calls) and the next.
    pub(super) fn nudges(&self, layout: &mut Layout, request: Option<u32>) {
        let (log, clock) = (self.log, self.clock);
        for nudge in log.nudges.iter().filter(|nudge| nudge.request == request) {
            layout.spine(TraceNode {
                began_ms: clock.at(nudge.at),
                request,
                ..plain(
                    nudge.id,
                    NodeKind::Nudge(nudge.facts.clone()),
                    nudge.facts.kind.title().to_string(),
                )
            });
        }
    }

    /// The rows of `request` (`last`: the turn's last request): what it was
    /// sent, the request, its parts, its calls and the nudges after it.
    pub(super) fn request_rows(
        &self,
        layout: &mut Layout,
        request: &RequestLog,
        last: Option<NodeId>,
    ) {
        let (log, clock) = (self.log, self.clock);
        let calls = self.calls_of(Some(request.n));
        let parts: Vec<_> = log
            .parts
            .iter()
            .filter(|part| part.request == Some(request.n))
            .filter(|part| part.shown || matches!(part.kind, PartKind::Draft { .. }))
            .collect();
        let text = first_line_of(&request.head);
        let answer = self.outcome == TurnStatus::Done
            && Some(request.id) == last
            && calls.is_empty()
            && request.drafted.is_none()
            && !text.is_empty();
        // What it was sent, where that changed, just before it: found by the
        // request's node, not its number, which a run resumed in the same
        // turn gives again from 1.
        if let Some(prompt) = log
            .prompts
            .iter()
            .find(|prompt| prompt.request == request.id)
        {
            layout.spine(TraceNode {
                id: prompt.id,
                kind: NodeKind::Prompt(prompt.facts.clone()),
                label: prompt.facts.title(),
                began_ms: clock.at(prompt.began),
                elapsed_ms: 0,
                status: NodeStatus::Done,
                request: Some(request.n),
                cell: NodeCell {
                    row: 0,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            });
        }
        layout.spine(self.request_node(request, &parts, text, answer));
        let row = layout.rows.len() - 1;
        self.part_nodes(layout, request, parts, row, answer);
        layout.fan(calls, request.fold, self.opened(Some(request.n)));
        self.nudges(layout, Some(request.n));
    }

    /// The node of `request`, whose shown `parts` are these, whose first
    /// line is `text`, and which is the turn's `answer` or not.
    fn request_node(
        &self,
        request: &RequestLog,
        parts: &[&record::PartLog],
        text: String,
        answer: bool,
    ) -> TraceNode {
        let clock = self.clock;
        let thought_ms = parts
            .iter()
            .filter(|part| part.kind == PartKind::Thinking)
            .map(|part| clock.took(part.began, part.ended))
            .sum();
        let status = match (request.ending, request.ended, self.outcome) {
            (Some(RequestEnding::Answered), _, _) => NodeStatus::Done,
            (Some(RequestEnding::Failed), _, _) => NodeStatus::Failed,
            (Some(RequestEnding::Stopped), _, _) => NodeStatus::Stopped,
            (None, None, _) => NodeStatus::Running,
            (None, Some(_), TurnStatus::Cancelled) => NodeStatus::Stopped,
            (None, Some(_), _) => NodeStatus::Failed,
        };
        let usage = &request.usage;
        // Unknown, not none, where the server did not report it.
        let cache_read_percent = (request.cache_reported && usage.input_tokens > 0).then(|| {
            let share = u64::from(usage.cache_read_tokens) * 100 / u64::from(usage.input_tokens);
            u8::try_from(share.min(100)).unwrap_or(100)
        });
        TraceNode {
            id: request.id,
            kind: NodeKind::Request(RequestFacts {
                n: request.n,
                ending: request.ending,
                model: request.model.clone(),
                usage: usage.clone(),
                usage_reported: request.counted(),
                cache_read_percent,
                first_token_ms: request.first_token_ms,
                thought_ms,
                text,
                answer,
                stop: request.stop.clone(),
                broke: request.broke.clone(),
            }),
            label: request.model.clone(),
            began_ms: clock.at(request.began),
            elapsed_ms: clock.took(request.began, request.ended),
            status,
            request: Some(request.n),
            // The spine places it.
            cell: NodeCell {
                row: 0,
                lane: Lane::Spine,
            },
            inside: None,
            step: None,
        }
    }

    /// The nodes of `request`'s `parts`, beside it on `row`, a rejected
    /// draft on the spine; a text is the turn's `answer` or not.
    fn part_nodes(
        &self,
        layout: &mut Layout,
        request: &RequestLog,
        parts: Vec<&record::PartLog>,
        row: usize,
        answer: bool,
    ) {
        let (refs, clock) = (&self.refs, self.clock);
        let mut beside = 0;
        for part in parts {
            let (kind, label) = match &part.kind {
                PartKind::Thinking => (NodeKind::Thinking, first_line_of(&part.head)),
                PartKind::Text => (NodeKind::Text { answer }, first_line_of(&part.head)),
                PartKind::Draft { capability, reason } => (
                    NodeKind::Draft {
                        capability: capability.clone(),
                    },
                    first_line_of(reason),
                ),
            };
            let node = TraceNode {
                id: part.id,
                kind,
                label,
                began_ms: clock.at(part.began),
                elapsed_ms: clock.took(part.began, part.ended),
                status: if part.ended.is_some() {
                    NodeStatus::Done
                } else {
                    NodeStatus::Running
                },
                request: part.request,
                cell: NodeCell {
                    row,
                    lane: Lane::Beside { at: beside },
                },
                inside: Some(request.id),
                step: refs
                    .iter()
                    .find(|(id, _)| *id == part.id)
                    .map(|(_, step)| step.clone()),
            };
            // A rejected draft is a card of its own, on the spine under its
            // request in the order it streamed them ([`is_own_card`]); the
            // text is the request's title, a thought its mark.
            if is_own_card(part) {
                layout.spine(TraceNode {
                    inside: None,
                    ..node
                });
            } else {
                beside += 1;
                layout.nodes.push(node);
            }
        }
    }

    /// Each wait, on the edge into the call it held; one whose call is not
    /// drawn is counted in `unplaced`.
    pub(super) fn waits(
        &self,
        layout: &Layout,
        unplaced: &mut BTreeMap<Unplaced, u32>,
    ) -> Vec<TraceNode> {
        let (log, clock) = (self.log, self.clock);
        let mut waits = Vec::new();
        for wait in &log.waits {
            let Some(held) = layout.node(wait.call) else {
                *unplaced.entry(Unplaced::Wait).or_default() += 1;
                continue;
            };
            let status = match (wait.ended, wait.allowed) {
                (None, _) => NodeStatus::Waiting,
                (Some(_), Some(true)) => NodeStatus::Done,
                (Some(_), Some(false)) => NodeStatus::Denied,
                (Some(_), None) => NodeStatus::Stopped,
            };
            waits.push(TraceNode {
                id: wait.id,
                kind: NodeKind::Waiting {
                    held: held.id,
                    asked: Asked {
                        for_session: wait.for_session,
                        rule: wait.rule.clone(),
                        findings: wait.findings.clone(),
                    },
                },
                label: held.label.clone(),
                began_ms: clock.at(wait.began),
                elapsed_ms: clock.took(wait.began, wait.ended),
                status,
                request: held.request,
                cell: NodeCell {
                    row: held.cell.row,
                    lane: Lane::OnEdge,
                },
                inside: held.inside,
                step: held.step.clone(),
            });
        }
        waits
    }

    /// What happened during a row, aside it: a hook, a compaction or a
    /// cut, a shed on its request's row, a change to the session, your own
    /// run.
    pub(super) fn asides(&self, layout: &Layout, view: &TurnView<'_>) -> Vec<TraceNode> {
        let mut per_row: Vec<usize> = vec![0; layout.rows.len().max(1)];
        let mut asides = Vec::new();
        for (_, on, node) in beside(self.turn, self.log, view, self.clock, Placed::During) {
            let row = on
                .and_then(|on| layout.node(on))
                .map_or_else(|| layout.row_at(node.began_ms), |on| on.cell.row);
            let at = per_row[row];
            per_row[row] += 1;
            asides.push(TraceNode {
                cell: NodeCell {
                    row,
                    lane: Lane::Aside { at },
                },
                ..node
            });
        }
        asides
    }
}
