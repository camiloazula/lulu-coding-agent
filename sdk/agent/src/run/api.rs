//! What a caller of the run loop holds: [`Runner`](super::Runner)'s methods, its
//! builder, a [`RunRequest`](super::RunRequest) and a resumed one, the preview of
//! a request, and the bounds its types meet.

use std::marker::PhantomData;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::Instrument;

use capabilities_core::{CapabilityContext, RequestEdit};
use model::{CallDecision, Message, Model, Part, ToolDef, ToolLabel};

use super::close::RunOutcome;
use super::driver::drive;
use super::event::sink::Events;
use super::open::open_run::{RunInput, RunStart};
use super::request::{fold_system_suffix, request_messages};
use super::tools::tool_dispatch::tool_label;
use super::{
    CapabilitySet, Deps, RunEnd, RunError, RunEvent, RunResult, RunStream, RunnerCore, TypedOutput,
};
use context::all_tool_defs;
use output_spec::{output_parse, OutputSpec};
use run_request::RunRequest;

pub(super) mod bounds;
pub(super) mod context;
pub(super) mod output_spec;
pub(super) mod resume;
pub(super) mod run_request;
mod runner_builder;

pub use runner_builder::RunnerBuilder;

pub struct Runner<D, O> {
    pub(in crate::run) core: RunnerCore<D>,
    _phantom: PhantomData<(D, O)>,
}

impl<D: Deps, O: TypedOutput> Runner<D, O> {
    pub fn builder() -> RunnerBuilder<D, O> {
        RunnerBuilder::new()
    }

    pub fn model(&self) -> &Arc<dyn Model> {
        &self.core.model
    }

    pub fn system_prompt(&self) -> &str {
        &self.core.system_prompt
    }

    /// How many steps one turn may take before it is asked to report
    /// ([`RunnerBuilder::max_iterations`]).
    pub fn max_iterations(&self) -> u32 {
        self.core.max_iterations
    }

    /// The reasoning-effort setting requests carry, when one was given
    /// ([`RunnerBuilder::effort`]).
    pub fn effort(&self) -> Option<&capabilities_core::LiveSetting> {
        self.core.effort.as_ref()
    }

    /// The thinking on/off setting, when one was given
    /// ([`RunnerBuilder::thinking`]).
    pub fn thinking(&self) -> Option<&capabilities_core::LiveSetting> {
        self.core.thinking.as_ref()
    }

    /// The capability dispatcher. Hooks are fired through its methods; there
    /// is deliberately no raw slice accessor on the agent.
    pub fn capability_set(&self) -> &CapabilitySet {
        &self.core.capabilities
    }

    /// Full streaming run. Returns a channel receiver + background task handle.
    ///
    /// The handle gives the run's whole conversation when it ends with an
    /// output, deferred calls or incomplete (the receiver's `FinalOutput`,
    /// `Deferred` or `TurnIncomplete`, then `Done`, say which), and the
    /// error when it fails, wherever it failed. A failed run sends that error
    /// as [`RunEvent::Error`] too, but for a failed model stream, which only
    /// the handle reports. An `Error` in place of `FinalOutput`, on a run
    /// whose handle gives its conversation, is the output failing to decode
    /// as `O` on its way to the receiver, which the run checked it does.
    pub fn run_stream(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: Vec<Message>,
    ) -> RunStream<O> {
        self.run_stream_with_images(deps, user_prompt, Vec::new(), history)
    }

    /// Like [`Self::run_stream`], but the user message also carries `images`
    /// (already-encoded [`Part::Image`] values) so a vision-capable provider
    /// receives the pixels. The text-only `run_stream` delegates here with no
    /// images.
    pub fn run_stream_with_images(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        history: Vec<Message>,
    ) -> RunStream<O> {
        let (tx, rx) = mpsc::channel::<RunEvent<O>>(256);
        let agent = self.clone();
        let input = RunInput::Prompt {
            text: user_prompt.to_string(),
            images,
            recovery: None,
        };

        // Propagate the caller's span (typically agent's `session.turn`)
        // into the spawned task so trace context survives `tokio::spawn`.
        // Without this, `drive` and every model/tool span underneath would
        // be orphaned roots in the trace tree.
        let parent_span = tracing::Span::current();
        let handle = tokio::spawn(
            async move {
                let start = RunStart {
                    deps,
                    input,
                    history,
                    events: Events::new(tx),
                    output: OutputSpec::of::<O>(agent.core.finish_tool_name),
                };
                drive(&agent.core, start)
                    .await
                    .map(|outcome| outcome.messages.all)
            }
            .instrument(parent_span),
        );

        (rx, handle)
    }

    /// Non-streaming run.
    ///
    /// Deprecated: build a `RunRequest::prompt(..).history(..)` and call
    /// [`Self::run_request`].
    #[deprecated(since = "0.1.0", note = "use Runner::run_request with a RunRequest")]
    pub async fn run(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
    ) -> Result<RunResult<O>, RunError> {
        self.run_request(deps, RunRequest::prompt(user_prompt).history(history))
            .await
    }

    /// Like [`Self::run`], but when `events` is supplied every intermediate
    /// [`RunEvent`] is forwarded to it as it happens, so a caller can
    /// render the run live while still receiving the assembled final
    /// result. A closed sink is not fatal — the run keeps draining so it
    /// completes and reports its usage.
    ///
    /// Deprecated: build a `RunRequest::prompt(..).history(..).events(..)` and
    /// call [`Self::run_request`].
    #[deprecated(since = "0.1.0", note = "use Runner::run_request with a RunRequest")]
    pub async fn run_with_events(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<RunResult<O>, RunError> {
        let request = RunRequest::prompt(user_prompt).history(history);
        self.run_request(deps, request.events_opt(events)).await
    }

    /// Like [`Self::run_with_events`], but the user message also carries
    /// `images` (already-encoded [`Part::Image`]) for vision-capable providers.
    ///
    /// Deprecated: build a
    /// `RunRequest::prompt(..).images(..).history(..).events(..)` and call
    /// [`Self::run_request`].
    #[deprecated(since = "0.1.0", note = "use Runner::run_request with a RunRequest")]
    pub async fn run_with_events_images(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<RunResult<O>, RunError> {
        let request = RunRequest::prompt(user_prompt).images(images);
        self.run_request(deps, request.history(history).events_opt(events))
            .await
    }

    /// Resume a run that ended [`RunEnd::Deferred`]: `history` is that run's
    /// [`RunResult::messages`] (or the same conversation reloaded from
    /// anywhere, since nothing is kept in process), and `decisions` answer
    /// some or all of the deferred calls by their original ids.
    ///
    /// The unanswered tool calls at the end of `history` run first, through
    /// the same gates as any call: the approval gate honours a decision, and
    /// a call left without one is gated again (and may defer again). Their
    /// results are appended as a new message, then the model loop continues.
    /// Fails with [`RunError::Resume`], before any hook fires, when the
    /// history does not end on unanswered tool calls or a decision names
    /// another call.
    ///
    /// Deprecated: build a `RunRequest::resume(..).history(..)` and call
    /// [`Self::run_request`].
    #[deprecated(since = "0.1.0", note = "use Runner::run_request with a RunRequest")]
    pub async fn resume(
        self: &Arc<Self>,
        deps: D,
        decisions: Vec<CallDecision>,
        history: &[Message],
    ) -> Result<RunResult<O>, RunError> {
        self.run_request(deps, RunRequest::resume(decisions).history(history))
            .await
    }

    /// Like [`Self::resume`], forwarding every intermediate [`RunEvent`]
    /// to `events` as [`Self::run_with_events`] does.
    ///
    /// Deprecated: build a `RunRequest::resume(..).history(..).events(..)` and
    /// call [`Self::run_request`].
    #[deprecated(since = "0.1.0", note = "use Runner::run_request with a RunRequest")]
    pub async fn resume_with_events(
        self: &Arc<Self>,
        deps: D,
        decisions: Vec<CallDecision>,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<RunResult<O>, RunError> {
        let request = RunRequest::resume(decisions).history(history);
        self.run_request(deps, request.events_opt(events)).await
    }

    /// Drive the run `request` asks for to its [`RunResult`], forwarding
    /// intermediate events to its sink when it has one: a prompt to answer
    /// ([`RunRequest::prompt`]) or deferred calls to resume
    /// ([`RunRequest::resume`]). The one entry point that waits for the run's
    /// end; [`Self::run_stream`] streams it instead. A failed run is the
    /// `Err`, never an event: every event but [`RunEvent::Error`] reaches the
    /// sink.
    pub async fn run_request(
        &self,
        deps: D,
        request: RunRequest<'_, O>,
    ) -> Result<RunResult<O>, RunError> {
        let RunRequest {
            input,
            history,
            events,
        } = request;
        // The loop sends each event straight to the caller's sink, with no
        // queue of the run's own between them: an event the loop sent is in
        // the caller's channel before the loop goes on, so a caller can put
        // its own messages after the run's (the session layer's questions).
        // The run is polled in the caller's future: cancellation drops the
        // model and tool futures directly, with no spawned task to outlive it.
        // On the heap: the loop holds the whole open run, and a caller's
        // future that held it inline would be as large.
        let start = RunStart {
            deps,
            input,
            history: history.to_vec(),
            events: Events::to_caller(events),
            output: OutputSpec::of::<O>(self.core.finish_tool_name),
        };
        let outcome = Box::pin(drive(&self.core, start)).await;
        let RunOutcome {
            end,
            messages,
            usage,
        } = outcome?;
        Ok(RunResult {
            end: decode_end(end)?,
            messages: messages.all,
            new_messages: messages.new,
            usage,
        })
    }

    /// The tool schemas shipped with every request (the registered tools),
    /// excluding the synthetic `_return_output` tool that only exists for
    /// structured-output runs. Used by the `/context` report to account for the
    /// per-request tool-schema overhead.
    pub fn tool_defs(&self) -> Vec<ToolDef> {
        all_tool_defs(&self.core, None)
    }

    /// Dry-run request assembly for `history`, returning the `(messages, tools)`
    /// a model request WOULD carry: the base system prompt, the history, the
    /// static tool defs, then every capability's `before_request` applied to a
    /// throwaway working copy (the same hook the real request path fires), with
    /// the system suffix folded in. This is the ONE authoritative assembly path
    /// the `/context` gauge should measure against — callers must not
    /// re-derive it (that copy silently drifts as assembly changes).
    ///
    /// Deliberately omits what shapes only the wire form, not the accounted
    /// context: the per-turn work ledger, proactive tool-result shedding,
    /// request validate/repair, and outgoing redaction. Those are turn-time
    /// concerns; the gauge reports the pre-shed carried size, which is also the
    /// input the compaction auto-threshold wants. `ctx` supplies the hook run
    /// state (session id, window, dry-run flag); build it detached for a
    /// preview.
    pub async fn preview_request(
        &self,
        ctx: &CapabilityContext,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>) {
        let (messages, tools, _) = self.preview_request_parts(ctx, history).await;
        (messages, tools)
    }

    /// [`Self::preview_request`], and the part of its system prompt the
    /// capabilities added to the base prompt (the workspace context and the
    /// skills), so a report can say how much of the system prompt is theirs.
    pub async fn preview_request_parts(
        &self,
        ctx: &CapabilityContext,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>, String) {
        let mut messages = request_messages(&self.core.system_prompt, history, &[]);
        let mut tools = self.tool_defs();
        let mut system_suffix = String::new();
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
            };
            // Nothing of who added what is kept for a preview.
            let mut added = crate::run::request::sent_parts::Added::default();
            self.core
                .capabilities
                .before_request(ctx, &mut edit, &mut added)
                .await;
        }
        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }
        (messages, tools, system_suffix)
    }

    /// What a person sees of a call of `name`: [`tool_label`], for the
    /// callers outside the run loop.
    pub(crate) fn tool_label(&self, name: &str, args: &serde_json::Value) -> ToolLabel {
        tool_label(&self.core, name, args)
    }
}

/// How the run ended, its output decoded as `O`. The loop checked that it
/// decodes (`OutputSpec::check`); were it not to (a `Deserialize` that is
/// not a function of its input), the run fails with that decode's text.
fn decode_end<O: TypedOutput>(end: RunEnd<serde_json::Value>) -> Result<RunEnd<O>, RunError> {
    Ok(match end {
        RunEnd::Output(value) => {
            RunEnd::Output(serde_json::from_value(value).map_err(|error| output_parse(&error))?)
        }
        RunEnd::Deferred(calls) => RunEnd::Deferred(calls),
        RunEnd::Incomplete(incomplete) => RunEnd::Incomplete(incomplete),
    })
}
