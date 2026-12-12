//! The agent's build: the global config's defaults, the bundle, and the agent started.

use super::provider_keys::ProviderKeys;
use super::{clean_notices, spawn_startup_build, Started, StartupBuildResult};
use crate::args::Cli;
use crate::runtime;
use crate::shutdown::{
    await_startup_build_cleanup, hard_exit, poll_pending_termination,
    run_headless_until_termination,
};
use agent::{Agent, AgentOp};
use anyhow::{anyhow, Result};

/// What start-up made before the provider keys, for the build to read or hand on.
pub(crate) struct Prepared {
    pub(crate) storage: agent::StorageDirs,
    pub(crate) memory_capability: std::sync::Arc<capability_memory::MemoryCapability>,
    pub(crate) telemetry: agent::telemetry::TelemetryGuard,
    pub(crate) mcp_capability: std::sync::Arc<capability_mcp::McpCapability>,
    pub(crate) registry: std::sync::Arc<agent::Registry>,
    pub(crate) loaded_session: Option<String>,
}

/// Fill the global config's defaults, build the agent's bundle and start the
/// agent, resuming the loaded session in it.
pub(crate) async fn start(
    cli: &Cli,
    prepared: Prepared,
    keys: ProviderKeys,
    termination: &mut runtime::terminal::TerminationSignals,
) -> Result<Started> {
    let Prepared {
        storage,
        memory_capability,
        telemetry,
        mcp_capability,
        registry,
        loaded_session,
    } = prepared;
    let ProviderKeys {
        cfg,
        mut global_cfg,
        key_notices,
        ignored_keys,
        credentials,
        secret_store,
    } = keys;
    // Every notice holds a path or a name read from disk. They all leave from
    // here (the one-shot print, the ACP hand-off and the TUI), so this is the
    // one place that strips what a terminal would obey.
    let mut key_notices = clean_notices(key_notices);
    // Make the GLOBAL config file explicit: fill each capability's declared
    // defaults and write it back — but operate on the global doc IN ISOLATION
    // (not the merged runtime `cfg`), so a project's local provider keys /
    // capability picks never leak into `~/.lulu/config.yaml`. Persist only when
    // materialization actually added something, so steady-state boots don't
    // rewrite the file. (Sampling/context_window have no universal default and
    // stay unset until set from the `/model` settings drill-in; the heuristic window is not
    // frozen into the file.)
    // Not when the global file holds an `api_key:` line: this save would drop it
    // in the very start that announces it, and it may be the only copy of the
    // key. The next save the user asks for (or a start without the line) writes
    // the defaults.
    let keeps_global_file = ignored_keys.iter().any(|file| file.global);
    let materialized = agent::capabilities_core::materialize_defaults(&mut global_cfg, &registry);
    if materialized && !keeps_global_file {
        // The document takes what the save wrote, which also gives a first start
        // (no file to read) the record of the file that later saves merge by.
        if let Ok(settled) = agent::config::save_config_to_path_settling(
            &agent::config::user_config_path(),
            &global_cfg,
            agent::config::Removal::NONE,
        ) {
            global_cfg.settle(&settled);
        }
    }
    if let Some(signal) = poll_pending_termination(termination).await {
        hard_exit(signal.exit_code());
    }

    let build_options = agent::BuildAgentOptions {
        model: cli.model.clone(),
        config: Some(cfg),
        registry: Some(std::sync::Arc::clone(&registry)),
        existing_capabilities: None,
        storage: Some(storage),
        secret_store: Some(std::sync::Arc::clone(&secret_store)),
        ..agent::BuildAgentOptions::default()
    };
    // A dedicated detached OS thread, rather than Tokio's blocking pool, lets
    // a startup signal return from `#[tokio::main]` even if a buggy capability
    // factory never returns. Tokio waits indefinitely for running
    // `spawn_blocking` closures when its runtime is dropped.
    let mut build_result = spawn_startup_build(build_options)
        .map_err(|error| anyhow!("failed to start agent build thread: {error}"))?;
    let bundle = match run_headless_until_termination(&mut build_result, termination.recv()).await {
        Ok(Ok(StartupBuildResult::Finished(result))) => {
            result.map_err(|error| anyhow!("failed to build agent: {error}"))?
        }
        Ok(Ok(StartupBuildResult::Panicked(error))) => {
            return Err(anyhow!("agent build task failed unexpectedly: {error}"));
        }
        Ok(Err(error)) => {
            return Err(anyhow!("agent build task stopped unexpectedly: {error}"));
        }
        Err(signal) => {
            await_startup_build_cleanup(build_result, &mcp_capability, termination, signal).await;
            hard_exit(signal.exit_code());
        }
    };

    let model = bundle.model.clone();
    let cfg = bundle.config.clone();
    let workspace_dirs = bundle.workspace_dirs();
    // A sandbox that is on but refuses every command (lulu run from inside its
    // own workspace): say so now, in the one place all three outputs read.
    key_notices.extend(clean_notices(
        agent::commands::sandbox::start_notice(&cfg, &workspace_dirs)
            .into_iter()
            .collect(),
    ));
    // Frontends list, load, and delete sessions through the bundle's session
    // memory (the registered memory capability's handle).
    let session_memory = bundle
        .session_memory()
        .unwrap_or_else(|| memory_capability.handle());
    // The welcome block's languages come from a workspace walk that only the
    // TUI starts ([`spawn_languages_walk`]).
    let code_intelligence = bundle.code_intelligence();

    let (op_tx, event_rx, agent_task) = Agent::new(bundle).start();
    // The agent holds no session; ops name it. Resuming one runs the
    // session boundary and republishes the context gauge for that
    // conversation (the load was validated above). FIFO puts it ahead of any
    // turn. An archived session is taken out of the archive by the load, and
    // the reply says so: the agent is idle at start, so it comes at once.
    let mut restored = None;
    if let Some(session_id) = &loaded_session {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let sent = op_tx
            .send(AgentOp::LoadSession {
                session_id: session_id.clone(),
                reply,
            })
            .await;
        if sent.is_ok() {
            restored = answer.await.ok().and_then(Result::ok).flatten();
        }
    }
    Ok(Started {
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
        loaded_session,
        restored,
        code_intelligence,
        _telemetry: telemetry,
    })
}
