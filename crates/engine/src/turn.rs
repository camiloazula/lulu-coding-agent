//! One user turn, run by the single agent.
//!
//! There is no orchestrator, no role registry, no manifest — lulu is one
//! brain. The engine hands the turn here; we run the main bundle's agent
//! ([`agent::Agent`]) in its flat tool-calling loop and forward its
//! [`AgentEvent`] stream to the engine's [`EngineEvent`] stream so the CLI
//! renders thinking, tool activity, and the streamed answer live. The agent
//! already carries the full tool set and every capability's instruction block
//! (composed in [`agent::bundle`]); this layer adds only event translation.

use std::sync::Arc;

use agent::{Agent, AgentError, AgentEvent, CapabilityContext};
use model::{ApprovalProvider, Message, Part, Usage};
use tokio::sync::mpsc;

use crate::events::EngineEvent;
use crate::stream_filter::StreamFilter;

/// What a turn produces across the agent/engine seam.
///
/// The agent may use a rich tool transcript internally, but durable cross-turn
/// history is an engine-owned reconstruction of successful turns: the expanded
/// user message plus the final assistant answer. Tool calls and tool results do
/// not cross this seam into durable history.
pub(crate) struct TurnOutcome {
    /// Final user-facing text, already streamed live. The engine may rewrite
    /// the durable copy (for example, head + spill marker + tail) before
    /// recording/persisting it.
    pub output: String,
    pub usage: Usage,
}

/// One turn of the single agent. Built by the engine from the main bundle's
/// agent plus the carried history, then `run` on a task so the engine's op
/// loop can keep multiplexing control ops (Cancel, Shutdown, `ApprovalResponse`)
/// while it streams.
pub(crate) struct AgentTurn {
    /// The engine's main agent — full tool set, composed system prompt, and the
    /// loaded capabilities (whose lifecycle hooks the run loop fires).
    pub agent: Arc<Agent<CapabilityContext, String>>,
    /// The prior conversation. The agent appends this turn's messages to its
    /// own copy; the engine records the user + final-answer pair afterwards.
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
    /// Stable conversation identity used to scope persisted spill artifacts.
    pub session_id: String,
    /// Engine-owned store for capability state scoped to this active session.
    pub session_state: capabilities_core::SessionState,
}

impl AgentTurn {
    pub(crate) async fn run(
        self,
        event_tx: mpsc::Sender<EngineEvent>,
    ) -> Result<TurnOutcome, AgentError> {
        // The capability context for this turn. The interactive approval
        // channel is the engine's bridge to the TUI prompt; the permission
        // capability's gate delegates to it. (Phase 3 will also populate the
        // context window for the compaction capability.)
        let mut ctx = CapabilityContext::detached();
        ctx.approval = self.approval.clone();
        ctx.session_id = Arc::from(self.session_id);
        ctx.session_state = self.session_state.clone();

        // The agent's run-loop emits `AgentEvent<String>`; a forwarder task
        // translates those into the engine's `EngineEvent`s (filtering leaked
        // reasoning/tool meta-tags out of the streamed text). `run_with_events`
        // drives the loop and, when it returns, drops the sender — which ends
        // the forwarder.
        let (ev_tx, ev_rx) = mpsc::channel::<AgentEvent<String>>(256);
        let forwarder = tokio::spawn(forward_agent_events(ev_rx, event_tx));

        let result = self
            .agent
            .run_with_events_images(
                ctx,
                &self.user_text,
                self.user_images.clone(),
                &self.history,
                Some(ev_tx),
            )
            .await;

        forwarder.await.ok();

        match result {
            Ok(res) => Ok(TurnOutcome {
                // The streamed deltas were already filtered live; clean the
                // assembled answer the same way before it's recorded to history
                // and replayed.
                output: filter_text(&res.output),
                usage: res.usage,
            }),
            Err(e) => Err(e),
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
