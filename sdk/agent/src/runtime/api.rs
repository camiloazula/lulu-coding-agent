use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::Instrument;

use model::{CallDecision, Message, Model, Part, Usage};

use super::event_sink::Events;
use super::open_run::{RunInput, RunStart};
use super::output_spec::OutputSpec;
use super::run_loop::drive;
use super::{
    AgentError, AgentResult, CapabilitySet, Deps, RunEnd, RunEvent, RunStream, Runner,
    RunnerBuilder, TypedOutput,
};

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
        // Without this, run_loop and every model/tool span underneath would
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
                drive(&agent.core, start).await.map(|messages| messages.all)
            }
            .instrument(parent_span),
        );

        (rx, handle)
    }

    /// Non-streaming run.
    pub async fn run(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_with_events(deps, user_prompt, history, None).await
    }

    /// Like [`Self::run`], but when `events` is supplied every intermediate
    /// [`RunEvent`] is forwarded to it as it happens, so a caller can
    /// render the run live while still receiving the assembled final
    /// result. A closed sink is not fatal — the run keeps draining so it
    /// completes and reports its usage.
    pub async fn run_with_events(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_with_events_images(deps, user_prompt, Vec::new(), history, events)
            .await
    }

    /// Like [`Self::run_with_events`], but the user message also carries
    /// `images` (already-encoded [`Part::Image`]) for vision-capable providers.
    /// The text-only `run_with_events` delegates here with no images.
    pub async fn run_with_events_images(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_prompt_with_events(deps, user_prompt, images, None, history, events)
            .await
    }

    /// Like [`Self::run_with_events_images`], resuming the session's
    /// unfinished last turn as `recovery` says: the conversation layer's
    /// entry point for every turn it runs.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(crate) async fn run_prompt_with_events(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        recovery: Option<super::Recovery>,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        let input = RunInput::Prompt {
            text: user_prompt.to_string(),
            images,
            recovery,
        };
        self.run_input_with_events(deps, input, history, events)
            .await
    }

    /// Resume a run that ended [`RunEnd::Deferred`]: `history` is that run's
    /// [`AgentResult::messages`] (or the same conversation reloaded from
    /// anywhere, since nothing is kept in process), and `decisions` answer
    /// some or all of the deferred calls by their original ids.
    ///
    /// The unanswered tool calls at the end of `history` run first, through
    /// the same gates as any call: the approval gate honours a decision, and
    /// a call left without one is gated again (and may defer again). Their
    /// results are appended as a new message, then the model loop continues.
    /// Fails with [`AgentError::Resume`], before any hook fires, when the
    /// history does not end on unanswered tool calls or a decision names
    /// another call.
    pub async fn resume(
        self: &Arc<Self>,
        deps: D,
        decisions: Vec<CallDecision>,
        history: &[Message],
    ) -> Result<AgentResult<O>, AgentError> {
        self.resume_with_events(deps, decisions, history, None)
            .await
    }

    /// Like [`Self::resume`], forwarding every intermediate [`RunEvent`]
    /// to `events` as [`Self::run_with_events`] does.
    pub async fn resume_with_events(
        self: &Arc<Self>,
        deps: D,
        decisions: Vec<CallDecision>,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_input_with_events(deps, RunInput::Resume(decisions), history, events)
            .await
    }

    /// Drive one run to its [`AgentResult`], forwarding intermediate events
    /// to `events`. The shared body of every non-streaming entry point.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn run_input_with_events(
        self: &Arc<Self>,
        deps: D,
        input: RunInput,
        history: &[Message],
        events: Option<mpsc::Sender<RunEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        let (tx, mut rx) = mpsc::channel::<RunEvent<O>>(256);
        let mut output: Option<O> = None;
        let mut deferred = None;
        let mut incomplete = None;
        let mut usage = Usage::default();
        let mut error: Option<AgentError> = None;

        // Poll the run loop and its event drain in one future tree. Cancellation
        // now drops the model/tool future directly; there is no nested spawned
        // task whose abort could outlive the agent's joined turn task.
        // On the heap: the loop holds the whole open run, and a caller's
        // future that held it inline would be as large.
        let start = RunStart {
            deps,
            input,
            history: history.to_vec(),
            events: Events::new(tx),
            output: OutputSpec::of::<O>(self.core.finish_tool_name),
        };
        let run_loop = Box::pin(drive(&self.core, start));
        let drain_events = async {
            while let Some(event) = rx.recv().await {
                match event {
                    RunEvent::FinalOutput(o) => {
                        output = Some(o.clone());
                        if let Some(sink) = &events {
                            sink.send(RunEvent::FinalOutput(o)).await.ok();
                        }
                    }
                    RunEvent::Deferred(calls) => {
                        deferred = Some(calls.clone());
                        if let Some(sink) = &events {
                            sink.send(RunEvent::Deferred(calls)).await.ok();
                        }
                    }
                    RunEvent::TurnIncomplete(ending) => {
                        incomplete = Some(ending.clone());
                        if let Some(sink) = &events {
                            sink.send(RunEvent::TurnIncomplete(ending)).await.ok();
                        }
                    }
                    RunEvent::Done { usage: u, .. } => {
                        usage = u.clone();
                        if let Some(sink) = &events {
                            sink.send(RunEvent::Done { usage: u }).await.ok();
                        }
                    }
                    RunEvent::Error(e) => {
                        error.get_or_insert(e);
                    }
                    other => {
                        if let Some(sink) = &events {
                            sink.send(other).await.ok();
                        }
                    }
                }
            }
        };

        let (joined, ()) = tokio::join!(run_loop, drain_events);
        if let Some(e) = error {
            return Err(e);
        }
        let messages = joined?;
        let end = match (deferred, incomplete, output) {
            (Some(calls), _, _) => RunEnd::Deferred(calls),
            (None, Some(incomplete), _) => RunEnd::Incomplete(incomplete),
            (None, None, Some(output)) => RunEnd::Output(output),
            (None, None, None) => {
                return Err(AgentError::OutputParse(
                    "output parse: no output produced".into(),
                ))
            }
        };

        Ok(AgentResult {
            end,
            messages: messages.all,
            new_messages: messages.new,
            usage,
        })
    }
}
