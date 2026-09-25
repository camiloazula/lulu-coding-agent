//! One user turn, run by the single agent.
//!
//! There is no orchestrator, no role registry, no manifest — LULU is one
//! brain. The engine hands the turn here; we run the main bundle's agent
//! ([`agent::Agent`]) in its flat tool-calling loop and forward its
//! [`AgentEvent`] stream to the engine's [`EngineEvent`] stream so the CLI
//! renders thinking, tool activity, and the streamed answer live. The agent
//! already carries the full tool set and every capability's instruction block
//! (composed in [`agent::bundle`]); this layer adds only event translation.

use std::sync::Arc;

use agent::{Agent, AgentError, AgentEvent, CapabilityContext, RunEnd};
use model::{ApprovalProvider, Message, Part, Usage};
use tokio::sync::mpsc;

use crate::events::EngineEvent;
use crate::stream_filter::StreamFilter;

/// What a turn produces across the agent/engine seam.
///
/// The agent may use a rich tool transcript internally, but durable cross-turn
/// history is a reconstruction of successful turns, saved to session memory:
/// the expanded user message plus the final assistant answer, both taken from
/// [`Self::new_messages`] with their run and conversation ids. Tool calls and
/// tool results do not cross into durable history.
pub(crate) struct TurnOutcome {
    /// Final user-facing text, already streamed live. The engine may rewrite
    /// the durable copy (for example, head + spill marker + tail) before
    /// recording/persisting it.
    pub output: String,
    pub usage: Usage,
    /// Every message the run appended, stamped with its run id and the
    /// session's conversation id; the user message comes first.
    pub new_messages: Vec<Message>,
}

/// One turn of the single agent. Built by the engine from the main bundle's
/// agent, the history loaded for the op's session, and the capability context
/// the bundle derives from that session id, then `run` on a task so the
/// engine's op loop can keep multiplexing control ops (Cancel, Shutdown,
/// `ApprovalResponse`) while it streams.
pub(crate) struct AgentTurn {
    /// The engine's main agent — full tool set, composed system prompt, and the
    /// loaded capabilities (whose lifecycle hooks the run loop fires).
    pub agent: Arc<Agent<CapabilityContext, String>>,
    /// The prior conversation, loaded from session memory for this turn. The
    /// agent appends this turn's messages to its own copy; the engine saves the
    /// user + final-answer pair back to session memory afterwards.
    pub history: Vec<Message>,
    /// The user's message (with `@file` mentions already expanded).
    pub user_text: String,
    /// Images inlined from the input (drop / `@path`), encoded as
    /// [`Part::Image`]. Carried out-of-band from `user_text` so the agent
    /// builds a multimodal request; empty for a plain text turn.
    pub user_images: Vec<Part>,
    /// The interactive approval channel for this turn, placed on the
    /// `CapabilityContext` so the permission capability's `before_tool` gate
    /// can prompt the user and await the answer.
    pub approval: Arc<dyn ApprovalProvider>,
    /// The session's capability context from
    /// [`agent::AgentBundle::session_context`]: session id and state, the
    /// session-memory resource, and the workspace roots.
    pub context: CapabilityContext,
    /// Completion registry for cancellation-only async lifecycle hooks.
    pub cleanup_tracker: capabilities_core::AsyncCleanupTracker,
}

impl AgentTurn {
    pub(crate) async fn run(
        self,
        event_tx: mpsc::Sender<EngineEvent>,
    ) -> Result<TurnOutcome, AgentError> {
        // The capability context for this turn: the session's context plus
        // the interactive approval channel (the engine's bridge to the
        // frontend prompt, which the permission capability's gate delegates
        // to) and the turn's cleanup tracker.
        let mut ctx = self.context;
        ctx.approval = self.approval.clone();
        ctx.set_cleanup_tracker(self.cleanup_tracker.clone());

        // The agent's run-loop emits `AgentEvent<String>`; a forwarding future
        // translates those into the engine's `EngineEvent`s (filtering leaked
        // reasoning/tool meta-tags out of the streamed text). `run_with_events`
        // drives the loop and, when it returns, drops the sender — which ends
        // the forwarder.
        let (ev_tx, ev_rx) = mpsc::channel::<AgentEvent<String>>(256);
        let run = self.agent.run_with_events_images(
            ctx,
            &self.user_text,
            self.user_images.clone(),
            &self.history,
            Some(ev_tx),
        );

        // Keep forwarding inside this turn task instead of spawning a detached
        // child. `drive_turn` aborts this task on Cancel/NewSession; a plain
        // spawned JoinHandle would be dropped (and therefore detached), letting
        // it drain buffered deltas after the caller had emitted the cancel/reset
        // boundary. `join!` polls both futures together, so aborting the turn
        // drops the model run and its forwarder atomically. On normal completion
        // the model sender closes and the forwarder still drains every event
        // before the outcome crosses back to the engine.
        let (result, ()) = tokio::join!(run, forward_agent_events(ev_rx, event_tx));

        let res = result?;
        match res.end {
            RunEnd::Output(output) => Ok(TurnOutcome {
                // The streamed deltas were already filtered live; clean the
                // assembled answer the same way before it's recorded to history
                // and replayed.
                output: filter_text(&output),
                usage: res.usage,
                new_messages: res.new_messages,
            }),
            // The engine answers approvals inline: the channel it installs
            // allows or denies, never defers. Approvals as data belong to a
            // host that drives `Agent::resume` itself.
            RunEnd::Deferred(calls) => Err(AgentError::Capability(format!(
                "the run deferred {} tool call(s) for a decision; this frontend \
                 answers approvals inline and cannot resume them",
                calls.len()
            ))),
        }
    }
}

/// Forward the agent's run-loop events to the engine event stream so the user
/// watches it work in real time: live reasoning, every tool call's start/end,
/// usage, and the streamed answer. `FinalOutput` / `Done` / `Error` are not
/// forwarded — they are consumed by `run_with_events`'s return value (the
/// assembled output, the usage, and any error).
async fn forward_agent_events(
    mut rx: mpsc::Receiver<AgentEvent<String>>,
    tx: mpsc::Sender<EngineEvent>,
) {
    // Weak local models sometimes leak `<thinking>` / `</thinking>` / tool-call
    // markers as raw text; strip them from what reaches the screen.
    let mut filter = StreamFilter::new();
    while let Some(event) = rx.recv().await {
        match event {
            AgentEvent::TextDelta(d) => {
                let safe = filter.push(&d);
                if !safe.is_empty() {
                    let _ = tx.send(EngineEvent::TextDelta { data: safe }).await;
                }
            }
            AgentEvent::ThinkingDelta(d) => {
                let _ = tx.send(EngineEvent::ThinkingDelta { data: d }).await;
            }
            AgentEvent::ToolStart {
                name,
                args,
                call_id,
            } => {
                let _ = tx
                    .send(EngineEvent::ToolStart {
                        name,
                        args,
                        call_id,
                    })
                    .await;
            }
            AgentEvent::ToolEnd { call_id, result } => {
                let _ = tx.send(EngineEvent::ToolEnd { call_id, result }).await;
            }
            AgentEvent::UsageUpdate { input, output } => {
                let _ = tx
                    .send(EngineEvent::UsageUpdate {
                        input_tokens: input,
                        output_tokens: output,
                    })
                    .await;
            }
            _ => {}
        }
    }
    let remainder = filter.flush();
    if !remainder.is_empty() {
        let _ = tx.send(EngineEvent::TextDelta { data: remainder }).await;
    }
}

/// Run a complete string through [`StreamFilter`] once (push + flush) to strip
/// leaked reasoning/tool meta-tags before the answer is recorded to history.
fn filter_text(s: &str) -> String {
    let mut filter = StreamFilter::new();
    let mut out = filter.push(s);
    out.push_str(&filter.flush());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A stream that floods the agent-event channel and then stays open. With
    /// the old detached forwarding task this leaves a sender blocked behind the
    /// engine-event channel when the outer turn is aborted.
    struct FloodModel;

    #[async_trait::async_trait]
    impl model::Model for FloodModel {
        fn name(&self) -> &'static str {
            "flood-model"
        }

        async fn complete(
            &self,
            _req: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            std::future::pending().await
        }

        fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
            use futures::StreamExt as _;

            let deltas = futures::stream::iter(
                (0..512).map(|n| Ok(model::StreamEvent::TextDelta(format!("delta-{n}")))),
            );
            Box::pin(deltas.chain(futures::stream::pending()))
        }
    }

    /// Calls one tool, once.
    struct OneCallModel;

    #[async_trait::async_trait]
    impl model::Model for OneCallModel {
        fn name(&self) -> &'static str {
            "one-call-model"
        }

        async fn complete(
            &self,
            _req: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            std::future::pending().await
        }

        fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
            let frames = [
                model::StreamEvent::ToolCallStart {
                    id: "c1".into(),
                    name: "write_it".into(),
                },
                model::StreamEvent::ToolCallArgsDelta {
                    id: "c1".into(),
                    fragment: "{}".into(),
                },
                model::StreamEvent::ToolCallEnd { id: "c1".into() },
                model::StreamEvent::Done {
                    usage: Usage::default(),
                    stop: Some(model::StopReason::ToolUse),
                },
            ];
            Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
        }
    }

    /// Defers every call, as a gate with no channel to the user does.
    struct DeferEverything;

    #[async_trait::async_trait]
    impl agent::Capability for DeferEverything {
        fn name(&self) -> &'static str {
            "defer-everything"
        }

        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> capabilities_core::ToolGate {
            capabilities_core::ToolGate::Defer
        }
    }

    #[tokio::test]
    async fn a_deferred_run_is_an_error_for_the_inline_frontend() {
        let tool = model::Tool::from_def(
            model::ToolDef::new(
                "write_it",
                "writes",
                serde_json::json!({"type":"object","properties":{}}),
            ),
            |_ctx: CapabilityContext, _args: serde_json::Value| async {
                Ok::<String, String>("{}".to_string())
            },
        );
        let agent = Arc::new(
            Agent::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(OneCallModel))
                .system_prompt("test")
                .tool(tool)
                .capabilities(vec![Arc::new(DeferEverything)])
                .build()
                .expect("test agent has a model"),
        );
        let turn = AgentTurn {
            agent,
            history: Vec::new(),
            user_text: "go".to_string(),
            user_images: Vec::new(),
            approval: Arc::new(capabilities_core::DeniedApproval),
            context: CapabilityContext::detached(),
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
        };
        let (event_tx, _event_rx) = mpsc::channel(64);

        let Err(error) = turn.run(event_tx).await else {
            panic!("a deferred run must not settle as a turn");
        };
        assert!(
            error.to_string().contains("deferred 1 tool call"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn aborting_turn_cannot_forward_deltas_after_reset_boundary() {
        let model = Arc::new(FloodModel);
        let agent = Arc::new(
            Agent::<CapabilityContext, String>::builder()
                .model_arc(model)
                .system_prompt("test")
                .build()
                .expect("test agent has a model"),
        );
        let turn = AgentTurn {
            agent,
            history: Vec::new(),
            user_text: "go".to_string(),
            user_images: Vec::new(),
            approval: Arc::new(capabilities_core::DeniedApproval),
            context: {
                let mut ctx = CapabilityContext::detached();
                ctx.session_id = Arc::from("test-session");
                ctx
            },
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
        };

        // Capacity one deterministically parks the event forwarder on its
        // second delta while the first occupies the channel.
        let (event_tx, mut event_rx) = mpsc::channel(1);
        let reset_tx = event_tx.clone();
        let handle = tokio::spawn(turn.run(event_tx));
        tokio::time::timeout(Duration::from_secs(2), async {
            while event_rx.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("first delta should reach the engine event channel");
        // Give the producer enough polls to queue more deltas behind the
        // blocked forwarder before cancellation.
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }

        handle.abort();
        let Err(join_error) = handle.await else {
            panic!("turn should be aborted");
        };
        assert!(
            join_error.is_cancelled(),
            "abort must cancel the whole turn task"
        );

        // Queue the same kind of boundary the engine emits after clearing a
        // session while the channel is still full. A detached forwarder was
        // already waiting for that slot and would win it, placing a stale delta
        // before (and then more after) SessionCleared.
        let reset = tokio::spawn(async move {
            reset_tx
                .send(EngineEvent::SessionCleared)
                .await
                .expect("test receiver stays open");
        });
        assert!(matches!(
            event_rx.recv().await,
            Some(EngineEvent::TextDelta { .. })
        ));
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
                .await
                .expect("reset marker should not be blocked by a stale forwarder"),
            Some(EngineEvent::SessionCleared)
        ));
        reset.await.expect("reset sender task should finish");

        assert!(
            tokio::time::timeout(Duration::from_millis(100), event_rx.recv())
                .await
                .expect("event channel should close once reset is delivered")
                .is_none(),
            "no stale turn delta may cross the reset boundary"
        );
    }
}
