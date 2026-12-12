//! The services a session needs before its agent: config, telemetry, MCP and the registry.

use super::{project_io, raw_stream_sink};
use crate::runtime;
use crate::shutdown::{hard_exit, poll_pending_termination};
use anyhow::Result;

/// What [`load`] makes: the configs, the telemetry guard (kept for the whole
/// run), the MCP capability and the capability registry.
pub(crate) struct Services {
    pub(crate) cfg: agent::Config,
    pub(crate) telemetry: agent::telemetry::TelemetryGuard,
    pub(crate) mcp_capability: std::sync::Arc<capability_mcp::McpCapability>,
    pub(crate) global_cfg: agent::Config,
    pub(crate) registry: std::sync::Arc<agent::Registry>,
}

/// Load the config, start telemetry and build the MCP capability and the
/// capability registry, which holds `memory_capability`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) async fn load(
    storage: &agent::StorageDirs,
    memory_capability: &std::sync::Arc<capability_memory::MemoryCapability>,
    termination: &mut runtime::terminal::TerminationSignals,
) -> Result<Services> {
    // Load config first — telemetry, capability registration, and the agent
    // bundle all read from it. No env vars: the config file is the single
    // source of truth for logger + telemetry settings.
    let cfg = agent::config::load_config();
    if let Some(signal) = poll_pending_termination(termination).await {
        hard_exit(signal.exit_code());
    }

    // Two-layer tracing: daily-rolling file at ~/.lulu/logs/lulu.log plus
    // OTLP export to MLflow. No stderr layer — the TUI owns the terminal.
    // The guard must outlive every span we want flushed; binding it to `_`
    // would drop it immediately. An exporter that cannot be built is not
    // fatal: the run goes on without export and says so (#776).
    let telemetry = agent::telemetry::init(&cfg, &storage.logs())
        .map_err(|e| anyhow::anyhow!("telemetry init failed: {e}"))?;
    // Seed the model-call prompt/completion capture flag from config.
    agent::providers::set_trace_payloads(cfg.telemetry.capture_payloads());
    // Opt-in raw capture of every model response (off by default).
    agent::providers::set_raw_stream_sink(raw_stream_sink(&cfg.logger));
    if let Some(signal) = poll_pending_termination(termination).await {
        hard_exit(signal.exit_code());
    }

    let mcp_capability = capability_mcp::register();

    // Build lulu's capability registry before the agent: there is no
    // process-global one, so this registry goes to the agent and to the
    // frontend that lists its capabilities. Each entry stores a factory;
    // nothing is constructed until discovery runs with a config. Order
    // defines slot fallbacks and peer hook order, and three dependencies on
    // it are pinned by `lulu_sdk::capabilities`'s docs and `registration`'s tests: the sanitizer cleans a tool
    // result, then redaction masks it, before grounding records it as
    // evidence (all in `after_tool`).
    // Mandatory redaction also runs as a final request-boundary pass,
    // independent of this list.
    //
    // The io capability works in the sources of the folder lulu starts in
    // (after `--worktree` or `--session` moved it there): that folder's
    // project, found in the user's own config (`docs/design/projects.md`).
    // The TUI, one-shot and ACP all build on this registry.
    let global_cfg = agent::config::load_global_config();
    let project_io = std::env::current_dir()
        .ok()
        .and_then(|cwd| project_io(&global_cfg, &cwd));
    let held: [std::sync::Arc<dyn agent::Capability>; 2] =
        [memory_capability.clone(), mcp_capability.clone()];
    let shared = held.into_iter().chain(project_io);
    let registry = std::sync::Arc::new(lulu_sdk::capabilities::registry(shared));
    if let Some(signal) = poll_pending_termination(termination).await {
        hard_exit(signal.exit_code());
    }
    Ok(Services {
        cfg,
        telemetry,
        mcp_capability,
        global_cfg,
        registry,
    })
}
