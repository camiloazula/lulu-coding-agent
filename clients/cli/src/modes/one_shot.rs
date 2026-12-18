//! The one-shot run: a single prompt, its answer on stdout and its notices on stderr.

use crate::shutdown::{
    await_application_shutdown, hard_exit, log_cleanup_error, run_headless_until_termination,
};
use crate::startup::worktree;
use crate::startup::Started;
use crate::{app, glyph, runtime, sanitize};
use agent::present::TurnProblem;
use agent::AgentOp;
use anyhow::{anyhow, Result};
use std::io::Write;
use std::ops::ControlFlow;

/// Run the one-shot prompt `text` in the started agent, in `permission_mode`
/// when given, then shut the agent down and leave `made_worktree` if the run
/// left it empty: the exit code, or the error that ended the run.
pub(crate) async fn run(
    started: Started,
    text: String,
    permission_mode: Option<capability_permission::Mode>,
    made_worktree: Option<agent::worktree::Worktree>,
    mut termination: runtime::terminal::TerminationSignals,
) -> Result<std::process::ExitCode> {
    let Started {
        op_tx,
        mut event_rx,
        agent_task,
        key_notices,
        workspace_dirs,
        session_memory,
        loaded_session,
        ..
    } = started;
    // One-time key notices go to stderr, never into the answer on stdout.
    for notice in &key_notices {
        eprintln!("{notice}");
    }
    let outcome = run_headless_until_termination(
        async {
            let session_id = one_shot_session(loaded_session, &op_tx, &workspace_dirs).await;
            // The process ends with this prompt: a background job the
            // model leaves running is stopped with the turn.
            op_tx
                .send(AgentOp::OneShot {
                    session_id: session_id.clone(),
                })
                .await
                .map_err(|_| anyhow!("the agent stopped before the prompt was sent"))?;
            if let Some(mode) = permission_mode {
                set_one_shot_permission_mode(&op_tx, &session_id, mode).await?;
            }
            run_one_shot(&op_tx, &mut event_rx, session_id, text).await
        },
        termination.recv(),
    )
    .await;
    let initial_signal = outcome.as_ref().err().copied();
    let (cleanup_outcome, cleanup_signal) =
        await_application_shutdown(agent_task, None, &mut termination, initial_signal).await;
    worktree::leave_if_empty(made_worktree.as_ref(), session_memory.as_ref()).await;
    match outcome {
        Ok(outcome) => {
            if let Err(error) = outcome {
                log_cleanup_error(cleanup_outcome);
                return Err(error);
            }
            if let Some(signal) = cleanup_signal {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code());
            }
            cleanup_outcome?;
            Ok(std::process::ExitCode::SUCCESS)
        }
        Err(signal) => {
            log_cleanup_error(cleanup_outcome);
            hard_exit(signal.exit_code())
        }
    }
}

/// The session a one-shot prompt runs in: the resumed one, else an id the
/// agent reserves (`AgentOp::ReserveSessionId`, as the TUI and ACP do) so
/// the exchange is saved like any other. When none can be reserved, the
/// prompt still runs, unsaved.
async fn one_shot_session(
    resumed: Option<String>,
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    workspace_dirs: &[std::path::PathBuf],
) -> String {
    if let Some(id) = resumed {
        return id;
    }
    let cwd = workspace_dirs
        .first()
        .cloned()
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    app::reserve_session_id(op_tx, &cwd)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "no session id reserved; the one-shot prompt will not be saved");
            String::new()
        })
}

/// Put the one-shot session in `mode` for this run only, and wait until the
/// agent has accepted it, so the turn's first tool call is already gated by
/// it. Like any live setting, it is never written to the config.
async fn set_one_shot_permission_mode(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    session_id: &str,
    mode: capability_permission::Mode,
) -> Result<()> {
    let stopped = || anyhow!("the agent stopped before the permission mode was set");
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetSessionSetting {
            session_id: session_id.to_string(),
            name: capability_permission::MODE_SETTING.to_string(),
            value: mode.as_str().to_string(),
            reply,
        })
        .await
        .map_err(|_| stopped())?;
    match answer.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(reason)) => Err(anyhow!(
            "permission mode `{}` was not applied: {reason}",
            mode.as_str()
        )),
        Err(_) => Err(stopped()),
    }
}

async fn run_one_shot(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    event_rx: &mut tokio::sync::mpsc::Receiver<agent::AgentEvent>,
    session_id: String,
    text: String,
) -> Result<()> {
    run_one_shot_to(
        op_tx,
        event_rx,
        session_id,
        text,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// [`run_one_shot`] writing the answer to `out` and notices to `err`.
///
/// Answer text is held until its segment ends, as ACP holds it: a capability's
/// `before_finish` may still reject the answer being streamed, and stdout is
/// what a script takes as the answer, so a draft must never reach it. A
/// segment followed by a tool call, an approval request, `Done` or an error
/// is printed; a rejected draft is dropped with a notice on `err`. An
/// incomplete turn's narration is dropped too, and the run fails with the
/// incomplete notice as its error.
async fn run_one_shot_to(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    event_rx: &mut tokio::sync::mpsc::Receiver<agent::AgentEvent>,
    session_id: String,
    text: String,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    // `/status` prints the report the TUI's `/status` and the editor's show,
    // and runs no turn.
    if text.trim() == "/status" {
        let (reply, report) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::StatusSnapshot { session_id, reply })
            .await
            .map_err(|_| anyhow!("{} before the status", TurnProblem::AgentGone.title()))?;
        let report = report
            .await
            .map_err(|_| anyhow!("{} before the status", TurnProblem::AgentGone.title()))?;
        writeln!(out, "{}", report.to_markdown())?;
        return Ok(());
    }
    // `/retry` runs the session's last question again, like the TUI's and
    // the editor's.
    let op = if text.trim() == "/retry" {
        AgentOp::Retry { session_id }
    } else {
        AgentOp::Chat {
            session_id,
            text,
            images: Vec::new(),
        }
    };
    op_tx.send(op).await.map_err(|_| {
        anyhow!(
            "{} before accepting the one-shot prompt",
            TurnProblem::AgentGone.title()
        )
    })?;

    let mut relay = OneShotRelay::new(out, err);
    let outcome = loop {
        let event = event_rx.recv().await;
        relay.record(event.as_ref());
        relay.print_notices();
        if let ControlFlow::Break(outcome) = relay.answer(event, op_tx).await {
            break outcome;
        }
    };

    // Best effort only: process teardown uses AgentTask's out-of-band lane in
    // `await_application_shutdown`, so this compatibility hint must not block
    // completion behind a full ordinary op queue.
    let _ = op_tx.try_send(AgentOp::Shutdown);
    outcome
}

/// What a one-shot run holds between a turn's events: the turn, as the
/// transcript (`agent::turn`) holds it, where the answer text waits until its
/// segment ends; what has reached `out`; and the incomplete notice the run
/// fails with once the turn is idle.
struct OneShotRelay<'a, O: Write, E: Write> {
    out: &'a mut O,
    err: &'a mut E,
    turn: agent::turn::Transcript,
    wrote_text: bool,
    output_done: bool,
    incomplete: Option<String>,
}

impl<'a, O: Write, E: Write> OneShotRelay<'a, O, E> {
    fn new(out: &'a mut O, err: &'a mut E) -> Self {
        let mut turn = agent::turn::Transcript::new();
        turn.begin(None);
        Self {
            out,
            err,
            turn,
            wrote_text: false,
            output_done: false,
            incomplete: None,
        }
    }

    /// What the turn is: every event of it goes to the transcript.
    fn record(&mut self, event: Option<&agent::AgentEvent>) {
        match event {
            Some(
                event @ (agent::AgentEvent::TextDelta { .. }
                | agent::AgentEvent::ThinkingDelta { .. }
                | agent::AgentEvent::ToolCalling { .. }
                | agent::AgentEvent::ToolStart { .. }
                | agent::AgentEvent::ToolEnd { .. }
                | agent::AgentEvent::DraftRejected { .. }
                | agent::AgentEvent::TurnIncomplete { .. }
                | agent::AgentEvent::Done { .. }
                | agent::AgentEvent::Error { .. }
                | agent::AgentEvent::Compacting
                | agent::AgentEvent::Compacted { in_turn: true, .. }
                | agent::AgentEvent::PromptCut { .. }
                | agent::AgentEvent::ThinkingCut { .. }
                | agent::AgentEvent::ThinkingRepeat { .. }
                | agent::AgentEvent::RepeatCut { .. }),
            ) => {
                self.turn.apply(event);
            }
            // A TurnIdle with no Done before it (the agent sends none today)
            // is not the end: keep waiting for the answer.
            Some(event @ agent::AgentEvent::TurnIdle) if self.output_done => {
                self.turn.apply(event);
            }
            None
            | Some(
                agent::AgentEvent::ToolArgsRewritten { .. }
                | agent::AgentEvent::StreamQuiet { .. }
                | agent::AgentEvent::HookRunning { .. }
                | agent::AgentEvent::ToolProgress { .. }
                | agent::AgentEvent::RequestStart { .. }
                | agent::AgentEvent::RequestEnd { .. }
                | agent::AgentEvent::UsageUpdate { .. }
                | agent::AgentEvent::TurnIdle
                | agent::AgentEvent::Compacted { in_turn: false, .. }
                | agent::AgentEvent::Nudged { .. }
                | agent::AgentEvent::Shed { .. }
                | agent::AgentEvent::ModelChanged { .. }
                | agent::AgentEvent::ToolsChanged { .. }
                | agent::AgentEvent::ContextUsage { .. }
                | agent::AgentEvent::SlashCommandsUpdated { .. }
                | agent::AgentEvent::SessionSaved { .. }
                | agent::AgentEvent::SessionSettingChanged { .. }
                | agent::AgentEvent::SessionSettingKept { .. }
                | agent::AgentEvent::SessionReset { .. }
                | agent::AgentEvent::SessionCleared
                | agent::AgentEvent::WorkingSetChanged { .. }
                | agent::AgentEvent::ApprovalRequest { .. },
            ) => {}
        }
    }

    /// The shared notices (a compaction, a cut) go to `err`, never stdout:
    /// the answer may lack part of what the model was given.
    fn print_notices(&mut self) {
        for notice in self.turn.take_notices() {
            let _ = writeln!(self.err, "{}", agent::present::notice(&notice));
        }
    }

    /// What `event` prints, and the run's outcome once it ends the run.
    async fn answer(
        &mut self,
        event: Option<agent::AgentEvent>,
        op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    ) -> ControlFlow<Result<()>> {
        match event {
            Some(agent::AgentEvent::DraftRejected {
                capability, reason, ..
            }) => self.on_draft_rejected(&capability, &reason),
            // The model stopped before finishing: its narration is not the
            // answer, so it never reaches stdout, and the run fails with the
            // shared notice once the turn is idle.
            Some(agent::AgentEvent::TurnIncomplete { .. }) => self.on_incomplete(),
            Some(agent::AgentEvent::ToolStart { .. }) => self.on_tool_start(),
            Some(agent::AgentEvent::Done { .. }) => self.on_done(),
            Some(agent::AgentEvent::TurnIdle) if self.output_done => {
                return ControlFlow::Break(self.on_idle());
            }
            // One-shot is non-interactive: there is no user at a prompt to
            // answer an approval, so answer it at once with `Unattended`:
            // a deny that tells the model nobody could be asked (and why the
            // call needed asking), not that a user said no. Ignoring the
            // request left the gate awaiting a reply forever — the turn hung
            // instead of finishing with a clean refusal the model can
            // explain.
            Some(agent::AgentEvent::ApprovalRequest { approval_id, .. }) => {
                self.on_approval(op_tx, approval_id).await;
            }
            // The problem's title every frontend shows (§9.10), then its
            // cause.
            Some(agent::AgentEvent::Error { message, source }) => {
                return ControlFlow::Break(self.on_error(&message, source));
            }
            // The agent went away: the answer it held back would never have
            // been judged, so none of it is printed (`Transcript::abandon`),
            // and the error says so.
            None => return ControlFlow::Break(self.on_agent_gone()),
            // Everything else is the transcript's (reasoning, a call being
            // written, tool results, notices), a gauge for a status line
            // one-shot does not have, a live setting (the mode or the effort)
            // changed mid-turn, or the agent's own housekeeping: none of it
            // is answer text, so it stays off stdout.
            Some(
                agent::AgentEvent::TextDelta { .. }
                | agent::AgentEvent::ThinkingDelta { .. }
                | agent::AgentEvent::ToolArgsRewritten { .. }
                | agent::AgentEvent::ToolCalling { .. }
                | agent::AgentEvent::StreamQuiet { .. }
                | agent::AgentEvent::HookRunning { .. }
                | agent::AgentEvent::ToolProgress { .. }
                | agent::AgentEvent::ToolEnd { .. }
                | agent::AgentEvent::RequestStart { .. }
                | agent::AgentEvent::RequestEnd { .. }
                | agent::AgentEvent::UsageUpdate { .. }
                | agent::AgentEvent::TurnIdle
                | agent::AgentEvent::Compacting
                | agent::AgentEvent::Compacted { .. }
                | agent::AgentEvent::Nudged { .. }
                | agent::AgentEvent::Shed { .. }
                | agent::AgentEvent::ModelChanged { .. }
                | agent::AgentEvent::ToolsChanged { .. }
                | agent::AgentEvent::PromptCut { .. }
                | agent::AgentEvent::ThinkingCut { .. }
                | agent::AgentEvent::ThinkingRepeat { .. }
                | agent::AgentEvent::RepeatCut { .. }
                | agent::AgentEvent::ContextUsage { .. }
                | agent::AgentEvent::SlashCommandsUpdated { .. }
                | agent::AgentEvent::SessionSaved { .. }
                | agent::AgentEvent::SessionSettingChanged { .. }
                | agent::AgentEvent::SessionSettingKept { .. }
                | agent::AgentEvent::SessionReset { .. }
                | agent::AgentEvent::SessionCleared
                | agent::AgentEvent::WorkingSetChanged { .. },
            ) => {}
        }
        ControlFlow::Continue(())
    }

    /// The draft was taken off the held text by the transcript: all of it, or
    /// only the last stream's (what came before is an earlier part of a reply
    /// the run keeps, continued after the length limit). It never reaches
    /// stdout.
    fn on_draft_rejected(&mut self, capability: &str, reason: &str) {
        let _ = writeln!(
            self.err,
            "{}",
            sanitize::sanitize_text(&format!(
                "{}{capability} rejected this draft: {}",
                glyph::Glyph::Retried.marker(),
                agent::first_line(reason)
            ))
        );
    }

    fn on_incomplete(&mut self) {
        let mut blocks = self.turn.release();
        self.turn.take_narration(&mut blocks);
        self.wrote_text |= print_segment(self.out, &mut answer_of(&blocks), self.wrote_text);
        // The problem every frontend shows (§9.10): its title and its
        // cause, on one line as one-shot's other errors.
        self.incomplete = blocks.iter().find_map(|block| match block {
            agent::turn::Block::Incomplete { ending } => Some(format!(
                "{}: {}",
                TurnProblem::incomplete(ending).title(),
                ending.detail()
            )),
            _ => None,
        });
    }

    fn on_tool_start(&mut self) {
        self.wrote_text |= print_segment(
            self.out,
            &mut answer_of(&self.turn.take_final()),
            self.wrote_text,
        );
    }

    fn on_done(&mut self) {
        self.wrote_text |= print_segment(
            self.out,
            &mut answer_of(&self.turn.release()),
            self.wrote_text,
        );
        if !self.output_done {
            if self.wrote_text || self.incomplete.is_none() {
                let _ = writeln!(self.out);
            }
            self.output_done = true;
        }
    }

    fn on_idle(&mut self) -> Result<()> {
        match self.incomplete.take() {
            Some(notice) => Err(anyhow!(sanitize::sanitize_text(&notice).into_owned())),
            None => Ok(()),
        }
    }

    async fn on_approval(&mut self, op_tx: &tokio::sync::mpsc::Sender<AgentOp>, approval_id: u64) {
        self.wrote_text |= print_segment(
            self.out,
            &mut answer_of(&self.turn.release()),
            self.wrote_text,
        );
        let _ = op_tx
            .send(AgentOp::ApprovalResponse {
                approval_id,
                answer: agent::ApprovalAnswer::Unattended,
            })
            .await;
    }

    fn on_error(&mut self, message: &str, source: agent::AgentErrorSource) -> Result<()> {
        self.wrote_text |= print_segment(
            self.out,
            &mut answer_of(&self.turn.release()),
            self.wrote_text,
        );
        if self.wrote_text && !self.output_done {
            let _ = writeln!(self.out);
        }
        // One-shot has no user to cancel, so a cancel reads as a
        // failed run, as it always has.
        let problem = TurnProblem::of_error(source).unwrap_or(TurnProblem::Failed);
        Err(anyhow!("{}: {message}", problem.title()))
    }

    fn on_agent_gone(&mut self) -> Result<()> {
        let held = self.turn.holds_text();
        let _ = self.turn.abandon();
        if self.wrote_text && !self.output_done {
            let _ = writeln!(self.out);
        }
        // The answer held back is dropped unjudged; the error says so, so a
        // short stdout does not read as the whole answer.
        let dropped = if held {
            "; the unfinished answer was not printed"
        } else {
            ""
        };
        Err(anyhow!(
            "{} before completing the one-shot prompt{dropped}",
            TurnProblem::AgentGone.title()
        ))
    }
}

/// The answer text of `blocks`: what the model said that is not a thought, a
/// rejected draft or a notice.
fn answer_of(blocks: &[agent::turn::Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            agent::turn::Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Print a held answer segment to `out`; `true` when something was printed.
///
/// Until the run has printed something (`started` is false), the blank lines
/// a segment opens with are not printed, and a segment that is only white
/// space prints nothing: a model's newline before a tool call is not the
/// answer, and stdout must start with the answer's first line. That
/// line keeps its indentation, which may be Markdown's.
fn print_segment(out: &mut impl Write, pending: &mut String, started: bool) -> bool {
    if !started {
        let lead = pending.len() - pending.trim_start().len();
        let blank = if lead == pending.len() {
            lead
        } else {
            pending[..lead].rfind('\n').map_or(0, |at| at + 1)
        };
        pending.drain(..blank);
    }
    if pending.is_empty() {
        return false;
    }
    // Model text goes straight to stdout here, with no ratatui buffer in
    // between, so the sanitiser is the only thing standing between a hostile
    // segment and the user's terminal. It runs whether or not stdout is a
    // TTY: a pipe can end in one too.
    let _ = write!(out, "{}", sanitize::sanitize_text(&std::mem::take(pending)));
    let _ = out.flush();
    true
}

#[cfg(test)]
mod tests;
