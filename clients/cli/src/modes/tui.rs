//! The TUI mode: the slash commands and the welcome's languages, the terminal UI, its end.

use crate::shutdown::{
    await_application_shutdown, hard_exit, log_cleanup_error, run_headless_until_termination,
};
use crate::startup::worktree;
use crate::startup::Started;
use crate::{app, runtime};
use agent::AgentOp;
use anyhow::{anyhow, Result};

/// Run the terminal UI on the started agent, resuming `session` when given,
/// then shut the agent down and leave `made_worktree` if the session left it
/// empty: the exit code, or the error that ended the UI.
pub(crate) async fn run(
    started: Started,
    session: Option<String>,
    made_worktree: Option<agent::worktree::Worktree>,
    mut termination: runtime::terminal::TerminationSignals,
) -> Result<std::process::ExitCode> {
    let Started {
        op_tx,
        event_rx,
        agent_task,
        model,
        cfg,
        global_cfg,
        key_notices,
        workspace_dirs,
        credentials,
        session_memory,
        registry,
        mcp_capability,
        restored,
        code_intelligence,
        ..
    } = started;
    // TUI mode from here: the welcome's languages walk runs while the
    // command catalog loads.
    let languages =
        code_intelligence.and_then(|code| spawn_languages_walk(move || code.languages()));

    // Seed the TUI from the agent's authoritative command catalog. Subsequent
    // config/capability rebuilds publish `SlashCommandsUpdated`, so this list
    // remains live rather than being a startup-only capability snapshot.
    let (slash_tx, slash_rx) = tokio::sync::oneshot::channel();
    let slash_commands = run_headless_until_termination(
        async {
            op_tx
                .send(AgentOp::SlashCommands {
                    // No session yet: the configured profile's skills.
                    session_id: String::new(),
                    reply: slash_tx,
                })
                .await
                .map_err(|_| anyhow!("agent stopped before listing slash commands"))?;
            slash_rx
                .await
                .map_err(|_| anyhow!("agent stopped before returning slash commands"))
        },
        termination.recv(),
    )
    .await;
    let slash_commands = match slash_commands {
        Ok(Ok(commands)) => commands,
        Ok(Err(error)) => {
            let (cleanup_outcome, _) =
                await_application_shutdown(agent_task, None, &mut termination, None).await;
            // Preserve the operation error that caused this shutdown. Cleanup
            // is still attempted and any secondary failure is observable.
            log_cleanup_error(cleanup_outcome);
            return Err(error);
        }
        Err(signal) => {
            let (cleanup_outcome, _) = await_application_shutdown(
                agent_task,
                Some(&mcp_capability),
                &mut termination,
                Some(signal),
            )
            .await;
            log_cleanup_error(cleanup_outcome);
            hard_exit(signal.exit_code());
        }
    };

    // TUI mode
    let languages = welcome_languages(languages).await;
    let outcome = Box::pin(runtime::run(
        op_tx,
        event_rx,
        runtime::RunConfig {
            runtime: cfg,
            global: global_cfg,
            credentials,
            // `/project` is lulu's own: a skill or plugin command of that
            // name is hidden, and said so once.
            notices: key_notices
                .into_iter()
                .chain(agent::project::hidden_command_notice(&slash_commands))
                .chain(restored)
                .collect(),
            workspace_dirs,
            capabilities: app::CapabilityHandles::new(
                mcp_capability.clone(),
                session_memory.clone(),
                registry,
            ),
            languages,
            model,
            initial_session: session,
            slash_commands,
        },
        termination.recv(),
    ))
    .await;
    let initial_signal = match outcome.as_ref() {
        Ok(runtime::RunOutcome::Signalled(signal)) => Some(*signal),
        Ok(runtime::RunOutcome::Completed) | Err(_) => None,
    };
    let (cleanup_outcome, cleanup_signal) = await_application_shutdown(
        agent_task,
        Some(&mcp_capability),
        &mut termination,
        initial_signal,
    )
    .await;
    worktree::leave_if_empty(made_worktree.as_ref(), session_memory.as_ref()).await;
    match outcome {
        Err(error) => {
            log_cleanup_error(cleanup_outcome);
            Err(error)
        }
        Ok(outcome @ runtime::RunOutcome::Signalled(_)) => {
            log_cleanup_error(cleanup_outcome);
            hard_exit(outcome.exit_code())
        }
        Ok(runtime::RunOutcome::Completed) => {
            if let Some(signal) = cleanup_signal {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code());
            }
            cleanup_outcome?;
            Ok(std::process::ExitCode::SUCCESS)
        }
    }
}

/// The longest start-up waits for the welcome block's languages; a slower
/// walk (a very large workspace) leaves them out.
const WELCOME_LANGUAGES_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Runs the welcome's languages `walk` on a detached OS thread and hands back
/// its result's receiver, or none when the thread cannot start. Like
/// `spawn_startup_build` in [`crate::startup`], it stays off
/// Tokio's blocking pool: the runtime waits for running `spawn_blocking`
/// closures when it drops, so a walk of a very large tree would hold the
/// process open after quit.
fn spawn_languages_walk(
    walk: impl FnOnce() -> Vec<String> + Send + 'static,
) -> Option<tokio::sync::oneshot::Receiver<Vec<String>>> {
    let (found_tx, found_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-welcome-languages".to_string())
        .spawn(move || {
            let _ = found_tx.send(walk());
        })
        .ok()?;
    Some(found_rx)
}

/// The languages `walk` found, or none when it is missing, failed, or takes
/// longer than [`WELCOME_LANGUAGES_WAIT`].
async fn welcome_languages(
    walk: Option<tokio::sync::oneshot::Receiver<Vec<String>>>,
) -> Vec<String> {
    let Some(walk) = walk else {
        return Vec::new();
    };
    tokio::time::timeout(WELCOME_LANGUAGES_WAIT, walk)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
