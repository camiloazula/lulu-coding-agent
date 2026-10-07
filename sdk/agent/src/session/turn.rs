//! One user turn, run by the single runner.
//!
//! There is no orchestrator, no role registry, no manifest — LULU is one
//! brain. The session layer hands the turn to the bundle's conversation layer
//! ([`AgentBundle::run_turn`]), which loads the session's conversation and
//! runs the runner over it, and forwards the runner's [`RunEvent`] stream to
//! the [`AgentEvent`] stream so the CLI renders thinking, tool
//! activity, and the streamed answer live. This layer adds event translation
//! and the inline route's approval policy: a run that defers is an error here.

use std::sync::Arc;

use crate::{
    AgentBundle, AgentError, RunEvent, SettledTurn, StreamFilter, TurnEnd, TurnError, TurnRequest,
};
use tokio::sync::mpsc;

use super::events::AgentEvent;

/// One turn of the runner, built by the session layer from the live bundle and
/// the op, then `run` on a task so the agent's op loop can keep multiplexing
/// control ops (Cancel, Shutdown, `ApprovalResponse`) while it streams.
pub(crate) struct AgentTurn {
    /// The live bundle: its runner runs the turn and its conversation layer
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
        event_tx: mpsc::Sender<AgentEvent>,
    ) -> Result<SettledTurn, TurnError> {
        // The run loop emits `RunEvent<String>`; a forwarding future
        // translates those into `AgentEvent`s (filtering leaked
        // reasoning/tool meta-tags out of the streamed text). `run_turn`
        // drives the loop and, when it returns, drops the sender, which ends
        // the forwarder.
        let (ev_tx, ev_rx) = mpsc::channel::<RunEvent<String>>(256);
        let run = self.bundle.run_turn(self.request, Some(ev_tx));

        // Keep forwarding inside this turn task instead of spawning a detached
        // child. `drive_turn` aborts this task on Cancel/NewSession; a plain
        // spawned JoinHandle would be dropped (and therefore detached), letting
        // it drain buffered deltas after the caller had emitted the cancel/reset
        // boundary. `join!` polls both futures together, so aborting the turn
        // drops the model run and its forwarder atomically. On normal completion
        // the model sender closes and the forwarder still drains every event
        // before the outcome crosses back to the agent.
        let (result, ()) = tokio::join!(run, forward_agent_events(ev_rx, event_tx));

        match result? {
            TurnEnd::Settled(settled) => Ok(settled),
            // The agent answers approvals inline: the channel it installs
            // allows or denies, never defers. Approvals as data belong to a
            // host that drives `Runner::resume` itself.
            TurnEnd::Deferred(calls) => Err(TurnError::Agent(AgentError::Capability(format!(
                "the run deferred {} tool call(s) for a decision; this frontend \
                 answers approvals inline and cannot resume them",
                calls.len()
            )))),
        }
    }
}

/// Forward the run loop's events to the agent event stream so the user
/// watches it work in real time: live reasoning, every tool call's start/end,
/// usage, and the streamed answer. `FinalOutput` / `Done` / `Error` are not
/// forwarded — they are consumed by `run_with_events`'s return value (the
/// assembled output, the usage, and any error).
async fn forward_agent_events(
    mut rx: mpsc::Receiver<RunEvent<String>>,
    tx: mpsc::Sender<AgentEvent>,
) {
    // Weak local models sometimes leak `<thinking>` / `</thinking>` / tool-call
    // markers as raw text; strip them from what reaches the screen.
    let mut filter = ShownText::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::TextDelta(d) => {
                let safe = filter.push(&d);
                if !safe.is_empty() {
                    let _ = tx.send(AgentEvent::TextDelta { data: safe }).await;
                }
            }
            RunEvent::ThinkingDelta(d) => {
                let _ = tx.send(AgentEvent::ThinkingDelta { data: d }).await;
            }
            RunEvent::ToolStart {
                name,
                label,
                args,
                call_id,
            } => {
                let _ = tx
                    .send(AgentEvent::ToolStart {
                        name,
                        label,
                        args,
                        call_id,
                    })
                    .await;
            }
            RunEvent::ToolEnd { call_id, result } => {
                let _ = tx.send(AgentEvent::ToolEnd { call_id, result }).await;
            }
            RunEvent::UsageUpdate { input, output } => {
                let _ = tx
                    .send(AgentEvent::UsageUpdate {
                        input_tokens: input,
                        output_tokens: output,
                    })
                    .await;
            }
            // The gauge follows the turn: each response's counted request.
            RunEvent::RequestCounted { tokens, window } => {
                let _ = tx
                    .send(AgentEvent::ContextUsage {
                        used_tokens: tokens,
                        window_tokens: window,
                    })
                    .await;
            }
            RunEvent::PromptCut { expected, reported } => {
                let _ = tx.send(AgentEvent::PromptCut { expected, reported }).await;
            }
            RunEvent::ThinkingCut { thought, limit } => {
                let _ = tx.send(AgentEvent::ThinkingCut { thought, limit }).await;
            }
            // The run counts the loop in the bytes of the raw stream; the
            // frontends hold the filtered text, so the count is translated.
            RunEvent::RepeatCut { dropped, bytes } => {
                let bytes = filter.cut(bytes);
                let _ = tx.send(AgentEvent::RepeatCut { dropped, bytes }).await;
            }
            RunEvent::Compacting => {
                let _ = tx.send(AgentEvent::Compacting).await;
            }
            // Compacted inside the turn: reported as a compaction after one
            // is, so every frontend says it the same way.
            RunEvent::Compacted { before, after } => {
                let _ = tx
                    .send(AgentEvent::Compacted {
                        before,
                        after,
                        in_turn: true,
                    })
                    .await;
            }
            RunEvent::FinishRejected { capability, reason } => {
                // The filter may still hold the draft's tail; flush it so the
                // draft is whole before the notice. A flush resets the
                // filter, so the retry's text starts clean.
                flush_text(&mut filter, &tx).await;
                let _ = tx
                    .send(AgentEvent::DraftRejected { capability, reason })
                    .await;
            }
            RunEvent::TurnIncomplete(ending) => {
                // The narration is whole before the notice that replaces it.
                flush_text(&mut filter, &tx).await;
                let _ = tx.send(AgentEvent::TurnIncomplete { ending }).await;
            }
            _ => {}
        }
    }
    flush_text(&mut filter, &tx).await;
}

/// The leak filter, and what is needed to translate a byte count of the raw
/// stream into one of the text the frontends hold: the raw text since the
/// filter was last flushed, and how much of it the filter let through.
struct ShownText {
    filter: StreamFilter,
    /// The raw pieces since the last flush, as they arrived: the filter's
    /// output depends on where a marker is split, so they are kept apart.
    raw: Vec<String>,
    shown: usize,
}

impl ShownText {
    fn new() -> Self {
        Self {
            filter: StreamFilter::new(),
            raw: Vec::new(),
            shown: 0,
        }
    }

    /// Filter the next piece of the raw stream.
    fn push(&mut self, delta: &str) -> String {
        self.raw.push(delta.to_string());
        let safe = self.filter.push(delta);
        self.shown += safe.len();
        safe
    }

    /// Whatever the filter still holds back; the filter starts clean.
    fn flush(&mut self) -> String {
        let remainder = self.filter.flush();
        self.raw.clear();
        self.shown = 0;
        remainder
    }

    /// The last `raw_bytes` of the raw stream are a loop the run dropped: how
    /// many bytes of the filtered text that has reached the frontends are
    /// that loop. The raw pieces before it are filtered afresh, at the
    /// boundaries they arrived with, to tell, and the filter starts clean (what
    /// it held of the loop is dropped with it).
    fn cut(&mut self, raw_bytes: usize) -> usize {
        let total: usize = self.raw.iter().map(String::len).sum();
        let mut left = total.saturating_sub(raw_bytes);
        let mut kept = StreamFilter::new();
        let mut kept_len = 0;
        for piece in &self.raw {
            if left == 0 {
                break;
            }
            let mut end = piece.len().min(left);
            while !piece.is_char_boundary(end) {
                end -= 1;
            }
            kept_len += kept.push(&piece[..end]).len();
            left -= end;
        }
        kept_len += kept.flush().len();
        let dropped = self.shown.saturating_sub(kept_len);
        *self = Self::new();
        dropped
    }
}

/// Send whatever text `filter` still holds back.
async fn flush_text(filter: &mut ShownText, tx: &mpsc::Sender<AgentEvent>) {
    let remainder = filter.flush();
    if !remainder.is_empty() {
        let _ = tx.send(AgentEvent::TextDelta { data: remainder }).await;
    }
}

#[cfg(test)]
mod tests;
