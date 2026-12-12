//! The shutdown: the signal waits, the bounded cleanups and the hard exit.

use crate::runtime;
use crate::startup::StartupBuildResult;
use agent::AgentTask;
use anyhow::{anyhow, Result};

const APPLICATION_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

pub(crate) async fn await_application_shutdown(
    agent_task: AgentTask,
    frontend_capabilities: Option<&std::sync::Arc<capability_mcp::McpCapability>>,
    termination: &mut runtime::terminal::TerminationSignals,
    initial_signal: Option<runtime::terminal::TerminationSignal>,
) -> (Result<()>, Option<runtime::terminal::TerminationSignal>) {
    // Process teardown has its own unbounded watch lane inside AgentTask, so
    // it cannot queue behind a saturated ordinary operation channel.
    agent_task.request_shutdown();
    let abort_handle = agent_task.abort_handle();
    let cleanup = async move {
        let agent_cleanup = async {
            agent_task
                .await
                .map_err(|error| anyhow!("agent task failed during shutdown: {error}"))
        };
        let frontend_cleanup = async {
            if let Some(mcp) = frontend_capabilities {
                await_frontend_capability_shutdown(mcp).await;
            }
        };
        let (agent_result, ()) = tokio::join!(agent_cleanup, frontend_cleanup);
        agent_result
    };
    tokio::pin!(cleanup);

    tokio::select! {
        biased;
        result = &mut cleanup => (result, None),
        signal = termination.recv() => {
            // A repeated signal is an explicit escalation: stop waiting for
            // graceful hooks. The OS signal streams stay installed throughout
            // startup and cleanup, so this path remains available after the
            // first signal was consumed by a frontend.
            abort_handle.abort();
            hard_exit(signal.exit_code())
        }
        () = tokio::time::sleep(APPLICATION_SHUTDOWN_TIMEOUT) => {
            abort_handle.abort();
            hard_exit(application_shutdown_timeout_exit_code(initial_signal))
        }
    }
}

const fn application_shutdown_timeout_exit_code(
    initial_signal: Option<runtime::terminal::TerminationSignal>,
) -> u8 {
    match initial_signal {
        Some(signal) => signal.exit_code(),
        None => 1,
    }
}

#[expect(
    clippy::exit,
    reason = "a repeated signal or expired hard shutdown deadline must bypass Tokio runtime Drop"
)]
pub(crate) fn hard_exit(code: u8) -> ! {
    std::process::exit(i32::from(code));
}

pub(crate) async fn await_startup_build_cleanup(
    build_result: tokio::sync::oneshot::Receiver<StartupBuildResult>,
    mcp: &std::sync::Arc<capability_mcp::McpCapability>,
    termination: &mut runtime::terminal::TerminationSignals,
    initial_signal: runtime::terminal::TerminationSignal,
) {
    let cleanup = async {
        let candidate = match build_result.await {
            Ok(StartupBuildResult::Finished(Ok(bundle))) => Some(bundle),
            Ok(StartupBuildResult::Finished(Err(error))) => {
                tracing::debug!(%error, "cancelled startup build settled with an expected error");
                None
            }
            Ok(StartupBuildResult::Panicked(error)) => {
                tracing::warn!(%error, "cancelled startup build panicked while settling");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "cancelled startup build channel closed unexpectedly");
                None
            }
        };
        let candidate_cleanup = async {
            if let Some(bundle) = candidate {
                bundle
                    .shutdown(agent::ShutdownBoundary::StartupCleanup)
                    .await;
            }
        };
        tokio::join!(candidate_cleanup, await_frontend_capability_shutdown(mcp),);
    };
    tokio::pin!(cleanup);
    tokio::select! {
        biased;
        () = &mut cleanup => {}
        _ = termination.recv() => hard_exit(initial_signal.exit_code()),
        () = tokio::time::sleep(APPLICATION_SHUTDOWN_TIMEOUT) => {
            hard_exit(initial_signal.exit_code())
        }
    }
}

pub(crate) fn log_cleanup_error(result: Result<()>) {
    if let Err(error) = result {
        tracing::warn!(%error, "application cleanup did not finish cleanly");
    }
}

pub(crate) async fn poll_pending_termination(
    termination: &mut runtime::terminal::TerminationSignals,
) -> Option<runtime::terminal::TerminationSignal> {
    // Poll the installed OS streams at synchronous startup boundaries. A
    // biased select lets an already-buffered signal win; otherwise one yield
    // keeps ordinary startup moving without adding a timer.
    tokio::select! {
        biased;
        signal = termination.recv() => Some(signal),
        () = tokio::task::yield_now() => None,
    }
}

pub(crate) async fn run_headless_until_termination<T>(
    run: impl std::future::Future<Output = T>,
    termination: impl std::future::Future<Output = runtime::terminal::TerminationSignal>,
) -> std::result::Result<T, runtime::terminal::TerminationSignal> {
    tokio::select! {
        biased;
        result = run => Ok(result),
        signal = termination => Err(signal),
    }
}

async fn await_frontend_capability_shutdown(mcp: &std::sync::Arc<capability_mcp::McpCapability>) {
    // These stable handles also power local panels when their capabilities are
    // disabled and therefore absent from the agent bundle. Always tear them
    // down so a panel-started MCP operation cannot outlive the TUI.
    // The agent's dispatcher owns the timeout and panic policy; hooks are
    // idempotent when the agent already shut the same Arc.
    let handles: Vec<std::sync::Arc<dyn agent::Capability>> = vec![mcp.clone()];
    agent::CapabilitySet::from(handles)
        .shutdown(agent::ShutdownBoundary::FrontendCleanup)
        .await;
}

#[cfg(test)]
mod tests;
