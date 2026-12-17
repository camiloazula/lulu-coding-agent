//! A turn's nodes and edges read from its record: a turn this launch ran, or a saved one.

use std::collections::BTreeMap;
use std::time::Instant;

use super::layout::{Clock, Layout};
use super::record::{self, AsideKind, CallLog, PartKind, Placed, TraceLog};
use super::{
    first_line_of, steps, Block, CallRef, Lane, NodeCell, NodeId, NodeKind, NodeStatus, StepRef,
    ToolFacts, TraceNode, TraceTurn, TurnStatus, TurnView, Unplaced,
};
use crate::present;
use crate::turn::detail;

mod live_record;

use live_record::LiveRecord;

fn plain(id: NodeId, kind: NodeKind, label: String) -> TraceNode {
    TraceNode {
        id,
        kind,
        label,
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: NodeCell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: None,
    }
}

/// Every step of turn `turn`, whose blocks are `blocks` ([`TurnView::blocks`]),
/// in order, each by the name the trace knows it by, with the block it is
/// at: a call by its [`CallRef`] (the `k`th call of the turn with its id is
/// `nth` `k`), a thought or a rejected draft by its block. A folded run of
/// reads is each of its reads, at the fold's block. The one naming every
/// frontend's detail view, walk and rows share.
#[must_use]
pub fn steps_of<'a>(
    turn: usize,
    blocks: impl IntoIterator<Item = &'a Block>,
) -> Vec<(usize, StepRef, &'a Block)> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (at, block) in blocks.into_iter().enumerate() {
        for step in detail::steps(std::iter::once(block)) {
            let named = match step.call_id() {
                Some(id) => {
                    let count = seen.entry(id).or_default();
                    let nth = *count;
                    *count += 1;
                    StepRef::Call(CallRef {
                        turn,
                        id: id.to_string(),
                        nth,
                    })
                }
                None => StepRef::Block { turn, at },
            };
            out.push((at, named, step));
        }
    }
    out
}

/// The node of your own `!cmd` run `local`, of turn `turn`: its step is its
/// block once the block is in the turn (`view`).
fn local_node(
    turn: usize,
    local: &record::LocalLog,
    view: &TurnView<'_>,
    clock: Clock,
) -> TraceNode {
    let call = CallRef::new(turn, local.call_id.clone());
    let printed = detail::steps(view.blocks.iter().copied())
        .iter()
        .any(|step| step.call_id() == Some(local.call_id.as_str()));
    let ended_ms = clock.at(local.at);
    TraceNode {
        id: local.id,
        kind: NodeKind::Tool(ToolFacts {
            call: call.clone(),
            family: steps::present_step(&local.name),
            label: local.label.clone(),
            size: local.size.clone(),
            waited_ms: 0,
            rewrite: None,
            held: None,
            yours: true,
        }),
        label: local.label.text(),
        began_ms: ended_ms.saturating_sub(local.elapsed_ms),
        elapsed_ms: local.elapsed_ms,
        status: local.status,
        request: None,
        cell: NodeCell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: printed.then_some(StepRef::Call(call)),
    }
}

/// What the trace draws beside the chain, placed `placed`, as nodes in the
/// order they happened: changes to the session, compactions and cuts, your
/// own runs. Hooks and the rest of the asides of the turn are not these.
fn beside(
    turn: usize,
    log: &TraceLog,
    view: &TurnView<'_>,
    clock: Clock,
    placed: Placed,
) -> Vec<(Instant, Option<NodeId>, TraceNode)> {
    let mut out = Vec::new();
    for change in log.changes.iter().filter(|change| change.placed == placed) {
        let began_ms = clock.at(change.at);
        out.push((
            change.at,
            None,
            TraceNode {
                began_ms,
                ..plain(
                    change.id,
                    NodeKind::Setting(change.change.clone()),
                    change.change.title(),
                )
            },
        ));
    }
    for aside in log.asides.iter().filter(|aside| aside.placed == placed) {
        out.push((
            aside.began,
            aside.on,
            TraceNode {
                id: aside.id,
                kind: match aside.kind {
                    AsideKind::Hook => NodeKind::Hook,
                    AsideKind::Context => NodeKind::Context(aside.context.clone()),
                },
                label: aside.label.clone(),
                began_ms: clock.at(aside.began),
                elapsed_ms: clock.took(aside.began, aside.ended),
                status: if aside.ended.is_some() {
                    NodeStatus::Done
                } else {
                    NodeStatus::Running
                },
                request: aside.request,
                cell: NodeCell {
                    row: 0,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            },
        ));
    }
    for local in log.local.iter().filter(|local| local.placed == placed) {
        out.push((local.at, None, local_node(turn, local, view, clock)));
    }
    out.sort_by_key(|(at, ..)| *at);
    out
}

/// What happened before the conversation's first turn, above its message.
fn before(layout: &mut Layout, turn: usize, log: &TraceLog, view: &TurnView<'_>, clock: Clock) {
    for (.., node) in beside(turn, log, view, clock, Placed::Before) {
        layout.loose(TraceNode {
            began_ms: 0,
            ..node
        });
    }
}

/// What happened after the turn ended, before the next began, after its
/// end; then, aside its last row, what could not be placed (`unplaced`).
fn after(
    layout: &mut Layout,
    turn: usize,
    log: &TraceLog,
    view: &TurnView<'_>,
    clock: Clock,
    unplaced: &BTreeMap<Unplaced, u32>,
) {
    for (.., node) in beside(turn, log, view, clock, Placed::After) {
        layout.loose(node);
    }
    let events: u32 = unplaced.values().sum();
    if events > 0 {
        let row = layout.rows.len().saturating_sub(1);
        let at = layout
            .nodes
            .iter()
            .filter(|node| node.cell.row == row && matches!(node.cell.lane, Lane::Aside { .. }))
            .count();
        layout.nodes.push(TraceNode {
            cell: NodeCell {
                row,
                lane: Lane::Aside { at },
            },
            began_ms: layout.rows.last().copied().unwrap_or(0),
            ..plain(
                log.gap,
                NodeKind::Unplaced(unplaced.iter().map(|(what, n)| (*what, *n)).collect()),
                present::unplaced(events),
            )
        });
    }
}

/// A saved turn: your message and the answer, nothing between; what
/// happened before or after it, as for any turn.
pub(super) fn saved(
    built: &mut TraceTurn,
    turn: usize,
    log: &TraceLog,
    message: Option<&str>,
    view: &TurnView<'_>,
    clock: Clock,
) {
    let mut layout = Layout::new();
    before(&mut layout, turn, log, view, clock);
    if let Some(message) = message {
        layout.spine(plain(log.you, NodeKind::You, first_line_of(message)));
    }
    let answer = view.answer();
    if !answer.trim().is_empty() {
        layout.spine(plain(
            log.end,
            NodeKind::Text { answer: true },
            first_line_of(&answer),
        ));
    }
    after(&mut layout, turn, log, view, clock, &log.unplaced);
    built.nodes = layout.nodes;
    built.edges = layout.edges;
}

/// The node of `call`, of turn `turn`, with the waits on it taken out of its
/// time.
fn call_node(turn: usize, log: &TraceLog, call: &CallLog, clock: Clock) -> TraceNode {
    let waits = || log.waits.iter().filter(|wait| wait.call == call.id);
    let waiting = waits().any(|wait| wait.ended.is_none());
    let waited_ms = waits().map(|wait| clock.took(wait.began, wait.ended)).sum();
    // It runs once it has started and nobody is asked any more.
    let runs_from = waits()
        .filter_map(|wait| wait.ended)
        .fold(call.began, Instant::max);
    let (began_ms, elapsed_ms) = if waiting {
        (clock.at(call.began), 0)
    } else {
        (clock.at(runs_from), clock.took(runs_from, call.ended))
    };
    let status = if waiting {
        NodeStatus::Waiting
    } else if call.held.is_some() {
        NodeStatus::Held
    } else {
        call.status.unwrap_or(NodeStatus::Running)
    };
    let named = CallRef {
        turn,
        id: call.call_id.clone(),
        nth: call.nth,
    };
    TraceNode {
        id: call.id,
        kind: NodeKind::Tool(ToolFacts {
            call: named.clone(),
            family: steps::present_step(&call.name),
            label: call.label.clone(),
            size: call.size.clone(),
            waited_ms,
            rewrite: call.rewrite.clone(),
            held: call.held,
            yours: false,
        }),
        label: call.label.text(),
        began_ms,
        elapsed_ms,
        status,
        request: call.request,
        cell: NodeCell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: Some(StepRef::Call(named)),
    }
}

/// Which thoughts and drafts open which block of the turn: the `k`th of a
/// kind recorded is the `k`th of that kind the turn holds, when both count
/// the same (blocks dropped past a cap, or taken back, and none is said). A
/// part that carries on the one before it (a thought continued in the next
/// request) opens the same block.
fn step_refs(turn: usize, log: &TraceLog, view: &TurnView<'_>) -> Vec<(NodeId, StepRef)> {
    // The parts of a kind, grouped by the block each group is.
    let groups = |thinking: bool| -> Vec<Vec<&record::PartLog>> {
        let mut groups: Vec<Vec<&record::PartLog>> = Vec::new();
        for part in &log.parts {
            let of_kind = match part.kind {
                PartKind::Thinking => thinking,
                PartKind::Draft { .. } => !thinking,
                PartKind::Text => false,
            };
            if !of_kind {
                continue;
            }
            match groups.last_mut() {
                Some(group) if part.continues => group.push(part),
                _ => groups.push(vec![part]),
            }
        }
        groups.retain(|group| group.iter().any(|part| part.shown));
        groups
    };
    let blocks = |thinking: bool| -> Vec<usize> {
        view.blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| match block {
                Block::Thinking { .. } => thinking && detail::is_step(block),
                Block::RejectedDraft { .. } => !thinking,
                _ => false,
            })
            .map(|(at, _)| at)
            .collect()
    };
    let mut refs = Vec::new();
    for thinking in [true, false] {
        let (groups, blocks) = (groups(thinking), blocks(thinking));
        if groups.len() == blocks.len() {
            for (group, at) in groups.into_iter().zip(blocks) {
                refs.extend(
                    group
                        .into_iter()
                        .map(|part| (part.id, StepRef::Block { turn, at })),
                );
            }
        }
    }
    refs
}

/// A turn this launch ran, from its record.
pub(super) fn live(
    built: &mut TraceTurn,
    turn: usize,
    log: &TraceLog,
    message: Option<&str>,
    view: &TurnView<'_>,
    clock: Clock,
) {
    let mut layout = Layout::new();
    let mut unplaced = log.unplaced.clone();
    let read = LiveRecord {
        turn,
        log,
        clock,
        refs: step_refs(turn, log, view),
        outcome: built.outcome,
    };
    before(&mut layout, turn, log, view, clock);
    if let Some(message) = message {
        layout.spine(plain(log.you, NodeKind::You, first_line_of(message)));
    }
    // Calls made before any request (a run resumed on them).
    layout.fan(read.calls_of(None), log.loose_fold, read.opened(None));
    read.nudges(&mut layout, None);
    let last = log.requests.last().map(|request| request.id);
    for request in &log.requests {
        read.request_rows(&mut layout, request, last);
    }
    // What streamed before any request has no request to ride in. A turn
    // with no request at all came from a source that says no request's
    // boundaries (every run of lulu's says them): it is drawn as it is.
    let parts_before = log
        .parts
        .iter()
        .filter(|part| part.request.is_none() && !log.requests.is_empty());
    for part in parts_before {
        if part.shown || matches!(part.kind, PartKind::Draft { .. }) {
            *unplaced.entry(Unplaced::Part).or_default() += 1;
        }
    }
    let waits = read.waits(&layout, &mut unplaced);
    layout.nodes.extend(waits);
    let asides = read.asides(&layout, view);
    layout.nodes.extend(asides);
    if built.outcome != TurnStatus::Running {
        layout.spine(end_node(built, log, view));
    }
    after(&mut layout, turn, log, view, clock, &unplaced);
    built.nodes = layout.nodes;
    built.edges = layout.edges;
}

/// The node `built`'s end is, for a turn that ended.
fn end_node(built: &TraceTurn, log: &TraceLog, view: &TurnView<'_>) -> TraceNode {
    let label = view.problem.map_or_else(
        || {
            present::footer(
                built.elapsed_ms,
                u64::from(built.tokens_in),
                u64::from(built.tokens_out),
            )
        },
        super::super::turn_view::problem_title,
    );
    TraceNode {
        began_ms: built.elapsed_ms,
        status: match built.outcome {
            TurnStatus::Done => NodeStatus::Done,
            TurnStatus::Cancelled => NodeStatus::Stopped,
            _ => NodeStatus::Failed,
        },
        ..plain(log.end, NodeKind::End(built.outcome), label)
    }
}
