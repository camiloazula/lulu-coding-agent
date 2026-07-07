use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::Instrument;

use capabilities_core::Capability;
use model::{Message, Model, Part, Usage};

use super::lifecycle::AbortOnDrop;
use super::{Agent, AgentBuilder, AgentError, AgentEvent, AgentResult, AgentStream, CapabilitySet};

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub fn builder() -> AgentBuilder<D, O> {
        AgentBuilder::new()
    }

    pub fn model(&self) -> &Arc<dyn Model> {
        &self.model
    }

    pub fn system_prompt(&self) -> &str {
        &self.system_prompt
    }

    pub fn capabilities(&self) -> &[Arc<dyn Capability>] {
        &self.capabilities
    }

    pub fn capability_set(&self) -> CapabilitySet {
        self.capabilities.clone()
    }

    /// Full streaming run. Returns a channel receiver + background task handle.
    pub fn run_stream(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: Vec<Message>,
    ) -> AgentStream<O> {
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
    ) -> AgentStream<O> {
        let (tx, rx) = mpsc::channel::<AgentEvent<O>>(256);
        let agent = self.clone();
        let user_prompt = user_prompt.to_string();

        // Propagate the caller's span (typically engine's `session.turn`)
        // into the spawned task so trace context survives `tokio::spawn`.
        // Without this, run_loop and every model/tool span underneath would
        // be orphaned roots in the trace tree.
        let parent_span = tracing::Span::current();
        let handle = tokio::spawn(
            async move {
                agent
                    .run_loop(deps, &user_prompt, images, history, tx)
                    .await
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
    /// [`AgentEvent`] is forwarded to it as it happens, so a caller can
    /// render the run live while still receiving the assembled final
    /// result. A closed sink is not fatal — the run keeps draining so it
    /// completes and reports its usage.
    pub async fn run_with_events(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
        events: Option<mpsc::Sender<AgentEvent<O>>>,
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
        events: Option<mpsc::Sender<AgentEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        let (mut rx, handle) =
            self.run_stream_with_images(deps, user_prompt, images, history.to_vec());
        // Tie the spawned `run_loop` task's lifetime to this future. A bare
        // `JoinHandle` does NOT abort on drop, so abandoning this future —
        // for example by dropping a timed-out caller future — would leave the
        // task running and billing model calls. The guard aborts it on drop
        // (H10).
        let mut guard = AbortOnDrop::new(handle);
        let mut output: Option<O> = None;
        let mut usage = Usage::default();
        let mut error: Option<AgentError> = None;

        while let Some(event) = rx.recv().await {
            match event {
                AgentEvent::FinalOutput(o) => {
                    output = Some(o.clone());
                    if let Some(sink) = &events {
                        sink.send(AgentEvent::FinalOutput(o)).await.ok();
                    }
                }
                AgentEvent::Done { usage: u, .. } => {
                    usage = u.clone();
                    if let Some(sink) = &events {
                        sink.send(AgentEvent::Done { usage: u }).await.ok();
                    }
                }
                AgentEvent::Error(e) => {
                    error.get_or_insert(e);
                    continue;
                }
                other => {
                    if let Some(sink) = &events {
                        sink.send(other).await.ok();
                    }
                }
            }
        }

        let joined = guard
            .join()
            .await
            .map_err(|e| AgentError::TaskJoin(e.to_string()))?;
        if let Some(e) = error {
            return Err(e);
        }
        let messages = joined?;
        let output = output
            .ok_or_else(|| AgentError::OutputParse("output parse: no output produced".into()))?;

        Ok(AgentResult {
            output,
            messages,
            usage,
        })
    }
}
