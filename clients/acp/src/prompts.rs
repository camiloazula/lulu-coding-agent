//! The prompts of every thread: the lock that serializes them, the queue
//! that waits for it and its cancel, and a prompt run as a turn of the
//! agent or a command.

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

use agent::present;
use agent::shell::{Ended, Runs};
use agent::turn::Block;

use super::turn::{await_idle, is_terminal_event, Arrived, PermissionAsk, TurnRelay, Wire};
use super::{
    bang_shell_command, command_parts, mpsc, text_chunk, translate, util, AcpState, AgentEvent,
    AgentOp, ApprovalAnswer, Client, ConnectionTo, Content, ContentBlock, Error, PermissionOption,
    PermissionOptionKind, PromptRequest, RequestPermissionOutcome, RequestPermissionRequest,
    Result, SessionId, SessionNotification, SessionUpdate, StdMutex, StopReason, TextContent,
    ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
};
use crate::commands::{run_command, Answering};
use crate::terminal::run_bang_shell;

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
            let answering = Answering {
                state: self,
                cx,
                session_id: &session_id,
                running: &running,
            };
            return run_bang_shell(&answering, command).await;
        }

        // A bare `/verb …` invoking an advertised command runs headlessly via
        // the agent's slash seam rather than being sent to the model.
        if images.is_empty() {
            if let Some((verb, arg)) = self.commands.parse(&text) {
                let answering = Answering {
                    state: self,
                    cx,
                    session_id: &session_id,
                    running: &running,
                };
                return run_command(&answering, verb, arg).await;
            }
            if let Some((verb, _)) = command_parts(&text) {
                let commands = self
                    .refresh_commands(&self.conversation_for(&session_id))
                    .await;
                self.advertise_commands(cx, &session_id, commands)?;
                if let Some((verb, arg)) = self.commands.parse(&text) {
                    let answering = Answering {
                        state: self,
                        cx,
                        session_id: &session_id,
                        running: &running,
                    };
                    return run_command(&answering, verb, arg).await;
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
