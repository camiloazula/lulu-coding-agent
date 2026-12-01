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
//! - text, a thought and a rejected draft keep their first lines;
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

use super::record::{AsideLog, ChangeLog, Placed, TraceLog};
use super::sent::Kept;
use super::{steps_of, CallRef, NodeId, StepRef, Unplaced};
use crate::sent::Version;
use crate::turn::{Block, Failure, Progress, ToolStatus, Transcript, UserMessage};
use crate::TurnIncomplete;

/// The version of a turn's body this build writes and reads: a body of
/// another is a turn with no record.
pub const RECORD_SCHEMA: u32 = 1;

/// How much of a text the record keeps: its first lines, up to these.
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

/// One call as the record keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CallRec {
    call_id: String,
    name: String,
    label: ToolLabel,
    /// `None`: not kept (past [`ARGS_BYTES`]).
    args: Option<Value>,
    status: ToolStatus,
    result: Option<String>,
    /// Some of the result was not kept.
    cut: bool,
    spill: Option<String>,
    /// What a call that settled without its output printed, first lines.
    partial: Option<String>,
    elapsed_ms: Option<u64>,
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
    },
    Thinking {
        text: String,
        cut: bool,
        elapsed_ms: Option<u64>,
    },
    Draft {
        text: String,
        cut: bool,
        capability: String,
        reason: String,
        continues: bool,
    },
    Call(CallRec),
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
    log: TraceLog<u64>,
    counts: Vec<LineCount>,
}

/// What happened after a turn ended, before the next began.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AfterBody {
    schema: u32,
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
        let mut lines = Vec::new();
        let mut kept: Vec<Option<(String, u64)>> = Vec::new();
        let mut written = HashSet::new();
        for (turn, run) in runs.iter().enumerate().take(transcript.turn_count()) {
            if let Some((last, Some((last_run, _)))) = turn
                .checked_sub(1)
                .map(|last| (last, kept.get(last).cloned().flatten()))
            {
                lines.extend(
                    transcript
                        .record_after(last, &last_run, (0, 0))
                        .map(|(line, _)| line),
                );
            }
            let known = kept.clone();
            let Some((line, refs, base)) =
                transcript.record_turn(turn, run, &|at| known.get(at).cloned().flatten())
            else {
                kept.push(None);
                continue;
            };
            for version in refs {
                if written.insert(version) {
                    lines.push(transcript.version_line(version));
                }
            }
            lines.push(line);
            kept.push(Some(((*run).to_string(), base)));
        }
        // As written to disk and read again.
        let lines = lines
            .iter()
            .filter_map(|line| serde_json::to_string(line).ok())
            .filter_map(|line| serde_json::from_str(&line).ok())
            .collect();
        Self::read(&TraceFile { lines, skipped: 0 })
    }

    /// Whether the record holds a turn of `run`.
    #[must_use]
    pub fn holds(&self, run: &str) -> bool {
        self.turns.contains_key(run)
    }

    /// The versions the record holds.
    pub(crate) fn version_keys(&self) -> impl Iterator<Item = Version> + '_ {
        self.versions.keys().filter_map(|key| Version::parse(key))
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

/// The first lines of `text`, and whether any was cut.
fn head(text: &str) -> (String, bool) {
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

/// The path a spilled result names, when it does: the tool cache's file.
fn spill_of(result: &str) -> Option<String> {
    result
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | ','))
        .find(|token| {
            token.contains("/tool-cache/")
                && std::path::Path::new(token.trim_end_matches(['.', ';', ':']))
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        })
        .map(|token| token.trim_end_matches(['.', ';', ':']).to_string())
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

fn call_rec(block: &Block) -> Option<CallRec> {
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
        status: *status,
        result: result_kept,
        cut,
        spill: result.as_deref().and_then(spill_of),
        partial: (!progress.text.is_empty()).then(|| head(&progress.text).0),
        elapsed_ms: *elapsed_ms,
    })
}

fn call_block(rec: CallRec) -> (Block, NotKept) {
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
            status: rec.status,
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
    /// may point at. `None` for a turn that has not ended.
    pub(crate) fn record_turn(
        &self,
        turn: usize,
        run: &str,
        runs: &impl Fn(usize) -> Option<(String, u64)>,
    ) -> Option<(TraceLine, Vec<Version>, u64)> {
        let mark = self.marks.get(turn)?;
        let ended = mark.ended?;
        let view = self.turn_view(turn)?;
        let base = mark.log.own_ids().into_iter().map(|id| id.0).min()?;
        let answered = view.done && view.problem.is_none();
        let last_step = view
            .blocks
            .iter()
            .rposition(|block| matches!(block, Block::ToolCall { .. } | Block::Steps { .. }))
            .map_or(0, |at| at + 1);
        let answer_texts = view.blocks[last_step..]
            .iter()
            .filter(|block| matches!(block, Block::Text { .. }))
            .count();
        let by_reference = answered && answer_texts == 1;
        let blocks = view
            .blocks
            .iter()
            .enumerate()
            .map(|(at, block)| match block {
                Block::UserBar { verb_len, .. } => BlockRec::You {
                    verb_len: *verb_len,
                },
                Block::Text { .. } if by_reference && at >= last_step => BlockRec::Answer,
                Block::Text { text } => {
                    let (text, cut) = head(text);
                    BlockRec::Text { text, cut }
                }
                Block::Thinking { text, elapsed_ms } => {
                    let (text, cut) = head(text);
                    BlockRec::Thinking {
                        text,
                        cut,
                        elapsed_ms: *elapsed_ms,
                    }
                }
                Block::RejectedDraft {
                    text,
                    capability,
                    reason,
                    continues,
                } => {
                    let (text, cut) = head(text);
                    BlockRec::Draft {
                        text,
                        cut,
                        capability: capability.clone(),
                        reason: head(reason).0,
                        continues: *continues,
                    }
                }
                Block::ToolCall { .. } => {
                    call_rec(block).map_or(BlockRec::AgentGone, BlockRec::Call)
                }
                Block::Steps { steps } => BlockRec::Steps {
                    steps: steps.iter().filter_map(call_rec).collect(),
                },
                Block::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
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
        let mut refs: Vec<Version> = Vec::new();
        let mut seen = HashSet::new();
        for sent in log
            .requests
            .iter()
            .filter_map(|request| request.sent.as_ref())
            .chain(log.prompts.iter().map(|prompt| &prompt.refs))
        {
            refs.extend(sent.versions().filter(|version| seen.insert(*version)));
        }
        let counts = self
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
        let body = TurnBody {
            schema: RECORD_SCHEMA,
            wall_ms: ms_since_epoch(mark.wall),
            elapsed_ms: ms(mark.began, ended),
            message: mark.message.is_some(),
            runs: table.into_inner(),
            blocks,
            log,
            counts,
        };
        let line = TraceLine::new(TraceEntry::Turn {
            run: run.to_string(),
            refs: refs.iter().map(ToString::to_string).collect(),
            body: serde_json::to_value(&body).ok()?,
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
    /// clock and how long it ran), as a line of that run, and taken out of
    /// the turn: a session read back takes no turn before this one, so what
    /// happened before it is placed after the last turn it saved.
    pub(crate) fn record_before(
        &mut self,
        turn: usize,
        last: &(String, u64, u64),
    ) -> Option<TraceLine> {
        let origin = self.wall_at(self.marks.get(turn)?.began);
        let mark = self.marks.get_mut(turn)?;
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
        mark.log.changes.retain(|change| !before(change.placed));
        mark.log.asides.retain(|aside| !before(aside.placed));
        let body = AfterBody {
            schema: RECORD_SCHEMA,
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
        for after in record.after.get(run).into_iter().flatten() {
            let Ok(after) = serde_json::from_value::<AfterBody>(after.clone()) else {
                continue;
            };
            if after.schema != RECORD_SCHEMA {
                continue;
            }
            log.changes.extend(after.changes);
            log.asides.extend(after.asides);
            for (what, count) in after.unplaced {
                log.unplaced.insert(what, count);
            }
        }
        // Its node ids: as many as it gave out, after every id given now.
        let own = log.own_ids();
        let (Some(min), Some(max)) = (
            own.iter().map(|id| id.0).min(),
            own.iter().map(|id| id.0).max(),
        ) else {
            return false;
        };
        let old_base = body.runs[0].base.min(min);
        // The gaps between turns' ids stay as they were, so a session read
        // back in order gives its nodes the ids they had.
        let shift = self
            .restored
            .values()
            .max_by_key(|restored| restored.turn)
            .map(|last| i128::from(last.new_base) - i128::from(last.old_base));
        let new_base = shift
            .and_then(|shift| u64::try_from(i128::from(old_base) + shift).ok())
            .filter(|base| *base > self.node_ids)
            .unwrap_or(self.node_ids + 1);
        self.node_ids = new_base + (max - old_base);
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
            Some(NodeId(to.new_base + id.0.checked_sub(base)?))
        };
        let own_node = |id: NodeId| NodeId(new_base + id.0.saturating_sub(old_base));
        log.renumber(&own_node, &sent_node, &turn_of);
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
        let text = |text: String, was_cut: bool, at: usize, cut: &mut Vec<(usize, NotKept)>| {
            if was_cut {
                cut.push((
                    at,
                    NotKept {
                        text: true,
                        ..NotKept::default()
                    },
                ));
            }
            text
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
                BlockRec::Text { text: t, cut: c } => Block::Text {
                    text: text(t, c, at, &mut cut),
                },
                BlockRec::Thinking {
                    text: t,
                    cut: c,
                    elapsed_ms,
                } => Block::Thinking {
                    text: text(t, c, at, &mut cut),
                    elapsed_ms,
                },
                BlockRec::Draft {
                    text: t,
                    cut: c,
                    capability,
                    reason,
                    continues,
                } => Block::RejectedDraft {
                    text: text(t, c, at, &mut cut),
                    capability,
                    reason,
                    continues,
                },
                BlockRec::Call(rec) => {
                    let (block, not_kept) = call_block(rec);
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
        self.pending_blocks.extend(blocks);
        self.marks.push(super::super::transcript::Mark {
            start,
            message: message.filter(|_| body.message),
            began,
            ended: Some(began + Duration::from_millis(body.elapsed_ms)),
            saved: false,
            wall: SystemTime::UNIX_EPOCH + Duration::from_millis(body.wall_ms),
            log,
            not_kept,
        });
        self.live.streaming = false;
        true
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
