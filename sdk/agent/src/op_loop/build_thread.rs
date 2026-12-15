//! The thread a rebuilt bundle is built on, off the async runtime, and what
//! it sends back: the bundle, the build's error, or its panic.

use crate::{build_bundle, AgentBundle, BundleOptions};

pub(super) enum AgentBuildThreadResult {
    Finished(Result<AgentBundle, crate::BundleBuildError>),
    Panicked(String),
}

pub(super) type AgentBuildReceiver = tokio::sync::oneshot::Receiver<AgentBuildThreadResult>;

pub(super) fn spawn_agent_build(options: BundleOptions) -> std::io::Result<AgentBuildReceiver> {
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-agent-build".to_string())
        .spawn(move || {
            let result = crate::panics::catch(|| build_bundle(options));
            let result = match result {
                Ok(result) => AgentBuildThreadResult::Finished(result),
                Err(payload) => AgentBuildThreadResult::Panicked(
                    crate::panics::message(payload.as_ref())
                        .unwrap_or_else(|| "unknown panic payload".to_string()),
                ),
            };
            let _ = result_tx.send(result);
        })?;
    Ok(result_rx)
}
