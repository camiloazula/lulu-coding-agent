//! Serving an op: the table for an idle agent and the table for one with work in flight.

use super::recorder::{EventOut, EventSink};

use std::collections::{HashSet, VecDeque};
use std::ops::ControlFlow;

use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::{ChangedFile, FileSides, WorkingSetError};
use capabilities_core::{HistoryMaintenanceTrigger, SlashOutcome};
use tokio::sync::{mpsc, oneshot};

use crate::{CompactError, ContextBreakdown, SlashCommandSpec, SlashError, StatusReport};

use super::slash::{push_command, BUILTINS};
use super::{events::AgentEvent, ops::AgentOp};

use super::{
    interruption::{CompactionEnd, Interrupted, Shutdown},
    Agent,
};

/// The ops held until the agent is idle.
pub(super) struct Deferred {
    /// Ops that arrived mid-turn (or mid-compaction) and can't run while
    /// the agent is busy, but must NOT be dropped — e.g. a `/clear`
    /// (`NewSession`) typed during a streaming turn. The outer loop
    /// drains this before reading the channel, so a deferred op is
    /// applied through its normal handler at the next safe boundary.
    pub(super) ops: VecDeque<AgentOp>,
}

impl Deferred {
    /// The op held longest, taken off the queue.
    pub(super) fn next(&mut self) -> Option<AgentOp> {
        self.ops.pop_front()
    }

    /// Hold `op` for the next idle boundary, behind the ops held before it.
    pub(super) fn hold(&mut self, op: AgentOp) {
        self.ops.push_back(op);
    }

    /// A session reset is a destructive boundary, not ordinary
    /// FIFO work. Cancel the active turn/maintenance, discard
    /// conversation-scoped work already deferred behind it (a held
    /// `Compact` or `Slash` is answered that it did not run), and
    /// make reset the very next idle op. Process settings rebuilds
    /// remain authoritative across a reset.
    pub(super) fn reset_first(&mut self) {
        let (dropped, kept): (VecDeque<AgentOp>, VecDeque<AgentOp>) = std::mem::take(&mut self.ops)
            .into_iter()
            .partition(ends_at_a_reset);
        self.ops = kept;
        dropped.into_iter().for_each(answer_dropped);
        self.ops.push_front(AgentOp::NewSession);
    }
}

/// Whether a held op is work of the conversation a reset ends.
fn ends_at_a_reset(op: &AgentOp) -> bool {
    matches!(
        op,
        AgentOp::Chat { .. }
            | AgentOp::Retry { .. }
            | AgentOp::LoadSession { .. }
            | AgentOp::Compact { .. }
            | AgentOp::Slash { .. }
            | AgentOp::NewSession
    )
}

/// Tell the caller of a held op a reset dropped that it did not run, in the
/// words a running one stopped by the same reset says. A turn has no reply,
/// and a load's caller has left the session it asked for.
fn answer_dropped(op: AgentOp) {
    match op {
        AgentOp::Compact { reply, .. } => {
            let _ = reply.send(Err(CompactError::Cancelled));
        }
        AgentOp::Slash { verb, reply, .. } => {
            let command = verb.trim().trim_start_matches('/').to_string();
            let _ = reply.send(Err(SlashError::Dropped { command }));
        }
        _ => {}
    }
}

impl Agent {
    /// Route an `ApprovalResponse` to whichever in-flight approval is
    /// waiting on this id. If the slot is gone, the response is stale and is
    /// ignored. Answered at once while work is in flight: the work may be
    /// blocked awaiting exactly this answer.
    pub(super) fn route_approval(&self, approval_id: u64, answer: super::ApprovalAnswer) {
        self.approvals.route(approval_id, answer);
    }

    /// Apply an `AgentOp::SetSessionSetting`, idle or mid-turn alike: write
    /// the value into the session's state, confirm it with
    /// `SessionSettingChanged`, and reply with the canonical value or the
    /// reason it was rejected.
    ///
    /// Never deferred: switching a runaway turn out of `bypass` must reach its
    /// very next tool call, and the turn shares the session state this writes.
    pub(super) async fn set_session_setting(
        &self,
        session_id: &str,
        name: &str,
        value: &str,
        reply: oneshot::Sender<Result<String, crate::SessionSettingError>>,
        event_tx: &impl EventOut,
    ) {
        // What it ran at before, for a reader of the change.
        let was = self.bundle.session_setting(session_id, name);
        let result = self
            .bundle
            .set_session_setting(session_id, name, value)
            .map(str::to_string);
        if let Ok(value) = &result {
            let _ = event_tx
                .send(AgentEvent::SessionSettingChanged {
                    session_id: session_id.to_string(),
                    name: name.to_string(),
                    value: value.clone(),
                    was: was.map(str::to_string),
                })
                .await;
        }
        let _ = reply.send(result);
    }

    /// Drop every unanswered approval at a turn boundary. The waiting provider
    /// sees the closed oneshot as a denial, and any late `ApprovalResponse` for
    /// the old id has no route.
    pub(super) fn drain_pending_approvals(&self) {
        self.approvals.drain();
    }

    /// Emit a fresh `ContextUsage` event. Sized against the same
    /// next-turn request shape as the `/context` report so the gauge and
    /// the report always agree.
    pub(super) async fn emit_context_usage(&self, session_id: &str, event_tx: &impl EventOut) {
        let breakdown = self.bundle.context_breakdown(session_id).await;
        Self::send_context_usage(&breakdown, event_tx).await;
    }

    pub(super) async fn send_context_usage(breakdown: &ContextBreakdown, event_tx: &impl EventOut) {
        let _ = event_tx
            .send(AgentEvent::ContextUsage {
                used_tokens: breakdown.used_tokens,
                window_tokens: breakdown.window_tokens,
                split: breakdown.split(),
            })
            .await;
    }

    /// Publish the agent-authoritative slash catalog after a bundle rebuild.
    /// This includes runtime-generated commands (currently one per discovered
    /// skill), so a frontend never has to rediscover capabilities on its own.
    pub(super) async fn emit_slash_commands(&self, session_id: &str, event_tx: &impl EventOut) {
        let _ = event_tx
            .send(AgentEvent::SlashCommandsUpdated {
                commands: self.slash_command_list(session_id),
            })
            .await;
    }

    /// `AgentOp::ContextReport`: the `/context` report. Read-only against
    /// session memory: a turn saves its pair only after it settles, and the
    /// store replaces a transcript atomically, so a compaction in flight is
    /// seen either before or after its rewrite. Answering inline keeps
    /// `/context` responsive instead of dropping the reply.
    async fn context_report(&self, session_id: &str, reply: oneshot::Sender<ContextBreakdown>) {
        let _ = reply.send(self.bundle.context_breakdown(session_id).await);
    }

    /// `AgentOp::StatusSnapshot`: the `/status` report. Read-only against the
    /// immutable live bundle, just like the command catalog. Keep `/status`
    /// responsive mid-turn without making the frontend rediscover
    /// capabilities.
    async fn status_snapshot(&self, session_id: &str, reply: oneshot::Sender<StatusReport>) {
        let _ = reply.send(self.bundle.status_report(session_id).await);
    }

    /// `AgentOp::WorkingSet`: the files the session's tools changed.
    /// Read-only: it reads the files and the record, writes none.
    async fn working_set(&self, session_id: &str, reply: oneshot::Sender<Vec<ChangedFile>>) {
        let _ = reply.send(self.bundle.working_set_changes(session_id).await);
    }

    /// `AgentOp::FileSides`: a changed file's two sides. Read-only: it
    /// reads the file and the record, writes neither.
    async fn file_sides(
        &self,
        session_id: &str,
        path: &str,
        reply: oneshot::Sender<Result<FileSides, WorkingSetError>>,
    ) {
        let _ = reply.send(self.bundle.file_sides(session_id, path).await);
    }

    /// `AgentOp::SlashCommands`: the slash catalog. Read-only: capabilities
    /// are fixed for the in-flight work, so the list is safe to answer inline
    /// (like `ContextReport`).
    fn slash_commands(&self, session_id: &str, reply: oneshot::Sender<Vec<SlashCommandSpec>>) {
        let _ = reply.send(self.slash_command_list(session_id));
    }

    /// Serve one op. `Break` ends the op loop: a `Shutdown`, as the op or
    /// arriving while a turn, a compaction, a revert or a shell run waited.
    pub(super) async fn serve_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &EventSink,
    ) -> ControlFlow<Shutdown> {
        match op {
            // The whole turn (expand → drive → record/persist → maybe
            // auto-compact) lives in `run_chat_turn`, mirroring how every
            // other arm delegates to a named helper. It signals back only
            // whether a `Shutdown` arrived mid-flight, which ends the loop.
            AgentOp::Chat {
                session_id,
                text,
                images,
            } => {
                return self
                    .run_chat_turn(&session_id, text, images, op_rx, event_tx)
                    .await;
            }
            AgentOp::Retry { session_id } => {
                return self.run_retry_turn(&session_id, op_rx, event_tx).await;
            }
            AgentOp::NewSession => self.new_session(event_tx).await,
            AgentOp::ReserveSessionId { cwd, reply } => self.reserve_session_id(&cwd, reply).await,
            AgentOp::LoadSession { session_id, reply } => {
                self.load_session(&session_id, reply, event_tx).await;
            }
            AgentOp::ResetSession { session_id, reply } => {
                self.reset_session_op(&session_id, reply, event_tx).await;
            }
            // No turn is running between turns, so there's nothing to
            // abort — a stray Cancel (e.g. Esc after a turn already
            // finished) is a no-op.
            AgentOp::Cancel | AgentOp::CancelDenied => {}
            AgentOp::SetModel {
                model,
                cfg,
                session_id,
                reply,
            } => {
                self.set_model(model, cfg, &session_id, reply, event_tx)
                    .await;
            }
            AgentOp::ReloadConfig {
                cfg,
                renames,
                session_id,
                reply,
            } => {
                self.reload_config(cfg, &renames, &session_id, reply, event_tx)
                    .await;
            }
            AgentOp::RefreshConfig { cfg, session_id } => {
                self.refresh_config(cfg, &session_id, event_tx).await;
            }
            op @ AgentOp::Compact { .. } => return self.compact_op(op, op_rx, event_tx).await,
            AgentOp::ContextReport { session_id, reply } => {
                self.context_report(&session_id, reply).await;
            }
            AgentOp::StatusSnapshot { session_id, reply } => {
                self.status_snapshot(&session_id, reply).await;
            }
            AgentOp::WorkingSet { session_id, reply } => {
                self.working_set(&session_id, reply).await;
            }
            AgentOp::FileSides {
                session_id,
                path,
                reply,
            } => self.file_sides(&session_id, &path, reply).await,
            AgentOp::WatchChanges { session_id } => {
                self.watch_changes(&session_id, event_tx).await;
            }
            AgentOp::OneShot { session_id } => self.bundle.mark_one_shot(&session_id),
            op @ AgentOp::RevertChange { .. } => return self.revert_op(op, op_rx, event_tx).await,
            op @ AgentOp::RunShell { .. } => return self.run_shell_op(op, op_rx, event_tx).await,
            AgentOp::SlashCommands { session_id, reply } => self.slash_commands(&session_id, reply),
            op @ AgentOp::Slash { .. } => self.slash_op(op, op_rx, event_tx).await,
            AgentOp::ApprovalResponse {
                approval_id,
                answer,
            } => self.route_approval(approval_id, answer),
            AgentOp::SetSessionSetting {
                session_id,
                name,
                value,
                reply,
            } => {
                self.set_session_setting(&session_id, &name, &value, reply, event_tx)
                    .await;
            }
            AgentOp::ModelMetadataReady {
                generation,
                session_id,
            } => {
                self.model_metadata_ready(generation, &session_id, event_tx)
                    .await;
            }
            AgentOp::Shutdown => return ControlFlow::Break(Shutdown),
        }
        ControlFlow::Continue(())
    }

    /// Serve an op while a turn, a compaction, a revert or a shell run
    /// waits. One shared implementation so the four callers of
    /// [`Self::multiplex_busy`] can't drift apart: reply-bearing mutations
    /// retain their channel and are deferred to the next idle boundary,
    /// `NewSession` becomes a reset barrier, and read-only / cheap ops are
    /// served inline. Interrupting ops are returned to the caller, which owns
    /// the in-flight work, as the interruption they are; every other op is
    /// handled here.
    pub(super) async fn serve_busy_op(
        &mut self,
        op: AgentOp,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Interrupted> {
        match op {
            AgentOp::Cancel => return ControlFlow::Break(Interrupted::Cancelled),
            AgentOp::CancelDenied => {
                // The stop that follows a person's deny: the turn ends, its
                // jobs stay. Said here and taken by the very abort this op
                // returns, so no later stop can read it.
                self.turn.denied_stop = true;
                return ControlFlow::Break(Interrupted::Cancelled);
            }
            AgentOp::Shutdown => return ControlFlow::Break(Interrupted::Shutdown),
            AgentOp::NewSession => {
                self.deferred.reset_first();
                return ControlFlow::Break(Interrupted::Cancelled);
            }
            // Answered at once, as when idle: each method says why that is
            // safe while work is in flight.
            AgentOp::ApprovalResponse {
                approval_id,
                answer,
            } => self.route_approval(approval_id, answer),
            AgentOp::SetSessionSetting {
                session_id,
                name,
                value,
                reply,
            } => {
                self.set_session_setting(&session_id, &name, &value, reply, event_tx)
                    .await;
            }
            AgentOp::ContextReport { session_id, reply } => {
                self.context_report(&session_id, reply).await;
            }
            AgentOp::StatusSnapshot { session_id, reply } => {
                self.status_snapshot(&session_id, reply).await;
            }
            AgentOp::WorkingSet { session_id, reply } => {
                self.working_set(&session_id, reply).await;
            }
            AgentOp::FileSides {
                session_id,
                path,
                reply,
            } => self.file_sides(&session_id, &path, reply).await,
            AgentOp::WatchChanges { session_id } => {
                self.watch_changes(&session_id, event_tx).await;
            }
            // A flag of the session's, set at once.
            AgentOp::OneShot { session_id } => self.bundle.mark_one_shot(&session_id),
            AgentOp::SlashCommands { session_id, reply } => self.slash_commands(&session_id, reply),
            // Kept, in FIFO order, for the next idle boundary, rather than
            // answered with a transient busy error or dropped:
            // - a setting (`SetModel`, `ReloadConfig`) can be chosen
            //   deliberately while a turn still runs; rejecting it would lose
            //   a user choice;
            // - a mutation of conversation or capability state (`LoadSession`,
            //   `ResetSession`, `ReserveSessionId`, `Compact`, `RevertChange`,
            //   `RunShell`, `Slash`) carries its own reply, kept until the
            //   agent is idle, for a command the user already submitted;
            // - a capability toggle (`RefreshConfig`) rebuilds: the in-flight
            //   run keeps its full tool set and the change applies to the
            //   upcoming turn (the fire-and-forget sibling of `ReloadConfig`);
            // - a model reading (`ModelMetadataReady`) is recomputed against
            //   settled history; the generation check in the outer loop
            //   discards a stale one;
            // - a user turn (`Chat`, `Retry`) a concurrent frontend submits
            //   while work is still busy: dropping it would lose the TUI
            //   message and wedge an ACP prompt waiting for events from a
            //   turn that never started.
            op @ (AgentOp::SetModel { .. }
            | AgentOp::ReloadConfig { .. }
            | AgentOp::LoadSession { .. }
            | AgentOp::ResetSession { .. }
            | AgentOp::ReserveSessionId { .. }
            | AgentOp::Compact { .. }
            | AgentOp::RevertChange { .. }
            | AgentOp::RunShell { .. }
            | AgentOp::Slash { .. }
            | AgentOp::RefreshConfig { .. }
            | AgentOp::ModelMetadataReady { .. }
            | AgentOp::Chat { .. }
            | AgentOp::Retry { .. }) => self.deferred.hold(op),
        }
        ControlFlow::Continue(())
    }

    /// Drive an in-flight `future` while keeping the agent's control ops live,
    /// returning when the future completes OR a `Cancel` / `Shutdown` arrives.
    ///
    /// This owns the one biased-`select!` ordering its four callers (a turn,
    /// a compaction, a revert and a shell run) share: ops are polled FIRST
    /// (`biased`, op arm ahead of the completion arm) so an
    /// `ApprovalResponse` the in-flight work is blocked awaiting is always
    /// routed through before the future is re-polled — the work can't finish
    /// until we answer, so prioritising the op side keeps the approval
    /// handshake from wedging under event backpressure. Reply-bearing
    /// mutations retain their sender in the deferred FIFO rather than being
    /// dropped or spuriously rejected. Keeping this in exactly one place is
    /// what stops those callers drifting apart.
    ///
    /// The future is passed by value (e.g. `&mut handle` for a `JoinHandle`, so
    /// the caller retains ownership to `.abort()` it when it is interrupted).
    /// `Err` is the interruption.
    pub(super) async fn multiplex_busy<F: std::future::Future + Unpin>(
        &mut self,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        mut future: F,
        event_tx: &impl EventOut,
    ) -> Result<F::Output, Interrupted> {
        loop {
            tokio::select! {
                biased;
                Some(mid_op) = op_rx.recv() => {
                    let flow = self.serve_busy_op(mid_op, event_tx).await;
                    if let ControlFlow::Break(interrupted) = flow {
                        return Err(interrupted);
                    }
                }
                out = &mut future => return Ok(out),
            }
        }
    }

    /// The slash commands a headless frontend can run in `session_id`: the
    /// agent built-ins plus every loaded capability's contributed commands
    /// (see [`crate::AgentBundle::slash_commands`]).
    pub(super) fn slash_command_list(&self, session_id: &str) -> Vec<SlashCommandSpec> {
        let mut out = Vec::new();
        let mut claimed = HashSet::new();
        for command in BUILTINS {
            push_command(&mut out, &mut claimed, SlashCommandSpec::from(command));
        }

        // The bundle lists capability verbs in routing precedence (static
        // before dynamic, then registration order), so the first claim here
        // is also the capability `run_slash` routes to.
        for command in self.bundle.slash_commands(session_id) {
            push_command(&mut out, &mut claimed, command);
        }
        out.sort_by(|left, right| left.name.cmp(&right.name));
        out
    }

    /// Execute a slash command headlessly in `session_id`, returning display
    /// text (`Ok`) or why it did not run (`Err`). Built-in verbs run against
    /// that session; anything else goes to its one owning capability through
    /// the bundle, with the session's context.
    pub(super) async fn run_slash(
        &mut self,
        session_id: &str,
        verb: &str,
        arg: &str,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> Result<SlashOutcome, SlashError> {
        let verb = verb.trim().trim_start_matches('/').to_lowercase();
        let canonical = BUILTINS
            .iter()
            .find(|command| command.matches(&verb))
            .map_or(verb.as_str(), |command| command.name);
        let message = match canonical {
            "compact" => match self
                .run_history_maintenance(
                    session_id,
                    HistoryMaintenanceTrigger::Manual,
                    op_rx,
                    event_tx,
                )
                .await
            {
                Ok(CompactionEnd::Applied { before, after }) => {
                    crate::present::compacted(before, after)
                }
                Ok(CompactionEnd::Unchanged) => "Already compact — nothing to do.".to_string(),
                Ok(CompactionEnd::Unavailable) => return Err(SlashError::CompactionUnavailable),
                Ok(CompactionEnd::Failed { reason }) => {
                    return Err(SlashError::CompactionFailed { reason })
                }
                Err(Interrupted::Cancelled | Interrupted::Shutdown) => {
                    return Err(SlashError::CompactionInterrupted);
                }
            },
            "context" => self
                .bundle
                .context_breakdown(session_id)
                .await
                .to_markdown(),
            "clear" => {
                // A headless frontend keeps naming the same id after a clear
                // (an editor thread's id is fixed), so clearing must empty
                // what is saved under it: the transcript and the session's
                // workspace state (spills, task journal), or the next turn
                // would reload and recall the pre-clear conversation. Then
                // that session's boundary; other sessions keep their state.
                self.bundle
                    .clear_session(session_id)
                    .await
                    .map_err(SlashError::Clear)?;
                self.bundle
                    .reset_session_of(session_id, SessionSource::New)
                    .await;
                let _ = event_tx
                    .send(AgentEvent::SessionReset {
                        session_id: session_id.to_string(),
                    })
                    .await;
                let _ = event_tx.send(AgentEvent::SessionCleared).await;
                "Conversation history cleared.".to_string()
            }
            "help" => self
                .slash_command_list(session_id)
                .into_iter()
                .map(|command| format!("/{} — {}", command.name, command.description))
                .collect::<Vec<_>>()
                .join("\n"),
            "status" => self.bundle.status_report(session_id).await.to_markdown(),
            _ => {
                let ctx = self.bundle.detached_context(session_id, "");
                return self.bundle.run_slash(&verb, arg, &ctx).await;
            }
        };
        Ok(SlashOutcome::SysMsg(message))
    }

    /// `AgentOp::Slash`: `run_slash`, answering the op's `reply`.
    pub(super) async fn slash_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) {
        // The op loop sends only a `Slash` here.
        let AgentOp::Slash {
            session_id,
            verb,
            arg,
            reply,
        } = op
        else {
            debug_assert!(false, "slash_op takes only a `Slash` op");
            return;
        };
        let result = self
            .run_slash(&session_id, &verb, &arg, op_rx, event_tx)
            .await;
        let _ = reply.send(result);
    }
}
