//! A turn's nodes and edges read from its record: a turn this launch ran, or a saved one.

use std::time::Instant;

use super::layout::{Clock, Layout};
use super::record::{self, AsideKind, CallLog, PartKind, Placed, TraceLog};
use super::{
    detail, first_line_of, is_own_card, steps, Asked, Block, CallRef, Cell, Lane, NodeId, NodeKind,
    NodeStatus, Outcome, RequestFacts, StepRef, ToolFacts, TraceNode, TraceTurn, TurnView,
    Unplaced,
};
use crate::{present, RequestEnding};

/// The fold noun every call shares, when they are all reads (or all
/// searches).
pub(super) fn common_noun(calls: &[TraceNode]) -> Option<(&'static str, &'static str)> {
    let verb = |node: &TraceNode| match &node.kind {
        NodeKind::Tool(facts) => match facts.family {
            present::Step::Call(Some(identity)) => {
                steps::Verb::of(identity.as_str()).and_then(steps::Verb::fold_noun)
            }
            _ => None,
        },
        _ => None,
    };
    let first = verb(calls.first()?)?;
    calls
        .iter()
        .all(|call| verb(call) == Some(first))
        .then_some(first)
}

/// A fold stands as the most pressing of its calls.
pub(super) fn fold_status(calls: &[TraceNode]) -> NodeStatus {
    [
        NodeStatus::Waiting,
        NodeStatus::Running,
        NodeStatus::Failed,
        NodeStatus::Denied,
        NodeStatus::Held,
        NodeStatus::Stopped,
    ]
    .into_iter()
    .find(|status| calls.iter().any(|call| call.status == *status))
    .unwrap_or(NodeStatus::Done)
}

fn plain(id: NodeId, kind: NodeKind, label: String) -> TraceNode {
    TraceNode {
        id,
        kind,
        label,
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: Cell {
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
        cell: Cell {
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
                cell: Cell {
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
    unplaced: &std::collections::BTreeMap<Unplaced, u32>,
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
            cell: Cell {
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
        cell: Cell {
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
    let refs = step_refs(turn, log, view);
    before(&mut layout, turn, log, view, clock);
    if let Some(message) = message {
        layout.spine(plain(log.you, NodeKind::You, first_line_of(message)));
    }
    let calls_of = |request: Option<u32>| -> Vec<TraceNode> {
        log.calls
            .iter()
            .filter(|call| call.request == request)
            .map(|call| call_node(turn, log, call, clock))
            .collect()
    };
    // When a reply's row of calls was first under way: its first call
    // started or was asked about.
    let opened = |request: Option<u32>| -> u64 {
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
    };
    // Lulu's own messages to the model after `request`, on the spine
    // between it (or its calls) and the next.
    let nudges = |layout: &mut Layout, request: Option<u32>| {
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
    };
    // Calls made before any request (a run resumed on them).
    layout.fan(calls_of(None), log.loose_fold, opened(None));
    nudges(&mut layout, None);
    let last = log.requests.last().map(|request| request.id);
    for request in &log.requests {
        let calls = calls_of(Some(request.n));
        let parts: Vec<_> = log
            .parts
            .iter()
            .filter(|part| part.request == Some(request.n))
            .filter(|part| part.shown || matches!(part.kind, PartKind::Draft { .. }))
            .collect();
        let thought_ms = parts
            .iter()
            .filter(|part| part.kind == PartKind::Thinking)
            .map(|part| clock.took(part.began, part.ended))
            .sum();
        let text = first_line_of(&request.head);
        let answer = built.outcome == Outcome::Done
            && Some(request.id) == last
            && calls.is_empty()
            && request.drafted.is_none()
            && !text.is_empty();
        let status = match (request.ending, request.ended, built.outcome) {
            (Some(RequestEnding::Answered), _, _) => NodeStatus::Done,
            (Some(RequestEnding::Failed), _, _) => NodeStatus::Failed,
            (Some(RequestEnding::Stopped), _, _) => NodeStatus::Stopped,
            (None, None, _) => NodeStatus::Running,
            (None, Some(_), Outcome::Cancelled) => NodeStatus::Stopped,
            (None, Some(_), _) => NodeStatus::Failed,
        };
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
                cell: Cell {
                    row: 0,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            });
        }
        let usage = &request.usage;
        // Unknown, not none, where the server did not report it.
        let cache_read_percent = (request.cache_reported && usage.input_tokens > 0).then(|| {
            let share = u64::from(usage.cache_read_tokens) * 100 / u64::from(usage.input_tokens);
            u8::try_from(share.min(100)).unwrap_or(100)
        });
        layout.spine(TraceNode {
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
            cell: Cell {
                row: 0,
                lane: Lane::Spine,
            },
            inside: None,
            step: None,
        });
        let row = layout.rows.len() - 1;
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
                cell: Cell {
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
        layout.fan(calls, request.fold, opened(Some(request.n)));
        nudges(&mut layout, Some(request.n));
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
    // Each wait sits on the edge into the call it held.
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
            cell: Cell {
                row: held.cell.row,
                lane: Lane::OnEdge,
            },
            inside: held.inside,
            step: held.step.clone(),
        });
    }
    layout.nodes.extend(waits);
    // What happened during a row, aside it: a hook, a compaction or a cut, a
    // shed on its request's row, a change to the session, your own run.
    let mut per_row: Vec<usize> = vec![0; layout.rows.len().max(1)];
    let mut asides = Vec::new();
    for (_, on, node) in beside(turn, log, view, clock, Placed::During) {
        let row = on
            .and_then(|on| layout.node(on))
            .map_or_else(|| layout.row_at(node.began_ms), |on| on.cell.row);
        let at = per_row[row];
        per_row[row] += 1;
        asides.push(TraceNode {
            cell: Cell {
                row,
                lane: Lane::Aside { at },
            },
            ..node
        });
    }
    layout.nodes.extend(asides);
    if built.outcome != Outcome::Running {
        let label = view.problem.map_or_else(
            || {
                present::footer(
                    built.elapsed_ms,
                    u64::from(built.tokens_in),
                    u64::from(built.tokens_out),
                )
            },
            super::super::turns::problem_title,
        );
        layout.spine(TraceNode {
            began_ms: built.elapsed_ms,
            status: match built.outcome {
                Outcome::Done => NodeStatus::Done,
                Outcome::Cancelled => NodeStatus::Stopped,
                _ => NodeStatus::Failed,
            },
            ..plain(log.end, NodeKind::End(built.outcome), label)
        });
    }
    after(&mut layout, turn, log, view, clock, &unplaced);
    built.nodes = layout.nodes;
    built.edges = layout.edges;
}
