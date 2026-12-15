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

mod api;
mod bounds;
mod builder;
mod call_guards;
mod call_memory;
mod capability_set;
mod close;
mod context;
mod driver;
mod error;
mod event;
mod finish;
mod gathering;
mod hook_guard;
mod job_news;
mod lifecycle;
mod limits;
mod open;
mod output_spec;
mod poison;
mod polling;
mod print_only;
mod progress_scrub;
mod reply;
mod request;
mod resume;
mod run_request;
mod run_state;
mod shell_read;
mod stream;
mod tool_batch;
mod tool_calls;
mod tool_dispatch;
mod tool_gate;
mod tool_recovery;
mod tool_result;
mod turn_history;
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

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEnd<O> {
    /// The model finished with this output.
    Output(O),
    /// The run stopped on tool calls that need the caller's decision. Answer
    /// them with a [`RunRequest::resume`] over this run's
    /// [`AgentResult::messages`], given to [`Runner::run_request`]: the
    /// unanswered tool calls at the end of that history are exactly these.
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
pub use error::{AgentError, RunnerBuildError};
pub use event::{RequestEnding, RunEvent};
pub(crate) use lifecycle::truncate_job_command;
use limits::{
    CUT_REPLY_LIMIT, FINISH_RETRY_LIMIT, MALFORMED_TOOL_RETRY_LIMIT, MAX_TOKENS_CONTINUE_LIMIT,
    NO_PROGRESS_LIMIT, NO_PROGRESS_NOTICE_AT, NO_PROGRESS_STOP, PROACTIVE_KEEP_RECENT,
    RECOVERED_CALL_LIMIT, STALL_NUDGE_LIMIT, STALL_PROGRESS_CALLS, THINKING_STOP_LIMIT,
    TRUNCATED_RESEND_LIMIT, WORK_LEDGER_MAX_ENTRIES, WORK_LEDGER_MAX_LINE,
};
pub use limits::{
    DEFAULT_MAX_ITERATIONS, FAILED_EDIT_LIMIT, QUIET_NOTICE_AFTER, REDUNDANT_RESULT_LIMIT,
    REDUNDANT_RESULT_MIN_BYTES, REFUSED_CALL_STREAK_LIMIT, REPEATED_TOOL_CALL_LIMIT, RUN_LOOP_NAME,
};
pub(crate) use open::open_run::Recovery;
pub use reply::incomplete::{first_line, IncompleteReason, TurnIncomplete};
pub(crate) use reply::incomplete::{
    TITLE as INCOMPLETE_TITLE, TITLE_AGAIN as INCOMPLETE_TITLE_AGAIN,
};
pub(crate) use request::exact_count;
pub use run_request::RunRequest;
pub use stream::stream_break::{BrokenCall, StreamBreak};
pub use stream::thinking_stop::ThinkingRecovery;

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
                ctx.call.id = Arc::from(id);
                ctx.call.decision = decision.cloned();
                ctx.call.progress = Some(progress);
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
