//! A turn's trace kept on disk (`docs/design/sessions.md`, "What a turn did
//! is kept beside the transcript"): what [`Transcript::trace`] needs to draw
//! a turn again as it ran, written as one line of the session's trace record
//! when the turn ends ([`RecordWriter`]), and read back into the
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
//! - text and a rejected draft keep their first lines; those a request
//!   whose stream broke during a call wrote keep their last too
//!   ([`BodyTail`]), since the end of what it wrote is what says whether it was
//!   whole;
//! - a thought keeps its first lines and its last, and, when its request
//!   was stopped by the run, ended at the length limit or broke, or it is long
//!   ([`WHOLE_THOUGHT_BYTES`]), the thought itself (its first
//!   [`PIECE_BYTES`], redacted) as a version line of its own, which the turn
//!   refers to and which goes with it when the record is trimmed: what a
//!   thought that looped or ran on can be diagnosed from;
//! - a call's arguments are kept up to [`ARGS_BYTES`](super::ARGS_BYTES),
//!   its result as its envelope with each text cut to its first lines (its
//!   size, status and exit code read the same) and an edit's file before and
//!   after dropped (its line counts are kept), with the path of its spill
//!   when it has one;
//! - what a request was sent is kept by version, each text once a record
//!   ([`TraceEntry::Version`]), a piece past [`PIECE_BYTES`] not kept.
//!
//! [`NotKept`]: super::NotKept
//! [`BodyTail`]: super::record_body::BodyTail
//! [`WHOLE_THOUGHT_BYTES`]: super::record_body::WHOLE_THOUGHT_BYTES

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::time::{Instant, SystemTime};

use capabilities_core::{TraceEntry, TraceLine};
use model::StopReason;
use serde_json::Value;

use super::record::{AsideLog, ChangeLog, PartKind, PartLog, Placed, TraceLog};
use super::record_body::{
    call_rec, ends, head, keep_thought, ms, AfterBody, BlockRec, LineCount, Recorded, RunRef,
    StatsRec, TurnBody, PIECE_BYTES, RECORD_SCHEMA, SHRINK_STAGES, TURN_MAX_BYTES,
    WHOLE_THOUGHT_BYTES,
};
use super::record_parts::RequestLog;
use crate::conversation::sent::Version;
use crate::run::{SAMPLE_CHARS, TOP_LINE_CHARS};
use crate::turn::turns::TurnMark;
use crate::turn::{Block, Transcript, TurnView};
use crate::{RequestEnding, WatchReport};

/// A request whose stream broke during a call: what it wrote keeps its last
/// lines too.
fn broke(request: &RequestLog) -> bool {
    request.broke.is_some()
}

/// A request that ended badly: the run stopped its stream, the engine's
/// length limit ended it or its stream broke. A thought it wrote is kept
/// whole, to say why.
fn ended_badly(request: &RequestLog) -> bool {
    request.ending == Some(RequestEnding::Stopped)
        || request.stop == Some(StopReason::MaxTokens)
        || broke(request)
}

/// The blocks (by place in `blocks`) that a request `wanted` wrote: a text,
/// a thought or a rejected draft the log's parts of that request pair with,
/// kind by kind, as [`Transcript::request_text`] pairs them. Where the parts
/// and the blocks do not count the same, none: a record keeps less, never the
/// wrong block's tail.
fn blocks_of_requests(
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
                .any(|part| part.request.is_some_and(|n| numbers.contains(&n)))
            {
                found.insert(at);
            }
        }
    }
    found
}

/// The path a spilled result names, when it does: a word of it the session
/// layout says is one of its spills (`is_spill`).
pub(super) fn spill_of(result: &str, is_spill: &dyn Fn(&str) -> bool) -> Option<String> {
    result
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | '(' | ')' | ','))
        .map(|token| token.trim_end_matches(['.', ';', ':']))
        .find(|token| is_spill(token))
        .map(str::to_string)
}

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

/// What a report keeps of the model's own words (the line said most, the
/// start of a loop), redacted; a text cut at `limit` characters loses its last
/// word, which the cut may have split.
fn scrub_cut(text: &mut String, limit: usize) {
    let cut = text.chars().count() >= limit;
    redaction::scrub_text(text);
    if cut {
        let end = text.trim_end().rfind(char::is_whitespace).unwrap_or(0);
        text.truncate(end);
    }
}

/// `report` with what it quotes of the model redacted.
fn scrub_report(report: &mut WatchReport) {
    for view in [&mut report.thinking, &mut report.text]
        .into_iter()
        .flatten()
    {
        if let Some(top) = &mut view.top_line {
            scrub_cut(&mut top.text, TOP_LINE_CHARS);
        }
    }
    if let Some(found) = &mut report.fired {
        scrub_cut(&mut found.sample, SAMPLE_CHARS);
    }
}

fn ms_since_epoch(wall: SystemTime) -> u64 {
    wall.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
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
            .and_then(|last| record_before(transcript, turn, last));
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
        let Some(recorded) = record_turn(
            transcript,
            turn,
            run,
            &|at| runs.get(at).cloned().flatten(),
            &is_spill,
            before_moved,
        ) else {
            return lines;
        };
        lines.extend(
            recorded
                .versions
                .into_iter()
                .map(|version| version_line(transcript, version)),
        );
        lines.extend(recorded.thoughts);
        lines.push(recorded.line);
        if self.runs.len() <= turn {
            self.runs.resize(turn + 1, None);
        }
        self.runs[turn] = Some((run.to_string(), recorded.base));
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
        match record_after(transcript, last, &run, told) {
            Some((line, now)) => {
                self.told = Some((last, now));
                vec![line]
            }
            None => Vec::new(),
        }
    }
}

/// What the record keeps of one turn that ended.
struct TurnLines {
    /// The turn's own line.
    line: TraceLine,
    /// The versions of what its requests were sent, which its line refers to.
    versions: Vec<Version>,
    /// The thoughts it keeps whole, each a version line its line refers to.
    thoughts: Vec<TraceLine>,
    /// The lowest node id it gave out.
    base: u64,
}

/// The record of turn `turn` (from 0), which ended, as the line a
/// session's trace record keeps for run `run`, and the versions it
/// refers to. `runs` names the turns of this conversation already
/// recorded (their run and lowest node id), which a request's origins
/// may point at; `is_spill` says which word of a result is the path of
/// its spill (the session layout's). `None` for a turn that has not
/// ended. A turn whose line would be past [`TURN_MAX_BYTES`] keeps less
/// ([`TurnBody::shrink`]), and its pages say what was not kept.
fn record_turn(
    transcript: &Transcript,
    turn: usize,
    run: &str,
    runs: &impl Fn(usize) -> Option<(String, u64)>,
    is_spill: &dyn Fn(&str) -> bool,
    before_moved: bool,
) -> Option<TurnLines> {
    let mark = transcript.marks.get(turn)?;
    let ended = mark.ended?;
    let view = transcript.turn_view(turn)?;
    let base = mark.log.own_ids().into_iter().map(|id| id.0).min()?;
    let (blocks, thoughts) = block_recs(&view, &mark.log, is_spill);
    let (mut log, runs_named) = saved_log(mark, turn, run, base, runs, before_moved);
    let counts = line_counts_of(transcript, turn);
    let elapsed_ms = ms(mark.began, ended);
    let stats = unfooted_stats(&blocks, &mark.log, elapsed_ms);
    if log.totals.is_none() {
        log.totals = Some(mark.log.tokens());
    }
    let body = TurnBody {
        schema: RECORD_SCHEMA,
        wall_ms: ms_since_epoch(mark.wall),
        elapsed_ms,
        message: mark.message.is_some(),
        runs: runs_named,
        blocks,
        body: Some(view.body).filter(|body| *body < view.blocks.len()),
        log,
        counts,
        stats,
    };
    let (line, versions) = turn_line(body, run)?;
    let thoughts = thoughts
        .into_iter()
        .map(|(key, text)| {
            TraceLine::new(TraceEntry::Version {
                key: key.to_string(),
                body: Value::String(text),
            })
        })
        .collect();
    Some(TurnLines {
        line,
        versions,
        thoughts,
        base,
    })
}

/// The blocks of `view` as the record keeps them: the answer by reference
/// when it is the one text after the work, the rest bounded, a block `log`
/// says a broken stream wrote with its last lines too, and a thought with its
/// last lines whatever wrote it. With them, the thoughts kept whole, each
/// once by its version.
fn block_recs(
    view: &TurnView<'_>,
    log: &TraceLog,
    is_spill: &dyn Fn(&str) -> bool,
) -> (Vec<BlockRec>, Vec<(Version, String)>) {
    let answered = view.done && view.problem.is_none();
    // Where the answer begins: the one rule of the turn's work.
    let last_step = view.blocks.len() - view.after_work().len();
    let answer_texts = view.blocks[last_step..]
        .iter()
        .filter(|block| matches!(block, Block::Text { .. }))
        .count();
    let by_reference = answered && answer_texts == 1;
    let tailed = blocks_of_requests(&view.blocks, log, broke);
    let kept_whole = blocks_of_requests(&view.blocks, log, ended_badly);
    let mut thoughts: Vec<(Version, String)> = Vec::new();
    let recs = view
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
                let whole = kept_whole.contains(&at) || text.len() >= WHOLE_THOUGHT_BYTES;
                let kept = keep_thought(text, whole);
                let key = kept.whole.map(|(key, body)| {
                    if !thoughts.iter().any(|(known, _)| *known == key) {
                        thoughts.push((key, body));
                    }
                    key.to_string()
                });
                BlockRec::Thinking {
                    text: kept.text,
                    cut: kept.cut,
                    tail: kept.tail,
                    whole: key,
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
    (recs, thoughts)
}

/// `mark`'s log in milliseconds from the turn's start, its requests'
/// origins named by run (turn `turn` is run `run`, whose lowest id is
/// `base`; `runs` names the others), what came before it left out when it
/// was `before_moved`, and its heads scrubbed; with the runs it names.
fn saved_log(
    mark: &TurnMark,
    turn: usize,
    run: &str,
    base: u64,
    runs: &impl Fn(usize) -> Option<(String, u64)>,
    before_moved: bool,
) -> (TraceLog<u64>, Vec<RunRef>) {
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
    for report in log
        .requests
        .iter_mut()
        .filter_map(|request| request.watch.as_deref_mut())
    {
        scrub_report(report);
    }
    (log, table.into_inner())
}

/// The line counts of turn `turn`'s calls, by call and by nth.
fn line_counts_of(transcript: &Transcript, turn: usize) -> Vec<LineCount> {
    let mut counts: Vec<LineCount> = transcript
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
    counts.sort_by(|first, second| (&first.call, first.nth).cmp(&(&second.call, second.nth)));
    counts
}

/// What the turn spent, for a turn whose `blocks` have no footer.
fn unfooted_stats(blocks: &[BlockRec], log: &TraceLog, elapsed_ms: u64) -> Option<StatsRec> {
    // A turn that failed, was cancelled or ended incomplete has no `Done`,
    // so no footer and no totals: its requests' tokens are what it spent,
    // and the record says so (a failed turn can be the one that spent
    // millions).
    let footed = blocks
        .iter()
        .any(|block| matches!(block, BlockRec::Stats { .. }));
    (!footed).then(|| {
        let (in_tok, out_tok) = log.tokens();
        StatsRec {
            in_tok,
            out_tok,
            unreported: log.unreported(),
            elapsed_ms,
        }
    })
}

/// `body` as the line of run `run`, shrunk until it fits, and the versions
/// it refers to.
fn turn_line(mut body: TurnBody, run: &str) -> Option<(TraceLine, Vec<Version>)> {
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
        refs: refs
            .iter()
            .map(ToString::to_string)
            .chain(body.thought_keys())
            .collect(),
        body: value,
    });
    Some((line, refs))
}

/// What happened after turn `turn` ended that the record has not been
/// told (beyond the first `changes` changes and `asides` asides placed
/// after it), as a line of run `run`; with how many of each it has been
/// told now. `None` when nothing new happened.
fn record_after(
    transcript: &Transcript,
    turn: usize,
    run: &str,
    told: (usize, usize),
) -> Option<(TraceLine, (usize, usize))> {
    let mark = transcript.marks.get(turn)?;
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
/// ([`record_turn`]'s `before_moved`): a session read back takes
/// no turn before this one, so what happened before it is placed after
/// the last turn it saved.
fn record_before(
    transcript: &Transcript,
    turn: usize,
    last: &(String, u64, u64),
) -> Option<TraceLine> {
    let origin = transcript.clock.wall_at(transcript.marks.get(turn)?.began);
    let mark = transcript.marks.get(turn)?;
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

/// What `version` is, as a version line of a trace record: not kept
/// (`null`) past [`PIECE_BYTES`], or when the reducer let it go, and a
/// page says so.
fn version_line(transcript: &Transcript, version: Version) -> TraceLine {
    let body = transcript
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
