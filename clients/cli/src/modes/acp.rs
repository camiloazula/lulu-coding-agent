//! The ACP mode: the agent served to an editor over stdio, until it or a signal ends it.

use crate::runtime;
use crate::shutdown::{
    await_application_shutdown, hard_exit, log_cleanup_error, run_headless_until_termination,
};
use crate::startup::Started;
use anyhow::Result;

/// Serve the started agent over ACP on stdin and stdout, then shut it down:
/// the exit code, or the error that ended the server.
pub(crate) async fn run(
    started: Started,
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
        ..
    } = started;
    let outcome = run_headless_until_termination(
        acp::serve(
            op_tx.clone(),
            event_rx,
            model.clone(),
            acp::ServeConfig {
                config: cfg.clone(),
                global_config: std::sync::Arc::new(global_cfg.clone()),
                startup_notices: key_notices.clone(),
                workspace_dirs: workspace_dirs.to_vec(),
                // The store the TUI and the app write keys to: in memory mode
                // it refuses and says why, never a key kept in this process.
                credentials: Some(std::sync::Arc::clone(&credentials)),
            },
            session_memory.clone(),
            std::sync::Arc::clone(&registry),
        ),
        termination.recv(),
    )
    .await;
    let initial_signal = outcome.as_ref().err().copied();
    let (cleanup_outcome, cleanup_signal) =
        await_application_shutdown(agent_task, None, &mut termination, initial_signal).await;
    match outcome {
        Ok(outcome) => {
            if let Err(error) = outcome {
                log_cleanup_error(cleanup_outcome);
                return Err(anyhow::anyhow!("acp: {error}"));
            }
            if let Some(signal) = cleanup_signal {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code());
            }
            cleanup_outcome?;
            Ok(std::process::ExitCode::SUCCESS)
        }
        Err(signal) => {
            // Cleanup failures must not rewrite a conventional signal code
            // to exit 1. A second signal has already forced the bounded
            // cleanup future to stop.
            log_cleanup_error(cleanup_outcome);
            hard_exit(signal.exit_code())
        }
    }
}
