use std::collections::VecDeque;
use std::future::Future;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use agent::capabilities_core::RecoverPoisonedLock;
use tokio::sync::futures::Notified;
use tokio::sync::Notify;

use agent::shell::{Ended, Runs};
use agent::turn::{Block, Transcript, UnfinishedStep, Unstarted};
use agent::{first_line, present, IncompleteReason};

use super::{
    available_commands, bang_shell_command, command_parts, merge_command_lists, mpsc, step,
    text_chunk, translate, util, AcpState, ActiveSession, AgentEvent, AgentOp, ApprovalAnswer,
    AvailableCommandsUpdate, Client, ConnectionTo, Content, ContentBlock, Error, Mode,
    PermissionOption, PermissionOptionKind, PromptRequest, RequestPermissionOutcome,
    RequestPermissionRequest, Result, SessionId, SessionNotification, SessionSettings,
    SessionUpdate, SlashCommandSpec, StdMutex, StopReason, TextContent, ToolCall, ToolCallContent,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
};

/// Which prompts run and which wait, by thread: what a `session/cancel`, which
/// names a thread, needs to stop the prompts that are its.
#[derive(Default)]
pub(super) struct Prompts {
    /// The prompt that holds the prompt lock, as [`Waiting::start`] recorded
    /// it.
    running: Option<RunningPrompt>,
    /// The prompts waiting for the prompt lock.
    queued: Vec<Queued>,
    /// The id the next queued prompt takes.
    issued: u64,
    /// The `!cmd` the fallback runs (`agent::shell::Runs`, the stop the TUI and
    /// the app use). One for the server, not one for each thread: the prompt
    /// lock lets one prompt run at a time, so at most one command is going,
    /// and a cancel stops it only when it names that prompt's thread.
    shells: Runs,
}

/// The prompt that runs.
struct RunningPrompt {
    /// The id it had in the queue.
    id: u64,
    thread: SessionId,
    /// A `session/cancel` for the thread came in while it ran. Its first step
    /// reads this under the mutex it is started under ([`Running::begin_step`]).
    cancelled: bool,
}

/// A prompt waiting for the prompt lock, which a `session/cancel` for its
/// thread marks. It is forgotten when the wait ends, so a cancel never
/// outlives the wait it came in: a prompt sent after it is not marked.
struct Queued {
    id: u64,
    thread: SessionId,
    cancelled: bool,
    /// Woken by the cancel; a wake before the wait begins is kept.
    wake: Arc<Notify>,
}

/// The prompts' record, locked. A poisoned lock is taken as it is: a panic
/// elsewhere must not change which prompts run, so poison is never an answer.
fn locked(prompts: &StdMutex<Prompts>) -> MutexGuard<'_, Prompts> {
    prompts.lock().recover_poisoned()
}

/// A prompt's place in the queue for the prompt lock, from
/// [`PromptQueue::queue_prompt`] until the wait ends; forgotten when this drops.
/// It owns its share of the record, so the request handler can take it before
/// the prompt's task is spawned and hand it over.
pub(super) struct Waiting {
    prompts: Arc<StdMutex<Prompts>>,
    id: u64,
    wake: Arc<Notify>,
}

impl Waiting {
    /// Ready once a `session/cancel` named this prompt's thread while it waited.
    pub(super) async fn cancelled(&self) {
        self.wake.notified().await;
    }

    /// The prompt lock is held: record the thread as the one that runs, unless
    /// a cancel marked the prompt, which then gives `None` and must end
    /// `Cancelled` before anything runs. The queue and `running` change under
    /// one lock, so a cancel finds the prompt waiting or running, never
    /// neither.
    pub(super) fn start(self) -> Option<Running> {
        let mut prompts = locked(&self.prompts);
        let at = prompts
            .queued
            .iter()
            .position(|queued| queued.id == self.id)?;
        let queued = prompts.queued.remove(at);
        if queued.cancelled {
            return None;
        }
        prompts.running = Some(RunningPrompt {
            id: queued.id,
            thread: queued.thread,
            cancelled: false,
        });
        Some(Running(Arc::clone(&self.prompts)))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        locked(&self.prompts)
            .queued
            .retain(|queued| queued.id != self.id);
    }
}

/// The prompt that runs, as [`Waiting::start`] recorded it; forgotten when this
/// drops. Every step that starts the prompt's work goes through it.
pub(super) struct Running(Arc<StdMutex<Prompts>>);

impl Running {
    /// Take the first step of a piece of work the prompt starts (the `Chat`
    /// sent, a `!cmd` started, the watch an `/aside` or the editor's terminal
    /// waits on taken), unless a `session/cancel` for the thread already came
    /// in: then `None`, and the prompt ends `Cancelled` without having done it.
    ///
    /// `first` runs under the mutex `cancel_prompt` sets the flag under, so a
    /// cancel is either before it (read here, nothing starts) or after it,
    /// and then `first` has left whatever the cancel reaches in place: the
    /// `Chat` already on the agent's queue ahead of the cancel's `Cancel`, the
    /// run in the shell record, the watch taken before the signal. No cancel
    /// falls between the check and the start.
    pub(super) fn begin_step<T>(&self, first: impl FnOnce(&mut Runs) -> T) -> Option<T> {
        let mut prompts = locked(&self.0);
        if prompts
            .running
            .as_ref()
            .is_none_or(|prompt| prompt.cancelled)
        {
            return None;
        }
        Some(first(&mut prompts.shells))
    }

    /// Begin running `command` in `folder` as the fallback does
    /// (`agent::shell::Runs::start`), as a first step; `None` when the prompt
    /// was cancelled first and nothing started.
    pub(super) fn start_shell(
        &self,
        command: &str,
        folder: PathBuf,
        timeout: Duration,
    ) -> Option<impl Future<Output = Option<Ended>> + Send + 'static> {
        self.begin_step(|shells| shells.start(command.to_string(), folder, timeout))
    }

    /// A command started with [`Self::start_shell`] ended as `ended`: the step
    /// it ends as. ACP has no card to ask about the output, and a `!cmd` is not
    /// saved into the conversation, so the run is skipped as the card's Skip
    /// does, which leaves nothing in the record.
    pub(super) fn shell_ended(&self, ended: Ended) -> Block {
        let (Ended::Finished(block, _) | Ended::Stopped(block, _)) = &ended;
        let block = block.clone();
        let mut prompts = locked(&self.0);
        prompts.shells.ended(ended, false);
        prompts.shells.skip();
        block
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        locked(&self.0).running = None;
    }
}

/// The prompts of every thread: the lock that serializes them, the queue
/// that waits for it, the turn's events, and the signal a `session/cancel`
/// sends. Each keeps its own lock.
pub(crate) struct PromptQueue {
    /// ACP clients normally issue one prompt at a time, matching lulu's single
    /// agent turn. Serialize at the adapter boundary so each request consumes
    /// exactly its own ordered segment of the shared agent event stream.
    pub(crate) prompt: tokio::sync::Mutex<()>,
    /// The thread whose prompt holds [`Self::prompt`] now, and the prompts
    /// waiting for it: a `session/cancel` names a thread, and stops only that
    /// thread's prompts, the running one and the waiting alike.
    pub(crate) prompts: Arc<StdMutex<Prompts>>,
    /// Turn events forwarded by the continuous agent router. A prompt locks
    /// this receiver for its full model turn; state-only events never enter it.
    pub(crate) turn: tokio::sync::Mutex<mpsc::Receiver<AgentEvent>>,
    /// Woken by `session/cancel`: what the session agent's `Cancel` and the shell
    /// record's stop do not reach, an `/aside` waiting on its side agent and a
    /// `!cmd` the editor's terminal runs, stops too. A run takes it with
    /// [`PromptQueue::cancel_watch`], as its first step ([`Running::begin_step`]).
    pub(crate) cancel_signal: Notify,
    /// Held by a test to keep a prompt that has started from taking its first
    /// step.
    #[cfg(test)]
    pub(crate) before_first_step: tokio::sync::Mutex<()>,
}

impl PromptQueue {
    /// No prompt yet, the turn's events read from `turn_rx`.
    pub(crate) fn new(turn_rx: mpsc::Receiver<AgentEvent>) -> Self {
        Self {
            prompt: tokio::sync::Mutex::new(()),
            prompts: Arc::default(),
            turn: tokio::sync::Mutex::new(turn_rx),
            cancel_signal: Notify::new(),
            #[cfg(test)]
            before_first_step: tokio::sync::Mutex::new(()),
        }
    }

    /// Join the queue for the prompt lock as thread `session_id`'s prompt. The
    /// request handler takes it as the request arrives, on the serial dispatch
    /// loop and before the prompt's task is spawned, so a `session/cancel`
    /// right behind the request on the wire finds the prompt waiting.
    pub(super) fn queue_prompt(&self, session_id: &SessionId) -> Waiting {
        let wake = Arc::new(Notify::new());
        let mut prompts = locked(&self.prompts);
        let id = prompts.issued;
        prompts.issued += 1;
        prompts.queued.push(Queued {
            id,
            thread: session_id.clone(),
            cancelled: false,
            wake: Arc::clone(&wake),
        });
        Waiting {
            prompts: Arc::clone(&self.prompts),
            id,
            wake,
        }
    }

    /// How many prompts wait for the prompt lock now.
    #[cfg(test)]
    pub(super) fn queued_prompts(&self) -> usize {
        locked(&self.prompts).queued.len()
    }

    /// Record `session_id` as the thread whose prompt runs now, until the guard
    /// drops, for a test that runs without queueing.
    #[cfg(test)]
    pub(super) fn mark_running(&self, session_id: &SessionId) -> Running {
        let mut prompts = locked(&self.prompts);
        let id = prompts.issued;
        prompts.issued += 1;
        prompts.running = Some(RunningPrompt {
            id,
            thread: session_id.clone(),
            cancelled: false,
        });
        Running(Arc::clone(&self.prompts))
    }

    /// The thread whose prompt runs now.
    #[cfg(test)]
    pub(super) fn running_thread(&self) -> Option<SessionId> {
        locked(&self.prompts)
            .running
            .as_ref()
            .map(|prompt| prompt.thread.clone())
    }

    /// Start watching for `session/cancel`: ready once one arrives after this
    /// call. A `Notified` receives `notify_waiters` from the moment it is
    /// created, polled or not, so a cancel between this call and the first
    /// poll is not lost; the watch is taken before anything is awaited.
    pub(super) fn cancel_watch(&self) -> Pin<Box<Notified<'_>>> {
        Box::pin(self.cancel_signal.notified())
    }
}

impl AcpState {
    /// `session/cancel` for thread `session_id`: stop the turn in flight (the session
    /// agent's `Cancel`), an `/aside` waiting on its side agent and a running
    /// `!cmd`, when it is `session_id`'s prompt that runs, and mark each of `session_id`'s
    /// prompts still waiting for the prompt lock, which then ends `Cancelled`
    /// without running. A cancel for another thread, or for one with nothing
    /// running and nothing waiting, stops nothing and is not remembered: the
    /// agent's `Cancel` and the signal reach whatever runs, whichever thread
    /// it is.
    ///
    /// A running prompt is marked too ([`RunningPrompt::cancelled`]), so one
    /// that has not taken its first step yet never takes it
    /// ([`Running::begin_step`]). Everything a cancel does to the running
    /// prompt is done under one hold of the mutex, after the agent's queue has
    /// a place for the `Cancel` (`reserve`, which waits for room outside the
    /// mutex): the mark, the `Cancel`, the stop of the `!cmd` and the signal.
    /// So a `Chat` sent before the mark is ahead of the `Cancel` on the queue,
    /// the `Cancel` is ahead of whatever the stopped `!cmd` lets in (the next
    /// prompt's `Chat`), and the stop cannot reach a command a later prompt
    /// of the thread started.
    pub(super) async fn cancel_prompt(&self, session_id: &SessionId) {
        let running = {
            let mut prompts = locked(&self.queue.prompts);
            for queued in prompts
                .queued
                .iter_mut()
                .filter(|queued| queued.thread == *session_id)
            {
                queued.cancelled = true;
                queued.wake.notify_one();
            }
            prompts
                .running
                .as_ref()
                .filter(|prompt| prompt.thread == *session_id)
                .map(|prompt| prompt.id)
        };
        let Some(running) = running else {
            return;
        };
        // An agent that is gone has no turn to stop; the rest still holds.
        let cancel = self.op_tx.reserve().await.ok();
        let mut prompts = locked(&self.queue.prompts);
        // The prompt ended while this waited for room: it is over, and a
        // prompt of the thread that runs now was sent after this cancel.
        let Some(prompt) = prompts
            .running
            .as_mut()
            .filter(|prompt| prompt.id == running)
        else {
            return;
        };
        prompt.cancelled = true;
        if let Some(cancel) = cancel {
            cancel.send(AgentOp::Cancel);
        }
        prompts.shells.stop();
        self.queue.cancel_signal.notify_waiters();
    }

    pub(super) fn agent_gone() -> Error {
        util::internal_error("agent channel closed")
    }

    /// Run one prompt turn: feed the agent, forward its event stream as ACP
    /// `session/update` notifications, bridge approvals to
    /// `session/request_permission`, and resolve to a `StopReason` when the turn
    /// settles. Holds the event receiver for the whole turn.
    ///
    /// `waiting` is the prompt's place in the queue, taken when its request
    /// arrived (see [`PromptQueue::queue_prompt`]). A `session/cancel` for the
    /// thread while the prompt waits ends it at once, without the lock; one
    /// that lands as the lock is won marks the prompt for `start`. Either way
    /// it ends `Cancelled` before anything runs, the boot's notices included,
    /// which the next prompt still shows.
    pub(super) async fn run_prompt(
        &self,
        request: &PromptRequest,
        cx: &ConnectionTo<Client>,
        waiting: Waiting,
    ) -> Result<StopReason> {
        let session_id = request.session_id.clone();
        let _prompt = tokio::select! {
            prompt = self.queue.prompt.lock() => prompt,
            () = waiting.cancelled() => return Ok(StopReason::Cancelled),
        };
        let Some(running) = waiting.start() else {
            return Ok(StopReason::Cancelled);
        };
        // A test holds the prompt here, after it started and before its first
        // step.
        #[cfg(test)]
        drop(self.queue.before_first_step.lock().await);
        // The boot's one-time notices come before the first reply, once.
        for notice in self.take_startup_notices() {
            self.chunk(
                cx,
                &session_id,
                SessionUpdate::AgentMessageChunk(text_chunk(format!("{notice}\n\n"))),
            )?;
        }
        let (text, images) = translate::prompt_to_input(&request.prompt);

        // `!cmd` is a user-authored shell escape, matching the TUI behavior:
        // execute it directly, do not send it to the model, and do not route it
        // through the approval-gated bash tool.
        if let Some(command) = bang_shell_command(&text, !images.is_empty()) {
            return self
                .run_bang_shell(&running, &session_id, cx, command)
                .await;
        }

        // A bare `/verb …` invoking an advertised command runs headlessly via
        // the agent's slash seam rather than being sent to the model.
        if images.is_empty() {
            if let Some((verb, arg)) = self.commands.parse(&text) {
                return self.run_command(&running, &session_id, cx, verb, arg).await;
            }
            if let Some((verb, _)) = command_parts(&text) {
                let commands = self
                    .refresh_commands(&self.conversation_for(&session_id))
                    .await;
                self.advertise_commands(cx, &session_id, commands)?;
                if let Some((verb, arg)) = self.commands.parse(&text) {
                    return self.run_command(&running, &session_id, cx, verb, arg).await;
                }
                tracing::debug!(
                    verb = %verb,
                    "slash-prefixed prompt is not an advertised command; routing to the model"
                );
            }
        }

        self.run_agent_chat(&running, &session_id, cx, text, images)
            .await
    }

    pub(super) async fn run_agent_chat(
        &self,
        running: &Running,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        text: String,
        images: Vec<agent::Part>,
    ) -> Result<StopReason> {
        let op = AgentOp::Chat {
            session_id: self.conversation_for(session_id),
            text,
            images,
        };
        self.run_agent_turn(running, session_id, cx, op).await
    }

    /// Send `op`, which starts a turn (a `Chat` or a `Retry`), and relay the
    /// turn to the editor until it settles.
    pub(super) async fn run_agent_turn(
        &self,
        running: &Running,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        op: AgentOp,
    ) -> Result<StopReason> {
        let prompt_start = Instant::now();
        // The room on the agent's queue is taken first (it may have to be
        // waited for), then the `Chat` goes out in the first step, under the
        // mutex a cancel marks the prompt under: a cancel that came in before
        // it ends the prompt here with nothing sent, and one after it queues
        // its `Cancel` behind the `Chat`.
        let Ok(room) = self.op_tx.reserve().await else {
            return self.agent_gone_turn(cx, session_id);
        };
        if running.begin_step(|_| room.send(op)).is_none() {
            return Ok(StopReason::Cancelled);
        }

        // What the turn is, as the transcript (`agent::turn`) holds it, the
        // events' receiver, and what the loop keeps between events
        // ([`TurnRelay`]).
        let mut relay = TurnRelay {
            state: self,
            cx,
            session_id,
            rx: self.queue.turn.lock().await,
            wire: Wire::new(prompt_start),
            cwd: self.active_cwd(),
            held: VecDeque::new(),
            output_done: false,
            stop: StopReason::EndTurn,
        };
        loop {
            let Some((event, at)) = relay.next_event().await else {
                // Nothing will end the calls still running.
                relay.settle_stopped()?;
                return self.agent_gone_turn(cx, session_id);
            };
            if let ControlFlow::Break(stop) = relay.on_event(Arrived { event: &event, at }).await? {
                return Ok(stop);
            }
        }
    }

    /// The agent is gone mid-prompt: the TUI's `✗ The agent stopped
    /// unexpectedly` (§9.10) with ACP's own cause, since nothing in this
    /// process can run a turn again, and the prompt ends.
    pub(crate) fn agent_gone_turn(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
    ) -> Result<StopReason> {
        self.chunk(cx, session_id, agent_gone_problem())?;
        Ok(StopReason::EndTurn)
    }

    pub(super) async fn cancel_and_drain_turn(
        &self,
        rx: &mut mpsc::Receiver<AgentEvent>,
    ) -> Option<AgentEvent> {
        let _ = self.op_tx.send(AgentOp::Cancel).await;
        while let Some(event) = rx.recv().await {
            if is_terminal_event(&event) {
                let terminal = event.clone();
                await_idle(&event, rx).await;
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
        session_id: &SessionId,
        update: SessionUpdate,
    ) -> Result<()> {
        let update = self.messages.stamp(session_id, update);
        cx.send_notification(SessionNotification::new(session_id.clone(), update))
    }

    pub(super) fn emit_agent_text(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        text: impl Into<String>,
    ) -> Result<()> {
        self.chunk(
            cx,
            session_id,
            SessionUpdate::AgentMessageChunk(text_chunk(text)),
        )
    }

    pub(super) fn next_tool_call_id(&self, prefix: &str) -> String {
        let n = self.next_call.fetch_add(1, Ordering::Relaxed);
        format!("lulu-{prefix}-{n}")
    }

    /// Ask the client to authorize a tool call, with the question card's
    /// choices (§9.11): `Allow once`, `Allow <rule> for this session` when
    /// the request names a session rule, and `Deny, and tell Lulu why`.
    /// Returns the answer; anything but an allow is a deny.
    pub(super) async fn request_permission(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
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
            findings,
        } = request;
        // Reference the EXACT tool call the agent is gating (from the
        // ApprovalRequest event) — the same id we sent in its `tool_call`
        // update — so the editor's permission UI attaches to the right call.
        let mut fields = ToolCallUpdateFields::new()
            .title(title)
            .kind(translate::tool_kind(&tool_name))
            .status(ToolCallStatus::Pending)
            .raw_input(args);
        // Under the command, one line for each reason the gate judged it
        // risky, as the TUI's card words them.
        if !findings.is_empty() {
            let rows: Vec<String> = findings.iter().map(present::risk_row).collect();
            fields = fields.content(vec![ToolCallContent::Content(Content::new(
                ContentBlock::Text(TextContent::new(rows.join("\n"))),
            ))]);
        }
        let tool_call = ToolCallUpdate::new(call_id, fields);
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
        let response = cx
            .send_request(RequestPermissionRequest::new(
                session_id.clone(),
                tool_call,
                options,
            ))
            .block_task()
            .await?;
        Ok(match response.outcome {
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
    async fn on_event(&mut self, arrived: Arrived<'_>) -> Result<ControlFlow<StopReason>> {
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
    async fn next_event(&mut self) -> Option<(AgentEvent, Instant)> {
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
                    // Today's behaviour; phase 10b: an agent gone here
                    // answers with an error, not the text and `end_turn`.
                    self.state
                        .op_tx
                        .send(op)
                        .await
                        .map_err(|_| AcpState::agent_gone())?;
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
            PermissionResolution::ChannelClosed => {
                // Today's behaviour; phase 10b: the calls settle as
                // stopped, and the prompt answers with an error.
                self.settle_stopped()?;
                Err(AcpState::agent_gone())
            }
        }
    }

    /// Send what the transcript released, in the words the editor reads: the
    /// answer as messages, the thoughts and a rejected draft as thoughts, the
    /// settled steps as updates and the footer or the problem last.
    async fn send_blocks(&mut self, blocks: Vec<Block>) -> Result<()> {
        for update in self.wire.updates(blocks, self.cwd.as_deref()) {
            self.chunk_or_cancel_turn(update).await?;
        }
        Ok(())
    }

    /// Send the steps the transcript settled since: each is one update, at
    /// once, whatever text is held.
    async fn send_steps(&mut self) -> Result<()> {
        let steps = self.wire.turn.take_steps();
        self.send_blocks(steps).await
    }

    /// Send everything held once the turn has ended, without the cancel path.
    fn send_final(&mut self) -> Result<()> {
        let blocks = self.wire.turn.release();
        for update in self.wire.updates(blocks, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
    }

    /// Send a live, nonterminal turn update. Once the agent has accepted the
    /// Chat, losing the ACP client cannot simply return: cancel and consume the
    /// turn through its true idle/error boundary so its remaining events cannot
    /// be mistaken for the next prompt's output.
    pub(super) async fn chunk_or_cancel_turn(&mut self, update: SessionUpdate) -> Result<()> {
        match self.state.chunk(self.cx, self.session_id, update) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.state.cancel_and_drain_turn(&mut self.rx).await;
                Err(error)
            }
        }
    }

    /// The agent went away (its event channel closed) with calls still
    /// running: each settles as stopped, so the editor shows none in
    /// progress after the turn, and nothing else the turn held is sent: the
    /// agent will not judge it (`Transcript::abandon`). The turn is over, so
    /// a send that fails ends it as any other.
    fn settle_stopped(&mut self) -> Result<()> {
        let steps = self.wire.turn.abandon();
        for update in self.wire.updates(steps, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
    }

    /// Send the steps the turn settled, and nothing else it holds, once it
    /// has ended.
    fn send_final_steps(&mut self) -> Result<()> {
        let steps = self.wire.turn.take_steps();
        for update in self.wire.updates(steps, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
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

/// ACP's own cause for an agent that is gone (`docs/design/acp.md` §9.10):
/// the editor starts the agent, so it is where to restart it.
const AGENT_GONE_CAUSE: &str = "Restart the agent from your editor.";

/// The TUI's `✗ The agent stopped unexpectedly` (§9.10) with ACP's own cause,
/// and no commands: nothing in this process can run a turn again.
pub(super) fn agent_gone_problem() -> SessionUpdate {
    SessionUpdate::AgentMessageChunk(text_chunk(
        present::TurnProblem::AgentGone.text(AGENT_GONE_CAUSE, false),
    ))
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

/// What ACP keeps beside the transcript for one turn: what the editor has
/// been told that the transcript does not know. A replayed turn
/// (`history`) is said through one too, with nothing streamed.
pub(super) struct Wire {
    turn: Transcript,
    /// Reasoning blocks sent as they streamed, which are dropped when they
    /// settle.
    streamed_thoughts: usize,
    /// Notices that wait behind held text and are said set apart from it by
    /// blank lines.
    set_apart: Vec<String>,
}

impl Wire {
    pub(super) fn new(began: Instant) -> Self {
        let mut turn = Transcript::new();
        turn.begin_at(None, began);
        Self {
            turn,
            streamed_thoughts: 0,
            set_apart: Vec::new(),
        }
    }

    /// The updates that say `blocks` to the editor, in order: the answer and
    /// the thoughts, then the settled steps, then the footer or the problem.
    pub(super) fn updates(
        &mut self,
        mut blocks: Vec<Block>,
        cwd: Option<&std::path::Path>,
    ) -> Vec<SessionUpdate> {
        let mut said = Vec::new();
        let mut steps = Vec::new();
        let mut last = Vec::new();
        // The model stopped before finishing: what it said it would do goes
        // to the thought stream, whole, ahead of the rest.
        let narration = self.turn.take_narration(&mut blocks);
        if !narration.is_empty() {
            said.push(SessionUpdate::AgentThoughtChunk(text_chunk(narration)));
        }
        // Answer text that only a thought sent as it streamed came between is
        // one message.
        let mut answer = String::new();
        for block in blocks {
            let ends_answer = match &block {
                Block::Text { .. } | Block::ToolCall { .. } => false,
                Block::Thinking { .. } => self.streamed_thoughts == 0,
                _ => true,
            };
            if ends_answer && !answer.is_empty() {
                said.push(SessionUpdate::AgentMessageChunk(text_chunk(
                    std::mem::take(&mut answer),
                )));
            }
            match block {
                Block::Text { text } => answer.push_str(&text),
                Block::Thinking { text, .. } => {
                    if self.streamed_thoughts > 0 {
                        self.streamed_thoughts -= 1;
                    } else if !text.is_empty() {
                        said.push(SessionUpdate::AgentThoughtChunk(text_chunk(text)));
                    }
                }
                // A draft the capability sent back: a thought, under its
                // reason, kept from merging with the thoughts that follow.
                Block::RejectedDraft {
                    text,
                    capability,
                    reason,
                    ..
                } => {
                    let notice = format!(
                        "\n{} {capability} rejected this draft: {}\n\n{text}\n",
                        present::glyph::RETRIED,
                        first_line(&reason)
                    );
                    said.push(SessionUpdate::AgentThoughtChunk(text_chunk(notice)));
                }
                Block::System { text } => {
                    let apart = self
                        .set_apart
                        .iter()
                        .position(|held| *held == text)
                        .map(|at| self.set_apart.remove(at))
                        .is_some();
                    let notice = present::notice(&text);
                    // Compacting is said as a thought: the notice of the
                    // compaction itself follows it.
                    let update = if text == present::COMPACTING {
                        SessionUpdate::AgentThoughtChunk(text_chunk(notice))
                    } else if apart {
                        SessionUpdate::AgentMessageChunk(text_chunk(format!("\n\n{notice}\n\n")))
                    } else {
                        SessionUpdate::AgentMessageChunk(text_chunk(notice))
                    };
                    said.push(update);
                }
                // A step still running has no end to report.
                Block::ToolCall {
                    call_id,
                    name,
                    label,
                    status,
                    result,
                    elapsed_ms,
                    ..
                } if status != agent::turn::ToolStatus::Running => {
                    let result = result.unwrap_or_default();
                    let held = match status {
                        agent::turn::ToolStatus::Held(held) => Some(held),
                        _ => None,
                    };
                    let mut fields = step::settled(&name, &label, &result, held, elapsed_ms, cwd);
                    // The guard's text is for the model: raw output is what the
                    // tool returned, and nothing ran.
                    if held.is_none() && !present::is_unfinished_step(&result) {
                        fields = fields.raw_output(serde_json::from_str(&result).ok());
                    }
                    steps.push(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id, fields,
                    )));
                }
                Block::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
                    work,
                } => {
                    let footer = present::work_footer(
                        work,
                        elapsed_ms,
                        u64::from(in_tok),
                        u64::from(out_tok),
                    );
                    last.push(SessionUpdate::AgentThoughtChunk(text_chunk(footer)));
                }
                // The TUI's problem block (§9.10): glyph and title, the
                // cause, the way forward; no resume on a second strike.
                Block::Incomplete { ending } => {
                    let problem = present::TurnProblem::incomplete(&ending);
                    last.push(SessionUpdate::AgentMessageChunk(text_chunk(
                        problem.text(&ending.detail(), true),
                    )));
                }
                // The terminal event says the rest (`finish_terminal_event`).
                _ => {}
            }
        }
        if !answer.is_empty() {
            said.push(SessionUpdate::AgentMessageChunk(text_chunk(answer)));
        }
        said.extend(steps);
        said.extend(last);
        said
    }
}

/// What an `AgentEvent::ApprovalRequest` asks the editor about.
pub(super) struct PermissionAsk {
    pub(super) tool_name: String,
    /// The call as a person reads it: the title of its `tool_call`.
    pub(super) title: String,
    pub(super) args: serde_json::Value,
    pub(super) call_id: String,
    pub(super) session_rule: Option<String>,
    /// What made the gate judge the call risky: a line of the request's
    /// content for each (`present::risk_row`).
    pub(super) findings: Vec<agent::model::RiskFinding>,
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
    permission: impl Future<Output = Result<ApprovalAnswer>>,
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
                // What the run sends while it waits (a hook's word) is kept
                // for after the answer, never lost, with when it arrived.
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
                ..
            } if name == capability_permission::MODE_SETTING => {
                session_settings.routed(&session_id, Mode::from_config_str(&value));
            }
            // A new default reached the agent, and a session that chose
            // nothing kept what it ran at: the editor keeps showing that.
            AgentEvent::SessionSettingKept {
                session_id,
                name,
                value,
                provider,
            } => {
                session_settings.kept(&session_id, &name, &value, provider.as_ref());
                if let Some(state) = state.upgrade() {
                    state.announce_changed_options();
                }
            }
            // The session's boundary ran in the agent: what was kept for it
            // before is gone, however late its event came.
            AgentEvent::SessionReset { session_id } => {
                session_settings.reset_routed(&session_id);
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

/// The editor answered the permission request on `call_id` with `answer`:
/// the turn stops waiting on its user (the wait ends now, and the call's own
/// time starts), and a deny settles the call as denied at once.
pub(super) fn settle_answer(turn: &mut Transcript, call_id: &str, answer: ApprovalAnswer) {
    turn.answered(call_id, answer);
    if answer == ApprovalAnswer::Deny {
        turn.settle_unfinished(call_id, UnfinishedStep::Denied, None);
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
        // A gate rewrote a started call: the step is renamed in the turn.
        | AgentEvent::ToolArgsRewritten { .. }
        | AgentEvent::ToolEnd { .. }
        // A compaction inside the turn is relayed as its notice.
        | AgentEvent::Compacted { .. }
        | AgentEvent::Compacting
        // So is a silent cut, a thinking cut-off and a repeating reply.
        | AgentEvent::PromptCut { .. }
        | AgentEvent::ThinkingCut { .. }
        | AgentEvent::ThinkingRepeat { .. }
        | AgentEvent::RepeatCut { .. }
        // A request's boundaries reach the turn's reducer, which sends
        // nothing for them.
        | AgentEvent::RequestStart { .. }
        | AgentEvent::RequestEnd { .. }
        // So do lulu's own message to the model and what a request was shed
        // of: the trace's, with nothing on the wire.
        | AgentEvent::Nudged { .. }
        | AgentEvent::Shed { .. }
        | AgentEvent::ApprovalRequest { .. }
        | AgentEvent::Done { .. }
        | AgentEvent::TurnIdle
        | AgentEvent::Error { .. } => true,
        // Gauges with no ACP wire equivalent: the token count and the
        // context meter.
        AgentEvent::UsageUpdate { .. } | AgentEvent::ContextUsage { .. } => false,
        // The lines a running command has printed: the editor shows the step
        // once, when it ends, with the result.
        AgentEvent::ToolProgress { .. } => false,
        // A call still being written: ACP cannot take back a tool call it
        // announced, and the run may discard this one before it runs. Its
        // `ToolStart` announces it once it is whole and dispatched.
        AgentEvent::ToolCalling { .. } => false,
        // A slow hook's word is the live line's phase; ACP has no live line.
        AgentEvent::HookRunning { .. } => false,
        // A quiet stream is the live line's phase too; ACP has none.
        AgentEvent::StreamQuiet { .. } => false,
        // Persistence and boundaries: the editor names its own session.
        AgentEvent::SessionSaved { .. } | AgentEvent::SessionCleared => false,
        // The router answers these itself, turn or no turn.
        AgentEvent::SlashCommandsUpdated { .. }
        | AgentEvent::SessionSettingChanged { .. }
        | AgentEvent::SessionSettingKept { .. }
        | AgentEvent::SessionReset { .. } => false,
        // A frontend's own list (the app's Changes tab); ACP sends no such thing.
        AgentEvent::WorkingSetChanged { .. } => false,
        // A rebuild's model and tools: sent between turns (a switch asked
        // during a turn waits for its end), so never a turn's. ACP sends
        // nothing for them.
        AgentEvent::ModelChanged { .. } | AgentEvent::ToolsChanged { .. } => false,
    }
}

/// After a turn's `terminal_event` event, read up to its `TurnIdle`: an `Error` is
/// followed by the turn's `TurnIdle`, which must not reach the next prompt.
async fn await_idle(terminal_event: &AgentEvent, rx: &mut mpsc::Receiver<AgentEvent>) {
    if matches!(terminal_event, AgentEvent::TurnIdle) {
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
