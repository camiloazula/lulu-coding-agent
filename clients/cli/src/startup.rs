//! The start-up: early exits, where the session runs, its saved session and services, and helpers.

use crate::sanitize;

pub(crate) mod early;
pub(crate) mod place;
pub(crate) mod saved_session;
pub(crate) mod services;

pub(crate) enum StartupBuildResult {
    Finished(Result<agent::AgentBundle, agent::BuildAgentError>),
    Panicked(String),
}

pub(crate) fn spawn_startup_build(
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
/// and names read from disk). The one call in `main`, so no surface prints one raw.
pub(crate) fn clean_notices(notices: Vec<String>) -> Vec<String> {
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
