use serde_json::Value;

use capabilities_core::SlashCommandSpec;

// `AgentEvent` crosses only an in-process tokio mpsc channel (agent → CLI),
// where it is matched by variant — it is never serialized — so it carries no
// serde derive.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    TextDelta {
        data: String,
    },
    ThinkingDelta {
        data: String,
    },
    ToolStart {
        name: String,
        /// What a person sees of the call: the verb and target its tool
        /// declares (design spec §9.6). Every frontend shows this, never
        /// `name`.
        label: model::ToolLabel,
        args: Value,
        call_id: String,
    },
    /// A `before_tool` gate (a plugin's, say) rewrote the arguments of the
    /// call `call_id`, whose `ToolStart` carried the model's. `args` are the
    /// ones that would run and `label` names the call by them; the step shows
    /// these from now on ([`crate::turn`] replaces them). Sent after the
    /// call's `ToolStart` and before the gate asks anyone: an
    /// `ApprovalRequest` comes after both, in its place among the run's
    /// events, and carries the same label and arguments itself.
    ToolArgsRewritten {
        call_id: String,
        label: model::ToolLabel,
        args: Value,
    },
    /// The model began writing a tool call; its arguments are still
    /// streaming. `verb` is the verb the tool declares (design spec §9.6),
    /// `None` when the name is not one of the run's own tools (an MCP tool, a
    /// tool that does not exist, a name the stream split). It says what is
    /// happening now, not that a call will run: `ToolStart` follows only once
    /// the call is whole and dispatched, and never for one the run discards.
    /// Any later event but a gauge (`UsageUpdate`) ends it; the reply's
    /// `ContextUsage` at the latest.
    ToolCalling {
        verb: Option<String>,
    },
    /// The open stream is quiet: `Some(ms)` says it has delivered no output
    /// for `ms` milliseconds (sent once per quiet stretch, past
    /// [`crate::run::QUIET_NOTICE_AFTER`]); `None` says output resumed,
    /// sent before that output's own event. [`crate::turn`] shows it as the
    /// live line's phase; a frontend that does not follow it ignores it.
    StreamQuiet {
        quiet_ms: Option<u64>,
    },
    /// A capability's hook has run past 300 ms: `label` is the word it gives
    /// for it (a plugin's `status_message`, else `<plugin> · <hook>`), which
    /// [`crate::turn`] shows as the live line's phase word until a `None` says
    /// the hook ended. A frontend that follows `crate::turn` does nothing with
    /// it; one that does not may show `label` itself.
    HookRunning {
        label: Option<String>,
    },
    /// A running tool call has printed `chunk` before it ends: whole lines of
    /// the output so far (`bash` reports its command's, within the tool's
    /// output budget). Arrives between the call's `ToolStart` and `ToolEnd`;
    /// the result at the end stays the one record of the output. A frontend
    /// that cannot draw a step as it runs ignores it.
    ToolProgress {
        call_id: String,
        chunk: String,
        /// The tool shows no more while it runs: its budget is spent, and the
        /// rest of the output arrives with the result. A frontend says so
        /// ([`crate::present::OUTPUT_AT_END`]), so a long run does not look
        /// frozen.
        spent: bool,
    },
    ToolEnd {
        call_id: String,
        result: String,
        /// One of lulu's own guards refused to run the call ([`crate::Held`]):
        /// `result` is the guard's text for the model, not what a person
        /// reads. The reducer shows the kind's notice as a neutral outcome
        /// beside `Denied`, never as a failure. `None` for a call that ran,
        /// failed, or was denied by the permission gate or a plugin.
        held: Option<crate::Held>,
    },
    /// The answer text streamed since the last tool call (a thought in
    /// between does not end it) was a draft, and the model is taking another
    /// pass: a capability's `before_finish` rejected it, or the run itself is
    /// asking again after a broken stream or a thinking cut-off (`capability`
    /// is then the run loop's). A frontend should set the draft apart from the
    /// final answer, and not leave it standing because a thought followed it.
    /// Every `TextDelta` of the draft arrives before this event.
    /// `reason` is the feedback the model receives and may run to several
    /// lines; show its [`crate::first_line`].
    ///
    /// `draft_solid_bytes` says how much of that text is the draft. `None`: all
    /// of it. `Some(n)`: only the end of it, from where `n` bytes of text that
    /// is not whitespace remain ([`crate::present::take_draft`] finds the
    /// place, and [`crate::present::solid_bytes`] counts, in the `TextDelta`s
    /// the frontend received); what comes before is the earlier part of a reply
    /// the run keeps (cut at the length limit and continued, or text the run asked again
    /// after: a nudged announcement, a re-issued malformed call, a repair), not
    /// a draft: it stays shown as it was. Until the reply is
    /// accepted it is provisional: a later rejection of the whole text
    /// (`None`) takes it back with the rest.
    DraftRejected {
        capability: String,
        reason: String,
        draft_solid_bytes: Option<usize>,
    },
    /// The turn stopped before the model finished, after the run's one retry
    /// for the cause (see [`crate::RunEnd::Incomplete`]). Arrives before
    /// `Done`; every `TextDelta` of the turn arrives before it. The text since
    /// the last tool call was unfinished narration, never the answer: a
    /// frontend shows the problem in its place
    /// (`present::TurnProblem::incomplete`), which on the second strike
    /// (`ending.recovery_spent`) says to retry, rephrase or switch model.
    TurnIncomplete {
        ending: crate::TurnIncomplete,
    },
    /// The run sends request `n` of the turn to the model `model`: what
    /// streams from here (thoughts, text, the calls the reply makes) belongs
    /// to it, but for text the leak filter held back from the request before
    /// and lets go after this event (`crate::turn::trace` says when). Sent
    /// just before the model's stream, and its `gen_ai.call` span, opens,
    /// inside the turn's `agent.iteration` span `n`: the run sends one
    /// request per iteration, so `n` counts from 1 in each turn and a re-ask
    /// (a rejected draft, a thought cut off, a broken stream sent again, a
    /// reply continued past the length limit) is the next request, with the
    /// next `n`. The summary
    /// call of a compaction is not one of the turn's requests. `sent` is
    /// what the request was sent, after redaction: its system prompt, the
    /// blocks added to it, its tools and the context at its end, each by its
    /// version, with the text only when the session's last request was not
    /// sent that version ([`crate::conversation::sent`]). A frontend that draws no trace
    /// ignores it; the reducer keeps what it carries
    /// ([`crate::turn::trace`]).
    RequestStart {
        n: u32,
        model: String,
        sent: std::sync::Arc<crate::conversation::sent::RequestSent>,
    },
    /// Request `n` is over: its stream ended, and `ending` says how (it
    /// answered, it failed, or the run stopped it). `usage` is that
    /// request's alone: the input and the output, and the input read from
    /// and written to the server's cache when `cache_reported` (only a
    /// stream's closing frame reports them; when the run fell back on a
    /// mid-stream count, or on its estimate of what it sent, they are zero
    /// and not known). `usage_reported` is whether the server reported the
    /// request's tokens at all: a stream that broke before its closing frame
    /// often reports none, and its `usage` is then zero (or the run's
    /// estimate), never a count. `first_token_ms` is how long the model took to begin
    /// answering (`None` when it never did), and `stop` the stop reason the
    /// server reported (`None` when it reported none, or the stream broke or
    /// was stopped by the run). Sent after the stream has ended (the
    /// `gen_ai.call` span is closed), once the request's usage is settled,
    /// after its `ContextUsage`; a cancelled turn sends none for the request
    /// it stopped. The tool calls the reply made start after it and belong to
    /// it. `broke` is what a stream that broke during a tool call held: the
    /// calls the server delivered and its own error. `watch` is what the
    /// repeat watches saw of the stream, for the trace.
    RequestEnd {
        n: u32,
        ending: crate::RequestEnding,
        usage: model::Usage,
        cache_reported: bool,
        usage_reported: bool,
        first_token_ms: Option<u64>,
        stop: Option<model::StopReason>,
        broke: Option<crate::StreamBreak>,
        watch: Option<Box<crate::WatchReport>>,
    },
    /// Mid-stream cumulative usage. Forwarded from the model provider
    /// when it reports incremental usage (Anthropic does this on
    /// `message_start` and each `message_delta`; `OpenAI`'s stream
    /// typically only reports usage in the final chunk). The CLI uses
    /// these to keep the "Working" bar showing live token counts in
    /// the same shape as the end-of-turn stats line.
    UsageUpdate {
        input_tokens: u32,
        output_tokens: u32,
    },
    /// Model output is complete and token totals are final. Persistence and
    /// automatic history maintenance may still be running; frontends should
    /// wait for [`Self::TurnIdle`] before starting queued agent work.
    Done {
        input_tokens: u32,
        output_tokens: u32,
    },
    /// The completed turn's persistence and automatic history maintenance have
    /// settled. This is the safe boundary for releasing frontend prompt locks
    /// and dispatching queued commands/turns.
    TurnIdle,
    Error {
        message: String,
        source: AgentErrorSource,
    },
    /// The run started compacting the saved conversation inside a turn, to
    /// make room for a request (`Compacted { in_turn: true }`, or the refusal,
    /// follows).
    Compacting,
    /// The saved conversation was compacted: `before` messages became `after`.
    /// `in_turn` when it happened inside a turn, to make room for a request
    /// that would otherwise be refused "context full" (it arrives before the
    /// turn's `Done`); otherwise after a turn or for `/compact`.
    Compacted {
        before: usize,
        after: usize,
        in_turn: bool,
        /// The model call that wrote the summary (its model, tokens and
        /// time), `None` when no model wrote one.
        summary: Option<capabilities_core::SummaryCall>,
    },
    /// The run spoke to the model on its own to make it go on, after the
    /// request before it: a guard's nudge ([`crate::conversation::nudge`]). `text` is the
    /// note's body (redacted) before the run wraps it for the model: the
    /// words without the `<lulu_notice>` label, and without the neutralising
    /// of a marker tag the body quotes ([`capabilities_core::defang`]), so a
    /// trace shows the words alone. A kind that is only recorded
    /// ([`crate::NudgeKind::JobEndedEarlier`], [`crate::NudgeKind::JobStopped`])
    /// adds nothing to the conversation: its `text` is what lulu knows and the
    /// model was not told. `None` when it added nothing and sent the same
    /// request again ([`crate::NudgeKind::Resent`], whose `calls` name the
    /// calls the broken stream was writing). Arrives after the request's
    /// `RequestEnd` (the calls it ran, for the gathering notice) and before
    /// the next `RequestStart`. The trace draws it; a frontend that draws no
    /// trace ignores it.
    Nudged {
        kind: crate::NudgeKind,
        text: Option<String>,
        calls: Vec<String>,
    },
    /// Request `n` of the turn was made to fit the window by cutting old
    /// tool output to a stub, for the first time this run: `results` results
    /// (`calls`, the call each answered by its label, one a result), freeing
    /// about `tokens`. A result shed again on a later request (the carried
    /// conversation is shed anew each time) is not said again. Arrives once
    /// the request is final, before its `RequestStart`.
    Shed {
        n: u32,
        results: usize,
        tokens: usize,
        calls: Vec<String>,
    },
    /// The agent's model changed (a switch, or a new config naming another
    /// model): `was` before, `is` now, `None` where none was resolved. It
    /// applies to every session of the agent, from its next request; it is
    /// sent between turns (a switch asked during a turn waits for its end).
    ModelChanged {
        was: Option<model::ModelRef>,
        is: Option<model::ModelRef>,
    },
    /// A rebuild of the agent changed the tools it has (a capability, a
    /// plugin, an MCP server turned on or off, a tool's definition changed):
    /// by name, those added, removed and changed. Sent between turns, after
    /// the rebuild, for every session of the agent.
    ToolsChanged {
        added: Vec<String>,
        removed: Vec<String>,
        changed: Vec<String>,
    },
    /// The server read far less of a request than lulu sent: it cut the
    /// conversation without an error. The run shed old tool output to fit.
    /// Every frontend shows [`crate::present::prompt_cut`] as a notice.
    PromptCut {
        expected: usize,
        reported: usize,
    },
    /// The model thought past its limit and the run stopped the stream:
    /// nothing of the half-reply is kept, and the run goes on as `recovery`
    /// says (asks again without reasoning, or tells the model). Every
    /// frontend shows [`crate::present::thinking_cut`] as a notice.
    ThinkingCut {
        thought: usize,
        limit: usize,
        recovery: crate::ThinkingRecovery,
    },
    /// The model's thinking began to repeat itself and the run stopped the
    /// stream after `thought` tokens of it, `looped` of them the loop:
    /// nothing of the half-reply is kept, and the run goes on as `recovery`
    /// says. Every frontend shows [`crate::present::thinking_repeat`] as a
    /// notice.
    ThinkingRepeat {
        thought: usize,
        looped: usize,
        recovery: crate::ThinkingRecovery,
    },
    /// The reply started repeating itself and the run stopped the stream:
    /// the saved reply ends where the loop began, and the last `bytes` of the
    /// text streamed (`dropped` tokens, estimated) are the loop. A frontend
    /// that still holds the text cuts it back ([`crate::present::drop_tail`]),
    /// and one that already showed it takes it off the screen (the TUI). Every
    /// frontend shows [`crate::present::repeat_cut`] as a notice.
    RepeatCut {
        dropped: usize,
        bytes: usize,
    },
    /// Estimated size of the next turn's request (carried history +
    /// system prompt + tool schemas) vs. the model's input context
    /// window. Emitted after `Compacted`, after each completed turn, after a
    /// model swap, and after a config reload (the window can change with the
    /// model).
    /// Drives the CLI context-utilisation gauge. `used_tokens` is the
    /// cheap char-based estimate (see `model::estimate`), not a true
    /// tokenisation — err generous. `window_tokens == 0` means the endpoint did
    /// not advertise a window, so the UI must present it as unknown.
    /// `split` is the same count in its three parts (the system prompt, the
    /// tool definitions, the messages), adding up to `used_tokens`.
    ContextUsage {
        used_tokens: usize,
        window_tokens: usize,
        split: crate::ContextSplit,
    },
    /// The command catalog changed after a live model/config/capability
    /// rebuild, as the session the rebuild named sees it. Frontends use this to
    /// replace their advertised palette rather than keeping the capability
    /// snapshot captured at process startup.
    SlashCommandsUpdated {
        commands: Vec<SlashCommandSpec>,
    },
    SessionSaved {
        session_id: String,
    },
    /// `session_id`'s live setting `name` is now `value` (canonical
    /// spelling), after an `AgentOp::SetSessionSetting`. It may arrive in the
    /// middle of a turn. Frontends show a session's settings from this event,
    /// never from a global. A session boundary returns settings to their
    /// configured defaults without one: `LoadSession`, `ResetSession` and
    /// `/clear` for the session they name, `NewSession` for every session.
    SessionSettingChanged {
        session_id: String,
        name: String,
        value: String,
        /// What the session ran at before, when the agent could say.
        was: Option<String>,
    },
    /// A new configured default reached the agent (a frontend saved a
    /// choice, or the config was edited), and `session_id`, which had not
    /// chosen its own `name`, keeps the value it ran at, `value`: a saved
    /// default reaches new sessions only. `provider` names the provider of a
    /// setting kept per provider (the effort, the thinking switch). From now
    /// on the session reads as one that chose `value`.
    SessionSettingKept {
        session_id: String,
        name: String,
        value: String,
        provider: Option<model::ProviderName>,
    },
    /// `session_id`'s boundary ran (`LoadSession`, `ResetSession`, `/clear`):
    /// its state is dropped, so its live settings are back at the configured
    /// defaults and whatever was kept for it before (`SessionSettingKept`) is
    /// gone. It follows every event the agent sent for the session before the
    /// boundary, so a frontend that mirrors kept values drops them here.
    SessionReset {
        session_id: String,
    },
    /// The agent applied `AgentOp::NewSession`: history and capability
    /// session state are now reset. The CLI uses this as the boundary for
    /// ignoring stale events after `/clear` cancels an in-flight turn.
    SessionCleared,
    /// A change to `session_id`'s working set (`AgentOp::WatchChanges`): a
    /// tool wrote a file, or a revert put one back. `change.file` is the row
    /// the file now makes, `None` when it no longer differs from the content
    /// the session first saw. It may arrive in the middle of a turn.
    WorkingSetChanged {
        session_id: String,
        change: capabilities_core::ChangeEvent,
    },
    /// Interactive approval request emitted by the agent's approval gateway
    /// when the current mode requires user confirmation for a tool call.
    /// The CLI is expected to surface a prompt and send back an
    /// `AgentOp::ApprovalResponse { approval_id, answer }`. While the
    /// agent is awaiting the response, the chat turn is paused.
    ///
    /// The call's raw `args` are forwarded verbatim; how to summarize them for
    /// a human (or map them onto a structured permission request) is the
    /// frontend's concern, not the agent's — the agent doesn't know any
    /// capability's argument schema.
    ApprovalRequest {
        approval_id: u64,
        tool_name: String,
        /// The arguments that would run: the ones the gates settled on, a
        /// rewrite's included.
        args: Value,
        /// The call by those arguments, as its step names it (§9.6): the
        /// card's title. A gate's rewrite reaches the frontend apart from
        /// this request and may come after it, so the request says it
        /// itself, and [`crate::turn`] renames the step from it.
        label: model::ToolLabel,
        /// The id of the tool call this approval gates — lets a frontend
        /// correlate the prompt with the exact `ToolStart`/`tool_call` it
        /// already showed, instead of inferring "the most recent one".
        call_id: String,
        /// What an allow for this session would cover, in words: the
        /// program (`cargo test`) or the tool (`edit`), from
        /// [`capabilities_core::SessionRule`]. `None` when no rule can cover
        /// the call (a compound command): a frontend then offers no
        /// [`super::ApprovalAnswer::AllowForSession`].
        session_rule: Option<String>,
        /// What made the gate judge the call risky, one finding per reason
        /// (`deletes your home directory` · `~`); empty when it found
        /// nothing. A frontend shows one row under the command for each, and
        /// a call with findings has no `session_rule`: it is allowed once
        /// or denied.
        findings: Vec<model::RiskFinding>,
    },
}

/// Where a turn's [`AgentEvent::Error`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentErrorSource {
    /// The run loop failed: the model, a tool, or a capability errored.
    Run,
    /// The run failed because the model's server ran out of memory for the
    /// request ([`model::ModelError::ServerOutOfMemory`]); the event's message
    /// is the server's own words.
    OutOfMemory,
    /// The user cancelled the turn.
    Cancel,
    /// The session layer failed around the run: the conversation could not be
    /// loaded, or the turn task stopped unexpectedly.
    Agent,
}
