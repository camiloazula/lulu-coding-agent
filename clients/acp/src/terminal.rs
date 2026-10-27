use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use agent::present::{self, Step};
use agent::turn::Block;

use super::{
    step, AcpState, Client, ConnectionTo, CreateTerminalRequest, KillTerminalRequest,
    ReleaseTerminalRequest, Result, SessionId, SessionUpdate, StopReason, Terminal, TerminalId,
    ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
    WaitForTerminalExitRequest,
};

impl AcpState {
    pub(super) async fn run_bang_shell(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        cmd: &str,
    ) -> Result<StopReason> {
        if self.client_terminal.load(Ordering::Relaxed) {
            match self.run_client_terminal(sid, cx, cmd).await {
                Ok(()) => return Ok(StopReason::EndTurn),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "ACP terminal command failed before display; falling back to local shell"
                    );
                }
            }
        }

        self.run_local_shell(sid, cx, cmd).await?;
        Ok(StopReason::EndTurn)
    }

    /// The folder a `!cmd` runs in, in the editor's terminal and without it:
    /// the one the editor opened this thread in, which it named. Only a thread
    /// the server has no record of falls back to the folder the server runs
    /// in, which is where its tools work. A relative path is no folder to
    /// run in, so both paths drop it alike.
    fn shell_folder(&self, sid: &SessionId) -> Option<PathBuf> {
        self.cwd_for(sid)
            .or_else(|| std::env::current_dir().ok())
            .filter(|folder| folder.is_absolute())
    }

    /// The fallback: the run is `agent::shell::run`, the one the TUI and the app
    /// show, and the call's title, status and text are what `step::settled`
    /// makes of the step it ends with, so the words are the SDK's. It runs in
    /// the folder the editor opened the thread in; a thread the server has no
    /// record of runs where the server runs, as the editor's terminal does.
    async fn run_local_shell(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        cmd: &str,
    ) -> Result<()> {
        let folder = self.shell_folder(sid).unwrap_or_else(|| PathBuf::from("."));
        let call_id = self.next_tool_call_id("shell");
        let call = ToolCall::new(call_id.clone(), call_title(cmd))
            .kind(ToolKind::Execute)
            .status(ToolCallStatus::InProgress)
            .raw_input(serde_json::json!({ "command": cmd }));
        self.chunk(cx, sid, SessionUpdate::ToolCall(call))?;

        let fields = settle_local_shell(cmd, folder, agent::shell::TIMEOUT).await;
        self.chunk(
            cx,
            sid,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(call_id, fields)),
        )
    }

    pub(super) async fn run_client_terminal(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        cmd: &str,
    ) -> Result<()> {
        let mut create = CreateTerminalRequest::new(sid.clone(), "sh")
            .args(vec!["-c".to_string(), cmd.to_string()])
            .output_byte_limit(1_048_576_u64);
        if let Some(cwd) = self.shell_folder(sid) {
            create = create.cwd(cwd);
        }

        let created = cx.send_request(create).block_task().await?;
        let terminal_id = created.terminal_id;
        let call_id = self.next_tool_call_id("shell");
        let call = ToolCall::new(call_id.clone(), call_title(cmd))
            .kind(ToolKind::Execute)
            .status(ToolCallStatus::InProgress)
            .content(vec![ToolCallContent::Terminal(Terminal::new(
                terminal_id.clone(),
            ))])
            .raw_input(serde_json::json!({ "command": cmd }));
        self.chunk(cx, sid, SessionUpdate::ToolCall(call))?;

        let started = Instant::now();
        let status = self
            .wait_for_terminal(cx, sid, &terminal_id)
            .await
            .unwrap_or(ToolCallStatus::Failed);
        let title = ended_title(cmd, status, started.elapsed());
        self.chunk(
            cx,
            sid,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                call_id,
                ToolCallUpdateFields::new().status(status).title(title),
            )),
        )?;
        let _ = cx
            .send_request(ReleaseTerminalRequest::new(
                sid.clone(),
                terminal_id.clone(),
            ))
            .block_task()
            .await;
        Ok(())
    }

    pub(super) async fn wait_for_terminal(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        terminal_id: &TerminalId,
    ) -> Option<ToolCallStatus> {
        let wait = cx
            .send_request(WaitForTerminalExitRequest::new(
                sid.clone(),
                terminal_id.clone(),
            ))
            .block_task();
        match tokio::time::timeout(agent::shell::TIMEOUT, wait).await {
            Ok(Ok(resp)) => {
                if resp.exit_status.exit_code == Some(0) && resp.exit_status.signal.is_none() {
                    Some(ToolCallStatus::Completed)
                } else {
                    Some(ToolCallStatus::Failed)
                }
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "ACP terminal wait failed");
                Some(ToolCallStatus::Failed)
            }
            Err(_) => {
                let _ = cx
                    .send_request(KillTerminalRequest::new(sid.clone(), terminal_id.clone()))
                    .block_task()
                    .await;
                Some(ToolCallStatus::Failed)
            }
        }
    }
}

/// The title of a `!cmd` call as it starts: the SDK's words for the step
/// (`Run <command>`), the same on every path.
fn call_title(cmd: &str) -> String {
    agent::shell::local_run_label(cmd).text()
}

/// The title of a `!cmd` call the editor's terminal ran, once it ended: the
/// words of the start and the time, as `step::settled` titles a step (the
/// editor draws the output itself, so the result has no size to add).
fn ended_title(cmd: &str, status: ToolCallStatus, elapsed: Duration) -> String {
    let failed = status == ToolCallStatus::Failed;
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    present::with_meta(
        &call_title(cmd),
        &present::meta(Step::Shell, failed, "", Some(elapsed_ms)),
    )
}

/// Run `cmd` with `agent::shell::run` in `folder` and give the update that ends
/// its call: the status, title and text the TUI shows for the same step.
pub(super) async fn settle_local_shell(
    cmd: &str,
    folder: PathBuf,
    timeout: Duration,
) -> ToolCallUpdateFields {
    let block = agent::shell::run(cmd.to_string(), folder.clone(), timeout).await;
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
    step::settled(&name, &label, &result, elapsed_ms, Some(&folder))
        .raw_output(serde_json::from_str(&result).ok())
}

pub(super) fn bang_shell_command(text: &str, has_images: bool) -> Option<&str> {
    if has_images {
        None
    } else {
        text.trim().strip_prefix('!')
    }
}
