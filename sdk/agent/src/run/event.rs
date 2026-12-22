//! What a run tells its caller while it runs: [`RunEvent`], and how each request's stream ended.

use std::sync::Arc;

use model::{DeferredCall, Usage};

use super::{RunError, StreamBreak, ThinkingRecovery, TurnIncomplete, WatchReport};

pub(super) mod sink;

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
    /// [`QUIET_NOTICE_AFTER`](super::QUIET_NOTICE_AFTER); sent once per quiet stretch. `None`: output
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
    /// `capability` is [`RUN_LOOP_NAME`](super::RUN_LOOP_NAME)). A thought after the text does not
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
    /// The run ended without finishing (see [`RunEnd::Incomplete`](super::RunEnd::Incomplete)); `Done`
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
    /// session's last request was not sent that version ([`crate::conversation::sent`]).
    RequestStart {
        n: u32,
        model: String,
        sent: Arc<crate::conversation::sent::RequestSent>,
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
        /// What the repeat watches saw of the stream.
        watch: Option<Box<WatchReport>>,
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
    /// nudge, [`crate::conversation::nudge`]), after request `n`'s reply: `text` is what it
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
    /// The run failed with this error, which it also returns; a failed model
    /// stream sends none. Or, in place of [`Self::FinalOutput`], the output
    /// did not decode as `O` on its way to the caller, and the run went on.
    Error(RunError),
}

impl<O> RunEvent<O> {
    /// This event with its final output, if it carries one, replaced by what
    /// `decode` makes of it: the run loop's events carry the output as JSON,
    /// and the caller's sink decodes it. Every other event is the same.
    fn with_output<P>(self, decode: impl FnOnce(O) -> RunEvent<P>) -> RunEvent<P> {
        /// Matches `$event` with one arm per variant and no wildcard, so the
        /// compiler still rejects a variant left out: `FinalOutput` goes to
        /// `$decode`, and each variant listed is rebuilt as it is, field for
        /// field.
        macro_rules! rebuild {
            (
                $event:expr, $decode:expr;
                $($variant:ident $(($value:ident))? $({ $($field:ident),* })?),* $(,)?
            ) => {
                match $event {
                    Self::FinalOutput(output) => $decode(output),
                    $(Self::$variant $(($value))? $({ $($field),* })? => {
                        RunEvent::$variant $(($value))? $({ $($field),* })?
                    })*
                }
            };
        }
        rebuild!(self, decode;
            TextDelta(value),
            ThinkingDelta(value),
            ToolStart { name, label, args, call_id },
            ToolArgsRewritten { call_id, label, args },
            ToolCalling { verb },
            StreamQuiet { quiet_ms },
            HookRunning { label },
            ToolProgress { call_id, chunk, spent },
            ToolEnd { call_id, result, held },
            FinishRejected { capability, reason, draft_bytes },
            TurnIncomplete(value),
            Deferred(value),
            RequestStart { n, model, sent },
            RequestEnd {
                n, ending, usage, cache_reported, usage_reported, first_token_ms, stop, broke, watch
            },
            UsageUpdate { input, output },
            RequestCounted { tokens, window, split },
            PromptCut { expected, reported },
            ThinkingCut { thought, limit, recovery },
            ThinkingRepeat { thought, looped, recovery },
            RepeatCut { dropped, bytes },
            Compacting,
            Compacted { before, after, summary },
            Nudged { kind, text, calls },
            Shed { n, results, tokens, calls },
            Done { usage },
            Error(value),
        )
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
