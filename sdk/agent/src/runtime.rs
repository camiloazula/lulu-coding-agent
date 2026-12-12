//! The agent run-loop: turn execution, tool dispatch, streaming, retry
//! on refusal/empty, approval gating, telemetry.
//!
//! Builds on [`model::Model`] for inference and emits the higher-level
//! [`RunEvent`] stream that callers consume. See [`super::bundle`] for
//! how this gets wired with capabilities + sandbox + permissions.
//!
//! ## Structured output (`O != String`) — intentional foundation, not dead code
//!
//! [`Runner`] is generic over an output type `O`. Production builds only ever
//! instantiate `Runner<CapabilityContext, String>` (free text), so the
//! structured-output machinery — the synthetic `_return_output` finish tool
//! and the check of an answer (both in `OutputSpec`, worked out once per
//! run), its decode where the events leave the loop (`Events`), the
//! structured branch of the run loop, the
//! [`model::coerce_loose_args`] coercion, and
//! the repair ladder ([`RunnerBuilder::max_repair_attempts`]) — is exercised
//! today only by this module's unit tests. It is **kept deliberately** as the
//! runtime foundation for typed model output (the project's structured-I/O
//! direction): when a caller wants `Runner<_, MyType>`, the path is already in
//! place. Do not remove it as "unused" without that context.

use std::{marker::PhantomData, sync::Arc};
use tokio::sync::mpsc;

use capabilities_core::{Capability, CapabilityContext, LiveSetting, ToolIdentity, ToolProgress};
use model::{Decision, DeferredCall, Message, Model, Tool, Usage};
use thiserror::Error;

mod api;
mod args_repeat;
mod bounce;
mod bounds;
mod builder;
mod call_memory;
mod capability_set;
mod context;
mod cut_reply;
mod ending;
mod event_sink;
pub(crate) mod exact_count;
mod final_report;
mod finish;
mod gathering;
mod hook_guard;
mod in_turn_compaction;
mod incomplete;
mod iteration;
mod job_news;
mod lifecycle;
mod open_run;
mod output_spec;
mod poison;
mod polling;
mod print_only;
mod progress_scrub;
mod quoted_call;
mod repetition;
mod reply;
mod request;
mod request_cycle;
mod resume;
mod run_loop;
mod run_state;
mod sent;
mod shed_report;
mod shutdown_boundary;
mod stream;
mod stream_break;
mod stream_watch;
mod thinking_stop;
mod tool_calls;
mod tool_dispatch;
mod tool_gate;
mod tool_recovery;
mod tool_result;
mod truncated;
mod turn_history;
mod turn_start;
mod work_ledger;

#[cfg(test)]
use capabilities_core::{history, OutputVerdict, RequestEdit, ToolGate};
#[cfg(test)]
use model::{CompletionRequest, Part, Role, StreamEvent, ToolDef};
#[cfg(test)]
use request::append_transient_user_context;
#[cfg(test)]
use tool_recovery::{
    announces_action, balanced_object, infer_json_value, looks_like_tool_call, recover_tool_call,
    tool_alias, StallSignal, STALL_BLANK_RUN,
};
#[cfg(test)]
use turn_history::TurnHistory;
#[cfg(test)]
use work_ledger::{normalize_arg_digest, WorkLedger};

/// Invalid agent-builder states detected before a run can start.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RunnerBuildError {
    #[error("agent model is required")]
    MissingModel,
}

/// Errors raised by the agent run-loop. Variants preserve the layer that failed
/// while their display strings remain the user-facing messages the UI already
/// rendered.
#[derive(Debug, Error)]
pub enum AgentError {
    #[error("model: {0}")]
    Model(#[from] model::ModelError),
    #[error("{0}")]
    Capability(String),
    #[error("{0}")]
    Budget(String),
    #[error("agent stopped: exceeded {max_iterations} iterations without completing")]
    IterationCap { max_iterations: u32 },
    #[error(
        "agent stopped: the model kept sending tool calls that were refused, {streak} turns in a row"
    )]
    RepeatLoop { streak: u32 },
    #[error("{0}")]
    OutputParse(String),
    #[error("{0}")]
    TaskJoin(String),
    /// A resume could not start: the history does not end on unanswered tool
    /// calls, or a decision names a call that is not one of them.
    #[error("resume: {0}")]
    Resume(String),
}

/// High-level event the agent run-loop emits over its streaming channel.
/// `O` is the structured output type (typically `String` for free-form
/// responses).
#[derive(Debug)]
pub enum RunEvent<O> {
    TextDelta(String),
    ThinkingDelta(String),
    ToolStart {
        name: String,
        /// What a person sees of the call: the verb and target its tool
        /// declares (design spec §9.6), never its raw id.
        label: model::ToolLabel,
        args: serde_json::Value,
        call_id: String,
    },
    /// A `before_tool` gate rewrote the arguments of the call `call_id`,
    /// whose `ToolStart` carried the model's: `args` are the ones the gates
    /// settled on and that would run, and `label` names the call by them.
    /// Sent after the call's `ToolStart` and before anyone is asked about it.
    ToolArgsRewritten {
        call_id: String,
        label: model::ToolLabel,
        args: serde_json::Value,
    },
    /// The model began writing a call to `name`: its arguments are still
    /// streaming, and `ToolStart` follows only once they are whole and the
    /// call is dispatched (never, when the run discards it). `verb` is the
    /// verb the tool declares (design spec §9.6) when the name is one of the
    /// run's own tools; `None` for an MCP tool, a tool that does not exist or
    /// a name the stream split. Sent once per call; any later event but a
    /// `UsageUpdate` ends it, the reply's `RequestCounted` at the latest.
    ToolCalling {
        verb: Option<String>,
    },
    /// The open stream is quiet. `Some(ms)`: it has delivered no output
    /// ([`model::StreamEvent::is_output`]) for `ms` milliseconds, past
    /// [`QUIET_NOTICE_AFTER`]; sent once per quiet stretch. `None`: output
    /// resumed, sent before that output's own event. A run that stops waiting
    /// on the stream ends the stretch with its own events.
    StreamQuiet {
        quiet_ms: Option<u64>,
    },
    /// A capability's hook is slow: while `label` is `Some`, it names what
    /// the run is waiting on (a plugin's `status_message`), shown as the
    /// phase word; `None` says the hook ended. Sent only for a hook that has
    /// run past 300 ms ([`capabilities_core::HookStatus`]).
    HookRunning {
        label: Option<String>,
    },
    /// A running tool call has produced output (`chunk`, whole lines) before
    /// it ends. Arrives between the call's `ToolStart` and `ToolEnd`, and only
    /// for a tool that reports it (`bash`).
    ToolProgress {
        call_id: String,
        chunk: String,
        /// The tool will show no more while it runs (its budget is spent).
        spent: bool,
    },
    ToolEnd {
        call_id: String,
        result: String,
        /// One of lulu's own guards refused to run the call (a guard of the
        /// run loop, or a weak-model gate's [`capabilities_core::ToolGate::hold`]):
        /// `result` is the guard's text for the model, and a frontend shows
        /// the notice of this kind instead of a failure. `None` for a call
        /// that ran, failed, or was denied by the permission gate or a plugin.
        held: Option<crate::Held>,
    },
    FinalOutput(O),
    /// The answer just streamed was a draft, not the final output, and the
    /// run is going back for another pass: a capability's `before_finish`
    /// rejected it (`capability` names it, and `reason` is its feedback,
    /// which may run to several lines; the model receives it inside lulu's
    /// note that the user has not seen the draft), or the run's own check
    /// found a rewrite of a rejected answer left that answer out, or the
    /// stream broke during a tool call, or was stopped for thinking too
    /// long, and the run is sending the request again (for these three
    /// `capability` is [`RUN_LOOP_NAME`]). A thought after the text does not
    /// end the draft.
    ///
    /// `draft_bytes` says how much of the text streamed the draft is. `None`:
    /// all of it since the last tool call (a `before_finish` rejection judges
    /// the whole answer, a reply continued after the length limit included,
    /// and the rewrite starts clean). `Some(n)`: only the last `n` bytes, the
    /// text of the one stream the run stopped; what came before it is an
    /// earlier part of a reply the run keeps, and stands: a reply cut at the
    /// length limit and continued (it is in the recorded answer), or text the
    /// run asked again after and kept in the history only (an announcement it
    /// nudged, a malformed tool call it had re-issued, a structured-output
    /// repair).
    FinishRejected {
        capability: String,
        reason: String,
        draft_bytes: Option<usize>,
    },
    /// The run ended without finishing (see [`RunEnd::Incomplete`]); `Done`
    /// follows, and no `FinalOutput` is sent. Text streamed since the last
    /// tool call was the model's unfinished narration, not an answer.
    TurnIncomplete(TurnIncomplete),
    /// The run ended on tool calls that need the caller's decision; `Done`
    /// follows. None of these calls ran. The first one may already have had
    /// a `ToolStart` (it is emitted before the gate); it gets no `ToolEnd`.
    Deferred(Vec<DeferredCall>),
    /// Request `n` of the run (its iteration `n`, one request each) is sent
    /// to `model`: sent where the `gen_ai.call` span opens. `sent` is what
    /// it was sent, after redaction, each text carried only when the
    /// session's last request was not sent that version ([`crate::sent`]).
    RequestStart {
        n: u32,
        model: String,
        sent: Arc<crate::sent::RequestSent>,
    },
    /// Request `n` is over, `ending` says how: `usage` is its own (the cache
    /// counts only when `cache_reported`, and is a count only when
    /// `usage_reported`), `first_token_ms` the time to its first output,
    /// `stop` the reason the server reported, `broke` what a stream that broke
    /// during a tool call held. Sent after the
    /// stream ends, once the request's usage is settled, after its
    /// `RequestCounted`; a cancelled run sends none.
    RequestEnd {
        n: u32,
        ending: RequestEnding,
        usage: Usage,
        cache_reported: bool,
        /// The server reported the request's tokens (`false`: `usage` is
        /// zero, or the run's own estimate, and no count).
        usage_reported: bool,
        first_token_ms: Option<u64>,
        stop: Option<model::StopReason>,
        /// What the stream held when it broke during a tool call.
        broke: Option<StreamBreak>,
    },
    /// Mid-stream usage update — forwarded from the provider so the UI
    /// can display live token counts in the "Working" indicator. Not
    /// every provider sends these per-chunk; if absent, the live count
    /// stays at 0 until `Done` arrives.
    UsageUpdate {
        input: u32,
        output: u32,
    },
    /// The request a response just answered, counted
    /// ([`capabilities_core::budget::RequestCount`]): the server's reported
    /// prompt size, or lulu's corrected estimate when it reported none.
    /// `window` is the model's window (`0` when unknown). Sent after every
    /// response, so a context gauge follows the turn as it grows.
    RequestCounted {
        tokens: usize,
        window: usize,
        /// The request in its three parts, scaled to `tokens`.
        split: crate::ContextSplit,
    },
    /// The server read far less of the request than lulu sent
    /// ([`capabilities_core::budget::Observed::Cut`]): it cut the
    /// conversation without saying so. The run has shed old tool output to
    /// fit. Sent once per run.
    PromptCut {
        expected: usize,
        reported: usize,
    },
    /// The model thought past its limit (`thought` tokens against
    /// `limit`): the stream was stopped, nothing of the half-reply is
    /// kept, and the run goes on as `recovery` says. Sent once per stop.
    ThinkingCut {
        thought: usize,
        limit: usize,
        recovery: ThinkingRecovery,
    },
    /// The model's thinking began to repeat itself (a block coming round a
    /// third time) after `thought` tokens, `looped` of them the loop: the
    /// stream was stopped, nothing of the half-reply is kept, and the run
    /// goes on as `recovery` says. Sent once per stop.
    ThinkingRepeat {
        thought: usize,
        looped: usize,
        recovery: ThinkingRecovery,
    },
    /// The reply started repeating itself (a block of prose coming round a
    /// third time): the stream was stopped and the reply is whole as it stood
    /// where the loop began. `dropped` is the loop's size in tokens,
    /// estimated, and `bytes` its size in bytes: the end of the text streamed
    /// that a frontend still holding it cuts off. Sent once per stop.
    RepeatCut {
        dropped: usize,
        bytes: usize,
    },
    /// The run starts compacting the conversation saved before this turn,
    /// rather than refuse a request "context full": the summary is a model
    /// call, so the person learns what the turn waits on. `Compacted`, or the
    /// refusal, follows.
    Compacting,
    /// The conversation saved before this turn was compacted inside it,
    /// rather than the turn refused "context full": `before` messages became
    /// `after`. The session reports it as it reports a compaction after a
    /// turn.
    Compacted {
        before: usize,
        after: usize,
        /// The model call that wrote the summary, when one did.
        summary: Option<capabilities_core::SummaryCall>,
    },
    /// The run spoke to the model on its own to make it go on (a guard's
    /// nudge, [`crate::nudge`]), after request `n`'s reply: `text` is what it
    /// added, as the model is sent it (redacted), `None` when it added
    /// nothing and sent the same request again; `calls` names the calls a
    /// broken stream was writing ([`crate::NudgeKind::Resent`]). Sent where
    /// the message is added, before the next request starts.
    Nudged {
        kind: crate::NudgeKind,
        text: Option<String>,
        calls: Vec<String>,
    },
    /// Request `n` was made to fit the window by shedding old tool output
    /// it had not gone without before: `results` tool results were cut to a
    /// stub (`calls`, the call each answered by its label, one a result),
    /// freeing about `tokens`. Sent once the request is final, before its
    /// `RequestStart`.
    Shed {
        n: u32,
        results: usize,
        tokens: usize,
        calls: Vec<String>,
    },
    Done {
        usage: Usage,
    },
    Error(AgentError),
}

impl<O> RunEvent<O> {
    /// This event with its final output, if it carries one, replaced by what
    /// `decode` makes of it: the run loop's events carry the output as JSON,
    /// and the caller's sink decodes it. Every other event is the same.
    /// One arm per variant, so a new variant cannot be passed over.
    #[rustfmt::skip]
    fn with_output<P>(self, decode: impl FnOnce(O) -> RunEvent<P>) -> RunEvent<P> {
        match self {
            Self::TextDelta(value) => RunEvent::TextDelta(value),
            Self::ThinkingDelta(value) => RunEvent::ThinkingDelta(value),
            Self::ToolStart { name, label, args, call_id } =>
                RunEvent::ToolStart { name, label, args, call_id },
            Self::ToolArgsRewritten { call_id, label, args } =>
                RunEvent::ToolArgsRewritten { call_id, label, args },
            Self::ToolCalling { verb } => RunEvent::ToolCalling { verb },
            Self::StreamQuiet { quiet_ms } => RunEvent::StreamQuiet { quiet_ms },
            Self::HookRunning { label } => RunEvent::HookRunning { label },
            Self::ToolProgress { call_id, chunk, spent } =>
                RunEvent::ToolProgress { call_id, chunk, spent },
            Self::ToolEnd { call_id, result, held } => RunEvent::ToolEnd { call_id, result, held },
            Self::FinalOutput(value) => decode(value),
            Self::FinishRejected { capability, reason, draft_bytes } =>
                RunEvent::FinishRejected { capability, reason, draft_bytes },
            Self::TurnIncomplete(value) => RunEvent::TurnIncomplete(value),
            Self::Deferred(value) => RunEvent::Deferred(value),
            Self::RequestStart { n, model, sent } => RunEvent::RequestStart { n, model, sent },
            Self::RequestEnd {
                n, ending, usage, cache_reported,
                usage_reported, first_token_ms, stop, broke,
            } => RunEvent::RequestEnd {
                n, ending, usage, cache_reported,
                usage_reported, first_token_ms, stop, broke,
            },
            Self::UsageUpdate { input, output } => RunEvent::UsageUpdate { input, output },
            Self::RequestCounted { tokens, window, split } =>
                RunEvent::RequestCounted { tokens, window, split },
            Self::PromptCut { expected, reported } => RunEvent::PromptCut { expected, reported },
            Self::ThinkingCut { thought, limit, recovery } =>
                RunEvent::ThinkingCut { thought, limit, recovery },
            Self::ThinkingRepeat { thought, looped, recovery } =>
                RunEvent::ThinkingRepeat { thought, looped, recovery },
            Self::RepeatCut { dropped, bytes } => RunEvent::RepeatCut { dropped, bytes },
            Self::Compacting => RunEvent::Compacting,
            Self::Compacted { before, after, summary } =>
                RunEvent::Compacted { before, after, summary },
            Self::Nudged { kind, text, calls } => RunEvent::Nudged { kind, text, calls },
            Self::Shed { n, results, tokens, calls } =>
                RunEvent::Shed { n, results, tokens, calls },
            Self::Done { usage } => RunEvent::Done { usage },
            Self::Error(value) => RunEvent::Error(value),
        }
    }
}

/// How a request's stream ended ([`RunEvent::RequestEnd`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestEnding {
    /// The stream ran to its end: the model answered.
    Answered,
    /// The stream failed: the server refused the request (its context full,
    /// out of memory), returned an error, or the stream broke. The run may
    /// send it again, as the next request.
    Failed,
    /// The run stopped the stream itself: the model thought past its limit,
    /// its thinking repeated, or its reply did (that reply is kept, cut where
    /// the loop began).
    Stopped,
}

pub struct RunnerBuilder<D, O> {
    model: Option<Arc<dyn Model>>,
    system_prompt: String,
    tools: Vec<Tool<D>>,
    capabilities: Vec<Arc<dyn Capability>>,
    capability_adapter: Option<CapabilityAdapter<D>>,
    effort: Option<LiveSetting>,
    thinking: Option<LiveSetting>,
    max_iterations: u32,
    max_repair_attempts: u32,
    finish_tool_name: &'static str,
    _phantom: PhantomData<(D, O)>,
}

/// Hard ceiling on agent run-loop iterations. A tool-error feedback loop
/// (model keeps calling a tool that keeps failing) would otherwise spin
/// forever, burning tokens and never returning (C5). Generous enough for
/// real multi-step tasks; hitting it ends the turn with an error.
pub const DEFAULT_MAX_ITERATIONS: u32 = 100;

/// How many times an identical tool call (same name + same arguments) may
/// be dispatched before the loop refuses to re-run it. The first call runs;
/// the 2nd (== this limit) and every one after get an error result instead of
/// execution. An identical call yields an identical result, so even one
/// needless re-run is wasted minutes on a slow local model — refuse it on the
/// second attempt rather than letting it repeat.
pub const REPEATED_TOOL_CALL_LIMIT: u32 = 2;

/// How many `edit` or `write` calls of one path may fail in a row, with no
/// `read` of it between, before the next is refused until the model reads
/// the file again (`poison::EditStreaks`). Two: a third try from the same
/// stale lines fails the same way, and a read gives the lines back.
pub const FAILED_EDIT_LIMIT: u32 = 2;

/// How many consecutive iterations may consist solely of tool calls a guard
/// refused (the repeat guard; a gathering call after the stop) before the run
/// stops with
/// [`AgentError::RepeatLoop`]. The guard's error result is meant to change
/// the model's next move; a model decoding greedily gets the same context back
/// and emits the same call again, forever. Three refused turns in a row is
/// that loop, not a model thinking — stop there instead of at the iteration
/// cap, which on a slow local model is many minutes away.
pub const REFUSED_CALL_STREAK_LIMIT: u32 = 3;

/// How many times a *byte-identical* tool result body may be delivered to the
/// model before the loop stops re-injecting it and hands back a nudge instead.
/// This complements [`REPEATED_TOOL_CALL_LIMIT`], which keys on the call
/// *signature* (name + args): a weak model can vary its arguments so each call
/// has a fresh signature yet returns the exact same large body, which this
/// catches by keying on the body. The second identical body is proof of
/// re-gathering, so we shed the duplicate context and nudge it to use what it
/// has.
///
/// Scope note: this only fires on genuinely byte-identical bodies above
/// [`REDUNDANT_RESULT_MIN_BYTES`]. It deliberately does NOT try to collapse
/// "same information, different framing" (e.g. `repo_map(.)` vs
/// `repo_map(crates)`, whose bodies differ by their root and their counts
/// even when the symbol set matches) — forcing those equal would be wrong in a repo
/// where the narrower scope is a real subset. That softer "you already learned
/// this" signal is the job of the per-run `WorkLedger`, which surfaces both
/// calls so the model can notice, rather than the agent silently overriding a
/// distinct query.
pub const REDUNDANT_RESULT_LIMIT: u32 = 2;

/// Minimum raw result size (bytes) for the result-equality guard to apply. An
/// empty/near-empty result — most importantly a zero-hit `text_search` /
/// `ast_search` envelope, which encodes its scope but NOT its query — is
/// byte-identical across DISTINCT searches for different patterns over the same
/// scope. Treating that as redundant would replace a real, distinct "absence"
/// fact with an error (zero-trust: an empty result is never proof the model
/// "already has" a different query's answer). Such envelopes are small, so
/// gating on size lets two distinct zero-hit searches both pass through while
/// still catching the large duplicated bodies the guard targets. Small results
/// are also cheap to re-inject, so nothing is lost by never deduping them.
pub const REDUNDANT_RESULT_MIN_BYTES: usize = 512;

/// How many times a capability's [`Capability::before_finish`] may bounce the
/// final answer back for another pass before the run loop accepts it regardless.
/// Bounds the retry so a misbehaving validator can't loop the turn forever
/// (same anti-runaway posture as the structured-output repair budget).
const FINISH_RETRY_LIMIT: u32 = 3;

/// How many times a turn may recover a tool call that a weak model emitted as
/// TEXT (a `<tool_call>{…}</tool_call>` or fenced `json` block) instead of via
/// the tool-call API. Bounds it so a model that ONLY ever emits text calls can't
/// loop forever.
const RECOVERED_CALL_LIMIT: u32 = 5;

/// How many times a terminal turn whose text LOOKS like a tool call but couldn't
/// be parsed/recovered into one is bounced back with a "malformed call, re-issue
/// it" message before the loop accepts the text as the answer. The format-
/// agnostic fallback behind [`recover_tool_call`]: catches dialects we don't
/// parse and unknown/typo'd tool names without an endless loop.
const MALFORMED_TOOL_RETRY_LIMIT: u32 = 2;

/// How many times a run may send back a reply that announced an action but
/// made no tool call (see [`tool_recovery::announces_action`]), or that
/// stopped to call a tool and carried none. A stall is nudged again only when
/// [`STALL_PROGRESS_CALLS`] tool calls have run since the last nudge (the model
/// recovered and stalled anew); a stall with fewer in between ends the turn
/// incomplete, so a model that always stalls cannot loop it. Three in all, so
/// one that recovers and stalls forever cannot either.
const STALL_NUDGE_LIMIT: u32 = 3;

/// How many tool calls must run after a stall nudge before the next stall
/// counts as a new one. Two, not one: the nudge's retry requires a call, so
/// the first call that runs after it is the nudge's own doing, and only a
/// second, which the model chose to make, is progress.
const STALL_PROGRESS_CALLS: u32 = 2;

/// How many times a run may ask the model to continue a reply that stopped
/// at the length limit (`StopReason::MaxTokens`). Once: a reply cut off again
/// ends the turn [`RunEnd::Incomplete`].
const MAX_TOKENS_CONTINUE_LIMIT: u32 = 1;

/// How many times a run may send a request again after its stream broke
/// during a tool call (`StreamErrorKind::Truncated`, or the server's `BrokenCall`
/// naming a tool the request offered). Once: a stream that
/// breaks again ends the turn [`RunEnd::Incomplete`].
const TRUNCATED_RESEND_LIMIT: u32 = 1;

/// How many replies in a row the run may find cut while a call was being
/// written (the server's length limit, a dropped connection, a silent stream,
/// a looping call: [`cut_reply`]) and go on from, telling the model each time.
/// A second ends the turn [`RunEnd::Incomplete`], with the results of the
/// calls that arrived whole kept.
const CUT_REPLY_LIMIT: u32 = 2;

/// How many streams a turn may have stopped for their thinking and gone on
/// from by asking for less (a level down, or no thinking: `thinking_guard`)
/// before it ends [`RunEnd::Incomplete`]. The third ends it: a model that
/// thinks past its limit at every level it is stepped down to is not helped by
/// a lower one. A stop that only tells the model is bounded by
/// [`CUT_REPLY_LIMIT`] instead, and none is counted while the final report is
/// asked for.
const THINKING_STOP_LIMIT: u32 = 3;

/// How long an open stream may deliver no output before the run says so
/// ([`RunEvent::StreamQuiet`]).
pub const QUIET_NOTICE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The name a draft notice carries when the run loop itself, not a
/// capability, set the streamed text aside ([`RunEvent::FinishRejected`]).
pub const RUN_LOOP_NAME: &str = "lulu";

/// How many of the most-recent tool results the proactive context-budget
/// shedder keeps verbatim. Older results are stubbed once the request
/// estimate crosses the window, so a deep investigation stays bounded while
/// the model retains its latest grounding. See [`capabilities_core::budget`].
const PROACTIVE_KEEP_RECENT: usize = 3;

/// How many gathering (read/search-type) calls may bring nothing new in a row
/// before a call that is known beforehand to bring nothing is refused (see
/// `gathering.rs`). A re-read of lines the turn has returned already is that
/// call, however its arguments are varied. It is not the volume of a turn that
/// is limited (a read-only review may read a hundred files, each once, and the
/// context window bounds that), only a run of calls that got nothing, which
/// is how a weak model loops. Eight: the session this rule came from never had
/// more than three in a row (three missing files), and a model that is only
/// finding its way out of a wrong guess gets that and then some, while the
/// exact repeat is stopped at the second by [`REPEATED_TOOL_CALL_LIMIT`]. The
/// number to tune with the bench; the notice and the stop are fractions of it.
const NO_PROGRESS_LIMIT: u32 = 8;

/// The streak at which the model is told how many calls it has made with
/// nothing new and how many more like them will run: two thirds of
/// [`NO_PROGRESS_LIMIT`], once per streak. A model that heeds it meets the
/// limit knowingly; a shorter streak is the ordinary groping for a file and
/// is not remarked on.
const NO_PROGRESS_NOTICE_AT: u32 = NO_PROGRESS_LIMIT * 2 / 3;

/// The streak at which requests stop offering the gathering tools and every
/// gathering call is refused until progress or a change: twice
/// [`NO_PROGRESS_LIMIT`]. The tools stay offered up to the limit and beyond
/// it, so the tool list and the prompt cache are kept; a miss or an empty
/// search cannot be known to be one before it runs, so a streak can pass the
/// limit regardless, and this is where it ends.
const NO_PROGRESS_STOP: u32 = NO_PROGRESS_LIMIT * 2;

/// Whether the call `name(args)` gathers context, for the no-progress streak:
/// a read/search-type tool, or a `bash` line that starts with an inspection
/// program and writes no file outside the scratch folders
/// ([`capabilities_core::ShellLineKind::gathers`]: `Reads` and `Unknown`) —
/// the shell route a weak model takes around `read`/`text_search`, which must
/// count in the same streak. A line that writes a file
/// (`cat > f << 'EOF'`) gathers nothing. `scope` is where the workspace is:
/// a file in it is never scratch.
fn is_gathering_call(
    name: &str,
    args: &serde_json::Value,
    scope: capabilities_core::ShellScope<'_>,
) -> bool {
    ToolIdentity::parse(name).is_some_and(|tool| tool.is_gathering_call(args, scope))
}

/// Maximum number of distinct prior actions the per-run work ledger keeps (see
/// [`WorkLedger`]). The ledger is injected into every request's transient tail
/// context to remind a weak model what it has already gathered, so it must
/// itself stay small. Oldest entries are dropped once the cap is hit; the most recent
/// actions are the ones most worth surfacing.
const WORK_LEDGER_MAX_ENTRIES: usize = 12;

/// Maximum characters of any single ledger line (the per-tool `summary`
/// excerpt). Tool summaries are already short (e.g. "525 symbol(s) across 90
/// file(s)"), but an external tool could return a long one; clamp so a single
/// action can't bloat the injected reminder.
const WORK_LEDGER_MAX_LINE: usize = 100;

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEnd<O> {
    /// The model finished with this output.
    Output(O),
    /// The run stopped on tool calls that need the caller's decision. Answer
    /// them with [`Runner::resume`], passing this run's
    /// [`AgentResult::messages`] as the history: the unanswered tool calls at
    /// its end are exactly these.
    Deferred(Vec<DeferredCall>),
    /// The model stopped before finishing, after the loop's one retry for
    /// that cause: it announced an action and made no call, its reply was
    /// cut off at the length limit, its stream broke during a tool call, or
    /// lulu stopped it twice in a row (a silent stream, a looping call).
    /// There is no answer; the last assistant message in
    /// [`AgentResult::new_messages`] holds whatever text it wrote.
    Incomplete(TurnIncomplete),
}

pub struct AgentResult<O> {
    pub end: RunEnd<O>,
    /// The whole conversation the run ended with: the caller's history
    /// followed by [`Self::new_messages`].
    pub messages: Vec<Message>,
    /// The messages this run appended, in order: the user message first, then
    /// every assistant step and tool-result message, ending with the final
    /// answer. Each carries the run's `run_id` and, for a run inside a
    /// conversation, its `conversation_id`.
    pub new_messages: Vec<Message>,
    pub usage: Usage,
}

impl<O> AgentResult<O> {
    /// The final output, or `None` when the run ended deferred or incomplete.
    pub fn output(&self) -> Option<&O> {
        match &self.end {
            RunEnd::Output(output) => Some(output),
            RunEnd::Deferred(_) | RunEnd::Incomplete(_) => None,
        }
    }

    /// The tool calls awaiting a decision; empty when the run did not defer.
    pub fn deferred(&self) -> &[DeferredCall] {
        match &self.end {
            RunEnd::Deferred(calls) => calls,
            RunEnd::Output(_) | RunEnd::Incomplete(_) => &[],
        }
    }

    /// Why the run stopped before finishing, or `None` when it did not.
    pub fn incomplete(&self) -> Option<&TurnIncomplete> {
        match &self.end {
            RunEnd::Incomplete(incomplete) => Some(incomplete),
            RunEnd::Output(_) | RunEnd::Deferred(_) => None,
        }
    }
}

// Telemetry lives in `providers::instrumented`: the
// `InstrumentedModel<M>` decorator wraps every `Model` at resolve
// time (see `providers::resolver::wrap`), so `self.model.stream()`
// here automatically produces a `gen_ai.call` child span — no
// hand-rolled span construction needed in the runtime.

pub type RunStream<O> = (
    mpsc::Receiver<RunEvent<O>>,
    tokio::task::JoinHandle<Result<Vec<Message>, AgentError>>,
);

pub use bounds::{Deps, TypedOutput};
pub(crate) use capability_set::{tools_generation_of, GateOutcome};
pub use capability_set::{CapabilitySet, ShutdownBoundary, CAPABILITY_LIFECYCLE_TIMEOUT};
pub use incomplete::{first_line, IncompleteReason, TurnIncomplete};
pub(crate) use incomplete::{TITLE as INCOMPLETE_TITLE, TITLE_AGAIN as INCOMPLETE_TITLE_AGAIN};
pub use iteration::ThinkingRecovery;
pub(crate) use lifecycle::truncate_job_command;
pub(crate) use open_run::Recovery;
pub use stream_break::{BrokenCall, StreamBreak};

/// Typed bridge between the generic run loop and production capability deps.
///
/// The bridge is installed only by the specialized
/// [`RunnerBuilder::capabilities`] method, so an arbitrary dependency type can
/// never accidentally opt into capability hooks or context mutation. Keeping
/// the functions typed over `D` avoids runtime type tests while preserving
/// hook-free generic agents used by structured-output tests.
struct CapabilityAdapter<D> {
    hook_context: fn(&D) -> CapabilityContext,
    /// The inverse of `hook_context`: the run-enriched context (run id, step,
    /// usage, model handle, window) back into the handler's dependency type,
    /// so a tool handler sees the SAME live-run state a lifecycle hook does.
    handler_context: fn(CapabilityContext) -> D,
    /// Name the tool call a handler runs for: its id and, in a resumed run,
    /// the caller's decision for it (so a handler that asks its own approval,
    /// like `use_skill`'s trust check, can honour the answer already given),
    /// and where it reports the output it has so far.
    with_tool_call: fn(D, &str, Option<&Decision>, ToolProgress) -> D,
}

impl CapabilityAdapter<CapabilityContext> {
    fn production() -> Self {
        Self {
            hook_context: Clone::clone,
            handler_context: std::convert::identity,
            with_tool_call: |mut ctx, id, decision, progress| {
                ctx.tool_call_id = Arc::from(id);
                ctx.call_decision = decision.cloned();
                ctx.tool_progress = Some(progress);
                ctx
            },
        }
    }
}

pub struct Runner<D, O> {
    core: RunnerCore<D>,
    _phantom: PhantomData<(D, O)>,
}

/// Everything a run reads of its runner. No output type: the loop works on
/// JSON, and only the caller's end of a run knows `O`.
pub(super) struct RunnerCore<D> {
    model: Arc<dyn Model>,
    system_prompt: String,
    tools: Vec<Tool<D>>,
    /// The loaded capabilities, kept so the run loop can fire their lifecycle
    /// hooks. Empty for non-production agents (tests).
    capabilities: CapabilitySet,
    /// Present only when capabilities were installed through the typed
    /// `RunnerBuilder<CapabilityContext, _>` API.
    capability_adapter: Option<CapabilityAdapter<D>>,
    /// The reasoning-effort setting for this runner's model (see
    /// [`crate::effort`]): each request carries the level its session holds,
    /// read when the request is built. `None` sends no effort.
    effort: Option<LiveSetting>,
    /// The thinking on/off setting for this runner's model (see
    /// [`crate::effort`]), beside the effort: while a session holds `off` and
    /// the model's engine has an off switch, its requests say so. `None`: no
    /// switch.
    thinking: Option<LiveSetting>,
    max_iterations: u32,
    /// Structured-output repair budget. `0` (the default) preserves the
    /// legacy abort-on-first-invalid-output behavior; `> 0` lets a weak model
    /// retry after an invalid `_return_output` (or a missing `_return_output`
    /// call). See [`RunnerBuilder::max_repair_attempts`].
    max_repair_attempts: u32,
    /// Name of the synthetic structured-output finish tool (always
    /// `_return_output`). Only meaningful for a structured (`O != String`) run.
    finish_tool_name: &'static str,
}

#[cfg(test)]
mod tests;
