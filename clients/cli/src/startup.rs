//! The start-up: `start`, from the saved session to the started agent, and its helpers.

use crate::args::Cli;
use crate::{runtime, sanitize};
use anyhow::Result;

mod build;
pub(crate) mod early;
pub(crate) mod place;
mod provider_keys;
mod saved_session;
mod services;

/// What start-up hands the modes: the started agent and what each mode reads.
pub(crate) struct Started {
    pub(crate) op_tx: tokio::sync::mpsc::Sender<agent::AgentOp>,
    pub(crate) event_rx: tokio::sync::mpsc::Receiver<agent::AgentEvent>,
    pub(crate) agent_task: agent::AgentTask,
    pub(crate) model: Option<agent::ModelRef>,
    pub(crate) cfg: std::sync::Arc<agent::Config>,
    pub(crate) global_cfg: agent::Config,
    pub(crate) key_notices: Vec<String>,
    pub(crate) workspace_dirs: std::sync::Arc<[std::path::PathBuf]>,
    pub(crate) credentials: std::sync::Arc<dyn agent::credentials::CredentialStore>,
    pub(crate) session_memory: std::sync::Arc<dyn agent::capabilities_core::SessionMemory>,
    pub(crate) registry: std::sync::Arc<agent::Registry>,
    pub(crate) mcp_capability: std::sync::Arc<capability_mcp::McpCapability>,
    pub(crate) loaded_session: Option<String>,
    pub(crate) restored: Option<String>,
    pub(crate) code_intelligence:
        Option<std::sync::Arc<dyn agent::capabilities_core::CodeIntelligence>>,
    /// The telemetry guard, kept for the whole run and dropped last.
    pub(crate) _telemetry: agent::telemetry::TelemetryGuard,
}

/// Start a session's agent: open the saved session, load the services, boot
/// the provider keys and build the agent; or the exit code of a refusal.
pub(crate) async fn start(
    cli: &Cli,
    termination: &mut runtime::terminal::TerminationSignals,
) -> Result<Result<Started, std::process::ExitCode>> {
    // Lulu asks for its own defaults: config, transcripts and logs all live
    // under `~/.lulu`. The SDK picks no location on its own.
    let storage = agent::StorageDirs::lulu_home();

    // The memory capability owns every session. One instance serves the
    // bundle and the frontends, so it is built first: an explicit `--session`
    // must fail before telemetry, model probing, or terminal setup when the
    // session cannot be resumed.
    let memory_capability =
        std::sync::Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let (loaded_session, resumed_notice) =
        match saved_session::open(cli, &memory_capability, termination).await? {
            Ok(opened) => opened,
            Err(code) => return Ok(Err(code)),
        };

    let services::Services {
        cfg,
        telemetry,
        mcp_capability,
        global_cfg,
        registry,
    } = services::load(&storage, &memory_capability, termination).await?;

    let keys = provider_keys::boot(
        cli,
        cfg,
        global_cfg,
        &telemetry,
        resumed_notice,
        termination,
    )
    .await?;
    let prepared = build::Prepared {
        storage,
        memory_capability,
        telemetry,
        mcp_capability,
        registry,
        loaded_session,
    };
    build::start(cli, prepared, keys, termination).await.map(Ok)
}

pub(crate) enum StartupBuildResult {
    Finished(Result<agent::AgentBundle, agent::BuildAgentError>),
    Panicked(String),
}

fn spawn_startup_build(
    options: agent::BuildAgentOptions,
) -> std::io::Result<tokio::sync::oneshot::Receiver<StartupBuildResult>> {
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-startup-build".to_string())
        .spawn(move || {
            let result = agent::panics::catch(|| agent::build_agent(options));
            let result = match result {
                Ok(result) => StartupBuildResult::Finished(result),
                Err(payload) => StartupBuildResult::Panicked(
                    agent::panics::message(payload.as_ref())
                        .unwrap_or_else(|| "unknown panic payload".to_string()),
                ),
            };
            let _ = result_tx.send(result);
        })?;
    Ok(result_rx)
}

/// The io capability for a session that runs in `cwd`: its project's sources
/// (`global`'s record), `cwd` first, as the desktop app builds it. A folder
/// with no project gets `cwd` alone, which is what the registry's own entry
/// builds. `None` only for a list with no folder, which a project never gives.
fn project_io(
    global: &agent::Config,
    cwd: &std::path::Path,
) -> Option<std::sync::Arc<dyn agent::Capability>> {
    let sources = agent::project::Project::find(global, cwd).sources(cwd);
    let io = capability_io::LocalIo::with_workspace(sources).ok()?;
    Some(std::sync::Arc::new(io))
}

/// Boot notices as they are shown: each through the sanitiser (they hold paths
/// and names read from disk). Its calls are all in the start-up's build
/// (`startup/build.rs`), so no surface prints one raw.
fn clean_notices(notices: Vec<String>) -> Vec<String> {
    notices
        .into_iter()
        .map(|notice| sanitize::sanitize_text(&notice).into_owned())
        .collect()
}

/// The raw model stream sink `logger.capture_raw_streams` asks for: the
/// telemetry crate's owner-only, retention-pruned file, or none (the default).
fn raw_stream_sink(
    logger: &agent::config::LoggerSettings,
) -> Option<agent::providers::RawStreamSink> {
    logger.capture_raw_streams().then(|| {
        let sink: agent::providers::RawStreamSink =
            std::sync::Arc::new(agent::telemetry::append_raw_stream);
        sink
    })
}

#[cfg(test)]
mod tests;
