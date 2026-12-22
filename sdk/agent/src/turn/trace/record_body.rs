//! What one line of a session's trace record holds of a turn: [`Recorded`] and
//! the record types beneath it, and how a turn's blocks and log are trimmed to
//! fit it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use capabilities_core::{TraceEntry, TraceFile};
use model::ToolLabel;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::{AsideLog, ChangeLog, TraceLog};
use super::saved::{spill_of, RecordWriter};
use super::Unplaced;
use crate::conversation::sent::Version;
use crate::turn::{Block, Failure, Progress, ToolStatus, Transcript};
use crate::{present, TurnIncomplete};

mod thought;
pub(super) use thought::{keep_thought, thought_in, whole_cost};
pub use thought::{WHOLE_THOUGHTS_BUDGET, WHOLE_THOUGHT_BYTES};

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
    pub(super) turn: usize,
    pub(super) old_base: u64,
    pub(super) new_base: u64,
}

/// A turn a record refers to: its run, and the lowest node id it gave out
/// when it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RunRef {
    pub(super) run: String,
    pub(super) base: u64,
}

/// The last lines of a text the record kept the first lines of, when the
/// two do not meet: `skipped` bytes lie between them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct BodyTail {
    text: String,
    skipped: usize,
}

/// One call as the record keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct CallRec {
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
pub(super) enum BlockRec {
    You {
        verb_len: Option<usize>,
    },
    /// The turn's answer: the transcript's.
    Answer,
    Text {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<BodyTail>,
    },
    Thinking {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<BodyTail>,
        /// The version line that holds the thought whole, when the record
        /// keeps it so ([`thought`]), and how long the redacted thought was
        /// before the first [`PIECE_BYTES`] of it were kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole_of: Option<usize>,
        elapsed_ms: Option<u64>,
    },
    Draft {
        text: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<BodyTail>,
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
pub(super) struct LineCount {
    pub(super) call: String,
    pub(super) nth: usize,
    pub(super) lines: Option<(usize, usize)>,
}

/// A turn's body in the record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TurnBody {
    pub(super) schema: u32,
    /// When it began, in milliseconds since the Unix epoch.
    pub(super) wall_ms: u64,
    pub(super) elapsed_ms: u64,
    /// It opened with your message (a `/retry` does not).
    pub(super) message: bool,
    /// The turns it refers to, itself first.
    pub(super) runs: Vec<RunRef>,
    pub(super) blocks: Vec<BlockRec>,
    /// How many of `blocks` are the turn's own, when some follow its end
    /// (your `!cmd`, printed once it was over): read back, those stay out of
    /// its work even when it has no footer to say where it ended. Absent
    /// when every block is its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) body: Option<usize>,
    pub(super) log: TraceLog<u64>,
    pub(super) counts: Vec<LineCount>,
    /// What the turn spent, written for a turn whose blocks have no footer
    /// of their own (it failed, was cancelled or ended incomplete): the sum
    /// of its requests' tokens, which the footer would have said. Read back
    /// it is not drawn: only whoever reads the record sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stats: Option<StatsRec>,
}

/// The tokens and time of a turn that ended without a footer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct StatsRec {
    pub(super) in_tok: u32,
    pub(super) out_tok: u32,
    /// Requests that ended without the server reporting their tokens, which
    /// `in_tok` and `out_tok` leave out.
    pub(super) unreported: usize,
    pub(super) elapsed_ms: u64,
}

/// What happened after a turn ended, before the next began.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct AfterBody {
    pub(super) schema: u32,
    /// Its node ids are another launch's (what happened before a resumed
    /// session's first turn): read back, they take new ones.
    #[serde(default)]
    pub(super) foreign: bool,
    pub(super) changes: Vec<ChangeLog<u64>>,
    pub(super) asides: Vec<AsideLog<u64>>,
    pub(super) unplaced: BTreeMap<Unplaced, u32>,
}

/// A session's trace record read back, for [`Transcript::replay_recorded`].
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    pub(super) turns: HashMap<String, (Vec<String>, Value)>,
    pub(super) after: HashMap<String, Vec<Value>>,
    pub(super) versions: HashMap<String, Value>,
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
pub(super) fn head(text: &str) -> (String, bool) {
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
                let end = line.floor_char_boundary(HEAD_BYTES.min(line.len()));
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
                start = text.ceil_char_boundary(text.len() - HEAD_BYTES.min(line.len()));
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
pub(super) fn ends(text: &str, with_tail: bool) -> (String, bool, Option<BodyTail>) {
    let mut whole = text.to_string();
    redaction::scrub_text(&mut whole);
    ends_scrubbed(&whole, with_tail)
}

/// [`ends`] of a text already redacted.
fn ends_scrubbed(whole: &str, with_tail: bool) -> (String, bool, Option<BodyTail>) {
    let (first, cut) = first_lines(whole);
    if !with_tail || !cut {
        return (first, cut, None);
    }
    let rest = &whole[first.len()..];
    let last = last_lines(rest);
    let skipped = rest.len() - last.len();
    if skipped == 0 {
        return (whole.to_string(), false, None);
    }
    (
        first,
        true,
        Some(BodyTail {
            text: last.to_string(),
            skipped,
        }),
    )
}

/// The text a record's ends make when read back: the first lines, a line
/// saying how much lies between, and the last lines.
pub(super) fn joined(head: String, tail: Option<BodyTail>) -> String {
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

pub(super) fn call_rec(block: &Block, is_spill: &dyn Fn(&str) -> bool) -> Option<CallRec> {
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

pub(super) fn call_block(mut rec: CallRec) -> (Block, NotKept) {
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
pub(super) const SHRINK_STAGES: u32 = 7;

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
    pub(super) fn shrink(&mut self, stage: u32) {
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

    /// The version lines that hold the turn's thoughts whole, once each.
    pub(super) fn thought_keys(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.blocks
            .iter()
            .filter_map(|block| match block {
                BlockRec::Thinking { whole, .. } => whole.clone(),
                _ => None,
            })
            .filter(|key| seen.insert(key.clone()))
            .collect()
    }

    /// Every version the turn's requests and Prompt nodes refer to, once.
    pub(super) fn refs(&self) -> Vec<Version> {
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

pub(super) fn ms(from: Instant, to: Instant) -> u64 {
    u64::try_from(to.saturating_duration_since(from).as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
