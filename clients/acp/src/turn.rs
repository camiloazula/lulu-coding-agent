use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use agent::{first_line, present, IncompleteReason};

use super::{
    available_commands, bang_shell_command, command_parts, merge_command_lists, mpsc, step,
    text_chunk, translate, util, AcpState, ActiveSession, AgentEvent, AgentOp, ApprovalAnswer,
    AvailableCommandsUpdate, Client, ConnectionTo, Content, ContentBlock, Error, Mode,
    PermissionOption, PermissionOptionKind, PromptRequest, RequestPermissionOutcome,
    RequestPermissionRequest, Result, SessionId, SessionNotification, SessionSettings,
    SessionUpdate, SlashCommandSpec, StdMutex, StopReason, TextContent, ToolCall, ToolCallContent,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};

impl AcpState {
    /// `session/cancel`: stop the turn in flight (the session agent's
    /// `Cancel`) and an `/aside` waiting on its side agent.
    pub(super) async fn cancel_prompt(&self) {
        self.aside_cancel.notify_waiters();
        let _ = self.op_tx.send(AgentOp::Cancel).await;
    }

    pub(super) fn agent_gone() -> Error {
        util::internal_error("agent channel closed")
    }

    /// Run one prompt turn: feed the agent, forward its event stream as ACP
    /// `session/update` notifications, bridge approvals to
    /// `session/request_permission`, and resolve to a `StopReason` when the turn
    /// settles. Holds the event receiver for the whole turn.
    pub(super) async fn run_prompt(
        &self,
        req: &PromptRequest,
        cx: &ConnectionTo<Client>,
    ) -> Result<StopReason> {
        let _prompt = self.prompt.lock().await;
        let sid = req.session_id.clone();
        // The boot's one-time notices come before the first reply, once.
        for notice in self.take_startup_notices() {
            self.chunk(
                cx,
                &sid,
                SessionUpdate::AgentMessageChunk(text_chunk(format!("{notice}\n\n"))),
            )?;
        }
        let (text, images) = translate::prompt_to_input(&req.prompt);

        // `!cmd` is a user-authored shell escape, matching the TUI behavior:
        // execute it directly, do not send it to the model, and do not route it
        // through the approval-gated bash tool.
        if let Some(cmd) = bang_shell_command(&text, !images.is_empty()) {
            return self.run_bang_shell(&sid, cx, cmd).await;
        }

        // A bare `/verb …` invoking an advertised command runs headlessly via
        // the agent's slash seam rather than being sent to the model.
        if images.is_empty() {
            if let Some((verb, arg)) = self.parse_command(&text) {
                return self.run_command(&sid, cx, verb, arg).await;
            }
            if let Some((verb, _)) = command_parts(&text) {
                let commands = self.refresh_commands(&self.conversation_for(&sid)).await;
                self.advertise_commands(cx, &sid, commands)?;
                if let Some((verb, arg)) = self.parse_command(&text) {
                    return self.run_command(&sid, cx, verb, arg).await;
                }
                tracing::debug!(
                    verb = %verb,
                    "slash-prefixed prompt is not an advertised command; routing to the model"
                );
            }
        }

        self.run_agent_chat(&sid, cx, text, images).await
    }

    pub(super) async fn run_agent_chat(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        text: String,
        images: Vec<agent::Part>,
    ) -> Result<StopReason> {
        let op = AgentOp::Chat {
            session_id: self.conversation_for(sid),
            text,
            images,
        };
        self.run_agent_turn(sid, cx, op).await
    }

    /// Send `op`, which starts a turn (a `Chat` or a `Retry`), and relay the
    /// turn to the editor until it settles.
    pub(super) async fn run_agent_turn(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        op: AgentOp,
    ) -> Result<StopReason> {
        let prompt_start = Instant::now();
        if self.op_tx.send(op).await.is_err() {
            return self.agent_gone_turn(cx, sid);
        }

        let mut rx = self.turn.lock().await;
        let mut output_done = false;
        // Answer text held back until we know what it is. ACP cannot take a
        // message chunk back, and a capability's `before_finish` may still
        // reject the answer being streamed, so text is sent only at the end
        // of its segment: as a message when a tool call or the end of the run
        // follows it, or as a thought when it was a rejected draft. Thoughts and
        // notices that follow held text wait behind it, in order (`Held`), and
        // a rejection takes back the text of every piece. Editors see each
        // segment whole instead of token by token.
        let mut pending = Held::default();
        let mut stop_reason = StopReason::EndTurn;
        // Each call as it started, by call id: its permission request shows
        // the same words as the `tool_call` the editor already has, and its
        // end adds its meta to them.
        let mut started: HashMap<String, Started> = HashMap::new();
        // Events that arrived while a permission request was open, with when
        // each arrived, handled after its answer in the order they came.
        let mut held: VecDeque<(AgentEvent, Instant)> = VecDeque::new();
        // The calls settled without their own end (a deny): a start or an
        // end that arrives for one later changes nothing.
        let mut settled: HashSet<String> = HashSet::new();
        let cwd = self.active_cwd();
        loop {
            let (event, arrived) = if let Some(item) = held.pop_front() {
                item
            } else {
                let Some(event) = rx.recv().await else {
                    // Nothing will end the calls still running.
                    self.settle_stopped(cx, sid, &mut started, cwd.as_deref())?;
                    return self.agent_gone_turn(cx, sid);
                };
                (event, Instant::now())
            };
            match event {
                // Text, thoughts and notices are held in the order they came
                // and go out together once the text is settled: a later
                // rejection takes back all the text, whatever came between
                // its pieces.
                AgentEvent::TextDelta { data } => pending.push_text(&data),
                // A thought that follows held text waits behind it: the text
                // may be a draft a capability, or a thinking cut-off, rejects,
                // and ACP cannot take a message chunk back.
                AgentEvent::ThinkingDelta { data } => {
                    if pending.has_text() {
                        pending.push_thought(&data);
                    } else {
                        // Nothing to wait behind: a notice held with no text
                        // goes out first, then the thought.
                        if pending.has_notice() {
                            self.release_message(cx, sid, &mut pending, &mut rx).await?;
                        }
                        self.chunk_or_cancel_turn(
                            cx,
                            sid,
                            SessionUpdate::AgentThoughtChunk(text_chunk(data)),
                            &mut rx,
                        )
                        .await?;
                    }
                }
                // The held-back text was a draft a capability rejected: it
                // goes to the thought stream, under the reason, so the only
                // message the editor shows is the answer that was accepted.
                // When the draft is only the last stream's text
                // (`draft_solid_bytes`), what was held before it is an earlier
                // part of a reply the run keeps (cut at the length limit and
                // continued): it stays held, not sent, because the reply it is
                // joined to may still be rejected whole, and goes out with
                // the retry's text once that is settled.
                AgentEvent::DraftRejected {
                    capability,
                    reason,
                    draft_solid_bytes,
                } => {
                    let (draft, aside) = pending.take_draft(draft_solid_bytes);
                    let notice = format!(
                        "\n{} {capability} rejected this draft: {}\n\n{draft}\n",
                        present::glyph::RETRIED,
                        first_line(&reason)
                    );
                    if pending.parts.is_empty() {
                        self.chunk_or_cancel_turn(
                            cx,
                            sid,
                            SessionUpdate::AgentThoughtChunk(text_chunk(notice)),
                            &mut rx,
                        )
                        .await?;
                        self.release_parts(cx, sid, aside, &mut rx).await?;
                    } else {
                        // An earlier part stays held: the draft's notice and
                        // the thoughts that came inside it wait behind it, in
                        // the order they came, as the TUI shows them.
                        pending.parts.push(Part::Apart(notice));
                        pending.parts.extend(aside);
                    }
                }
                // The model stopped before finishing: the held-back text is
                // its narration, so it goes to the thought stream, and the
                // one message the editor shows is the notice. A reply cut off
                // at the length limit ends the turn `max_tokens`.
                AgentEvent::TurnIncomplete { ending } => {
                    let (narration, aside) = pending.take_draft(None);
                    if !narration.is_empty() {
                        self.chunk_or_cancel_turn(
                            cx,
                            sid,
                            SessionUpdate::AgentThoughtChunk(text_chunk(narration)),
                            &mut rx,
                        )
                        .await?;
                    }
                    self.release_parts(cx, sid, aside, &mut rx).await?;
                    // A call that lost its end settles before the problem, as
                    // the TUI's step does.
                    self.settle_ended(cx, sid, &mut started, cwd.as_deref(), &mut rx)
                        .await?;
                    // The TUI's problem block (§9.10): glyph and title, the
                    // cause, the way forward; no resume on a second strike.
                    let problem = present::Problem::incomplete(&ending);
                    self.chunk_or_cancel_turn(
                        cx,
                        sid,
                        SessionUpdate::AgentMessageChunk(text_chunk(
                            problem.text(&ending.detail(), true),
                        )),
                        &mut rx,
                    )
                    .await?;
                    if ending.reason == IncompleteReason::MaxTokens {
                        stop_reason = StopReason::MaxTokens;
                    }
                }
                AgentEvent::ToolStart {
                    name,
                    label,
                    args,
                    call_id,
                } => {
                    // A call that was settled already (denied) starts nothing.
                    if settled.contains(&call_id) {
                        continue;
                    }
                    // A call that asked for permission was announced with its
                    // request (see `ApprovalRequest`); its start adds nothing but
                    // its time, which counts from when the start arrived, as the
                    // TUI's does (held behind the request, it arrived during the
                    // wait, which is part of the call's time).
                    if let Some(call) = started.get_mut(&call_id) {
                        if call.from_request {
                            call.from_request = false;
                            call.at = arrived;
                        }
                        continue;
                    }
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    // The title is the step as a person reads it (`Read
                    // src/main.rs`), as the TUI shows it; never the tool id.
                    let title = label.text();
                    started.insert(
                        call_id.clone(),
                        Started {
                            name: name.clone(),
                            label,
                            at: arrived,
                            from_request: false,
                        },
                    );
                    let call = ToolCall::new(call_id, title)
                        .kind(translate::tool_kind(&name))
                        .status(ToolCallStatus::InProgress)
                        .raw_input(args);
                    self.chunk_or_cancel_turn(cx, sid, SessionUpdate::ToolCall(call), &mut rx)
                        .await?;
                }
                AgentEvent::ToolEnd { call_id, result } => {
                    // Its call settled already, from a deny.
                    if settled.contains(&call_id) {
                        continue;
                    }
                    // The step settles as the TUI's row does (§9.6, §9.7):
                    // its words and meta, its diff or its failure's rows.
                    let raw = serde_json::from_str::<serde_json::Value>(&result).ok();
                    let fields = match started.remove(&call_id) {
                        Some(call) => step::settled(
                            &call.name,
                            &call.label,
                            &result,
                            Some(elapsed_ms(call.at)),
                            cwd.as_deref(),
                        ),
                        // An end with no start: its status and summary.
                        None => step::unstarted(&result),
                    }
                    .raw_output(raw);
                    self.chunk_or_cancel_turn(
                        cx,
                        sid,
                        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(call_id, fields)),
                        &mut rx,
                    )
                    .await?;
                }
                AgentEvent::ApprovalRequest {
                    approval_id,
                    tool_name,
                    args,
                    call_id,
                    session_rule,
                } => {
                    // The text leading up to the call belongs before the
                    // permission prompt, not after the user answers it.
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    // The call's start reaches us through the run's relay,
                    // its permission request straight from the gate, so
                    // either can come first. The call is announced here when
                    // it was not yet, so the editor has it before the request
                    // and the answer settles it.
                    if !started.contains_key(&call_id) {
                        let label = agent::capabilities_core::tool_label(&tool_name, &args);
                        let call = ToolCall::new(call_id.clone(), label.text())
                            .kind(translate::tool_kind(&tool_name))
                            .status(ToolCallStatus::Pending)
                            .raw_input(args.clone());
                        started.insert(
                            call_id.clone(),
                            Started {
                                name: tool_name.clone(),
                                label,
                                at: Instant::now(),
                                from_request: true,
                            },
                        );
                        self.chunk_or_cancel_turn(cx, sid, SessionUpdate::ToolCall(call), &mut rx)
                            .await?;
                    }
                    let title = started
                        .get(&call_id)
                        .map(|call| call.label.text())
                        .unwrap_or_default();
                    let ask = PermissionAsk {
                        tool_name,
                        title,
                        args,
                        call_id: call_id.clone(),
                        session_rule,
                    };
                    match wait_for_permission_or_terminal(
                        self.request_permission(cx, sid, ask),
                        &mut rx,
                        &mut held,
                    )
                    .await
                    {
                        PermissionResolution::Client(Ok(answer)) => {
                            // A deny stops the turn, as the TUI's `Deny,
                            // and tell Lulu why` does: the user says why in
                            // the next prompt, which resumes it (§9.11).
                            for op in AgentOp::answer_approval(approval_id, answer) {
                                self.op_tx.send(op).await.map_err(|_| Self::agent_gone())?;
                            }
                            // The answer settles the pending call: it runs,
                            // or it failed, in the TUI's words (§9.11). The
                            // stop after a deny can land before the call's
                            // end, so the editor's call must not wait for it.
                            let fields = if answer == ApprovalAnswer::Deny {
                                stop_reason = StopReason::Cancelled;
                                settled.insert(call_id.clone());
                                // Announced above with its request, so it is
                                // among the started calls.
                                started.remove(&call_id).map_or_else(
                                    || ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                                    |call| {
                                        step::settled(
                                            &call.name,
                                            &call.label,
                                            &present::unfinished_step(present::STEP_DENIED),
                                            Some(elapsed_ms(call.at)),
                                            cwd.as_deref(),
                                        )
                                    },
                                )
                            } else {
                                ToolCallUpdateFields::new().status(ToolCallStatus::InProgress)
                            };
                            self.chunk_or_cancel_turn(
                                cx,
                                sid,
                                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(call_id, fields)),
                                &mut rx,
                            )
                            .await?;
                        }
                        PermissionResolution::Client(Err(error)) => {
                            // A failed/disconnected permission UI must not leave
                            // the agent blocked on its approval oneshot. Cancel
                            // fail-safe, then consume the terminal event so no
                            // stale Error/Done leaks into the next prompt.
                            let _ = self.cancel_and_drain_turn(&mut rx).await;
                            return Err(error);
                        }
                        PermissionResolution::Terminal(event) => {
                            // `session/cancel` can terminate the agent while
                            // the editor's permission request is still open.
                            // Returning drops that request future; the ACP SDK
                            // auto-sends `$/cancel_request` to close its UI.
                            self.settle_stopped(cx, sid, &mut started, cwd.as_deref())?;
                            let stop = self.finish_terminal_event(cx, sid, &event);
                            await_idle(event, &mut rx).await;
                            return stop;
                        }
                        PermissionResolution::ChannelClosed => {
                            self.settle_stopped(cx, sid, &mut started, cwd.as_deref())?;
                            return Err(Self::agent_gone());
                        }
                    }
                }
                AgentEvent::Done {
                    input_tokens,
                    output_tokens,
                } => {
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    // A call that lost its end settles above the footer.
                    self.settle_ended(cx, sid, &mut started, cwd.as_deref(), &mut rx)
                        .await?;
                    // The turn footer (§9.8) as the turn's last thought, never
                    // in the message, so a copied answer carries none.
                    let elapsed = elapsed_ms(prompt_start);
                    if input_tokens > 0 || output_tokens > 0 || elapsed > 0 {
                        let footer = present::footer(
                            elapsed,
                            u64::from(input_tokens),
                            u64::from(output_tokens),
                        );
                        self.chunk_or_cancel_turn(
                            cx,
                            sid,
                            SessionUpdate::AgentThoughtChunk(text_chunk(footer)),
                            &mut rx,
                        )
                        .await?;
                    }
                    output_done = true;
                }
                // The turn's own compaction: inside it, to make room for a
                // request, or after it, which the session layer runs between
                // `Done` and `TurnIdle`; the TUI's notice (§9.9). Any other one
                // before `Done` was a `/compact` between turns, whose reply
                // already said it.
                AgentEvent::Compacted {
                    before,
                    after,
                    in_turn,
                } if output_done || in_turn => {
                    let notice = present::notice(&present::compacted(before, after));
                    if !output_done && pending.has_text() {
                        // The run goes on after compacting, with the held text
                        // possibly the start of a reply a gate may yet reject:
                        // the notice waits behind it.
                        pending.push_notice(notice);
                        continue;
                    }
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    self.chunk_or_cancel_turn(
                        cx,
                        sid,
                        SessionUpdate::AgentMessageChunk(text_chunk(notice)),
                        &mut rx,
                    )
                    .await?;
                }
                // The turn compacts to make room: the TUI's notice (§9.9) as a
                // thought, since the `Compacted` notice follows it.
                AgentEvent::Compacting => {
                    let notice = present::notice(present::COMPACTING);
                    if pending.has_text() {
                        pending.parts.push(Part::Apart(notice));
                        continue;
                    }
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    self.chunk_or_cancel_turn(
                        cx,
                        sid,
                        SessionUpdate::AgentThoughtChunk(text_chunk(notice)),
                        &mut rx,
                    )
                    .await?;
                }
                // A silent cut, mid-turn: the TUI's notice (§9.9), after the
                // text held back so far.
                AgentEvent::PromptCut { expected, reported } => {
                    let notice = present::notice(&present::prompt_cut(expected, reported));
                    if pending.has_text() {
                        // The text is held until a gate has seen it (the cut is
                        // reported before the gate runs): the notice waits
                        // behind it, set apart from a reply that goes on.
                        pending.push_notice(notice);
                        continue;
                    }
                    self.release_message(cx, sid, &mut pending, &mut rx).await?;
                    self.chunk_or_cancel_turn(
                        cx,
                        sid,
                        SessionUpdate::AgentMessageChunk(text_chunk(notice)),
                        &mut rx,
                    )
                    .await?;
                }
                // The model thought past its limit: the TUI's notice,
                // after the text held back so far.
                AgentEvent::ThinkingCut { thought, limit } => {
                    let notice = present::notice(&present::thinking_cut(thought, limit));
                    if pending.has_text() {
                        // Text of the reply the run keeps (continued after
                        // the length limit) is still held, and a gate may
                        // yet reject the whole reply: the notice waits
                        // behind it, as a repeat cut's does, and the retry's text
                        // follows it (maybe mid-word): set apart by blank lines.
                        pending.push_notice(format!("\n\n{notice}\n\n"));
                    } else {
                        self.release_message(cx, sid, &mut pending, &mut rx).await?;
                        self.chunk_or_cancel_turn(
                            cx,
                            sid,
                            SessionUpdate::AgentMessageChunk(text_chunk(notice)),
                            &mut rx,
                        )
                        .await?;
                    }
                }
                // The reply repeated itself and was stopped: the TUI's notice,
                // after the text held back so far.
                AgentEvent::RepeatCut { dropped, bytes } => {
                    // The held text ends where the loop began. The notice
                    // waits behind it: a gate may still reject the text,
                    // and it must not have been sent already.
                    pending.drop_tail(bytes);
                    pending.push_notice(present::notice(&present::repeat_cut(dropped)));
                }
                AgentEvent::TurnIdle => {
                    if !output_done {
                        tracing::warn!("agent reported TurnIdle before Done");
                    }
                    // The run is over: send what is left without the cancel
                    // path, which would wait for a second terminal event.
                    self.send_message(cx, sid, &mut pending)?;
                    return Ok(stop_reason);
                }
                terminal @ AgentEvent::Error { .. } => {
                    // Text streamed before an error or a cancel is kept, as
                    // it was when it streamed live.
                    self.send_message(cx, sid, &mut pending)?;
                    self.settle_stopped(cx, sid, &mut started, cwd.as_deref())?;
                    let stop = self.finish_terminal_event(cx, sid, &terminal);
                    // The `TurnIdle` after the error is this turn's; left
                    // unread, it would end the next prompt before it ran.
                    await_idle(terminal, &mut rx).await;
                    return stop;
                }
                AgentEvent::Compacted { .. } => {
                    tracing::debug!("dropping a compaction from before this turn");
                }
                // Never forwarded to a turn (`is_turn_event` says why each).
                AgentEvent::UsageUpdate { .. }
                | AgentEvent::ToolCalling { .. }
                | AgentEvent::ContextUsage { .. }
                | AgentEvent::SlashCommandsUpdated { .. }
                | AgentEvent::SessionSaved { .. }
                | AgentEvent::SessionSettingChanged { .. }
                | AgentEvent::SessionCleared => {}
            }
        }
    }

    /// The agent is gone mid-prompt: the TUI's `✗ The agent stopped
    /// unexpectedly` (§9.10) with ACP's own cause, since nothing in this
    /// process can run a turn again, and the prompt ends.
    pub(crate) fn agent_gone_turn(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
    ) -> Result<StopReason> {
        let text = present::Problem::AgentGone.text(AGENT_GONE_CAUSE, false);
        self.chunk(cx, sid, SessionUpdate::AgentMessageChunk(text_chunk(text)))?;
        Ok(StopReason::EndTurn)
    }

    /// Send everything held, in the order it came, mid-turn: the text once it
    /// is settled, with the thoughts and notices that came between.
    async fn release_message(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        pending: &mut Held,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Result<()> {
        let parts = std::mem::take(&mut pending.parts);
        self.release_parts(cx, sid, parts, rx).await
    }

    /// Send `parts` in order.
    async fn release_parts(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        parts: Vec<Part>,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Result<()> {
        for part in parts {
            if let Some(update) = part.update() {
                self.chunk_or_cancel_turn(cx, sid, update, rx).await?;
            }
        }
        Ok(())
    }

    /// Send what is held once the turn has ended.
    fn send_message(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        pending: &mut Held,
    ) -> Result<()> {
        for part in std::mem::take(&mut pending.parts) {
            if let Some(update) = part.update() {
                self.chunk(cx, sid, update)?;
            }
        }
        Ok(())
    }

    /// Send a live, nonterminal turn update. Once the agent has accepted the
    /// Chat, losing the ACP client cannot simply return: cancel and consume the
    /// turn through its true idle/error boundary so its remaining events cannot
    /// be mistaken for the next prompt's output.
    pub(super) async fn chunk_or_cancel_turn(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        update: SessionUpdate,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Result<()> {
        match self.chunk(cx, sid, update) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.cancel_and_drain_turn(rx).await;
                Err(error)
            }
        }
    }

    /// The turn stopped (a cancel, a deny's stop, a failed run) with calls
    /// still running: each settles as stopped ([`unfinished_updates`]). The
    /// turn is over, so a send that fails ends it as any other.
    fn settle_stopped(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        started: &mut HashMap<String, Started>,
        cwd: Option<&std::path::Path>,
    ) -> Result<()> {
        for update in unfinished_updates(started, present::STEP_STOPPED, cwd) {
            self.chunk(cx, sid, update)?;
        }
        Ok(())
    }

    /// The model's turn finished (`Done`, or `TurnIncomplete`) with calls that
    /// never reported a result: each settles as ended without one. The turn
    /// goes on to its last events, so a send that fails cancels and drains it
    /// as the other sends of the turn do.
    async fn settle_ended(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        started: &mut HashMap<String, Started>,
        cwd: Option<&std::path::Path>,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Result<()> {
        for update in unfinished_updates(started, present::STEP_NO_RESULT, cwd) {
            self.chunk_or_cancel_turn(cx, sid, update, rx).await?;
        }
        Ok(())
    }

    pub(super) fn finish_terminal_event(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        event: &AgentEvent,
    ) -> Result<StopReason> {
        match event {
            AgentEvent::TurnIdle => Ok(StopReason::EndTurn),
            AgentEvent::Error { source, message } => {
                Ok(match present::Problem::of_error(*source) {
                    None => StopReason::Cancelled,
                    // No ACP "failed" stop reason: the TUI's problem block
                    // (§9.10) as visible agent text, then the turn ends with
                    // history preserved.
                    Some(problem) => {
                        self.chunk(
                            cx,
                            sid,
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

    pub(super) async fn cancel_and_drain_turn(
        &self,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Option<AgentEvent> {
        let _ = self.op_tx.send(AgentOp::Cancel).await;
        while let Some(event) = rx.recv().await {
            if is_terminal_event(&event) {
                let terminal = event.clone();
                await_idle(event, rx).await;
                return Some(terminal);
            }
            // Defensive fail-safe: if a second approval somehow races the
            // cancellation, explicitly deny it rather than waiting for input.
            if let AgentEvent::ApprovalRequest { approval_id, .. } = event {
                let _ = self
                    .op_tx
                    .send(AgentOp::ApprovalResponse {
                        approval_id,
                        answer: ApprovalAnswer::Deny,
                    })
                    .await;
            }
        }
        None
    }

    pub(super) fn chunk(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        update: SessionUpdate,
    ) -> Result<()> {
        cx.send_notification(SessionNotification::new(sid.clone(), update))
    }

    pub(super) fn emit_agent_text(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        text: impl Into<String>,
    ) -> Result<()> {
        self.chunk(cx, sid, SessionUpdate::AgentMessageChunk(text_chunk(text)))
    }

    pub(super) fn next_tool_call_id(&self, prefix: &str) -> String {
        let n = self.next_call.fetch_add(1, Ordering::Relaxed);
        format!("lulu-{prefix}-{n}")
    }

    pub(super) fn emit_tool_text(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        title: impl Into<String>,
        kind: ToolKind,
        text: impl Into<String>,
        status: ToolCallStatus,
    ) -> Result<()> {
        let call = ToolCall::new(self.next_tool_call_id("command"), title.into())
            .kind(kind)
            .status(status)
            .content(vec![ToolCallContent::Content(Content::new(
                ContentBlock::Text(TextContent::new(text.into())),
            ))]);
        self.chunk(cx, sid, SessionUpdate::ToolCall(call))
    }

    /// Ask the client to authorize a tool call, with the question card's
    /// choices (§9.11): `Allow once`, `Allow <rule> for this session` when
    /// the request names a session rule, and `Deny, and tell Lulu why`.
    /// Returns the answer; anything but an allow is a deny.
    pub(super) async fn request_permission(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        request: PermissionAsk,
    ) -> Result<ApprovalAnswer> {
        const ALLOW: &str = "allow";
        const ALLOW_SESSION: &str = "allow_session";
        let PermissionAsk {
            tool_name,
            title,
            args,
            call_id,
            session_rule,
        } = request;
        // Reference the EXACT tool call the agent is gating (from the
        // ApprovalRequest event) — the same id we sent in its `tool_call`
        // update — so the editor's permission UI attaches to the right call.
        let tool_call = ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new()
                .title(title)
                .kind(translate::tool_kind(&tool_name))
                .status(ToolCallStatus::Pending)
                .raw_input(args),
        );
        // The question card's choices, in its words (§9.11).
        let mut options = vec![PermissionOption::new(
            ALLOW,
            present::ALLOW_ONCE,
            PermissionOptionKind::AllowOnce,
        )];
        if let Some(rule) = session_rule {
            options.push(PermissionOption::new(
                ALLOW_SESSION,
                present::allow_for_session(&rule),
                PermissionOptionKind::AllowAlways,
            ));
        }
        options.push(PermissionOption::new(
            "reject",
            present::DENY_AND_SAY_WHY,
            PermissionOptionKind::RejectOnce,
        ));
        let resp = cx
            .send_request(RequestPermissionRequest::new(
                sid.clone(),
                tool_call,
                options,
            ))
            .block_task()
            .await?;
        Ok(match resp.outcome {
            RequestPermissionOutcome::Selected(sel) => match sel.option_id.0.as_ref() {
                ALLOW => ApprovalAnswer::AllowOnce,
                ALLOW_SESSION => ApprovalAnswer::AllowForSession,
                _ => ApprovalAnswer::Deny,
            },
            // Cancelled or any future outcome variant → fail-safe deny.
            _ => ApprovalAnswer::Deny,
        })
    }
}

/// ACP's own cause for an agent that is gone (`docs/design/acp.md` §9.10):
/// the editor starts the agent, so it is where to restart it.
const AGENT_GONE_CAUSE: &str = "Restart the agent from your editor.";

/// One piece of what a turn holds back, in the order it came.
enum Part {
    /// Answer text.
    Text(String),
    /// A thought that arrived behind held text.
    Thought(String),
    /// A thought that stands apart (a rejected draft's notice with the draft, a
    /// compaction's notice): kept from merging with the thoughts that follow.
    Apart(String),
    /// A notice (a cut's, an in-turn compaction's) that came while the text was held.
    Notice(String),
}

impl Part {
    /// The update that sends it: text and notices are messages, a thought a
    /// thought. Nothing for an empty piece.
    fn update(self) -> Option<SessionUpdate> {
        match self {
            Self::Text(text) | Self::Notice(text) if !text.is_empty() => {
                Some(SessionUpdate::AgentMessageChunk(text_chunk(text)))
            }
            Self::Thought(text) | Self::Apart(text) if !text.is_empty() => {
                Some(SessionUpdate::AgentThoughtChunk(text_chunk(text)))
            }
            _ => None,
        }
    }
}

/// What a turn holds back until it knows what it is: answer text, and the
/// thoughts and notices that came after it, in order. The text may be a
/// rejected draft, and a message chunk cannot be taken back, so all of it
/// waits for the end of its segment; a rejection takes back the text of every
/// piece, whatever came between them.
#[derive(Default)]
struct Held {
    parts: Vec<Part>,
}

impl Held {
    fn push_text(&mut self, data: &str) {
        match self.parts.last_mut() {
            Some(Part::Text(text)) => text.push_str(data),
            _ => self.parts.push(Part::Text(data.to_string())),
        }
    }

    fn push_thought(&mut self, data: &str) {
        match self.parts.last_mut() {
            Some(Part::Thought(thought)) => thought.push_str(data),
            _ => self.parts.push(Part::Thought(data.to_string())),
        }
    }

    fn push_notice(&mut self, notice: String) {
        self.parts.push(Part::Notice(notice));
    }

    /// Answer text that is more than whitespace is held.
    fn has_text(&self) -> bool {
        self.parts
            .iter()
            .any(|part| matches!(part, Part::Text(text) if !text.trim().is_empty()))
    }

    fn has_notice(&self) -> bool {
        self.parts
            .iter()
            .any(|part| matches!(part, Part::Notice(_)))
    }

    /// The held text ends where a loop began: `bytes` come off the end of the
    /// text, whatever thoughts or notices sit between its pieces.
    fn drop_tail(&mut self, bytes: usize) {
        let mut left = bytes;
        for part in self.parts.iter_mut().rev() {
            if left == 0 {
                break;
            }
            if let Part::Text(text) = part {
                let before = text.len();
                present::drop_tail(text, left);
                left = left.saturating_sub(before - text.len());
            }
        }
    }

    /// The draft the held text holds, and the thoughts and notices that came
    /// with it, in order, to go out after its notice. `None`: all the text
    /// (every piece joined). `Some(solid)`: only its end
    /// ([`present::take_draft`]); the earlier part of the reply stays held,
    /// and so do the thoughts and notices that sit before the draft began.
    fn take_draft(&mut self, solid: Option<usize>) -> (String, Vec<Part>) {
        let mut all: String = self
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let Some(solid) = solid else {
            let aside = self
                .parts
                .drain(..)
                .filter(|part| !matches!(part, Part::Text(_)))
                .collect();
            return (all, aside);
        };
        let draft = present::take_draft(&mut all, solid);
        // Whitespace alone is no earlier reply.
        let mut left = if all.trim().is_empty() { 0 } else { all.len() };
        let (mut kept, mut aside) = (Vec::new(), Vec::new());
        let mut drafting = false;
        for part in self.parts.drain(..) {
            match part {
                Part::Text(text) if left >= text.len() => {
                    left -= text.len();
                    kept.push(Part::Text(text));
                }
                Part::Text(mut text) => {
                    if left > 0 {
                        text.truncate(left);
                        kept.push(Part::Text(text));
                        left = 0;
                    }
                    drafting = true;
                }
                other if drafting => aside.push(other),
                other => kept.push(other),
            }
        }
        self.parts = kept;
        (draft, aside)
    }
}

/// A call as it started: its tool, its label and when its `ToolStart` arrived
/// (a call announced by its permission request counts from there once that
/// arrives, as the TUI's does; until then, from the request).
struct Started {
    name: String,
    label: agent::ToolLabel,
    at: Instant,
    /// Announced by its permission request, its own start not yet seen.
    from_request: bool,
}

/// The updates that settle every call in `started` (drained, in the order they
/// started) as failed saying `why`, in the TUI's words (§9.6), so the editor
/// shows none in progress after the turn.
fn unfinished_updates(
    started: &mut HashMap<String, Started>,
    why: &str,
    cwd: Option<&std::path::Path>,
) -> Vec<SessionUpdate> {
    let mut running: Vec<(String, Started)> = started.drain().collect();
    running.sort_by_key(|(_, call)| call.at);
    running
        .into_iter()
        .map(|(call_id, call)| {
            let fields = step::settled(
                &call.name,
                &call.label,
                &present::unfinished_step(why),
                Some(elapsed_ms(call.at)),
                cwd,
            );
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(call_id, fields))
        })
        .collect()
}

/// The milliseconds since `at`.
fn elapsed_ms(at: Instant) -> u64 {
    u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// What an `AgentEvent::ApprovalRequest` asks the editor about.
pub(super) struct PermissionAsk {
    pub(super) tool_name: String,
    /// The call as a person reads it: the title of its `tool_call`.
    pub(super) title: String,
    pub(super) args: serde_json::Value,
    pub(super) call_id: String,
    pub(super) session_rule: Option<String>,
}

pub(super) fn requested_permission_mode(value: &str, current: Mode) -> Option<Mode> {
    if value.eq_ignore_ascii_case("cycle") {
        let index = Mode::ALL
            .iter()
            .position(|mode| *mode == current)
            .unwrap_or(0);
        Some(Mode::ALL[(index + 1) % Mode::ALL.len()])
    } else {
        Mode::parse(value)
    }
}

pub(super) enum PermissionResolution {
    Client(Result<ApprovalAnswer>),
    Terminal(AgentEvent),
    ChannelClosed,
}

/// Await the editor's permission decision and the agent terminal stream at
/// the same time. The agent can terminate independently when `session/cancel`
/// arrives; waiting only on the client request would otherwise wedge the ACP
/// prompt until the permission dialog eventually answered.
pub(super) async fn wait_for_permission_or_terminal(
    permission: impl std::future::Future<Output = Result<ApprovalAnswer>>,
    rx: &mut mpsc::Receiver<AgentEvent>,
    held: &mut VecDeque<(AgentEvent, Instant)>,
) -> PermissionResolution {
    tokio::pin!(permission);
    loop {
        tokio::select! {
            result = &mut permission => return PermissionResolution::Client(result),
            event = rx.recv() => match event {
                Some(event) if is_terminal_event(&event) => {
                    return PermissionResolution::Terminal(event);
                }
                // The call's own start can still arrive (it travels apart
                // from the request): kept for after the answer, never lost,
                // with when it arrived.
                Some(event) => held.push_back((event, Instant::now())),
                None => return PermissionResolution::ChannelClosed,
            }
        }
    }
}

/// Drain the agent continuously, even when the ACP client is issuing only
/// local commands. State-only events are applied or discarded here; turn
/// events are forwarded to the prompt consumer. Without this pump, repeated
/// model/config commands can fill the agent's bounded event channel before a
/// reply is sent and deadlock both sides.
pub(super) async fn route_agent_events(
    mut agent_rx: mpsc::Receiver<AgentEvent>,
    turn_tx: mpsc::Sender<AgentEvent>,
    commands: Arc<StdMutex<Vec<SlashCommandSpec>>>,
    active_session: Arc<StdMutex<Option<ActiveSession>>>,
    session_settings: SessionSettings,
    state: std::sync::Weak<AcpState>,
) {
    while let Some(event) = agent_rx.recv().await {
        if turn_tx.is_closed() {
            break;
        }
        match event {
            // A session's mode, as the agent confirmed it, possibly mid-turn:
            // what that session's mode picker and `/permissions` report,
            // unless a later change or a boundary already superseded it.
            AgentEvent::SessionSettingChanged {
                session_id,
                name,
                value,
            } if name == capability_permission::MODE_SETTING => {
                session_settings.routed(&session_id, Mode::from_config_str(&value));
            }
            AgentEvent::SlashCommandsUpdated {
                commands: agent_commands,
            } => {
                let merged = merge_command_lists(agent_commands);
                if let Ok(mut known) = commands.lock() {
                    known.clone_from(&merged);
                }
                advertise_live_commands(&active_session, &merged);
            }
            // The gauge is refreshed when the agent learns something about
            // the model's server (a window, a detected engine): what the
            // editor is offered may follow, a `thinking` option for one.
            AgentEvent::ContextUsage { .. } => {
                if let Some(state) = state.upgrade() {
                    state.announce_changed_options();
                }
            }
            // The turn's events go to it; the rest (`is_turn_event` says why
            // each) have no ACP wire equivalent here: other live settings too,
            // since the effort is recorded from the agent's reply to the
            // change, under its provider.
            event => {
                if is_turn_event(&event) && turn_tx.send(event).await.is_err() {
                    break;
                }
            }
        }
    }
}

pub(super) fn advertise_live_commands(
    active_session: &StdMutex<Option<ActiveSession>>,
    commands: &[SlashCommandSpec],
) {
    let active = active_session.lock().ok().and_then(|active| active.clone());
    let Some(active) = active else {
        return;
    };
    let update = SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(
        available_commands(commands),
    ));
    if let Err(error) = active
        .client
        .send_notification(SessionNotification::new(active.id, update))
    {
        tracing::warn!(error = %error, "failed to advertise refreshed ACP commands");
    }
}

/// Whether `event` belongs to the turn in flight, which the router forwards
/// to it. Every variant is named, so a new one fails to compile here until it
/// is placed.
pub(super) fn is_turn_event(event: &AgentEvent) -> bool {
    match event {
        AgentEvent::TextDelta { .. }
        | AgentEvent::ThinkingDelta { .. }
        | AgentEvent::DraftRejected { .. }
        | AgentEvent::TurnIncomplete { .. }
        | AgentEvent::ToolStart { .. }
        | AgentEvent::ToolEnd { .. }
        // A compaction inside the turn is relayed as its notice.
        | AgentEvent::Compacted { .. }
        | AgentEvent::Compacting
        // So is a silent cut, a thinking cut-off and a repeating reply.
        | AgentEvent::PromptCut { .. }
        | AgentEvent::ThinkingCut { .. }
        | AgentEvent::RepeatCut { .. }
        | AgentEvent::ApprovalRequest { .. }
        | AgentEvent::Done { .. }
        | AgentEvent::TurnIdle
        | AgentEvent::Error { .. } => true,
        // Gauges with no ACP wire equivalent: the token count and the
        // context meter.
        AgentEvent::UsageUpdate { .. } | AgentEvent::ContextUsage { .. } => false,
        // A call still being written: ACP cannot take back a tool call it
        // announced, and the run may discard this one before it runs. Its
        // `ToolStart` announces it once it is whole and dispatched.
        AgentEvent::ToolCalling { .. } => false,
        // Persistence and boundaries: the editor names its own session.
        AgentEvent::SessionSaved { .. } | AgentEvent::SessionCleared => false,
        // The router answers these itself, turn or no turn.
        AgentEvent::SlashCommandsUpdated { .. } | AgentEvent::SessionSettingChanged { .. } => false,
    }
}

/// After a turn's `terminal` event, read up to its `TurnIdle`: an `Error` is
/// followed by the turn's `TurnIdle`, which must not reach the next prompt.
async fn await_idle(terminal: AgentEvent, rx: &mut mpsc::Receiver<AgentEvent>) {
    if matches!(terminal, AgentEvent::TurnIdle) {
        return;
    }
    while let Some(event) = rx.recv().await {
        if matches!(event, AgentEvent::TurnIdle) {
            return;
        }
        tracing::debug!(?event, "dropping an event after the turn's error");
    }
}

pub(super) fn is_terminal_event(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnIdle | AgentEvent::Error { .. })
}
