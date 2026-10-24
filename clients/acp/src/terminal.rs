use std::sync::atomic::Ordering;

use super::{
    AcpState, Client, ConnectionTo, CreateTerminalRequest, KillTerminalRequest,
    ReleaseTerminalRequest, Result, SessionId, SessionUpdate, StopReason, Terminal, TerminalId,
    ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
    WaitForTerminalExitRequest, LOCAL_SHELL_TIMEOUT,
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

        let output = run_local_shell(cmd, self.cwd_for(sid).as_deref()).await;
        self.emit_tool_text(
            cx,
            sid,
            format!("$ {cmd}"),
            ToolKind::Execute,
            output.text,
            if output.success {
                ToolCallStatus::Completed
            } else {
                ToolCallStatus::Failed
            },
        )?;
        Ok(StopReason::EndTurn)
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
        // The folder this thread was opened in, which the editor named. Only a
        // thread the server has no record of falls back to the folder the
        // server runs in, which is where its tools work.
        let cwd = self
            .cwd_for(sid)
            .or_else(|| std::env::current_dir().ok())
            .filter(|cwd| cwd.is_absolute());
        if let Some(cwd) = cwd {
            create = create.cwd(cwd);
        }

        let created = cx.send_request(create).block_task().await?;
        let terminal_id = created.terminal_id;
        let call_id = self.next_tool_call_id("shell");
        let call = ToolCall::new(call_id.clone(), format!("$ {cmd}"))
            .kind(ToolKind::Execute)
            .status(ToolCallStatus::InProgress)
            .content(vec![ToolCallContent::Terminal(Terminal::new(
                terminal_id.clone(),
            ))])
            .raw_input(serde_json::json!({ "command": cmd }));
        self.chunk(cx, sid, SessionUpdate::ToolCall(call))?;

        let status = self
            .wait_for_terminal(cx, sid, &terminal_id)
            .await
            .unwrap_or(ToolCallStatus::Failed);
        self.chunk(
            cx,
            sid,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                call_id,
                ToolCallUpdateFields::new().status(status),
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
        match tokio::time::timeout(LOCAL_SHELL_TIMEOUT, wait).await {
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

pub(super) fn bang_shell_command(text: &str, has_images: bool) -> Option<&str> {
    if has_images {
        None
    } else {
        text.trim().strip_prefix('!')
    }
}

pub(super) struct LocalShellOutput {
    pub(super) text: String,
    pub(super) success: bool,
}

/// Run `cmd` with `sh -c` in `cwd`, the folder the session was opened in; with
/// none known it runs where the server runs.
pub(super) async fn run_local_shell(cmd: &str, cwd: Option<&std::path::Path>) -> LocalShellOutput {
    let mut command = tokio::process::Command::new("sh");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
        .arg("-c")
        .arg(cmd)
        // A timeout drops the run; the child must go with it rather than
        // outlive the server as an orphan.
        .kill_on_drop(true);
    // Capped capture (the same reader the `bash` tool uses), so a verbose
    // command cannot grow the server's memory without bound.
    let run = agent::capabilities_core::process::output_capped(&mut command);
    match tokio::time::timeout(LOCAL_SHELL_TIMEOUT, run).await {
        Ok(Ok(output)) => {
            let out = String::from_utf8_lossy(&output.stdout);
            let err = String::from_utf8_lossy(&output.stderr);
            let mut text = out.into_owned();
            if !text.is_empty() && !text.ends_with('\n') && !err.is_empty() {
                text.push('\n');
            }
            text.push_str(&err);
            if text.is_empty() {
                text = if output.status.success() {
                    "Command completed with no output.".to_string()
                } else if let Some(code) = output.status.code() {
                    format!("Command exited with status {code} and produced no output.")
                } else {
                    "Command was terminated and produced no output.".to_string()
                };
            }
            LocalShellOutput {
                text,
                success: output.status.success(),
            }
        }
        Ok(Err(error)) => LocalShellOutput {
            text: format!("Could not run command: {error}"),
            success: false,
        },
        Err(_) => LocalShellOutput {
            text: format!(
                "Command timed out after {}s.",
                LOCAL_SHELL_TIMEOUT.as_secs()
            ),
            success: false,
        },
    }
}
