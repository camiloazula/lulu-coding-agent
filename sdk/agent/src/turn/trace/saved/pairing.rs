//! Which blocks of a turn the record keeps more of: the blocks a request
//! wrote, paired by kind with the parts of the trace's log, and which thoughts
//! are kept whole.

use std::collections::HashSet;

use model::StopReason;

use crate::turn::trace::record::{PartKind, PartLog, TraceLog};
use crate::turn::trace::record_body::{whole_cost, WHOLE_THOUGHTS_BUDGET, WHOLE_THOUGHT_BYTES};
use crate::turn::trace::record_parts::RequestLog;
use crate::turn::Block;
use crate::RequestEnding;

/// A request whose stream broke during a call: what it wrote keeps its last
/// lines too.
pub(super) fn broke(request: &RequestLog) -> bool {
    request.broke.is_some()
}

/// A request that ended badly: anything but an answer (the run stopped its
/// stream, it failed or broke, or it never ended because the turn was
/// cancelled) or an answer the engine's length limit cut. A thought it wrote
/// is kept whole, to say why.
fn ended_badly(request: &RequestLog) -> bool {
    request.ending != Some(RequestEnding::Answered)
        || request.stop == Some(StopReason::MaxTokens)
        || broke(request)
}

/// The parts of one kind (0 a text, 1 a thought, 2 a rejected draft) of
/// `log`, grouped into the blocks they made (a part that continues another
/// joins its group), each with the place in `blocks` of the block it made, as
/// [`Transcript::request_text`] pairs them. `None` where the parts and the
/// blocks do not count the same.
fn pairing<'log>(
    blocks: &[&Block],
    log: &'log TraceLog,
    kind: usize,
) -> Option<Vec<(Vec<&'log PartLog>, usize)>> {
    let of_kind = |part: &PartLog| {
        matches!(
            (kind, &part.kind),
            (0, PartKind::Text) | (1, PartKind::Thinking) | (2, PartKind::Draft { .. })
        )
    };
    let mut groups: Vec<Vec<&PartLog>> = Vec::new();
    for part in log.parts.iter().filter(|part| of_kind(part)) {
        match groups.last_mut() {
            Some(group) if part.continues => group.push(part),
            _ => groups.push(vec![part]),
        }
    }
    groups.retain(|group| group.iter().any(|part| part.shown));
    let places = places_of_kind(blocks, kind);
    (groups.len() == places.len()).then(|| groups.into_iter().zip(places).collect())
}

/// The places in `blocks` of the blocks of one kind (as [`pairing`] counts
/// them) that have words.
fn places_of_kind(blocks: &[&Block], kind: usize) -> Vec<usize> {
    blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| match (kind, block) {
            (0, Block::Text { text })
            | (1, Block::Thinking { text, .. })
            | (2, Block::RejectedDraft { text, .. }) => !text.trim().is_empty(),
            _ => false,
        })
        .map(|(at, _)| at)
        .collect()
}

/// The blocks (by place in `blocks`) that a request `wanted` wrote: a text,
/// a thought or a rejected draft the log's parts of that request pair with,
/// kind by kind ([`pairing`]). Where the parts and the blocks do not count
/// the same, none: a record keeps less, never the wrong block's tail.
pub(super) fn blocks_of_requests(
    blocks: &[&Block],
    log: &TraceLog,
    wanted: impl Fn(&RequestLog) -> bool,
) -> HashSet<usize> {
    let numbers: HashSet<u32> = log
        .requests
        .iter()
        .filter(|request| wanted(request))
        .map(|request| request.n)
        .collect();
    let mut found = HashSet::new();
    if numbers.is_empty() {
        return found;
    }
    for kind in 0..3 {
        for (group, at) in pairing(blocks, log, kind).into_iter().flatten() {
            if group
                .iter()
                .any(|part| part.request.is_some_and(|n| numbers.contains(&n)))
            {
                found.insert(at);
            }
        }
    }
    found
}

/// The thoughts the record keeps whole whatever they
/// cost: those a request that ended badly wrote. Where the parts and the
/// blocks do not tell which request wrote which, and some request ended
/// badly, every thought of the turn: a thought lost is worse than bytes kept
/// (each is still cut at [`PIECE_BYTES`]).
fn thoughts_of_bad_requests(blocks: &[&Block], log: &TraceLog) -> HashSet<usize> {
    if !log.requests.iter().any(ended_badly) {
        return HashSet::new();
    }
    if pairing(blocks, log, 1).is_none() {
        return places_of_kind(blocks, 1).into_iter().collect();
    }
    blocks_of_requests(blocks, log, ended_badly)
}

/// The thoughts (by place in `blocks`) kept whole only because they are
/// [`WHOLE_THOUGHT_BYTES`] long: the newest first, while they fit
/// [`WHOLE_THOUGHTS_BUDGET`] (a loop that ran long is usually late in the
/// turn). `mandatory` are not counted.
fn long_thoughts(blocks: &[&Block], mandatory: &HashSet<usize>) -> HashSet<usize> {
    let mut budget = WHOLE_THOUGHTS_BUDGET;
    let mut kept = HashSet::new();
    for (at, block) in blocks.iter().enumerate().rev() {
        let Block::Thinking { text, .. } = block else {
            continue;
        };
        let cost = whole_cost(text);
        if text.len() >= WHOLE_THOUGHT_BYTES && !mandatory.contains(&at) && cost <= budget {
            budget -= cost;
            kept.insert(at);
        }
    }
    kept
}

/// The thoughts (by place in `blocks`) the record keeps whole: those of
/// requests that ended badly, and the long ones the turn's budget holds.
pub(super) fn thoughts_to_keep_whole(blocks: &[&Block], log: &TraceLog) -> HashSet<usize> {
    let mut whole = thoughts_of_bad_requests(blocks, log);
    whole.extend(long_thoughts(blocks, &whole));
    whole
}

#[cfg(test)]
mod tests;
