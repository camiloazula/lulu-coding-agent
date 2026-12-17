//! The calls of the turn's steps as the reducer follows them: started,
//! announced by a permission request, settled without their own end, renamed
//! by a question or a rewrite, and what their work has come to: a step from
//! its start to its end. (What a step says, its words and the folds it is
//! drawn in, is `steps.rs`'s.)
//!
//! Folding reads and searches (design spec §9.6): [`super::FOLD_AT`] or more
//! in a row are one [`Block::Steps`].
//!
//! A consumer that cannot redraw what it printed does not take a settled read
//! at once: it waits in [`Transcript::held`], where the run may still add to
//! it (the turn is running and nothing else has started, or the step running
//! now has the same verb). Anything else releases the run: three or more as
//! one fold, fewer one block each. A consumer that can redraw folds a whole
//! transcript at once with [`super::steps::fold_runs`].

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use capabilities_core::ToolIdentity;
use model::ToolLabel;
use serde_json::Value;

use super::steps::{self, Verb};
use super::trace::NodeStatus;
use super::{Block, Progress, Tally, ToolStatus, Transcript, UnfinishedStep};
use crate::{present, Held};

/// The turn's calls, by call id, and the work they have done.
#[derive(Debug, Default)]
pub(super) struct StepCalls {
    pub(super) started: HashMap<String, Started>,
    /// Calls announced by their permission request whose start has not come.
    pub(super) announced: HashMap<String, Unstarted>,
    pub(super) settled: HashSet<String>,
    /// What the turn's work has come to so far, counted as its steps settle:
    /// the footer says it ([`super::Block::Stats`]).
    pub(super) work: Tally,
    /// The model's own label and arguments of a started call a question or
    /// a rewrite renamed, until a rewrite says a hook changed them.
    pub(super) models_own: HashMap<String, (ToolLabel, Value)>,
}

/// A tool call as its `ToolStart` named it (design spec §9.6).
#[derive(Debug, Clone)]
pub struct Started {
    pub name: String,
    pub label: ToolLabel,
    pub args: Value,
    /// When the call started; its time counts from here.
    pub at: Instant,
}

/// What a call is before its start arrives: its tool, its label and its
/// arguments, for a step settled (denied, stopped) or announced by its
/// permission request before then.
#[derive(Debug, Clone)]
pub struct Unstarted {
    pub name: String,
    pub label: ToolLabel,
    pub args: Value,
    /// When the call was announced (its permission request arrived): its
    /// time counts from here, and a stop settles the calls in this order
    /// among the started ones. `None` for a call settled at once.
    pub since: Option<Instant>,
}

impl Unstarted {
    #[must_use]
    pub fn new(name: String, label: ToolLabel, args: Value) -> Self {
        Self {
            name,
            label,
            args,
            since: None,
        }
    }
}

impl Transcript {
    /// Whether `call_id` was settled without its own end (denied, stopped, or
    /// ended without a result): a start or an end for it changes nothing.
    #[must_use]
    pub fn is_settled(&self, call_id: &str) -> bool {
        self.calls.settled.contains(call_id)
    }

    /// The call `call_id` as its `ToolStart` named it, while it has not ended.
    #[must_use]
    pub fn started(&self, call_id: &str) -> Option<&Started> {
        self.calls.started.get(call_id)
    }

    /// Every call started and not yet ended.
    pub fn started_calls(&self) -> impl Iterator<Item = (&String, &Started)> {
        self.calls.started.iter()
    }

    /// Put the start of `call_id` at `at` (a frontend's test harness, or a
    /// call announced by its permission request whose own start arrived).
    pub fn set_started_at(&mut self, call_id: &str, at: Instant) {
        if let Some(call) = self.calls.started.get_mut(call_id) {
            call.at = at;
        }
    }

    /// Record a call as started without a block: the frontend drew it itself.
    pub fn record_started(&mut self, call_id: String, started: Started) {
        self.calls.started.insert(call_id, started);
    }

    /// How long `call_id` has run, if it has started and not ended.
    #[must_use]
    pub fn running_ms(&self, call_id: &str) -> Option<u64> {
        self.calls
            .started
            .get(call_id)
            .map(|call| self.clock.elapsed_ms(call.at))
    }

    // ------------------------------------------------------------------
    // Steps.

    pub(super) fn start_step(
        &mut self,
        name: &str,
        label: &ToolLabel,
        args: &Value,
        call_id: &str,
    ) {
        // A step still running (calls in parallel) stays live.
        self.park_running_step();
        self.flush_active();
        // The text before a call is no longer the start of an answer.
        self.reply_so_far.copy_continues = false;
        // A call announced by its permission request has started.
        self.calls.announced.remove(call_id);
        self.trace_call_started(call_id, name, label);
        self.calls.started.insert(
            call_id.to_string(),
            Started {
                name: name.to_string(),
                label: label.clone(),
                args: args.clone(),
                at: self.clock.now(),
            },
        );
        self.active_block = Some(Block::ToolCall {
            call_id: call_id.to_string(),
            name: name.to_string(),
            label: label.clone(),
            args: args.clone(),
            status: ToolStatus::Running,
            result: None,
            progress: Progress::default(),
            elapsed_ms: None,
        });
    }

    /// A running step printed `chunk`: it joins what the step shows, in the
    /// active block or among the steps kept running. A call that is not
    /// running (it ended, or never started) shows nothing of it.
    pub(super) fn progress_step(&mut self, call_id: &str, chunk: &str, spent: bool) {
        let running = self
            .running_steps
            .iter_mut()
            .chain(self.active_block.as_mut())
            .find(|step| step.is_running_step() && step.call_id() == Some(call_id));
        if let Some(Block::ToolCall { progress, .. }) = running {
            progress.text.push_str(chunk);
            progress.spent |= spent;
        }
    }

    /// A gate rewrote the arguments of `call_id`: the call is named by the
    /// arguments that would run, wherever it is held (started, announced by
    /// its permission request, running in the active block or pushed out of
    /// it). A call that is not live (it ended, or never started) is left.
    /// `rewritten`: a hook's rewrite said so (`ToolArgsRewritten`), not the
    /// question, which may come first with the same arguments.
    pub(super) fn rewrite_step(
        &mut self,
        call_id: &str,
        new_label: &ToolLabel,
        new_args: &Value,
        rewritten: bool,
    ) {
        self.trace_call_renamed(call_id, new_label);
        // The model's own arguments, before the question or a hook's rewrite
        // replaces them: kept until the rewrite says it, and then the trace
        // keeps both. A question with other arguments and no rewrite after
        // it renames the call and says nothing of a hook.
        let model = self
            .calls
            .started
            .get(call_id)
            .filter(|started| started.args != *new_args)
            .map(|started| (started.label.clone(), started.args.clone()));
        if let Some(model) = model {
            self.calls
                .models_own
                .entry(call_id.to_string())
                .or_insert(model);
        }
        if rewritten {
            if let Some((label, args)) = self
                .calls
                .models_own
                .remove(call_id)
                .filter(|(_, args)| args != new_args)
            {
                self.trace_call_rewritten(call_id, &label, &args, new_args);
            }
        }
        if let Some(started) = self.calls.started.get_mut(call_id) {
            started.label = new_label.clone();
            started.args = new_args.clone();
        }
        if let Some(announced) = self.calls.announced.get_mut(call_id) {
            announced.label = new_label.clone();
            announced.args = new_args.clone();
        }
        let running = self
            .running_steps
            .iter_mut()
            .chain(self.active_block.as_mut())
            .find(|step| step.is_running_step() && step.call_id() == Some(call_id));
        if let Some(Block::ToolCall { label, args, .. }) = running {
            *label = new_label.clone();
            *args = new_args.clone();
        }
    }

    pub(super) fn end_step(&mut self, call_id: &str, result: &str, held: Option<Held>) {
        // What the call's `ToolStart` said, taken before the active block is
        // borrowed mutably below.
        let started = self.calls.started.remove(call_id);
        // What it was before a question renamed it is no later call's.
        self.calls.models_own.remove(call_id);
        let elapsed_ms = started.as_ref().map(|tool| self.clock.elapsed_ms(tool.at));
        // What the run says of the call wins over what its text looks like:
        // a guard's refusal reads as a failure to the model, and is none.
        let status = held.map_or_else(|| status_of(result), ToolStatus::Held);
        // A call with a step to settle is one of the turn's steps; an end
        // with no start and no step is none.
        if let Some(name) = started
            .as_ref()
            .map(|tool| tool.name.clone())
            .or_else(|| self.step_name(call_id))
        {
            self.tally_step(&name, status, result);
        }
        let traced = match status {
            ToolStatus::Done => NodeStatus::Done,
            ToolStatus::Held(_) => NodeStatus::Held,
            _ => NodeStatus::Failed,
        };
        self.trace_call_ended(call_id, traced, Some(result), held, None);
        // Most of the time the active block is this call (serial execution).
        if let Some(Block::ToolCall {
            call_id: cid,
            name,
            label,
            status: state,
            result: slot,
            progress,
            elapsed_ms: block_elapsed,
            ..
        }) = &mut self.active_block
        {
            if cid == call_id {
                super::job::settle_label(name, label, result);
                *state = status;
                *slot = Some(result.to_string());
                if !keeps_partial(status, result) {
                    *progress = Progress::default();
                }
                *block_elapsed = elapsed_ms;
                self.flush_active();
                return;
            }
        }
        // The call left the active block when text or reasoning opened one of
        // its own, and waits running: it settles there and is taken once.
        if self.settle_running_step(call_id, status, result.to_string(), elapsed_ms) {
            return;
        }
        // Otherwise it lands as a settled step of its own, in the words its
        // `ToolStart` gave it.
        self.flush_active();
        if let Some(mut tool) = started {
            super::job::settle_label(&tool.name, &mut tool.label, result);
            self.pending_blocks.push(Block::ToolCall {
                call_id: call_id.to_string(),
                name: tool.name,
                label: tool.label,
                args: tool.args,
                status,
                result: Some(result.to_string()),
                progress: Progress::default(),
                elapsed_ms,
            });
        } else {
            // An end with no start has no words to show: the trace counts
            // it among what it could not place.
            tracing::warn!(%call_id, "a tool call ended that never started");
            self.count_unplaced(super::trace::Unplaced::CallEnd);
        }
    }

    /// The tool of the step `call_id` that has not settled yet: the active
    /// block's, or one kept running.
    fn step_name(&self, call_id: &str) -> Option<String> {
        self.running_steps
            .iter()
            .chain(self.active_block.as_ref())
            .find_map(|step| match step {
                Block::ToolCall {
                    call_id: id, name, ..
                } if id == call_id => Some(name.clone()),
                _ => None,
            })
    }

    /// One more step of the turn's work settled, as `status` with `result`:
    /// it counts, and so do the lines it changed when it is an edit or a new
    /// file that went through, read as [`TurnView`](super::TurnView) reads
    /// them.
    fn tally_step(&mut self, name: &str, status: ToolStatus, result: &str) {
        self.calls.work.steps += 1;
        if status != ToolStatus::Done {
            return;
        }
        let lines = ToolIdentity::parse(name)
            .and_then(|tool| present::file_change(tool, result))
            .map(|change| change.line_changes());
        if let Some((added, removed)) = lines {
            self.calls.work.added += added;
            self.calls.work.removed += removed;
        }
    }

    /// A step still running when text, reasoning or another step opens a
    /// block of its own leaves the active block for the running steps rather
    /// than being taken running: its `ToolEnd` takes it once, settled.
    pub(super) fn park_running_step(&mut self) {
        if matches!(&self.active_block, Some(block) if block.is_running_step()) {
            if let Some(step) = self.active_block.take() {
                self.running_steps.push(step);
            }
        }
    }

    /// The step `call_id` settled with `result` after `elapsed`, if it is one
    /// that was kept running: it leaves to be taken. `false` when no running
    /// step has that id.
    fn settle_running_step(
        &mut self,
        call_id: &str,
        status: ToolStatus,
        result: String,
        elapsed: Option<u64>,
    ) -> bool {
        let Some(at) = self
            .running_steps
            .iter()
            .position(|step| step.call_id() == Some(call_id))
        else {
            return false;
        };
        let mut step = self.running_steps.remove(at);
        if let Block::ToolCall {
            name,
            label,
            status: step_status,
            result: step_result,
            progress,
            elapsed_ms,
            ..
        } = &mut step
        {
            super::job::settle_label(name, label, &result);
            *step_status = status;
            if !keeps_partial(status, &result) {
                *progress = Progress::default();
            }
            *step_result = Some(result);
            *elapsed_ms = elapsed;
        }
        // Whatever is active closes first, so the step lands after it; a step
        // still running there stays live too.
        self.park_running_step();
        self.flush_active();
        self.pending_blocks.push(step);
        true
    }

    /// A call whose permission request came before its start: the frontend
    /// shows it already, and it is settled with the others if the turn stops
    /// or it is denied before its start arrives. Its time counts from `since`
    /// (now when `None`).
    pub fn announce(&mut self, call_id: &str, mut call: Unstarted) {
        call.since.get_or_insert_with(|| self.clock.now());
        self.calls.announced.insert(call_id.to_string(), call);
    }

    /// The call `call_id`, announced by its request, while it has not
    /// started.
    #[must_use]
    pub fn announced(&self, call_id: &str) -> Option<&Unstarted> {
        self.calls.announced.get(call_id)
    }

    /// Settle `call_id`'s step without its own end, as a failure that says
    /// `why` ([`UnfinishedStep::words`]): in the active block, among the
    /// running steps, or, when its start has not arrived yet, as a new step
    /// drawn from `unstarted` (or from the call announced by its request),
    /// timed from the request. A `ToolStart` or `ToolEnd` that arrives for it
    /// later changes nothing.
    pub fn settle_unfinished(
        &mut self,
        call_id: &str,
        why: UnfinishedStep,
        unstarted: Option<Unstarted>,
    ) {
        if !self.calls.settled.insert(call_id.to_string()) {
            return;
        }
        let announced = self.calls.announced.remove(call_id);
        self.calls.models_own.remove(call_id);
        let unstarted = unstarted.map(|mut call| {
            call.since = call
                .since
                .or(announced.as_ref().and_then(|seen| seen.since));
            call
        });
        let unstarted = unstarted.or(announced);
        if let Some(name) = self
            .step_name(call_id)
            .or_else(|| unstarted.as_ref().map(|call| call.name.clone()))
        {
            self.tally_step(&name, ToolStatus::Error, "");
        }
        self.trace_call_ended(
            call_id,
            NodeStatus::from(why),
            None,
            None,
            unstarted
                .as_ref()
                .map(|call| (call.name.as_str(), &call.label, call.since)),
        );
        let result = present::unfinished_step(why.words());
        let elapsed = self
            .calls
            .started
            .remove(call_id)
            .map(|tool| self.clock.elapsed_ms(tool.at));
        if let Some(Block::ToolCall {
            call_id: active,
            status,
            result: settled,
            elapsed_ms,
            ..
        }) = self.active_block.as_mut()
        {
            if active == call_id {
                *status = ToolStatus::Error;
                // What it printed stays: it settled without its output.
                *settled = Some(result);
                *elapsed_ms = elapsed;
                self.flush_active();
                return;
            }
        }
        if self.settle_running_step(call_id, ToolStatus::Error, result.clone(), elapsed) {
            return;
        }
        if let Some(call) = unstarted {
            self.park_running_step();
            self.flush_active();
            self.pending_blocks.push(Block::ToolCall {
                call_id: call_id.to_string(),
                name: call.name,
                label: call.label,
                args: call.args,
                status: ToolStatus::Error,
                result: Some(result),
                progress: Progress::default(),
                elapsed_ms: call.since.map(|since| self.clock.elapsed_ms(since)),
            });
        }
    }

    /// The calls still running, in the order they started: those kept among
    /// the running steps (a step is kept when the next one opens), the
    /// active block's, and the calls announced by their request, each where
    /// its time puts it.
    fn running_call_ids(&self) -> Vec<String> {
        let mut running: Vec<String> = self
            .running_steps
            .iter()
            .filter_map(|step| step.call_id().map(str::to_string))
            .collect();
        if let Some(block) = &self.active_block {
            if block.is_running_step() {
                running.extend(block.call_id().map(str::to_string));
            }
        }
        if self.calls.announced.is_empty() {
            return running;
        }
        // A call that has not started starts last among those announced with
        // it; sorted by when each began, stably.
        let mut timed: Vec<(Option<Instant>, String)> = running
            .into_iter()
            .map(|id| (self.calls.started.get(&id).map(|call| call.at), id))
            .collect();
        timed.extend(
            self.calls
                .announced
                .iter()
                .map(|(id, call)| (call.since, id.clone())),
        );
        timed.sort_by(|first, second| first.0.cmp(&second.0).then_with(|| first.1.cmp(&second.1)));
        timed.into_iter().map(|(_, id)| id).collect()
    }

    /// Every step still running settles without its own end, as a failure
    /// that says `why` ([`UnfinishedStep::Stopped`] when the turn stopped,
    /// [`UnfinishedStep::NoResult`] when it finished), in the order they
    /// started, so none reads `running` once the turn is over.
    pub fn settle_running_steps(&mut self, why: UnfinishedStep) {
        for call_id in self.running_call_ids() {
            self.settle_unfinished(&call_id, why, None);
        }
    }

    /// The person denied `call_id`'s call, which stops the turn. Its step
    /// settles as denied and every other step still running as stopped, all
    /// at once and in the order they started, so the rows read in start order
    /// whichever call was denied. `unstarted` is as for
    /// [`Self::settle_unfinished`]; a call whose start has not arrived started
    /// last.
    pub fn deny(&mut self, call_id: &str, unstarted: Option<Unstarted>) {
        let running = self.running_call_ids();
        let at = running
            .iter()
            .position(|id| id == call_id)
            .unwrap_or(running.len());
        for id in &running[..at] {
            self.settle_unfinished(id, UnfinishedStep::Stopped, None);
        }
        self.settle_unfinished(call_id, UnfinishedStep::Denied, unstarted);
        for id in running.iter().skip(at + 1) {
            self.settle_unfinished(id, UnfinishedStep::Stopped, None);
        }
    }

    // ------------------------------------------------------------------
    // Folds.

    /// The blocks to take now, in order: `blocks` with each settled read or
    /// search moved into the held run, and the run itself once it has ended.
    pub fn fold_settle(&mut self, blocks: Vec<Block>) -> Vec<Block> {
        let mut out = Vec::new();
        for block in blocks {
            match steps::fold_verb(&block) {
                Some(verb) if self.held_verb().is_none_or(|held| held == verb) => {
                    self.held_steps.push(block);
                }
                Some(_) => {
                    self.release_held(&mut out);
                    self.held_steps.push(block);
                }
                None => {
                    self.release_held(&mut out);
                    out.push(block);
                }
            }
        }
        if !self.may_grow() {
            self.release_held(&mut out);
        }
        out
    }

    /// The held run as it reads now: folded once it is long enough.
    #[must_use]
    pub fn held_view(&self) -> Vec<Block> {
        steps::fold(self.held_steps.clone())
    }

    fn held_verb(&self) -> Option<Verb> {
        self.held_steps.first().and_then(steps::fold_verb)
    }

    /// Whether the next thing the run does can still join the held run.
    fn may_grow(&self) -> bool {
        let Some(verb) = self.held_verb() else {
            return false;
        };
        self.live.streaming
            && match &self.active_block {
                None => true,
                Some(Block::ToolCall { name, status, .. }) if *status == ToolStatus::Running => {
                    Verb::of(name) == Some(verb)
                }
                Some(_) => false,
            }
    }

    fn release_held(&mut self, out: &mut Vec<Block>) {
        out.extend(steps::fold(std::mem::take(&mut self.held_steps)));
    }
}

/// Whether a step that ended with `result` keeps the lines it printed while it
/// ran: it failed and its result holds no output (a timeout, a refusal), so
/// they are all there is of it. A result with its data holds the output.
fn keeps_partial(status: ToolStatus, result: &str) -> bool {
    status == ToolStatus::Error
        && serde_json::from_str::<Value>(result)
            .ok()
            .and_then(|parsed| parsed.get("data").cloned())
            .is_none_or(|data| data.is_null())
}

/// The state of a settled step from its result: a failure (a tool's own
/// envelope, the run loop's refusal `{"code":"error","error":…}`, or an
/// external tool's plain `{"error":…}`) is
/// [`ToolStatus::Error`]; the classification is shared with every frontend by
/// [`capabilities_core::is_error_result`].
#[must_use]
pub fn status_of(result: &str) -> ToolStatus {
    if capabilities_core::is_error_result(result) {
        ToolStatus::Error
    } else {
        ToolStatus::Done
    }
}
