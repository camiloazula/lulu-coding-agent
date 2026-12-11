//! A turn's trace kept on disk (`docs/design/sessions.md`, "What a turn did
//! is kept beside the transcript"): what [`Transcript::trace`] needs to draw
//! a turn again as it ran, written as one line of the session's trace record
//! when the turn ends ([`Transcript::record_turn`]), and read back into the
//! reducer when the session is opened ([`Transcript::replay_recorded`]).
//!
//! The record is the reducer's own state at the turn's end, not the events
//! that led to it: the blocks (bounded) and the trace's log, times in
//! milliseconds from the turn's start. Read back, it is the state a live
//! turn ends in, so every reader (the turns, the trace, the walk, a step's
//! page) is the live one. What the record does not keep by design is
//! marked, and a page says `not kept` there ([`NotKept`]):
//!
//! - your message and the answer of a turn that answered are the
//!   transcript's, never written twice;
//! - text, a thought and a rejected draft keep their first lines; those a
//!   request whose stream broke during a call wrote keep their last too
//!   ([`Tail`]), since the end of what it wrote is what says whether it was
//!   whole;
//! - a call's arguments are kept up to [`ARGS_BYTES`], its result as its
//!   envelope with each text cut to its first lines (its size, status and
//!   exit code read the same) and an edit's file before and after dropped
//!   (its line counts are kept), with the path of its spill when it has one;
//! - what a request was sent is kept by version, each text once a record
//!   ([`TraceEntry::Version`]), a piece past [`PIECE_BYTES`] not kept.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use capabilities_core::{TraceEntry, TraceFile, TraceLine};
use model::ToolLabel;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::{AsideLog, ChangeLog, PartKind, PartLog, Placed, TraceLog};
use super::sent::Kept;
use super::{steps_of, CallRef, NodeId, StepRef, Unplaced};
use crate::sent::Version;
use crate::turn::{Block, Failure, Progress, Tally, ToolStatus, Transcript, UserMessage};
use crate::{present, TurnIncomplete};

/// The version of a turn's body this build writes and reads: a body of
/// another is a turn with no record.
pub const RECORD_SCHEMA: u32 = 1;

/// How much of a text the record keeps at each end: its first lines and its
/// last, up to these.
const HEAD_LINES: usize = 20;
const HEAD_BYTES: usize = 2048;
/// The most bytes of a call's arguments the record keeps; past it, none.
pub const ARGS_BYTES: usize = 2048;
/// The most items of a list in a result the record keeps.
const ITEMS: usize = 20;
/// The most bytes of one piece a request was sent (a system prompt, a tool,
/// a block) the record keeps; past it, the piece is not kept.
pub const PIECE_BYTES: usize = 64 * 1024;

/// What the record of a turn read back did not keep of a step, for its page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotKept {
    /// The rest of a text, a thought or a draft past its first lines.
    pub text: bool,
    /// A call's arguments.
    pub args: bool,
    /// The rest of a call's output (an edit's diff included).
    pub output: bool,
    /// Where the call's whole output was saved, when it was.
    pub spill: Option<String>,
}

/// Where a turn read back is, and how its node ids moved: id `old` is
/// `new_base + (old - old_base)` now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::turn) struct Restored {
    turn: usize,
    old_base: u64,
    new_base: u64,
}

/// A turn a record refers to: its run, and the lowest node id it gave out
/// when it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RunRef {
    run: String,
    base: u64,
}

/// The last lines of a text the record kept the first lines of, when the
/// two do not meet: `skipped` bytes lie between them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Tail {
    text: String,
    skipped: usize,
}

/// One call as the record keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CallRec {
    call_id: String,
    name: String,
    label: ToolLabel,
    /// `None`: not kept (past [`ARGS_BYTES`]).
    args: Option<Value>,
    /// A call the run held back is written as a failure, the way a record
    /// without `held` reads it, with the kind beside it.
    status: ToolStatus,
    /// Which guard of lulu's refused to run the call, when one did.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::held::lenient"
    )]
    held: Option<crate::Held>,
    result: Option<String>,
    /// Some of the result was not kept.
    cut: bool,
    spill: Option<String>,
    /// What a call that settled without its output printed, first lines.
    partial: Option<String>,
    elapsed_ms: Option<u64>,
}

impl CallRec {
    /// The call ended in a failure, or never ran: what a turn that outgrew its
    /// line keeps the output of to the end.
    fn failed(&self) -> bool {
        matches!(self.status, ToolStatus::Error)
            || self
                .result
                .as_deref()
                .is_some_and(capabilities_core::is_error_result)
    }

    /// Keep only the row of the output, as the page of a step reads it.
    fn bare(&mut self) {
        if let Some(result) = &mut self.result {
            *result = bare_result(result);
            self.cut = true;
        }
    }
}

/// One block as the record keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "block", rename_all = "snake_case")]
enum BlockRec {
    You {
        verb_len: Option<usize>,
    },
    /// The turn's answer: the transcript's.
    Answer,
    Text {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<Tail>,
    },
    Thinking {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<Tail>,
        elapsed_ms: Option<u64>,
    },
    Draft {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<Tail>,
        capability: String,
        reason: String,
        continues: bool,
    },
    Call(Box<CallRec>),
    Steps {
        steps: Vec<CallRec>,
    },
    Stats {
        in_tok: u32,
        out_tok: u32,
        elapsed_ms: u64,
    },
    Cancelled {
        elapsed_ms: u64,
    },
    Incomplete {
        ending: TurnIncomplete,
    },
    Failed {
        failure: Failure,
        message: String,
    },
    AgentGone,
    System {
        text: String,
    },
    Error {
        text: String,
    },
}

/// What the lines added by a settled edit, by its call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LineCount {
    call: String,
    nth: usize,
    lines: Option<(usize, usize)>,
}

/// A turn's body in the record.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TurnBody {
    schema: u32,
    /// When it began, in milliseconds since the Unix epoch.
    wall_ms: u64,
    elapsed_ms: u64,
    /// It opened with your message (a `/retry` does not).
    message: bool,
    /// The turns it refers to, itself first.
    runs: Vec<RunRef>,
    blocks: Vec<BlockRec>,
    /// How many of `blocks` are the turn's own, when some follow its end
    /// (your `!cmd`, printed once it was over): read back, those stay out of
    /// its work even when it has no footer to say where it ended. Absent
    /// when every block is its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<usize>,
    log: TraceLog<u64>,
    counts: Vec<LineCount>,
    /// What the turn spent, written for a turn whose blocks have no footer
    /// of their own (it failed, was cancelled or ended incomplete): the sum
    /// of its requests' tokens, which the footer would have said. Read back
    /// it is not drawn: only whoever reads the record sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stats: Option<StatsRec>,
}

/// The tokens and time of a turn that ended without a footer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StatsRec {
    in_tok: u32,
    out_tok: u32,
    /// Requests that ended without the server reporting their tokens, which
    /// `in_tok` and `out_tok` leave out.
    unreported: usize,
    elapsed_ms: u64,
}

/// What happened after a turn ended, before the next began.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AfterBody {
    schema: u32,
    /// Its node ids are another launch's (what happened before a resumed
    /// session's first turn): read back, they take new ones.
    #[serde(default)]
    foreign: bool,
    changes: Vec<ChangeLog<u64>>,
    asides: Vec<AsideLog<u64>>,
    unplaced: BTreeMap<Unplaced, u32>,
}

/// A session's trace record read back, for [`Transcript::replay_recorded`].
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    turns: HashMap<String, (Vec<String>, Value)>,
    after: HashMap<String, Vec<Value>>,
    versions: HashMap<String, Value>,
    /// The runs in the order their turns were written.
    order: Vec<String>,
    /// Lines the record could not read.
    pub skipped: usize,
}

impl Recorded {
    /// The record `file` holds: a turn written twice is the later line.
    #[must_use]
    pub fn read(file: &TraceFile) -> Self {
        let mut read = Self {
            skipped: file.skipped,
            ..Self::default()
        };
        for line in &file.lines {
            match &line.entry {
                TraceEntry::Version { key, body } => {
                    read.versions.insert(key.clone(), body.clone());
                }
                TraceEntry::Turn { run, refs, body } => {
                    if read
                        .turns
                        .insert(run.clone(), (refs.clone(), body.clone()))
                        .is_none()
                    {
                        read.order.push(run.clone());
                    }
                }
                TraceEntry::After { run, body } => {
                    read.after
                        .entry(run.clone())
                        .or_default()
                        .push(body.clone());
                }
            }
        }
        read
    }

    /// The record the session layer would have written of `transcript`'s
    /// ended turns, the `k`th under `runs[k]`, read back as a frontend reads
    /// it: for a scripted session (a test, a board) that shows saved turns
    /// with their steps. A turn past `runs` is not recorded.
    #[must_use]
    pub fn of(transcript: &Transcript, runs: &[&str]) -> Self {
        let mut writer = RecordWriter::new(None);
        let mut lines = Vec::new();
        for (turn, run) in runs.iter().enumerate().take(transcript.turn_count()) {
            lines.extend(writer.turn_lines(transcript, turn, run));
        }
        lines.extend(writer.after_lines(transcript));
        // As written to disk and read again.
        let lines = lines
            .iter()
            .filter_map(|line| serde_json::to_string(line).ok())
            .filter_map(|line| serde_json::from_str(&line).ok())
            .collect();
        Self::read(&TraceFile { lines, skipped: 0 })
    }

    /// The calls the record says lulu held back (`Held`), by call id: for a
    /// frontend that replays a session from the model's own history, which
    /// cannot tell a guard's refusal from a failed call. A turn that does not
    /// read adds none.
    #[must_use]
    pub fn held_calls(&self) -> HashMap<String, crate::Held> {
        let mut held = HashMap::new();
        for (_, body) in self.turns.values() {
            let Ok(body) = serde_json::from_value::<TurnBody>(body.clone()) else {
                continue;
            };
            for block in body.blocks {
                let calls = match block {
                    BlockRec::Call(call) => vec![*call],
                    BlockRec::Steps { steps } => steps,
                    _ => continue,
                };
                for call in calls {
                    if let Some(kind) = call.held {
                        held.insert(call.call_id, kind);
                    }
                }
            }
        }
        held
    }

    /// Whether the record holds a turn of `run`.
    #[must_use]
    pub fn holds(&self, run: &str) -> bool {
        self.turns.contains_key(run)
    }

    /// The last turn written: its run, when it began (Unix ms) and how long
    /// it ran.
    pub(crate) fn last_turn(&self) -> Option<(String, u64, u64)> {
        let run = self.order.last()?;
        let (_, body) = self.turns.get(run)?;
        let wall = body.get("wall_ms")?.as_u64()?;
        let elapsed = body.get("elapsed_ms")?.as_u64()?;
        Some((run.clone(), wall, elapsed))
    }
}

/// The first lines of `text`, and whether any was cut: redacted before it
/// is cut, so a secret the cut would split is never half kept.
fn head(text: &str) -> (String, bool) {
    let mut whole = text.to_string();
    redaction::scrub_text(&mut whole);
    first_lines(&whole)
}

/// The first lines of `text`, already redacted, and whether any was cut.
fn first_lines(text: &str) -> (String, bool) {
    let mut out = String::new();
    for (at, line) in text.split_inclusive('\n').enumerate() {
        if at >= HEAD_LINES || out.len() + line.len() > HEAD_BYTES {
            if out.is_empty() {
                let mut end = HEAD_BYTES.min(line.len());
                while !line.is_char_boundary(end) {
                    end -= 1;
                }
                out.push_str(&line[..end]);
            }
            return (out, true);
        }
        out.push_str(line);
    }
    (out, false)
}

/// The last lines of `text`, already redacted: at most [`HEAD_LINES`] of
/// them and [`HEAD_BYTES`] bytes, the last bytes of a last line that is
/// longer.
fn last_lines(text: &str) -> &str {
    let mut start = text.len();
    for (at, line) in text.split_inclusive('\n').rev().enumerate() {
        if at >= HEAD_LINES || text.len() - start + line.len() > HEAD_BYTES {
            if start == text.len() {
                start = text.len() - HEAD_BYTES.min(line.len());
                while !text.is_char_boundary(start) {
                    start += 1;
                }
            }
            break;
        }
        start -= line.len();
    }
    &text[start..]
}

/// A text as the record keeps it: its first lines and whether it was cut,
/// and, where `with_tail` and it was, its last lines (redacted before the
/// cut, as [`head`] is). A text the two ends cover whole is kept whole.
fn ends(text: &str, with_tail: bool) -> (String, bool, Option<Tail>) {
    if !with_tail {
        let (first, cut) = head(text);
        return (first, cut, None);
    }
    let mut whole = text.to_string();
    redaction::scrub_text(&mut whole);
    let (first, cut) = first_lines(&whole);
    if !cut {
        return (first, false, None);
    }
    let rest = &whole[first.len()..];
    let last = last_lines(rest);
    let skipped = rest.len() - last.len();
    if skipped == 0 {
        return (whole, false, None);
    }
    (
        first,
        true,
        Some(Tail {
            text: last.to_string(),
            skipped,
        }),
    )
}

/// The blocks (by place in `blocks`) that a request whose stream broke
/// during a call wrote: a text, a thought or a rejected draft the log's
/// parts of that request pair with, kind by kind, as
/// [`Transcript::request_text`] pairs them. Where the parts and the blocks
/// do not count the same, none: a record keeps less, never the wrong block's
/// tail.
fn broken_blocks(blocks: &[&Block], log: &TraceLog) -> HashSet<usize> {
    let broken: HashSet<u32> = log
        .requests
        .iter()
        .filter(|request| request.broke.is_some())
        .map(|request| request.n)
        .collect();
    let mut found = HashSet::new();
    if broken.is_empty() {
        return found;
    }
    for kind in 0..3 {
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
        let places: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| match (kind, block) {
                (0, Block::Text { text })
                | (1, Block::Thinking { text, .. })
                | (2, Block::RejectedDraft { text, .. }) => !text.trim().is_empty(),
                _ => false,
            })
            .map(|(at, _)| at)
            .collect();
        if groups.len() != places.len() {
            continue;
        }
        for (group, at) in groups.iter().zip(places) {
            if group
                .iter()
                .any(|part| part.request.is_some_and(|n| broken.contains(&n)))
            {
                found.insert(at);
            }
        }
    }
    found
}

/// The text a record's ends make when read back: the first lines, a line
/// saying how much lies between, and the last lines.
fn joined(head: String, tail: Option<Tail>) -> String {
    match tail {
        Some(tail) => format!(
            "{}\n\n{}\n\n{}",
            head.trim_end(),
            present::text_elided(tail.skipped),
            tail.text.trim_start_matches('\n')
        ),
        None => head,
    }
}

/// `value` with every text cut to its first lines and every list to
/// [`ITEMS`] items; whether anything was.
fn trim_value(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let (kept, cut) = head(text);
            if cut {
                *text = kept;
            }
            cut
        }
        Value::Array(items) => {
            let mut cut = items.len() > ITEMS;
            items.truncate(ITEMS);
            for item in items {
                cut |= trim_value(item);
            }
            cut
        }
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |cut, field| trim_value(field) | cut),
        _ => false,
    }
}

/// The path a spilled result names, when it does: a word of it the session
/// layout says is one of its spills (`is_spill`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn spill_of(result: &str, is_spill: &dyn Fn(&str) -> bool) -> Option<String> {
    result
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | ','))
        .map(|token| token.trim_end_matches(['.', ';', ':']))
        .find(|token| is_spill(token))
        .map(str::to_string)
}

/// A call's result as the record keeps it: its envelope with each text cut
/// to its first lines (the fields its size, status and exit code are read
/// from are numbers and stay), an edit's or a write's file before and after
/// dropped; a result that is no envelope, its first lines.
fn trim_result(name: &str, result: &str) -> (String, bool) {
    let Ok(mut parsed) = serde_json::from_str::<Value>(result) else {
        return head(result);
    };
    let mut cut = false;
    let writes = matches!(
        capabilities_core::ToolIdentity::parse(name),
        Some(capabilities_core::ToolIdentity::Edit | capabilities_core::ToolIdentity::Write)
    );
    if writes {
        if let Some(data) = parsed.get_mut("data").and_then(Value::as_object_mut) {
            for key in ["before", "after"] {
                cut |= data.remove(key).is_some();
            }
        }
    }
    cut |= trim_value(&mut parsed);
    if !cut {
        return (result.to_string(), false);
    }
    (
        serde_json::to_string(&parsed).unwrap_or_else(|_| result.to_string()),
        true,
    )
}

fn call_rec(block: &Block, is_spill: &dyn Fn(&str) -> bool) -> Option<CallRec> {
    let Block::ToolCall {
        call_id,
        name,
        label,
        args,
        status,
        result,
        progress,
        elapsed_ms,
    } = block
    else {
        return None;
    };
    let args_bytes = serde_json::to_string(args).map_or(usize::MAX, |text| text.len());
    let (result_kept, cut) = match result {
        Some(result) => {
            let (kept, cut) = trim_result(name, result);
            (Some(kept), cut)
        }
        None => (None, false),
    };
    Some(CallRec {
        call_id: call_id.clone(),
        name: name.clone(),
        label: label.clone(),
        args: (args_bytes <= ARGS_BYTES).then(|| args.clone()),
        status: match status {
            ToolStatus::Held(_) => ToolStatus::Error,
            other => *other,
        },
        held: match status {
            ToolStatus::Held(held) => Some(*held),
            _ => None,
        },
        result: result_kept,
        cut,
        spill: result
            .as_deref()
            .and_then(|result| spill_of(result, is_spill)),
        partial: (!progress.text.is_empty()).then(|| head(&progress.text).0),
        elapsed_ms: *elapsed_ms,
    })
}

fn call_block(mut rec: CallRec) -> (Block, NotKept) {
    // A `wait` or a `stop` recorded before its label named the job: the
    // result says which.
    if let Some(result) = &rec.result {
        super::super::job::settle_label(&rec.name, &mut rec.label, result);
    }
    let not_kept = NotKept {
        text: false,
        args: rec.args.is_none(),
        output: rec.cut,
        spill: rec.spill,
    };
    (
        Block::ToolCall {
            call_id: rec.call_id,
            name: rec.name,
            label: rec.label,
            args: rec.args.unwrap_or(Value::Null),
            status: rec.held.map_or(rec.status, ToolStatus::Held),
            result: rec.result,
            progress: Progress {
                text: rec.partial.unwrap_or_default(),
                spent: false,
            },
            elapsed_ms: rec.elapsed_ms,
        },
        not_kept,
    )
}

/// The most bytes one turn's line keeps: a turn of hundreds of calls keeps
/// less, in stages ([`TurnBody::shrink`]), so the record always holds it.
pub const TURN_MAX_BYTES: usize = 512 * 1024;

/// `head`, the first lines the reducer kept of a text, redacted; cut at the
/// reducer's bound (512 bytes), its last word goes too, since the cut may
/// have split a secret the redaction could not see whole.
fn scrub_head(head: &mut String) {
    const REDUCERS_CUT: usize = 500;
    redaction::scrub_text(head);
    if head.len() >= REDUCERS_CUT {
        let end = head.trim_end().rfind(char::is_whitespace).unwrap_or(0);
        head.truncate(end);
    }
}

/// A call's result reduced to what its row reads: its code, its error or
/// summary's first lines, and the numbers and switches of its data.
fn bare_result(result: &str) -> String {
    let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(result) else {
        return head(result)
            .0
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
    };
    let mut bare = serde_json::Map::new();
    for (key, value) in parsed {
        match (key.as_str(), value) {
            ("data", Value::Object(data)) => {
                let scalars: serde_json::Map<String, Value> = data
                    .into_iter()
                    .filter(|(_, value)| value.is_number() || value.is_boolean())
                    .collect();
                bare.insert(key, Value::Object(scalars));
            }
            ("code", value) => {
                bare.insert(key, value);
            }
            ("error" | "summary", Value::String(text)) => {
                let first = head(&text).0.lines().next().unwrap_or_default().to_string();
                bare.insert(key, Value::String(first));
            }
            _ => {}
        }
    }
    Value::Object(bare).to_string()
}

/// How many of its last calls a turn that outgrew its line keeps the whole
/// output of at first, and how many when that is still too much. A failed
/// call keeps its output either way: a failure is the evidence.
const RECENT_CALLS: [usize; 2] = [40, 10];

/// The stages of [`TurnBody::shrink`]; the last one is the stage that takes
/// every call's arguments.
const SHRINK_STAGES: u32 = 7;

impl TurnBody {
    /// Every call of the turn in the order it ran, a step's calls included.
    fn calls_mut(&mut self) -> Vec<&mut CallRec> {
        self.blocks
            .iter_mut()
            .flat_map(|block| match block {
                BlockRec::Call(call) => std::slice::from_mut(&mut **call).iter_mut(),
                BlockRec::Steps { steps } => steps.iter_mut(),
                _ => [].iter_mut(),
            })
            .collect()
    }

    /// Keep less, stage by stage, for a turn whose line is past
    /// [`TURN_MAX_BYTES`], the evidence of what went wrong last:
    ///
    /// 0. a result a call already printed once is its bare row (the tenth
    ///    identical poll says nothing the first did not);
    /// 1. the output of a call is its bare row, but for the last
    ///    [`RECENT_CALLS`]`[0]` and every failed call;
    /// 2. what each request was sent is not kept (its page says so), each
    ///    text keeps its first line, and no call keeps partial output;
    /// 3. as 1, for the last [`RECENT_CALLS`]`[1]`;
    /// 4. every call's output is its bare row, a failed call's too;
    /// 5. no call's arguments;
    /// 6. none of the arguments of a request a broken stream delivered.
    fn shrink(&mut self, stage: u32) {
        match stage {
            0 => {
                let mut seen = HashSet::new();
                for call in self.calls_mut() {
                    if let Some(result) = &mut call.result {
                        if !seen.insert(result.clone()) {
                            *result = bare_result(result);
                            call.cut = true;
                        }
                    }
                }
            }
            1 | 3 => {
                let keep = RECENT_CALLS[usize::from(stage == 3)];
                let mut calls = self.calls_mut();
                let older = calls.len().saturating_sub(keep);
                for call in calls.drain(..older) {
                    if !call.failed() {
                        call.bare();
                    }
                }
            }
            2 => {
                for call in self.calls_mut() {
                    call.partial = None;
                }
                for request in &mut self.log.requests {
                    request.sent = None;
                }
                for prompt in &mut self.log.prompts {
                    prompt.before = None;
                }
                for block in &mut self.blocks {
                    if let BlockRec::Text { text, cut, tail }
                    | BlockRec::Thinking {
                        text, cut, tail, ..
                    }
                    | BlockRec::Draft {
                        text, cut, tail, ..
                    } = block
                    {
                        *cut |= tail.take().is_some();
                        if let Some(first) = text.lines().next().map(str::to_string) {
                            *cut |= first.len() < text.len();
                            *text = first;
                        }
                    }
                }
            }
            4 => self.calls_mut().into_iter().for_each(CallRec::bare),
            5 => {
                for call in self.calls_mut() {
                    call.args = None;
                }
            }
            _ => {
                for broke in self
                    .log
                    .requests
                    .iter_mut()
                    .filter_map(|request| request.broke.as_mut())
                {
                    for call in &mut broke.calls {
                        call.args.clear();
                    }
                }
            }
        }
    }

    /// Every version the turn's requests and Prompt nodes refer to, once.
    fn refs(&self) -> Vec<Version> {
        let mut refs = Vec::new();
        let mut seen = HashSet::new();
        for sent in self
            .log
            .requests
            .iter()
            .filter_map(|request| request.sent.as_ref())
            .chain(self.log.prompts.iter().map(|prompt| &prompt.refs))
        {
            refs.extend(sent.versions().filter(|version| seen.insert(*version)));
        }
        refs
    }
}

fn ms_since_epoch(wall: SystemTime) -> u64 {
    wall.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn ms(from: Instant, to: Instant) -> u64 {
    u64::try_from(to.saturating_duration_since(from).as_millis()).unwrap_or(u64::MAX)
}

impl Transcript {
    /// The record of turn `turn` (from 0), which ended, as the line a
    /// session's trace record keeps for run `run`, and the versions it
    /// refers to. `runs` names the turns of this conversation already
    /// recorded (their run and lowest node id), which a request's origins
    /// may point at; `is_spill` says which word of a result is the path of
    /// its spill (the session layout's). `None` for a turn that has not
    /// ended. A turn whose line would be past [`TURN_MAX_BYTES`] keeps less
    /// ([`TurnBody::shrink`]), and its pages say what was not kept.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn record_turn(
        &self,
        turn: usize,
        run: &str,
        runs: &impl Fn(usize) -> Option<(String, u64)>,
        is_spill: &dyn Fn(&str) -> bool,
        before_moved: bool,
    ) -> Option<(TraceLine, Vec<Version>, u64)> {
        let mark = self.marks.get(turn)?;
        let ended = mark.ended?;
        let view = self.turn_view(turn)?;
        let base = mark.log.own_ids().into_iter().map(|id| id.0).min()?;
        let answered = view.done && view.problem.is_none();
        // Where the answer begins: the one rule of the turn's work.
        let last_step = view.blocks.len() - view.after_work().len();
        let answer_texts = view.blocks[last_step..]
            .iter()
            .filter(|block| matches!(block, Block::Text { .. }))
            .count();
        let by_reference = answered && answer_texts == 1;
        let tailed = broken_blocks(&view.blocks, &mark.log);
        let blocks: Vec<BlockRec> = view
            .blocks
            .iter()
            .enumerate()
            .map(|(at, block)| match block {
                Block::UserBar { verb_len, .. } => BlockRec::You {
                    verb_len: *verb_len,
                },
                Block::Text { .. } if by_reference && at >= last_step => BlockRec::Answer,
                Block::Text { text } => {
                    let (text, cut, tail) = ends(text, tailed.contains(&at));
                    BlockRec::Text { text, cut, tail }
                }
                Block::Thinking { text, elapsed_ms } => {
                    let (text, cut, tail) = ends(text, tailed.contains(&at));
                    BlockRec::Thinking {
                        text,
                        cut,
                        tail,
                        elapsed_ms: *elapsed_ms,
                    }
                }
                Block::RejectedDraft {
                    text,
                    capability,
                    reason,
                    continues,
                } => {
                    let (text, cut, tail) = ends(text, tailed.contains(&at));
                    BlockRec::Draft {
                        text,
                        cut,
                        tail,
                        capability: capability.clone(),
                        reason: head(reason).0,
                        continues: *continues,
                    }
                }
                Block::ToolCall { .. } => call_rec(block, is_spill)
                    .map_or(BlockRec::AgentGone, |call| BlockRec::Call(Box::new(call))),
                Block::Steps { steps } => BlockRec::Steps {
                    steps: steps
                        .iter()
                        .filter_map(|step| call_rec(step, is_spill))
                        .collect(),
                },
                // What the work came to is read again from the turn's own
                // blocks when it is read back.
                Block::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
                    ..
                } => BlockRec::Stats {
                    in_tok: *in_tok,
                    out_tok: *out_tok,
                    elapsed_ms: *elapsed_ms,
                },
                Block::Cancelled { elapsed_ms } => BlockRec::Cancelled {
                    elapsed_ms: *elapsed_ms,
                },
                Block::Incomplete { ending } => BlockRec::Incomplete {
                    ending: ending.clone(),
                },
                Block::Failed { failure, message } => BlockRec::Failed {
                    failure: *failure,
                    message: head(message).0,
                },
                Block::AgentGone => BlockRec::AgentGone,
                Block::System { text } => BlockRec::System { text: head(text).0 },
                Block::Error { text } => BlockRec::Error { text: head(text).0 },
            })
            .collect();
        // What a request was sent, and where it was first sent as it is:
        // a turn by its place among the turns the record names.
        let table = RefCell::new(vec![RunRef {
            run: run.to_string(),
            base,
        }]);
        let index_of = |at: Option<usize>| -> Option<usize> {
            let at = at?;
            let (run, base) = if at == turn {
                (table.borrow()[0].run.clone(), base)
            } else {
                runs(at)?
            };
            let mut table = table.borrow_mut();
            Some(
                table
                    .iter()
                    .position(|known| known.run == run)
                    .unwrap_or_else(|| {
                        table.push(RunRef { run, base });
                        table.len() - 1
                    }),
            )
        };
        let mut log = mark.log.timed(|at| ms(mark.began, at));
        log.renumber(&|id| id, &|_, id| Some(id), &index_of);
        // What happened before it, written as the last saved turn's.
        if before_moved {
            log.changes.retain(|change| change.placed != Placed::Before);
            log.asides.retain(|aside| aside.placed != Placed::Before);
        }
        // The first lines the reducer kept of a reply or a part, redacted;
        // one it cut at its bound loses its last word, which the cut may have
        // split.
        for head in log
            .requests
            .iter_mut()
            .map(|request| &mut request.head)
            .chain(log.parts.iter_mut().map(|part| &mut part.head))
        {
            scrub_head(head);
        }
        let mut counts: Vec<LineCount> = self
            .line_counts
            .lock()
            .map(|counts| {
                counts
                    .iter()
                    .filter(|(call, _)| call.turn == turn)
                    .map(|(call, lines)| LineCount {
                        call: call.id.clone(),
                        nth: call.nth,
                        lines: *lines,
                    })
                    .collect()
            })
            .unwrap_or_default();
        counts.sort_by(|a, b| (&a.call, a.nth).cmp(&(&b.call, b.nth)));
        // A turn that failed, was cancelled or ended incomplete has no `Done`,
        // so no footer and no totals: its requests' tokens are what it spent,
        // and the record says so (a failed turn can be the one that spent
        // millions).
        let footed = blocks
            .iter()
            .any(|block| matches!(block, BlockRec::Stats { .. }));
        let elapsed_ms = ms(mark.began, ended);
        let stats = (!footed).then(|| {
            let (in_tok, out_tok) = mark.log.tokens();
            StatsRec {
                in_tok,
                out_tok,
                unreported: mark.log.unreported(),
                elapsed_ms,
            }
        });
        if log.totals.is_none() {
            log.totals = Some(mark.log.tokens());
        }
        let mut body = TurnBody {
            schema: RECORD_SCHEMA,
            wall_ms: ms_since_epoch(mark.wall),
            elapsed_ms,
            message: mark.message.is_some(),
            runs: table.into_inner(),
            blocks,
            body: Some(view.body).filter(|body| *body < view.blocks.len()),
            log,
            counts,
            stats,
        };
        let mut value = serde_json::to_value(&body).ok()?;
        for stage in 0..SHRINK_STAGES {
            if value.to_string().len() <= TURN_MAX_BYTES {
                break;
            }
            body.shrink(stage);
            value = serde_json::to_value(&body).ok()?;
        }
        let refs = body.refs();
        let line = TraceLine::new(TraceEntry::Turn {
            run: run.to_string(),
            refs: refs.iter().map(ToString::to_string).collect(),
            body: value,
        });
        Some((line, refs, base))
    }

    /// What happened after turn `turn` ended that the record has not been
    /// told (beyond the first `changes` changes and `asides` asides placed
    /// after it), as a line of run `run`; with how many of each it has been
    /// told now. `None` when nothing new happened.
    pub(crate) fn record_after(
        &self,
        turn: usize,
        run: &str,
        told: (usize, usize),
    ) -> Option<(TraceLine, (usize, usize))> {
        let mark = self.marks.get(turn)?;
        let log = mark.log.timed(|at| ms(mark.began, at));
        let changes: Vec<_> = log
            .changes
            .into_iter()
            .filter(|change| change.placed == Placed::After)
            .collect();
        let asides: Vec<_> = log
            .asides
            .into_iter()
            .filter(|aside| aside.placed == Placed::After)
            .collect();
        let now = (changes.len(), asides.len());
        if now.0 <= told.0 && now.1 <= told.1 {
            return None;
        }
        let body = AfterBody {
            schema: RECORD_SCHEMA,
            foreign: false,
            changes: changes.into_iter().skip(told.0).collect(),
            asides: asides.into_iter().skip(told.1).collect(),
            unplaced: log.unplaced,
        };
        let line = TraceLine::new(TraceEntry::After {
            run: run.to_string(),
            body: serde_json::to_value(&body).ok()?,
        });
        Some((line, now))
    }

    /// What happened before turn `turn` began that belongs after the turn
    /// a record already holds (`last`: its run, when it began by the wall
    /// clock and how long it ran), as a line of that run, its ids marked as
    /// another launch's; the turn's own line then leaves it out
    /// ([`Self::record_turn`]'s `before_moved`): a session read back takes
    /// no turn before this one, so what happened before it is placed after
    /// the last turn it saved.
    pub(crate) fn record_before(
        &self,
        turn: usize,
        last: &(String, u64, u64),
    ) -> Option<TraceLine> {
        let origin = self.wall_at(self.marks.get(turn)?.began);
        let mark = self.marks.get(turn)?;
        let began = mark.began;
        let (run, wall_ms, elapsed_ms) = last;
        // When something happened, from the start of the turn it follows.
        let since = |at: Instant| {
            let wall = origin
                .checked_sub(began.saturating_duration_since(at))
                .unwrap_or(origin);
            ms_since_epoch(wall)
                .saturating_sub(*wall_ms)
                .max(*elapsed_ms)
        };
        let before = |placed: Placed| placed == Placed::Before;
        let changes: Vec<ChangeLog<u64>> = mark
            .log
            .changes
            .iter()
            .filter(|change| before(change.placed))
            .map(|change| ChangeLog {
                id: change.id,
                change: change.change.clone(),
                at: since(change.at),
                placed: Placed::After,
            })
            .collect();
        let asides: Vec<AsideLog<u64>> = mark
            .log
            .asides
            .iter()
            .filter(|aside| before(aside.placed))
            .map(|aside| AsideLog {
                id: aside.id,
                kind: aside.kind,
                label: aside.label.clone(),
                request: aside.request,
                began: since(aside.began),
                ended: aside.ended.map(since),
                compacting: aside.compacting,
                context: aside.context.clone(),
                on: aside.on,
                placed: Placed::After,
            })
            .collect();
        if changes.is_empty() && asides.is_empty() {
            return None;
        }
        let body = AfterBody {
            schema: RECORD_SCHEMA,
            foreign: true,
            changes,
            asides,
            unplaced: BTreeMap::new(),
        };
        Some(TraceLine::new(TraceEntry::After {
            run: run.clone(),
            body: serde_json::to_value(&body).ok()?,
        }))
    }

    /// Put one turn of a saved session into the conversation from its
    /// record (`record`, the turn of run `run`): its blocks and its trace as
    /// they were when it ended, with real times of day, your message and the
    /// answer (`answer`, for a turn that answered) from the transcript.
    /// `false`, and nothing put, when the record holds no readable turn of
    /// `run`: the caller replays it as your message and the answer
    /// ([`Self::replay_saved`]).
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn replay_recorded(
        &mut self,
        message: String,
        answer: String,
        run: &str,
        record: &Recorded,
    ) -> bool {
        let Some((refs, body)) = record.turns.get(run) else {
            return false;
        };
        let Ok(body) = serde_json::from_value::<TurnBody>(body.clone()) else {
            tracing::warn!(%run, "a turn of the trace record does not read; shown as saved");
            return false;
        };
        if body.schema != RECORD_SCHEMA || body.runs.first().is_none_or(|first| first.run != run) {
            return false;
        }
        let mut log = body.log;
        let mut foreign = Vec::new();
        for after in record.after.get(run).into_iter().flatten() {
            let Ok(after) = serde_json::from_value::<AfterBody>(after.clone()) else {
                continue;
            };
            if after.schema != RECORD_SCHEMA {
                continue;
            }
            if after.foreign {
                foreign.push(after);
                continue;
            }
            log.changes.extend(after.changes);
            log.asides.extend(after.asides);
            for (what, count) in after.unplaced {
                log.unplaced.insert(what, count);
            }
        }
        // Its node ids: as many as it gave out, after every id given now. A
        // record whose ids do not hold together (a corrupted file) is a turn
        // with no record.
        let own = log.own_ids();
        let old_base = body.runs[0].base;
        let Some(max) = own.iter().map(|id| id.0).max() else {
            return false;
        };
        // A turn gives out a few ids an event; one that would need more than
        // this many is not one a turn wrote.
        const SPAN: u64 = 1 << 24;
        if own.iter().any(|id| id.0 < old_base) || max - old_base > SPAN {
            return false;
        }
        // The gaps between turns' ids stay as they were, so a session read
        // back in order gives its nodes the ids they had.
        let shift = self
            .restored
            .values()
            .max_by_key(|restored| restored.turn)
            .map(|last| i128::from(last.new_base) - i128::from(last.old_base));
        let fresh = self.node_ids.checked_add(1);
        let new_base = shift
            .and_then(|shift| u64::try_from(i128::from(old_base) + shift).ok())
            .filter(|base| *base > self.node_ids)
            .or(fresh);
        let foreign_ids = foreign
            .iter()
            .map(|after| after.changes.len() + after.asides.len())
            .sum::<usize>();
        let Some(top) = new_base
            .and_then(|base| base.checked_add(max - old_base))
            .and_then(|top| top.checked_add(u64::try_from(foreign_ids).ok()?))
        else {
            return false;
        };
        let new_base = top - (max - old_base) - u64::try_from(foreign_ids).unwrap_or(0);
        self.node_ids = top - u64::try_from(foreign_ids).unwrap_or(0);
        let turn = self.marks.len();
        self.restored.insert(
            run.to_string(),
            Restored {
                turn,
                old_base,
                new_base,
            },
        );
        let restored = &self.restored;
        let runs = &body.runs;
        let moved =
            |at: Option<usize>| -> Option<Restored> { restored.get(&runs.get(at?)?.run).copied() };
        let turn_of = |at: Option<usize>| moved(at).map(|to| to.turn);
        let sent_node = |at: Option<usize>, id: NodeId| {
            let to = moved(at)?;
            let base = runs.get(at?)?.base;
            Some(NodeId(to.new_base.checked_add(id.0.checked_sub(base)?)?))
        };
        let own_node = |id: NodeId| NodeId(new_base + (id.0 - old_base));
        log.renumber(&own_node, &sent_node, &turn_of);
        // What happened before a resumed session's first turn, placed after
        // this one: its ids were another launch's, so it takes new ones.
        for after in foreign {
            for mut change in after.changes {
                self.node_ids += 1;
                change.id = NodeId(self.node_ids);
                log.changes.push(change);
            }
            for mut aside in after.asides {
                self.node_ids += 1;
                aside.id = NodeId(self.node_ids);
                aside.on = None;
                log.asides.push(aside);
            }
        }
        // Its times, from now on the reducer's clock.
        let began = self.now();
        let log = log.timed(|at| began + Duration::from_millis(at));
        // What its requests were sent, for their pages.
        for key in refs {
            let (Some(version), Some(body)) = (Version::parse(key), record.versions.get(key))
            else {
                continue;
            };
            if let Ok(kept) = serde_json::from_value::<Kept>(body.clone()) {
                self.sent.keep(version, kept);
            }
        }
        self.sent.start_over();
        // Its blocks, your message and the answer the transcript's.
        let start = self.stream_len();
        let mut blocks = Vec::new();
        let mut cut: Vec<(usize, NotKept)> = Vec::new();
        let mut calls: Vec<NotKept> = Vec::new();
        let mut answer = Some(answer);
        let text = |text: String,
                    tail: Option<Tail>,
                    was_cut: bool,
                    at: usize,
                    cut: &mut Vec<(usize, NotKept)>| {
            if was_cut {
                cut.push((
                    at,
                    NotKept {
                        text: true,
                        ..NotKept::default()
                    },
                ));
            }
            joined(text, tail)
        };
        let mut message = Some(message);
        for rec in body.blocks {
            let at = blocks.len();
            let block = match rec {
                BlockRec::You { verb_len } => Block::UserBar {
                    text: message.take().unwrap_or_default(),
                    verb_len,
                },
                BlockRec::Answer => Block::Text {
                    text: answer.take().unwrap_or_default(),
                },
                BlockRec::Text {
                    text: t,
                    cut: c,
                    tail,
                } => Block::Text {
                    text: text(t, tail, c, at, &mut cut),
                },
                BlockRec::Thinking {
                    text: t,
                    cut: c,
                    tail,
                    elapsed_ms,
                } => Block::Thinking {
                    text: text(t, tail, c, at, &mut cut),
                    elapsed_ms,
                },
                BlockRec::Draft {
                    text: t,
                    cut: c,
                    tail,
                    capability,
                    reason,
                    continues,
                } => Block::RejectedDraft {
                    text: text(t, tail, c, at, &mut cut),
                    capability,
                    reason,
                    continues,
                },
                BlockRec::Call(rec) => {
                    let (block, not_kept) = call_block(*rec);
                    calls.push(not_kept);
                    block
                }
                BlockRec::Steps { steps } => Block::Steps {
                    steps: steps
                        .into_iter()
                        .map(|rec| {
                            let (block, not_kept) = call_block(rec);
                            calls.push(not_kept);
                            block
                        })
                        .collect(),
                },
                BlockRec::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
                } => Block::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
                    work: Tally::default(),
                },
                BlockRec::Cancelled { elapsed_ms } => Block::Cancelled { elapsed_ms },
                BlockRec::Incomplete { ending } => Block::Incomplete { ending },
                BlockRec::Failed { failure, message } => Block::Failed { failure, message },
                BlockRec::AgentGone => Block::AgentGone,
                BlockRec::System { text } => Block::System { text },
                BlockRec::Error { text } => Block::Error { text },
            };
            blocks.push(block);
        }
        // What a page says was not kept, by the step it opens.
        let mut not_kept: HashMap<StepRef, NotKept> = cut
            .into_iter()
            .map(|(at, kept)| (StepRef::Block { turn, at }, kept))
            .collect();
        let mut calls = calls.into_iter();
        for (_, step, _) in steps_of(turn, &blocks) {
            if let StepRef::Call(_) = step {
                if let Some(kept) = calls.next().filter(|kept| *kept != NotKept::default()) {
                    not_kept.insert(step, kept);
                }
            }
        }
        if let Ok(mut counts) = self.line_counts.lock() {
            for count in body.counts {
                counts.insert(
                    CallRef {
                        turn,
                        id: count.call,
                        nth: count.nth,
                    },
                    count.lines,
                );
            }
        }
        self.active_block = None;
        self.active_part = None;
        let mut log = log;
        if turn == 0 {
            if let Some(early) = self.early.take() {
                log.take_early(early);
            }
        }
        let message = blocks.iter().find_map(|block| match block {
            Block::UserBar { text, .. } => Some(text.clone()),
            _ => None,
        });
        let after_end = body.body.map_or(0, |own| blocks.len().saturating_sub(own));
        let first = self.pending_blocks.len();
        self.pending_blocks.extend(blocks);
        let closed_at = Some(self.stream_len().saturating_sub(after_end));
        self.marks.push(super::super::transcript::Mark {
            start,
            message: message.filter(|_| body.message),
            began,
            ended: Some(began + Duration::from_millis(body.elapsed_ms)),
            closed_at,
            saved: false,
            wall: SystemTime::UNIX_EPOCH + Duration::from_millis(body.wall_ms),
            log,
            not_kept,
        });
        self.live.streaming = false;
        // Its footer says what its work came to, as the turn's own blocks
        // count it (the record does not keep it twice).
        let work = self.turn_view(turn).map(|view| Tally {
            steps: view.steps,
            added: view.added,
            removed: view.removed,
        });
        if let Some(Block::Stats { work: footer, .. }) = self.pending_blocks[first..]
            .iter_mut()
            .find(|block| matches!(block, Block::Stats { .. }))
        {
            *footer = work.unwrap_or_default();
        }
        true
    }

    /// Put one turn of a saved session into the conversation, as every
    /// frontend reads one back: from its record (`record`, under the run its
    /// messages carry, `run`) where it has one ([`Self::replay_recorded`]),
    /// else your message and the answer alone ([`Self::replay_saved`]).
    /// `true` when the record told it. The `!cmd` runs saved into the
    /// message are the frontend's to show first: each shows a step its own
    /// way.
    pub fn replay_turn(
        &mut self,
        message: String,
        answer: String,
        run: Option<&str>,
        record: &Recorded,
    ) -> bool {
        let read = run
            .is_some_and(|run| self.replay_recorded(message.clone(), answer.clone(), run, record));
        if !read {
            self.replay_saved(message, answer);
        }
        read
    }

    /// What the record of a turn read back did not keep of `step`, for its
    /// page; `None` for a step whole, or of a turn that ran here.
    #[must_use]
    pub fn not_kept(&self, step: &StepRef) -> Option<&NotKept> {
        let turn = match step {
            StepRef::Call(call) => call.turn,
            StepRef::Block { turn, .. } => *turn,
        };
        self.marks.get(turn)?.not_kept.get(step)
    }

    /// Begin turn `message` for a record that keeps no text of it (the
    /// session layer's: the transcript holds your words).
    pub(crate) fn begin_recorded(&mut self, message: bool, at: Instant) {
        self.begin_at(
            message.then(|| UserMessage {
                text: String::new(),
                verb_len: None,
            }),
            at,
        );
    }
}

impl Transcript {
    /// What `version` is, as a version line of a trace record: not kept
    /// (`null`) past [`PIECE_BYTES`], or when the reducer let it go, and a
    /// page says so.
    pub(crate) fn version_line(&self, version: Version) -> TraceLine {
        let body = self
            .sent
            .piece(version)
            .as_ref()
            .and_then(|kept| serde_json::to_value(kept).ok())
            .filter(|body| body.to_string().len() <= PIECE_BYTES)
            .unwrap_or(Value::Null);
        TraceLine::new(TraceEntry::Version {
            key: version.to_string(),
            body,
        })
    }
}

/// What a session's trace record is told, turn by turn: the lines of each
/// turn that ends and of what happens after it. The one writer the session
/// layer's recorder and a scripted session ([`Recorded::of`]) share. Every
/// version a turn refers to is offered with it; the record writes each once
/// (memory leaves out one it holds, so one a trim let go comes back).
#[derive(Debug, Default)]
pub struct RecordWriter {
    /// Each turn's run and lowest node id, once it is written.
    runs: Vec<Option<(String, u64)>>,
    /// The last turn written, and how many of the changes and asides placed
    /// after it the record holds.
    told: Option<(usize, (usize, usize))>,
    /// The last turn the record held before this launch wrote any: what
    /// happens before this launch's first turn is placed after it.
    before: Option<(String, u64, u64)>,
    known: bool,
    /// Where the session's spills are, to name a result's.
    layout: Option<capabilities_core::SessionLayout>,
}

impl RecordWriter {
    /// A writer for a session whose spills are laid out as `layout`.
    #[must_use]
    pub fn new(layout: Option<capabilities_core::SessionLayout>) -> Self {
        Self {
            layout,
            ..Self::default()
        }
    }

    /// Whether it was told what the record already holds ([`Self::know`]).
    #[must_use]
    pub fn knows(&self) -> bool {
        self.known
    }

    /// What the record already holds: its last turn.
    pub fn know(&mut self, read: &Recorded) {
        self.before = read.last_turn();
        self.known = true;
    }

    /// Whether a turn has been written, so what happens now is after it.
    #[must_use]
    pub fn has_written(&self) -> bool {
        self.told.is_some()
    }

    /// The lines for turn `turn` of `transcript`, which ended, as run `run`:
    /// what came before it in this launch (placed after the record's last
    /// turn), what came after the turn before, the versions it refers to,
    /// and the turn.
    pub fn turn_lines(
        &mut self,
        transcript: &Transcript,
        turn: usize,
        run: &str,
    ) -> Vec<TraceLine> {
        let mut lines = Vec::new();
        let before = self.before.take();
        let moved = before
            .as_ref()
            .and_then(|last| transcript.record_before(turn, last));
        let before_moved = moved.is_some();
        lines.extend(moved);
        lines.extend(self.after_lines(transcript));
        let runs = self.runs.clone();
        let layout = self.layout.clone();
        let is_spill = |word: &str| {
            layout
                .as_ref()
                .is_some_and(|layout| layout.is_spill_path(word))
        };
        let Some((line, refs, base)) = transcript.record_turn(
            turn,
            run,
            &|at| runs.get(at).cloned().flatten(),
            &is_spill,
            before_moved,
        ) else {
            return lines;
        };
        lines.extend(
            refs.into_iter()
                .map(|version| transcript.version_line(version)),
        );
        lines.push(line);
        if self.runs.len() <= turn {
            self.runs.resize(turn + 1, None);
        }
        self.runs[turn] = Some((run.to_string(), base));
        self.told = Some((turn, (0, 0)));
        lines
    }

    /// What happened after the last turn written that the record was not
    /// told yet, as its line; nothing when nothing did.
    pub fn after_lines(&mut self, transcript: &Transcript) -> Vec<TraceLine> {
        let Some((last, told)) = self.told else {
            return Vec::new();
        };
        let Some((run, _)) = self.runs.get(last).cloned().flatten() else {
            return Vec::new();
        };
        match transcript.record_after(last, &run, told) {
            Some((line, now)) => {
                self.told = Some((last, now));
                vec![line]
            }
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn lines(range: std::ops::Range<usize>) -> String {
        range
            .map(|n| ["line ", &n.to_string(), "\n"].concat())
            .collect()
    }

    #[test]
    fn a_text_the_two_ends_cover_is_kept_whole() {
        let text = lines(0..30);
        assert_eq!(ends(&text, true), (text, false, None));
        let short = lines(0..3);
        assert_eq!(ends(&short, true), (short, false, None));
    }

    #[test]
    fn an_ordinary_text_keeps_only_its_first_lines() {
        let text = lines(0..100);
        let (first, cut, tail) = ends(&text, false);
        assert_eq!((first, cut, tail), (lines(0..HEAD_LINES), true, None));
    }

    /// A turn that outgrew its line keeps less, in stages; the last takes
    /// the arguments of a call a broken stream delivered too, and only the
    /// bytes it counted are left of them.
    #[test]
    fn the_last_stage_of_a_shrink_drops_the_arguments_of_a_broken_call() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/trace-record.jsonl");
        let golden = std::fs::read_to_string(path).unwrap();
        let line: TraceLine = golden
            .lines()
            .filter_map(|line| serde_json::from_str::<TraceLine>(line).ok())
            .find(|line| matches!(&line.entry, TraceEntry::Turn { run, .. } if run == "r8"))
            .expect("the golden record's broken-stream turn");
        let TraceEntry::Turn { body, .. } = line.entry else {
            unreachable!("found as a turn");
        };
        let mut body: TurnBody = serde_json::from_value(body).unwrap();
        let broke = |body: &TurnBody| {
            body.log
                .requests
                .iter()
                .find_map(|request| request.broke.clone())
                .expect("the request that broke")
        };
        assert_eq!(broke(&body).calls[0].args, r#"{"KEY": "VALUE"}"#);
        body.shrink(SHRINK_STAGES - 1);
        let after = broke(&body);
        assert_eq!(after.calls[0].args, "");
        assert_eq!(after.calls[0].bytes, 16, "what arrived is still counted");
        assert_eq!(after.code.as_deref(), Some("invalid_tool_call"));
    }

    #[test]
    fn a_long_text_keeps_its_first_and_its_last_lines_and_counts_the_rest() {
        let text = lines(0..100);
        let (first, cut, tail) = ends(&text, true);
        assert!(cut);
        assert_eq!(first, lines(0..HEAD_LINES));
        let tail = tail.expect("a tail");
        assert_eq!(tail.text, lines(100 - HEAD_LINES..100));
        assert_eq!(tail.skipped, text.len() - first.len() - tail.text.len());
        // Read back it is the two ends and a line between.
        let joined = joined(first, Some(tail));
        assert!(joined.starts_with("line 0\n"));
        assert!(joined.contains("bytes not kept"));
        assert!(joined.ends_with("line 99\n"));
        assert!(!joined.contains("line 50\n"));
    }

    #[test]
    fn the_last_lines_are_cut_by_bytes_as_the_first_are() {
        let long_line = format!("{}\n", "x".repeat(HEAD_BYTES * 3));
        let text = format!("{}{long_line}", lines(0..30));
        let (_, cut, tail) = ends(&text, true);
        assert!(cut);
        let tail = tail.expect("a tail");
        assert_eq!(tail.text.len(), HEAD_BYTES);
        assert!(tail.text.ends_with("x\n"));
        // And on a character boundary.
        let wide = format!("{}{}\n", lines(0..30), "é".repeat(HEAD_BYTES));
        let (_, _, tail) = ends(&wide, true);
        assert!(tail
            .expect("a tail")
            .text
            .chars()
            .all(|c| c == 'é' || c == '\n'));
    }

    #[test]
    fn a_secret_is_scrubbed_before_either_end_is_cut() {
        let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
        let text = format!("{}{key}\n", lines(0..100));
        let (first, _, tail) = ends(&text, true);
        let tail = tail.expect("a tail");
        assert!(
            !first.contains(&key) && !tail.text.contains("A1b2C3d4"),
            "{tail:?}"
        );
    }
}
