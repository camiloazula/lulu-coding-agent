use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use agent::present::{self, StepSource};
use agent::shell::{Ended, SavedRun};
use agent::turn::Block;

use crate::prompts::Running;

use super::{
    step, AcpState, Client, ConnectionTo, CreateTerminalRequest, KillTerminalRequest,
    ReleaseTerminalRequest, Result, SessionId, SessionUpdate, StopReason, Terminal, TerminalId,
    ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
    WaitForTerminalExitRequest,
};

/// How a wait on the editor's terminal ended.
enum Waited {
    /// The command ended, or the wait did, with this status.
    Ended(ToolCallStatus),
    /// `session/cancel` came first and the terminal was killed.
    Stopped,
}

impl AcpState {
    /// A `!cmd` is not the agent's turn, so the session agent's `Cancel` does
    /// not reach it. The fallback is a run in the shell record
    /// (`agent::shell::Runs`), which `session/cancel` stops; the editor's
    /// terminal races its wait against `session/cancel`
    /// ([`crate::prompts::PromptQueue::cancel_watch`]). Either way the first step is taken through
    /// `running` ([`Running::begin_step`]): a cancel that came in before it
    /// ends the prompt `Cancelled` with nothing started, and one that comes
    /// after it finds the run or the watch in place, even while the terminal
    /// is still being created. The prompt answers `Cancelled` when the cancel
    /// won.
    pub(super) async fn run_bang_shell(
        &self,
        running: &Running,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        command: &str,
    ) -> Result<StopReason> {
        if self.client_terminal.load(Ordering::Relaxed) {
            let Some(mut cancelled) = running.begin_step(|_| self.queue.cancel_watch()) else {
                return Ok(StopReason::Cancelled);
            };
            match self
                .run_client_terminal(session_id, cx, command, &mut cancelled)
                .await
            {
                Ok(stop) => return Ok(stop),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "ACP terminal command failed before display; falling back to local shell"
                    );
                }
            }
        }

        self.run_local_shell(running, session_id, cx, command).await
    }

    /// The folder a `!cmd` runs in, in the editor's terminal and without it:
    /// the one the editor opened this thread in, which it named. Only a thread
    /// the server has no record of falls back to the folder the server runs
    /// in, which is where its tools work. A relative path is no folder to
    /// run in, so both paths drop it alike.
    fn shell_folder(&self, session_id: &SessionId) -> Option<PathBuf> {
        self.cwd_for(session_id)
            .or_else(|| std::env::current_dir().ok())
            .filter(|folder| folder.is_absolute())
    }

    /// The fallback: the run is `agent::shell::run`, the one the TUI and the app
    /// show, and the call's title, status and text are what `step::settled`
    /// makes of the step it ends with, so the words are the SDK's. It runs in
    /// the folder the editor opened the thread in; a thread the server has no
    /// record of runs where the server runs, as the editor's terminal does.
    /// A cancel stops the run ([`Running::start_shell`], which `cancel_prompt`
    /// stops through the record), which kills the child, and the call ends as
    /// a stopped step. One that came in before the run started ends the
    /// prompt with no call at all.
    async fn run_local_shell(
        &self,
        running: &Running,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        command: &str,
    ) -> Result<StopReason> {
        let folder = self
            .shell_folder(session_id)
            .unwrap_or_else(|| PathBuf::from("."));
        let Some(run) = running.start_shell(command, folder.clone(), agent::shell::TIMEOUT) else {
            return Ok(StopReason::Cancelled);
        };
        let call_id = self.next_tool_call_id("shell");
        let call = ToolCall::new(call_id.clone(), call_title(command))
            .kind(ToolKind::Execute)
            .status(ToolCallStatus::InProgress)
            .raw_input(serde_json::json!({ "command": command }));
        self.chunk(cx, session_id, SessionUpdate::ToolCall(call))?;

        let (fields, stop) = settle_local_shell(running, command, &folder, run).await;
        self.chunk(
            cx,
            session_id,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(call_id, fields)),
        )?;
        Ok(stop)
    }

    /// The editor's terminal runs `command`. A cancel kills it (`terminal/kill`),
    /// the call ends `failed` with the title of a stopped step (the terminal
    /// keeps what it printed), and the terminal is released as after any end.
    pub(super) async fn run_client_terminal(
        &self,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        command: &str,
        cancelled: &mut (impl Future<Output = ()> + Unpin),
    ) -> Result<StopReason> {
        let mut create = CreateTerminalRequest::new(session_id.clone(), "sh")
            .args(vec!["-c".to_string(), command.to_string()])
            .output_byte_limit(1_048_576_u64);
        if let Some(cwd) = self.shell_folder(session_id) {
            create = create.cwd(cwd);
        }

        let created = cx.send_request(create).block_task().await?;
        let terminal_id = created.terminal_id;
        let call_id = self.next_tool_call_id("shell");
        let call = ToolCall::new(call_id.clone(), call_title(command))
            .kind(ToolKind::Execute)
            .status(ToolCallStatus::InProgress)
            .content(vec![ToolCallContent::Terminal(Terminal::new(
                terminal_id.clone(),
            ))])
            .raw_input(serde_json::json!({ "command": command }));
        self.chunk(cx, session_id, SessionUpdate::ToolCall(call))?;

        let started = Instant::now();
        let (status, title, stop) = match self
            .wait_for_terminal(cx, session_id, &terminal_id, cancelled)
            .await
        {
            Waited::Ended(status) => (
                status,
                ended_title(command, status, started.elapsed()),
                StopReason::EndTurn,
            ),
            Waited::Stopped => (
                ToolCallStatus::Failed,
                stopped_title(command, started.elapsed()),
                StopReason::Cancelled,
            ),
        };
        self.chunk(
            cx,
            session_id,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                call_id,
                ToolCallUpdateFields::new().status(status).title(title),
            )),
        )?;
        let _ = cx
            .send_request(ReleaseTerminalRequest::new(
                session_id.clone(),
                terminal_id.clone(),
            ))
            .block_task()
            .await;
        Ok(stop)
    }

    /// Wait for the terminal's command to end, for at most
    /// [`agent::shell::TIMEOUT`]; a cancel or the timeout kills it.
    async fn wait_for_terminal(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        terminal_id: &TerminalId,
        cancelled: &mut (impl Future<Output = ()> + Unpin),
    ) -> Waited {
        let wait = cx
            .send_request(WaitForTerminalExitRequest::new(
                session_id.clone(),
                terminal_id.clone(),
            ))
            .block_task();
        tokio::select! {
            biased;
            () = cancelled => {
                kill_terminal(cx, session_id, terminal_id).await;
                Waited::Stopped
            }
            waited = tokio::time::timeout(agent::shell::TIMEOUT, wait) => match waited {
                Ok(Ok(response)) => {
                    if response.exit_status.exit_code == Some(0) && response.exit_status.signal.is_none() {
                        Waited::Ended(ToolCallStatus::Completed)
                    } else {
                        Waited::Ended(ToolCallStatus::Failed)
                    }
                }
                Ok(Err(error)) => {
                    tracing::warn!(error = %error, "ACP terminal wait failed");
                    Waited::Ended(ToolCallStatus::Failed)
                }
                Err(_) => {
                    kill_terminal(cx, session_id, terminal_id).await;
                    Waited::Ended(ToolCallStatus::Failed)
                }
            },
        }
    }
}

/// The title of a `!cmd` call as it starts: the SDK's words for the step
/// (`Run <command>`), the same on every path.
fn call_title(command: &str) -> String {
    agent::shell::local_run_label(command).text()
}

/// The title of a `!cmd` call the editor's terminal ran, once it ended: the
/// words of the start and the time, as `step::settled` titles a step (the
/// editor draws the output itself, so the result has no size to add).
fn ended_title(command: &str, status: ToolCallStatus, elapsed: Duration) -> String {
    let failed = status == ToolCallStatus::Failed;
    present::with_meta(
        &call_title(command),
        &present::meta(StepSource::Shell, failed, "", Some(millis(elapsed))),
    )
}

/// The title of a `!cmd` call the editor's terminal ran, once a cancel
/// stopped it: the title of the stopped step the fallback ends with, the
/// SDK's words and the time it ran.
fn stopped_title(command: &str, elapsed: Duration) -> String {
    let block = agent::shell::stopped(command, millis(elapsed));
    settled_fields(block, None).title.unwrap_or_default()
}

fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// Wait for `run`, the `command` that [`Running::start_shell`] began in `folder`,
/// and give the update that ends its call: the status, title and text the TUI
/// shows for the same step. A `session/cancel` stops the run in the shell
/// record, which kills the child, and the call ends as the stopped step
/// (`agent::shell::stopped`), with the prompt's stop reason `Cancelled`.
pub(super) async fn settle_local_shell(
    running: &Running,
    command: &str,
    folder: &Path,
    run: impl Future<Output = Option<Ended>>,
) -> (ToolCallUpdateFields, StopReason) {
    let started = Instant::now();
    let Some(ended) = run.await else {
        // The record went before the run ended (the server is going away),
        // which stops it.
        let block = agent::shell::stopped(command, millis(started.elapsed()));
        return (settled_fields(block, Some(folder)), StopReason::Cancelled);
    };
    let stop = match ended {
        Ended::Finished(..) => StopReason::EndTurn,
        Ended::Stopped(..) => StopReason::Cancelled,
    };
    (
        settled_fields(running.shell_ended(ended), Some(folder)),
        stop,
    )
}

/// The update that ends the call of a `!cmd` step: what `step::settled`
/// makes of it.
fn settled_fields(block: Block, folder: Option<&Path>) -> ToolCallUpdateFields {
    // The run always ends as a step with its result; anything else is a bug
    // that must not leave the call running.
    let Block::ToolCall {
        name,
        label,
        result: Some(result),
        elapsed_ms,
        ..
    } = block
    else {
        return ToolCallUpdateFields::new().status(ToolCallStatus::Failed);
    };
    step::settled(&name, &label, &result, None, elapsed_ms, folder)
        .raw_output(serde_json::from_str(&result).ok())
}

/// The two updates that show a `!cmd` run saved into a message when the
/// session is replayed: the call, and the update that ends it with the words
/// a live run's end has (`settled_fields`). A saved run kept no time, so the
/// title has none.
pub(super) fn replayed_run(
    call_id: String,
    run: &SavedRun,
    cwd: Option<&Path>,
) -> [SessionUpdate; 2] {
    let call = ToolCall::new(call_id.clone(), call_title(&run.command))
        .kind(ToolKind::Execute)
        .status(ToolCallStatus::InProgress)
        .raw_input(serde_json::json!({ "command": run.command }));
    [
        SessionUpdate::ToolCall(call),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            settled_fields(run.block(), cwd),
        )),
    ]
}

/// Ask the editor to kill the terminal's command. The call ends either way,
/// so a failed request has nothing more to do.
async fn kill_terminal(
    cx: &ConnectionTo<Client>,
    session_id: &SessionId,
    terminal_id: &TerminalId,
) {
    let _ = cx
        .send_request(KillTerminalRequest::new(
            session_id.clone(),
            terminal_id.clone(),
        ))
        .block_task()
        .await;
}

pub(super) fn bang_shell_command(text: &str, has_images: bool) -> Option<&str> {
    if has_images {
        None
    } else {
        text.trim().strip_prefix('!')
    }
}
