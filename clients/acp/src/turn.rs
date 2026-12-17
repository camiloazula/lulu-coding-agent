//! A prompt's turn, relayed to the editor: an event at a time, each
//! answered by a method of the relay.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::Instant;

use agent::turn::{Block, Transcript, UnfinishedStep, Unstarted};
use agent::{present, IncompleteReason};

use super::{
    mpsc, step, text_chunk, translate, util, AcpState, AgentEvent, AgentOp, ApprovalAnswer, Client,
    ConnectionTo, Result, SessionId, SessionUpdate, StopReason, ToolCall, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields,
};

mod permission_ask;
mod routing;
mod wire;

pub(crate) use permission_ask::{
    wait_for_permission_or_terminal, PermissionAsk, PermissionResolution,
};
#[cfg(test)]
pub(crate) use routing::is_turn_event;
pub(crate) use routing::{await_idle, is_terminal_event, route_agent_events};
pub(crate) use wire::Wire;

/// One prompt's turn as it is relayed to the editor: the thread it is
/// sent to, the agent's events, the transcript that holds what is not sent
/// yet, and what the loop keeps between events.
pub(super) struct TurnRelay<'a> {
    pub(super) state: &'a AcpState,
    pub(super) cx: &'a ConnectionTo<Client>,
    pub(super) session_id: &'a SessionId,
    /// The turn's events, locked for the whole turn.
    pub(super) rx: tokio::sync::MutexGuard<'a, mpsc::Receiver<AgentEvent>>,
    /// What the turn is, as the transcript (`agent::turn`) holds it. ACP
    /// cannot take a message chunk back, and a capability's `before_finish`
    /// may still reject the answer being streamed, so the transcript keeps
    /// the answer text, and the thoughts and notices that follow it, until
    /// the end of its segment: as a message when a tool call or the end of
    /// the run follows it, or as a thought when it was a rejected draft.
    /// Editors see each segment whole instead of token by token.
    pub(super) wire: Wire,
    /// The folder the steps' paths are made absolute against.
    pub(super) cwd: Option<PathBuf>,
    /// Events that arrived while a permission request was open, with when
    /// each arrived, handled after its answer in the order they came.
    pub(super) held: VecDeque<(AgentEvent, Instant)>,
    /// Whether the agent said `Done`.
    pub(super) output_done: bool,
    /// How the turn ends when it goes idle.
    pub(super) stop: StopReason,
}

/// An event the relay takes, and when it arrived: its time is when it
/// came, or when it was held for an open question.
#[derive(Clone, Copy)]
pub(super) struct Arrived<'e> {
    pub(super) event: &'e AgentEvent,
    pub(super) at: Instant,
}

impl TurnRelay<'_> {
    /// What the editor is sent of one event, and whether the turn ends
    /// with it. The arms keep the order of the agent's events.
    pub(super) async fn on_event(
        &mut self,
        arrived: Arrived<'_>,
    ) -> Result<ControlFlow<StopReason>> {
        match arrived.event {
            // Text is held in the transcript until its segment ends.
            AgentEvent::TextDelta { .. } => Ok(self.apply(arrived)),
            // A thought that follows held text waits behind it: the text
            // may be a draft a capability, or a thinking cut-off, rejects,
            // and ACP cannot take a message chunk back.
            AgentEvent::ThinkingDelta { data } => self.on_thought(arrived, data).await,
            // The held-back text was a draft a capability rejected: it
            // goes to the thought stream, under the reason, so the only
            // message the editor shows is the answer that was accepted.
            // When the draft is only the last stream's text
            // (`draft_solid_bytes`), what was held before it is an earlier
            // part of a reply the run keeps (cut at the length limit and
            // continued): it stays held, not sent, because the reply it is
            // joined to may still be rejected whole, and goes out with
            // the retry's text once that is settled.
            AgentEvent::DraftRejected { .. } => self.on_draft_rejected(arrived).await,
            // The model stopped before finishing: the held-back text is
            // its narration, so it goes to the thought stream, and the
            // one message the editor shows is the problem. A reply cut
            // off at the length limit ends the turn `max_tokens`.
            AgentEvent::TurnIncomplete { ending } => self.on_incomplete(arrived, ending).await,
            AgentEvent::ToolStart {
                name,
                label,
                args,
                call_id,
            } => {
                self.on_call_started(arrived, name, label, args, call_id)
                    .await
            }
            // A gate rewrote the call's arguments: the turn names its step
            // by the ones that run, so the step it settles as carries them,
            // and the editor's call is updated at once with the title and
            // the raw input that run, before it is asked about the call.
            AgentEvent::ToolArgsRewritten {
                call_id,
                label,
                args,
            } => self.on_args_rewritten(arrived, call_id, label, args).await,
            AgentEvent::ToolEnd {
                call_id,
                result,
                held,
            } => self.on_call_ended(arrived, call_id, result, *held).await,
            AgentEvent::ApprovalRequest {
                approval_id,
                tool_name,
                args,
                label,
                call_id,
                session_rule,
                findings,
            } => {
                // The text leading up to the call belongs before the
                // permission prompt, not after the user answers it.
                self.announce_call(call_id, tool_name, label, args).await?;
                let ask = PermissionAsk {
                    tool_name: tool_name.clone(),
                    title: label.text(),
                    args: args.clone(),
                    call_id: call_id.clone(),
                    session_rule: session_rule.clone(),
                    findings: findings.clone(),
                };
                let resolution = self.ask(arrived, ask).await;
                self.settle(*approval_id, call_id, resolution).await
            }
            AgentEvent::Done { .. } => self.on_done(arrived).await,
            // The turn's own compaction: inside it, to make room for a
            // request, or after it, which the session layer runs between
            // `Done` and `TurnIdle`; the TUI's notice (§9.9). Any other one
            // before `Done` was a `/compact` between turns, whose reply
            // already said it.
            AgentEvent::Compacted { in_turn, .. } if self.output_done || *in_turn => {
                self.on_compacted(arrived).await
            }
            // The turn compacts to make room, a silent cut mid-turn: the
            // TUI's notices (§9.9), after the text held back so far.
            AgentEvent::Compacting | AgentEvent::PromptCut { .. } => {
                self.on_compacting(arrived).await
            }
            // The model thought past its limit, or its thinking began to
            // repeat itself: the TUI's notice, after the text held back so
            // far. Text of the reply the run keeps
            // (continued after the length limit) is still held, and a gate
            // may yet reject the whole reply: the notice waits behind it,
            // and the retry's text follows it (maybe mid-word): set apart
            // by blank lines.
            AgentEvent::ThinkingCut { .. } | AgentEvent::ThinkingRepeat { .. } => {
                self.on_thinking_stopped(arrived).await
            }
            // The reply repeated itself and was stopped: the held text
            // ends where the loop began. The notice waits behind it: a
            // gate may still reject the text, and it must not have been
            // sent already.
            AgentEvent::RepeatCut { .. } => Ok(self.apply(arrived)),
            AgentEvent::TurnIdle => self.on_idle(arrived),
            AgentEvent::Error { .. } => self.on_failed(arrived).await,
            AgentEvent::Compacted { .. } => {
                tracing::debug!("dropping a compaction from before this turn");
                Ok(ControlFlow::Continue(()))
            }
            // A request's boundaries: the reducer holds the same turn
            // as every frontend's, and nothing goes on the wire.
            // So does lulu's own message to the model and what a
            // request was shed of: the reducer holds the same turn as
            // every frontend's, and nothing goes on the wire.
            AgentEvent::RequestStart { .. }
            | AgentEvent::RequestEnd { .. }
            | AgentEvent::Nudged { .. }
            | AgentEvent::Shed { .. } => Ok(self.apply(arrived)),
            // Never forwarded to a turn (`is_turn_event` says why each).
            AgentEvent::UsageUpdate { .. }
            | AgentEvent::ToolProgress { .. }
            | AgentEvent::ToolCalling { .. }
            | AgentEvent::HookRunning { .. }
            | AgentEvent::StreamQuiet { .. }
            | AgentEvent::ContextUsage { .. }
            | AgentEvent::SlashCommandsUpdated { .. }
            | AgentEvent::SessionSaved { .. }
            | AgentEvent::SessionSettingChanged { .. }
            | AgentEvent::SessionSettingKept { .. }
            | AgentEvent::SessionReset { .. }
            | AgentEvent::WorkingSetChanged { .. }
            | AgentEvent::SessionCleared
            | AgentEvent::ModelChanged { .. }
            | AgentEvent::ToolsChanged { .. } => Ok(ControlFlow::Continue(())),
        }
    }

    /// The next event: one held while a question was open, else the next
    /// the agent sends, with when it arrived; none once the agent is gone.
    pub(super) async fn next_event(&mut self) -> Option<(AgentEvent, Instant)> {
        if let Some(item) = self.held.pop_front() {
            return Some(item);
        }
        let event = self.rx.recv().await?;
        Some((event, Instant::now()))
    }

    /// The transcript takes the event; nothing goes on the wire yet.
    fn apply(&mut self, arrived: Arrived<'_>) -> ControlFlow<StopReason> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        ControlFlow::Continue(())
    }

    async fn on_thought(
        &mut self,
        arrived: Arrived<'_>,
        data: &str,
    ) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        if self.wire.turn.holds_text() {
            return Ok(ControlFlow::Continue(()));
        }
        // Nothing to wait behind: a notice held with no text goes
        // out first, then the thought as it streams.
        if self
            .wire
            .turn
            .pending_blocks
            .iter()
            .any(|block| matches!(block, Block::System { .. }))
        {
            let blocks = self.wire.turn.take_pending();
            self.send_blocks(blocks).await?;
        }
        // The block settles later; what it holds is sent already.
        let starts = matches!(
            &self.wire.turn.active_block,
            Some(Block::Thinking { text, .. }) if text == data
        );
        if starts {
            self.wire.streamed_thoughts += 1;
        }
        // Its pieces are one message (`messageId`).
        let id = self
            .state
            .messages
            .streamed_thought(self.session_id, starts);
        self.chunk_or_cancel_turn(SessionUpdate::AgentThoughtChunk(
            text_chunk(data.to_owned()).message_id(id),
        ))
        .await?;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_draft_rejected(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        let blocks = self.wire.turn.take_final();
        self.send_blocks(blocks).await?;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_incomplete(
        &mut self,
        arrived: Arrived<'_>,
        ending: &agent::TurnIncomplete,
    ) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        let blocks = self.wire.turn.release();
        self.send_blocks(blocks).await?;
        if ending.reason == IncompleteReason::MaxTokens {
            self.stop = StopReason::MaxTokens;
        }
        Ok(ControlFlow::Continue(()))
    }

    async fn on_call_started(
        &mut self,
        arrived: Arrived<'_>,
        name: &str,
        label: &agent::model::ToolLabel,
        args: &serde_json::Value,
        call_id: &str,
    ) -> Result<ControlFlow<StopReason>> {
        // A call announced by its request was shown already.
        let announced = self.wire.turn.announced(call_id).is_some();
        // A call that was settled already (denied) starts nothing.
        if self
            .wire
            .turn
            .apply_at(arrived.event, arrived.at)
            .started
            .is_none()
        {
            return Ok(ControlFlow::Continue(()));
        }
        // A call announced with its request (see
        // `ApprovalRequest`): its start adds nothing but its
        // time, which counts from when the start arrived.
        if announced {
            return Ok(ControlFlow::Continue(()));
        }
        // The text leading up to the call is settled.
        let blocks = self.wire.turn.take_final();
        self.send_blocks(blocks).await?;
        let call = call_start(call_id, name, label, args, ToolCallStatus::InProgress);
        self.chunk_or_cancel_turn(SessionUpdate::ToolCall(call))
            .await?;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_args_rewritten(
        &mut self,
        arrived: Arrived<'_>,
        call_id: &str,
        label: &agent::model::ToolLabel,
        args: &serde_json::Value,
    ) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        let fields = ToolCallUpdateFields::new()
            .title(label.text())
            .raw_input(args.clone());
        self.chunk_or_cancel_turn(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id.to_owned(),
            fields,
        )))
        .await?;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_call_ended(
        &mut self,
        arrived: Arrived<'_>,
        call_id: &str,
        result: &str,
        held: Option<agent::Held>,
    ) -> Result<ControlFlow<StopReason>> {
        // An end with no start: its status and summary.
        if self.wire.turn.started(call_id).is_none() && !self.wire.turn.is_settled(call_id) {
            let mut fields = step::unstarted(result, held);
            // The guard's text is for the model: raw output is
            // what the tool returned, and nothing ran.
            if held.is_none() {
                let raw = serde_json::from_str::<serde_json::Value>(result).ok();
                fields = fields.raw_output(raw);
            }
            self.chunk_or_cancel_turn(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                call_id.to_owned(),
                fields,
            )))
            .await?;
            return Ok(ControlFlow::Continue(()));
        }
        // The step settles as the TUI's row does (§9.6, §9.7): its
        // words and meta, its diff or its failure's rows. One
        // settled by a deny stays as it was settled.
        self.wire.turn.apply_at(arrived.event, arrived.at);
        self.send_steps().await?;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_done(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        // The answer, a call that lost its end settled above the
        // footer, and the turn footer (§9.8) as the turn's last
        // thought, never in the message, so a copied answer
        // carries none.
        let blocks = self.wire.turn.release();
        self.send_blocks(blocks).await?;
        self.output_done = true;
        Ok(ControlFlow::Continue(()))
    }

    async fn on_compacted(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        // The run goes on after compacting, with the held text
        // possibly the start of a reply a gate may yet reject:
        // the notice waits behind it.
        if self.output_done || !self.wire.turn.holds_text() {
            let blocks = self.wire.turn.release();
            self.send_blocks(blocks).await?;
        }
        Ok(ControlFlow::Continue(()))
    }

    async fn on_compacting(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        self.wire.turn.apply_at(arrived.event, arrived.at);
        if !self.wire.turn.holds_text() {
            let blocks = self.wire.turn.release();
            self.send_blocks(blocks).await?;
        }
        Ok(ControlFlow::Continue(()))
    }

    async fn on_thinking_stopped(
        &mut self,
        arrived: Arrived<'_>,
    ) -> Result<ControlFlow<StopReason>> {
        let holds = self.wire.turn.holds_text();
        if holds {
            self.wire
                .set_apart
                .extend(thinking_stop_notice(arrived.event));
        }
        self.wire.turn.apply_at(arrived.event, arrived.at);
        if !holds {
            let blocks = self.wire.turn.release();
            self.send_blocks(blocks).await?;
        }
        Ok(ControlFlow::Continue(()))
    }

    fn on_idle(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        if !self.output_done {
            tracing::warn!("agent reported TurnIdle before Done");
        }
        // The run is over: send what is left without the cancel
        // path, which would wait for a second terminal event.
        self.wire.turn.apply_at(arrived.event, arrived.at);
        self.send_final()?;
        Ok(ControlFlow::Break(self.stop))
    }

    async fn on_failed(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
        // Text streamed before an error or a cancel is kept, as
        // it was when it streamed live; the calls still running
        // stop.
        self.wire.turn.apply_at(arrived.event, arrived.at);
        self.send_final()?;
        let stop = self.finish_terminal_event(arrived.event);
        // The `TurnIdle` after the error is this turn's; left
        // unread, it would end the next prompt before it ran.
        await_idle(arrived.event, &mut self.rx).await;
        stop.map(ControlFlow::Break)
    }

    /// A question about a call: the text leading up to it goes first, and a
    /// call with no start (a frontend's own gated action) is announced, so
    /// the editor has the call before the request and the answer settles
    /// it.
    async fn announce_call(
        &mut self,
        call_id: &str,
        tool_name: &str,
        label: &agent::model::ToolLabel,
        args: &serde_json::Value,
    ) -> Result<()> {
        let blocks = self.wire.turn.release();
        self.send_blocks(blocks).await?;
        // A model's call starts before it is asked about; a
        // request with no start (a frontend's own gated action)
        // is announced here, so the editor has the call before
        // the request and the answer settles it.
        if self.wire.turn.started(call_id).is_none() && self.wire.turn.announced(call_id).is_none()
        {
            let call = call_start(call_id, tool_name, label, args, ToolCallStatus::Pending);
            self.wire.turn.announce(
                call_id,
                Unstarted::new(tool_name.to_owned(), label.clone(), args.clone()),
            );
            self.chunk_or_cancel_turn(SessionUpdate::ToolCall(call))
                .await?;
        }
        Ok(())
    }

    /// Ask the editor about the call, while the agent's events go on: what
    /// the editor answered, or the event that ended the turn first.
    ///
    /// Events that arrive while the question is open are held, and dropped
    /// if a terminal event ends the wait. The run dispatches its calls one
    /// at a time, so nothing can be held here today; calls run in parallel
    /// would lose their updates.
    async fn ask(&mut self, arrived: Arrived<'_>, ask: PermissionAsk) -> PermissionResolution {
        // The request names the call by the arguments that
        // would run, a rewrite's included: the step takes them
        // from it, and so does the question.
        self.wire.turn.apply_at(arrived.event, arrived.at);
        wait_for_permission_or_terminal(
            self.state.request_permission(self.cx, self.session_id, ask),
            &mut self.rx,
            &mut self.held,
        )
        .await
    }

    /// What the question's answer does to the turn.
    async fn settle(
        &mut self,
        approval_id: u64,
        call_id: &str,
        resolution: PermissionResolution,
    ) -> Result<ControlFlow<StopReason>> {
        match resolution {
            PermissionResolution::Client(Ok(answer)) => {
                // A deny stops the turn, as the TUI's `Deny,
                // and tell Lulu why` does: the user says why in
                // the next prompt, which resumes it (§9.11).
                for op in AgentOp::answer_approval(approval_id, answer) {
                    // The agent went away before it took the answer: the
                    // call will never run, so it settles as stopped, and
                    // the prompt ends as any other turn the agent left.
                    if self.state.op_tx.send(op).await.is_err() {
                        return self.agent_gone();
                    }
                }
                // The answer settles the pending call: it runs,
                // or it failed, in the TUI's words (§9.11). The
                // stop after a deny can land before the call's
                // end, so the editor's call must not wait for it.
                settle_answer(&mut self.wire.turn, call_id, answer);
                if answer == ApprovalAnswer::Deny {
                    self.stop = StopReason::Cancelled;
                    self.send_steps().await?;
                } else {
                    let fields = ToolCallUpdateFields::new().status(ToolCallStatus::InProgress);
                    self.chunk_or_cancel_turn(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id.to_owned(),
                        fields,
                    )))
                    .await?;
                }
                Ok(ControlFlow::Continue(()))
            }
            PermissionResolution::Client(Err(error)) => {
                // A failed/disconnected permission UI must not leave
                // the agent blocked on its approval oneshot. Cancel
                // fail-safe, then consume the terminal event so no
                // stale Error/Done leaks into the next prompt.
                let _ = self.state.cancel_and_drain_turn(&mut self.rx).await;
                Err(error)
            }
            PermissionResolution::Terminal(event) => {
                // `session/cancel` can terminate the agent while
                // the editor's permission request is still open.
                // Returning drops that request future; the ACP SDK
                // auto-sends `$/cancel_request` to close its UI.
                self.wire.turn.apply(&event);
                self.send_final_steps()?;
                let stop = self.finish_terminal_event(&event);
                await_idle(&event, &mut self.rx).await;
                stop.map(ControlFlow::Break)
            }
            // The agent went away while the editor's request was open:
            // returning drops that request, as a cancel's does.
            PermissionResolution::ChannelClosed => self.agent_gone(),
        }
    }

    /// The agent went away mid-turn: the calls still running settle as
    /// stopped, and the prompt ends with the text that says so
    /// ([`AcpState::agent_gone_turn`]).
    fn agent_gone(&mut self) -> Result<ControlFlow<StopReason>> {
        self.settle_stopped()?;
        self.state
            .agent_gone_turn(self.cx, self.session_id)
            .map(ControlFlow::Break)
    }

    fn finish_terminal_event(&self, event: &AgentEvent) -> Result<StopReason> {
        match event {
            AgentEvent::TurnIdle => Ok(StopReason::EndTurn),
            AgentEvent::Error { source, message } => {
                Ok(match present::TurnProblem::of_error(*source) {
                    None => StopReason::Cancelled,
                    // No ACP "failed" stop reason: the TUI's problem block
                    // (§9.10) as visible agent text, then the turn ends with
                    // history preserved.
                    Some(problem) => {
                        self.state.chunk(
                            self.cx,
                            self.session_id,
                            SessionUpdate::AgentMessageChunk(text_chunk(
                                problem.text(message, true),
                            )),
                        )?;
                        StopReason::EndTurn
                    }
                })
            }
            _ => Err(util::internal_error("expected a terminal agent event")),
        }
    }
}

/// The `tool_call` that announces the call `call_id` to `name`: its title
/// the step as a person reads it (`Read src/main.rs`, never the tool id), its
/// kind, its status and its arguments as raw input (none where a saved turn
/// did not keep them).
pub(super) fn call_start(
    call_id: &str,
    name: &str,
    label: &agent::ToolLabel,
    args: &serde_json::Value,
    status: ToolCallStatus,
) -> ToolCall {
    ToolCall::new(call_id.to_string(), label.text())
        .kind(translate::tool_kind(name))
        .status(status)
        .raw_input((!args.is_null()).then(|| args.clone()))
}

/// The notice words of a stream the run stopped while the model was
/// thinking (past its limit, or repeating itself), the TUI's; `None` for any
/// other event.
fn thinking_stop_notice(event: &AgentEvent) -> Option<String> {
    match event {
        AgentEvent::ThinkingCut {
            thought,
            limit,
            recovery,
        } => Some(present::thinking_cut(*thought, *limit, *recovery)),
        AgentEvent::ThinkingRepeat {
            thought,
            looped,
            recovery,
        } => Some(present::thinking_repeat(*thought, *looped, *recovery)),
        _ => None,
    }
}

/// The editor answered the permission request on `call_id` with `answer`:
/// the turn stops waiting on its user (the wait ends now, and the call's own
/// time starts), and a deny settles the call as denied at once.
pub(super) fn settle_answer(turn: &mut Transcript, call_id: &str, answer: ApprovalAnswer) {
    turn.answered(call_id, answer);
    if answer == ApprovalAnswer::Deny {
        turn.settle_unfinished(call_id, UnfinishedStep::Denied, None);
    }
}
