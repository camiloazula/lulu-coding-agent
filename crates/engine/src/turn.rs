//! One user turn, run by the single agent.
//!
//! There is no orchestrator, no role registry, no manifest — LULU is one
//! brain. The engine hands the turn to the bundle's conversation layer
//! ([`AgentBundle::run_turn`]), which loads the session's conversation and
//! runs the agent over it, and forwards the agent's [`AgentEvent`] stream to
//! the engine's [`EngineEvent`] stream so the CLI renders thinking, tool
//! activity, and the streamed answer live. This layer adds event translation
//! and the inline route's approval policy: a run that defers is an error here.

use std::sync::Arc;

use agent::{
    AgentBundle, AgentError, AgentEvent, SettledTurn, StreamFilter, TurnEnd, TurnError, TurnRequest,
};
use tokio::sync::mpsc;

use crate::events::EngineEvent;

/// One turn of the single agent, built by the engine from the live bundle and
/// the op, then `run` on a task so the engine's op loop can keep multiplexing
/// control ops (Cancel, Shutdown, `ApprovalResponse`) while it streams.
pub(crate) struct AgentTurn {
    /// The live bundle: its agent runs the turn and its conversation layer
    /// loads the session's history.
    pub bundle: Arc<AgentBundle>,
    /// The session, the expanded user text and images, the interactive
    /// approval channel the permission capability's gate asks, and the
    /// turn's cleanup tracker.
    pub request: TurnRequest,
}

impl AgentTurn {
    pub(crate) async fn run(
        self,
        event_tx: mpsc::Sender<EngineEvent>,
    ) -> Result<SettledTurn, TurnError> {
        // The agent's run-loop emits `AgentEvent<String>`; a forwarding future
        // translates those into the engine's `EngineEvent`s (filtering leaked
        // reasoning/tool meta-tags out of the streamed text). `run_turn`
        // drives the loop and, when it returns, drops the sender, which ends
        // the forwarder.
        let (ev_tx, ev_rx) = mpsc::channel::<AgentEvent<String>>(256);
        let run = self.bundle.run_turn(self.request, Some(ev_tx));

        // Keep forwarding inside this turn task instead of spawning a detached
        // child. `drive_turn` aborts this task on Cancel/NewSession; a plain
        // spawned JoinHandle would be dropped (and therefore detached), letting
        // it drain buffered deltas after the caller had emitted the cancel/reset
        // boundary. `join!` polls both futures together, so aborting the turn
        // drops the model run and its forwarder atomically. On normal completion
        // the model sender closes and the forwarder still drains every event
        // before the outcome crosses back to the engine.
        let (result, ()) = tokio::join!(run, forward_agent_events(ev_rx, event_tx));

        match result? {
            TurnEnd::Settled(settled) => Ok(settled),
            // The engine answers approvals inline: the channel it installs
            // allows or denies, never defers. Approvals as data belong to a
            // host that drives `Agent::resume` itself.
            TurnEnd::Deferred(calls) => Err(TurnError::Agent(AgentError::Capability(format!(
                "the run deferred {} tool call(s) for a decision; this frontend \
                 answers approvals inline and cannot resume them",
                calls.len()
            )))),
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

#[cfg(test)]
mod tests;
