//! One user turn, run by the single runner.
//!
//! There is no orchestrator, no role registry, no manifest — LULU is one
//! brain. The session layer hands the turn to the bundle's conversation layer
//! ([`AgentBundle::run_turn`]), which loads the session's conversation and
//! runs the runner over it, and forwards the runner's [`RunEvent`] stream to
//! the [`AgentEvent`] stream so the CLI renders thinking, tool
//! activity, and the streamed answer live. This layer adds event translation
//! and the inline route's approval policy: a run that defers is an error here.

use super::recorder::{EventOut, EventSink};
use std::sync::Arc;

use crate::{
    AgentBundle, RunError, RunEvent, SettledTurn, StreamFilter, TurnEnd, TurnError, TurnRequest,
};
use tokio::sync::{mpsc, oneshot};

use super::events::AgentEvent;

/// One turn of the runner, built by the session layer from the live bundle and
/// the op, then `run` on a task so the agent's op loop can keep multiplexing
/// control ops (Cancel, Shutdown, `ApprovalResponse`) while it streams.
pub(crate) struct TurnTask {
    /// The live bundle: its runner runs the turn and its conversation layer
    /// loads the session's history.
    pub bundle: Arc<AgentBundle>,
    /// The session, the expanded user text and images, the interactive
    /// approval channel the permission capability's gate asks, and the
    /// turn's cleanup tracker.
    pub request: TurnRequest,
    /// The approval channel's questions waiting their turn behind the run's
    /// events ([`QuestionQueue`]); `None` for a channel that asks no one
    /// through this turn.
    pub questions: Option<WaitingQuestions>,
}

impl TurnTask {
    pub(crate) async fn run(
        self,
        event_tx: impl Into<EventSink>,
    ) -> Result<SettledTurn, TurnError> {
        let event_tx: EventSink = event_tx.into();
        // The run loop emits `RunEvent<String>`; a forwarding future
        // translates those into `AgentEvent`s (filtering leaked
        // reasoning/tool meta-tags out of the streamed text). `run_turn`
        // drives the loop and, when it returns, drops the sender, which ends
        // the forwarder.
        let (ev_tx, ev_rx) = mpsc::channel::<RunEvent<String>>(256);
        let run = self.bundle.run_turn(self.request, Some(ev_tx));
        let events = RunEvents {
            events: ev_rx,
            questions: self.questions,
        };

        // Keep forwarding inside this turn task instead of spawning a detached
        // child. `drive_turn` aborts this task on Cancel/NewSession; a plain
        // spawned JoinHandle would be dropped (and therefore detached), letting
        // it drain buffered deltas after the caller had emitted the cancel/reset
        // boundary. `join!` polls both futures together, so aborting the turn
        // drops the model run and its forwarder atomically. On normal completion
        // the model sender closes and the forwarder still drains every event
        // before the outcome crosses back to the agent.
        let (result, ()) = tokio::join!(run, forward_agent_events(events, event_tx));

        match result? {
            TurnEnd::Settled(settled) => Ok(settled),
            // The agent answers approvals inline: the channel it installs
            // allows or denies, never defers. Approvals as data belong to a
            // host that resumes them with `RunRequest::resume` itself.
            TurnEnd::Deferred(calls) => Err(TurnError::Agent(RunError::Capability(format!(
                "the run deferred {} tool call(s) for a decision; this frontend \
                 answers approvals inline and cannot resume them",
                calls.len()
            )))),
        }
    }
}

/// The queue a model turn's questions wait in for their turn behind the run's
/// events. The gate asks about a call while what the run sent before (the
/// call's start among it) may still wait in the turn's queue for the
/// forwarder: before it goes out, the question waits until the forwarder has
/// sent all of that on, so the frontend and the record hear it first, and
/// hear the answer right after the question (`approval.rs`). This is the
/// approval channel's side; the forwarder's is [`WaitingQuestions`].
#[derive(Clone)]
pub(crate) struct QuestionQueue(mpsc::Sender<oneshot::Sender<()>>);

/// The forwarder's side of [`QuestionQueue`]: the questions waiting their
/// turn, each told when the run's events before it are sent on.
pub(crate) struct WaitingQuestions(mpsc::Receiver<oneshot::Sender<()>>);

impl QuestionQueue {
    /// The approval channel's side, and the forwarder's.
    pub(crate) fn pair() -> (Self, WaitingQuestions) {
        let (waits, questions) = mpsc::channel(1);
        (Self(waits), WaitingQuestions(questions))
    }

    /// Wait until the forwarder has sent on every event the run sent before
    /// now; at once when the turn has no forwarder.
    pub(crate) async fn wait_for_turn(&self) {
        let (sent, all_sent) = oneshot::channel();
        if self.0.send(sent).await.is_ok() {
            let _ = all_sent.await;
        }
    }
}

/// What the turn's forwarder reads: the run's events, and the questions
/// waiting their turn behind them.
pub(crate) struct RunEvents {
    events: mpsc::Receiver<RunEvent<String>>,
    questions: Option<WaitingQuestions>,
}

impl From<mpsc::Receiver<RunEvent<String>>> for RunEvents {
    /// A run's events, with no question waiting behind them.
    fn from(events: mpsc::Receiver<RunEvent<String>>) -> Self {
        Self {
            events,
            questions: None,
        }
    }
}

impl RunEvents {
    /// The run's next event. A question that waits meanwhile is served only
    /// when the run's queue is empty (`biased`: the events come first), so
    /// every event the run sent before the question has been sent on. That
    /// is exact because every producer of the queue (the run loop, its tools
    /// and gates, the relay of hook words) runs in the turn's own task: while
    /// the question waits, none of them has an event on its way that is not
    /// in the queue yet. The one exception is a hook's word still in its own
    /// channel (`AgentBundle::run_turn` relays it into the queue as the run
    /// goes): it can follow the question.
    async fn next(&mut self) -> Option<RunEvent<String>> {
        loop {
            let Some(WaitingQuestions(questions)) = self.questions.as_mut() else {
                return self.events.recv().await;
            };
            tokio::select! {
                biased;
                event = self.events.recv() => return event,
                question = questions.recv() => match question {
                    Some(sent) => {
                        let _ = sent.send(());
                    }
                    None => self.questions = None,
                },
            }
        }
    }
}

/// Forward the run loop's events to the agent event stream so the user
/// watches it work in real time: live reasoning, every tool call's start/end,
/// usage, and the streamed answer. `FinalOutput` / `Done` / `Error` are not
/// forwarded — they are consumed by `Runner::run_request`'s return value
/// (the assembled output, the usage, and any error).
pub(crate) async fn forward_agent_events(events: impl Into<RunEvents>, event_tx: impl EventOut) {
    let mut events = events.into();
    // Weak local models sometimes leak `<thinking>` / `</thinking>` / tool-call
    // markers as raw text; strip them from what reaches the screen.
    let mut filter = ShownText::new();
    while let Some(event) = events.next().await {
        let Some(event) = forward_text(event, &mut filter, &event_tx).await else {
            continue;
        };
        let Some(event) = forward_tool(event, &mut filter, &event_tx).await else {
            continue;
        };
        let Some(event) = forward_request(event, &event_tx).await else {
            continue;
        };
        forward_notice(event, &mut filter, &event_tx).await;
    }
    flush_text(&mut filter, &event_tx).await;
}

/// The streamed text and thinking: the answer through the leak filter, the
/// thinking as it is, a repeat cut out of the filter text, and a quiet stream.
/// Gives back an event that is not one of these.
async fn forward_text(
    event: RunEvent<String>,
    filter: &mut ShownText,
    event_tx: &impl EventOut,
) -> Option<RunEvent<String>> {
    match event {
        RunEvent::TextDelta(delta) => {
            let safe = filter.push(&delta);
            if !safe.is_empty() {
                let _ = event_tx.send(AgentEvent::TextDelta { data: safe }).await;
            }
        }
        RunEvent::ThinkingDelta(delta) => {
            let _ = event_tx
                .send(AgentEvent::ThinkingDelta { data: delta })
                .await;
        }
        RunEvent::StreamQuiet { quiet_ms } => {
            let _ = event_tx.send(AgentEvent::StreamQuiet { quiet_ms }).await;
        }
        // The run counts the loop in the bytes of the raw stream; the
        // frontends hold the filtered text, so the count is translated.
        RunEvent::RepeatCut { dropped, bytes } => {
            let (unsent, bytes) = filter.cut(bytes);
            if !unsent.is_empty() {
                let _ = event_tx.send(AgentEvent::TextDelta { data: unsent }).await;
            }
            let _ = event_tx
                .send(AgentEvent::RepeatCut { dropped, bytes })
                .await;
        }
        other => return Some(other),
    }
    None
}

/// A tool call's life: its start (letting go of the text the filter holds
/// first), its rewritten arguments, its progress and its end, and a hook that
/// runs for it. Gives back an event that is not one of these.
async fn forward_tool(
    event: RunEvent<String>,
    filter: &mut ShownText,
    event_tx: &impl EventOut,
) -> Option<RunEvent<String>> {
    match event {
        RunEvent::ToolStart {
            name,
            label,
            args,
            call_id,
        } => {
            // The response that made the call is over: whatever the filter
            // holds (a mention of a tag that never closed) is let go now, not
            // carried into the next response.
            flush_text(filter, event_tx).await;
            let _ = event_tx
                .send(AgentEvent::ToolStart {
                    name,
                    label,
                    args,
                    call_id,
                })
                .await;
        }
        RunEvent::ToolArgsRewritten {
            call_id,
            label,
            args,
        } => {
            let _ = event_tx
                .send(AgentEvent::ToolArgsRewritten {
                    call_id,
                    label,
                    args,
                })
                .await;
        }
        // The call's text is the model's too: what the filter holds is
        // let go first, so the answer before the call stays whole.
        RunEvent::ToolCalling { verb } => {
            flush_text(filter, event_tx).await;
            let _ = event_tx.send(AgentEvent::ToolCalling { verb }).await;
        }
        RunEvent::HookRunning { label } => {
            let _ = event_tx.send(AgentEvent::HookRunning { label }).await;
        }
        RunEvent::ToolProgress {
            call_id,
            chunk,
            spent,
        } => {
            let _ = event_tx
                .send(AgentEvent::ToolProgress {
                    call_id,
                    chunk,
                    spent,
                })
                .await;
        }
        RunEvent::ToolEnd {
            call_id,
            result,
            held,
        } => {
            let _ = event_tx
                .send(AgentEvent::ToolEnd {
                    call_id,
                    result,
                    held,
                })
                .await;
        }
        other => return Some(other),
    }
    None
}

/// A request's boundaries, its usage, its size against the window, and the
/// history cut or compacted to fit. Gives back an event that is not one of
/// these.
async fn forward_request(
    event: RunEvent<String>,
    event_tx: &impl EventOut,
) -> Option<RunEvent<String>> {
    match event {
        // A request's boundaries, for the trace (`crate::turn`). The
        // filter's held text is left as it is: the stream that follows
        // it is the same as before these events existed.
        RunEvent::RequestStart { n, model, sent } => {
            let _ = event_tx
                .send(AgentEvent::RequestStart { n, model, sent })
                .await;
        }
        RunEvent::RequestEnd {
            n,
            ending,
            usage,
            cache_reported,
            usage_reported,
            first_token_ms,
            stop,
            broke,
        } => {
            let _ = event_tx
                .send(AgentEvent::RequestEnd {
                    n,
                    ending,
                    usage,
                    cache_reported,
                    usage_reported,
                    first_token_ms,
                    stop,
                    broke,
                })
                .await;
        }
        RunEvent::UsageUpdate { input, output } => {
            let _ = event_tx
                .send(AgentEvent::UsageUpdate {
                    input_tokens: input,
                    output_tokens: output,
                })
                .await;
        }
        // The gauge follows the turn: each response's counted request.
        RunEvent::RequestCounted {
            tokens,
            window,
            split,
        } => {
            let _ = event_tx
                .send(AgentEvent::ContextUsage {
                    used_tokens: tokens,
                    window_tokens: window,
                    split,
                })
                .await;
        }
        RunEvent::PromptCut { expected, reported } => {
            let _ = event_tx
                .send(AgentEvent::PromptCut { expected, reported })
                .await;
        }
        RunEvent::Compacting => {
            let _ = event_tx.send(AgentEvent::Compacting).await;
        }
        // Compacted inside the turn: reported as a compaction after one
        // is, so every frontend says it the same way.
        RunEvent::Compacted {
            before,
            after,
            summary,
        } => {
            let _ = event_tx
                .send(AgentEvent::Compacted {
                    before,
                    after,
                    in_turn: true,
                    summary,
                })
                .await;
        }
        // A request shed to fit: for the trace, and the filter's held text
        // is left as it is here too.
        RunEvent::Shed {
            n,
            results,
            tokens,
            calls,
        } => {
            let _ = event_tx
                .send(AgentEvent::Shed {
                    n,
                    results,
                    tokens,
                    calls,
                })
                .await;
        }
        other => return Some(other),
    }
    None
}

/// The notices: lulu's nudges to the model, a stopped thinking, a rejected
/// finish, and a turn that ended without its answer. Every other event is
/// not forwarded.
async fn forward_notice(event: RunEvent<String>, filter: &mut ShownText, event_tx: &impl EventOut) {
    match event {
        RunEvent::ThinkingCut {
            thought,
            limit,
            recovery,
        } => {
            let _ = event_tx
                .send(AgentEvent::ThinkingCut {
                    thought,
                    limit,
                    recovery,
                })
                .await;
        }
        RunEvent::ThinkingRepeat {
            thought,
            looped,
            recovery,
        } => {
            let _ = event_tx
                .send(AgentEvent::ThinkingRepeat {
                    thought,
                    looped,
                    recovery,
                })
                .await;
        }
        // Lulu's own message to the model: for the trace. The filter's
        // held text is left as it is, as for a request's boundaries.
        RunEvent::Nudged { kind, text, calls } => {
            let _ = event_tx
                .send(AgentEvent::Nudged { kind, text, calls })
                .await;
        }
        RunEvent::FinishRejected {
            capability,
            reason,
            draft_bytes,
        } => {
            // The filter may still hold the draft's tail; flush it so the
            // draft is whole before the notice. A flush resets the
            // filter, so the retry's text starts clean. The run counts
            // the draft in the bytes of the raw stream; the frontends
            // hold the filtered text, so the count is translated.
            let draft_solid_bytes = if let Some(raw) = draft_bytes {
                let (remainder, solid) = filter.reject(raw);
                if !remainder.is_empty() {
                    let _ = event_tx
                        .send(AgentEvent::TextDelta { data: remainder })
                        .await;
                }
                // The filter let none of the stopped stream through (it was
                // a leaked marker): nothing was shown that is a draft.
                if solid == 0 {
                    return;
                }
                Some(solid)
            } else {
                flush_text(filter, event_tx).await;
                None
            };
            let _ = event_tx
                .send(AgentEvent::DraftRejected {
                    capability,
                    reason,
                    draft_solid_bytes,
                })
                .await;
        }
        RunEvent::TurnIncomplete(ending) => {
            // The narration is whole before the notice that replaces it.
            flush_text(filter, event_tx).await;
            let _ = event_tx.send(AgentEvent::TurnIncomplete { ending }).await;
        }
        _ => {}
    }
}

/// The leak filter, and what is needed to translate a byte count of the raw
/// stream into one of the text the frontends hold: the raw text since the
/// filter was last flushed, and how much of it the filter let through.
struct ShownText {
    filter: StreamFilter,
    /// The raw text since the last flush.
    raw: String,
    /// The filtered text sent on since the last flush.
    sent: String,
}

impl ShownText {
    fn new() -> Self {
        Self {
            filter: StreamFilter::new(),
            raw: String::new(),
            sent: String::new(),
        }
    }

    /// Filter the next piece of the raw stream.
    fn push(&mut self, delta: &str) -> String {
        self.raw.push_str(delta);
        let safe = self.filter.push(delta);
        self.sent.push_str(&safe);
        safe
    }

    /// Whatever the filter still holds back; the filter starts clean.
    fn flush(&mut self) -> String {
        let remainder = self.filter.flush();
        self.raw.clear();
        self.sent.clear();
        remainder
    }

    /// The last `raw_bytes` of the raw stream are a loop the run dropped: the
    /// text of the reply before it stands, so whatever of it the filter still
    /// held (a mention of a tag that never closed) is returned to send before
    /// the cut, and how many bytes of the filtered text that has reached the
    /// frontends are that loop. The filter starts clean (what it held of the
    /// loop is dropped with it).
    fn cut(&mut self, raw_bytes: usize) -> (String, usize) {
        let kept = self.shown_before_tail(raw_bytes);
        let dropped = self.sent.len().saturating_sub(kept.len());
        let unsent = kept.get(self.sent.len()..).unwrap_or_default().to_string();
        *self = Self::new();
        (unsent, dropped)
    }

    /// The last `raw_bytes` of the raw stream are the one stream the run
    /// stopped, a draft; the text before it stands. Returns what the filter
    /// still holds (the draft's tail, to send before the notice) and how many
    /// bytes of the filtered text, remainder included, that are not whitespace
    /// are the draft ([`crate::present::solid_bytes`]: the frontends find the
    /// draft by that count, whatever whitespace they trimmed). The filter
    /// starts clean.
    fn reject(&mut self, raw_bytes: usize) -> (String, usize) {
        let kept = self.shown_before_tail(raw_bytes).len();
        let remainder = self.filter.flush();
        self.sent.push_str(&remainder);
        // `kept` is worked out by filtering the earlier text afresh, so a
        // leaked marker split across the earlier text and the draft can put it
        // a few bytes off (one short of the draft's end, or not on a character
        // boundary: then the whole text is taken as the draft). Bounded and
        // rare, and the frontends only ever cut at a character boundary of
        // what they hold.
        let draft = self.sent.get(kept..).unwrap_or_else(|| {
            tracing::debug!(
                kept,
                sent = self.sent.len(),
                "the earlier text's filtered length is no cut of the text sent"
            );
            &self.sent
        });
        let solid = crate::present::solid_bytes(draft);
        *self = Self::new();
        (remainder, solid)
    }

    /// The text the filter lets through from the raw stream before its last
    /// `raw_bytes`: that part is filtered afresh, and flushed, to tell.
    fn shown_before_tail(&self, raw_bytes: usize) -> String {
        let mut end = self.raw.len().saturating_sub(raw_bytes);
        while !self.raw.is_char_boundary(end) {
            end -= 1;
        }
        let mut kept = StreamFilter::new();
        let mut shown = kept.push(&self.raw[..end]);
        shown.push_str(&kept.flush());
        shown
    }
}

/// Send whatever text `filter` still holds back.
async fn flush_text(filter: &mut ShownText, event_tx: &impl EventOut) {
    let remainder = filter.flush();
    if !remainder.is_empty() {
        let _ = event_tx
            .send(AgentEvent::TextDelta { data: remainder })
            .await;
    }
}

#[cfg(test)]
mod tests;
