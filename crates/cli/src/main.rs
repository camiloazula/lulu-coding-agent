//! Thin CLI entry — argument parsing, capability registration, dispatch into
//! `runtime::run` (TUI) or a one-shot drain.

mod app;
mod config_writer;
mod events;
mod file_picker;
mod markdown;
mod panels;
mod runtime;
mod scrollback;
mod slash;
mod theme;
mod tui;
mod turn;

#[cfg(test)]
pub(crate) mod test_support {
    pub(crate) static WORKSPACE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
}

use anyhow::Result;
use clap::Parser;
use engine::{Engine, EngineOp};

#[derive(Parser, Debug)]
#[command(name = "lulu", about = "LULU - Local Coding Agent", version)]
struct Cli {
    /// Model to use (e.g. anthropic:claude-opus-4-7)
    #[arg(short, long)]
    model: Option<String>,

    /// Session ID to resume
    #[arg(short, long)]
    session: Option<String>,

    /// Run a single query and exit (non-interactive)
    #[arg(short = '1', long = "one-shot")]
    one_shot: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Load config first — telemetry, capability registration, and the agent
    // bundle all read from it. No env vars: the config file is the single
    // source of truth for logger + telemetry settings.
    let cfg = config::load_config();

    // Two-layer tracing: daily-rolling file at ~/.lulu/logs/lulu.log plus
    // OTLP export to MLflow. No stderr layer — the TUI owns the terminal.
    // The guard must outlive every span we want flushed; binding it to `_`
    // would drop it immediately.
    let _telemetry =
        telemetry::init(&cfg).map_err(|e| anyhow::anyhow!("telemetry init failed: {e}"))?;
    // Seed the model-call prompt/completion capture flag from config.
    providers::set_trace_payloads(cfg.telemetry.capture_payloads());

    // Register all capability crates before building the agent. Each call
    // stores a factory; nothing is constructed until discovery runs with a
    // config. Order defines slot fallbacks and peer hook order; mandatory
    // redaction also runs as a final request-boundary pass, independent of
    // this list.
    {
        use capabilities_core::{register_capability, Capability};
        use capability_io::LocalIo;
        use std::sync::Arc;

        register_capability(|_cfg| Arc::new(LocalIo::new()) as Arc<dyn Capability>);
        register_capability(|_cfg| capability_code::register());
        register_capability(|_cfg| capability_permission::register());
        register_capability(|_cfg| capability_thinking::register());
        register_capability(|_cfg| capability_compaction::register());
        register_capability(|_cfg| capability_redaction::register());
        register_capability(|_cfg| capability_session_context::register());
        register_capability(|_cfg| capability_grounding::register());
        register_capability(|_cfg| capability_web_search_ddg::register());
        register_capability(|_cfg| capability_web_search_exa::register());
        register_capability(|_cfg| capability_web_search_tavily::register());
        register_capability(|_cfg| capability_web_fetch::register());
        register_capability(|_cfg| capability_tool_search::register());
        register_capability(|_cfg| capability_skills::register());
        register_capability(|_cfg| capability_mcp::register());
        register_capability(|_cfg| capability_vision::register());
        // Browser control drives the user's installed Chrome. Its tools are
        // deferred (loaded on demand via search_tools); toggle the whole
        // capability at runtime via /capabilities, like every other one.
        register_capability(|_cfg| capability_browser::register());
    }

    // Make the GLOBAL config file explicit: fill each capability's declared
    // defaults and write it back — but operate on the global doc IN ISOLATION
    // (not the merged runtime `cfg`), so a project's local provider keys /
    // capability picks never leak into `~/.lulu/config.yaml`. Persist only when
    // materialization actually added something, so steady-state boots don't
    // rewrite the file. (Sampling/context_window have no universal default and
    // stay unset until set from the `/model` settings drill-in; the heuristic window is not
    // frozen into the file.)
    let mut global_cfg = config::load_global_config();
    if capabilities_core::materialize_defaults(&mut global_cfg) {
        let _ = config::save_user_config(&global_cfg);
    }

    let _ = agent::preload_model_metadata(cli.model.as_deref(), &cfg).await;

    let bundle = agent::build_agent(agent::BuildAgentOptions {
        model: cli.model.clone(),
        config: Some(cfg),
        registry: None,
        existing_capabilities: None,
    });

    let model_name = bundle.model_name.clone();
    let cfg = bundle.config.clone();
    sessions::sweep_workspace_orphans_background(capabilities_core::workspace_dirs());

    // Snapshot slash-command-contributing capabilities for the CLI before
    // the bundle is consumed by `Engine::new`. The trait object is kept
    // around via `Arc<dyn Capability>` so the dispatcher can call
    // `handle_slash` on it later.
    //
    // `capability-skills` is the first (and currently only) capability that
    // contributes a slash command (`/skills`). This snapshot is taken at boot
    // and is NOT refreshed when the engine rebuilds its bundle. Known
    // limitation: toggling the skills capability itself via `/capabilities`
    // mid-session leaves this `/skills` verb registration stale until restart
    // (the engine's tool/instruction set updates correctly; only the CLI slash
    // palette/dispatcher lags). Trust/untrust/reload OF skills work live — the
    // `/skills` handler ships `RefreshConfig`. Refreshing this snapshot on
    // rebuild needs the rebuild reply to carry the capability set back to the
    // CLI; deferred as a follow-up.
    let slash_caps: Vec<app::SlashCap> = bundle
        .capabilities()
        .iter()
        .filter_map(|c| {
            let commands = c.slash_commands();
            if commands.is_empty() {
                None
            } else {
                Some(app::SlashCap {
                    instance: c.clone(),
                    commands: commands.to_vec(),
                })
            }
        })
        .collect();

    let engine = Engine::new(bundle).with_session(cli.session.clone()).await;
    let (op_tx, mut event_rx) = engine.start();

    // One-shot mode kept in main.rs (not runtime::run) because it's a
    // text-only drain loop that doesn't touch the TUI terminal at all —
    // separating it keeps runtime::run focused on the interactive path.
    if let Some(text) = cli.one_shot {
        op_tx
            .send(EngineOp::Chat {
                text,
                images: Vec::new(),
            })
            .await?;

        loop {
            match event_rx.recv().await {
                Some(engine::EngineEvent::TextDelta { data }) => {
                    print!("{data}");
                }
                Some(engine::EngineEvent::Done { .. }) => {
                    println!();
                    break;
                }
                Some(engine::EngineEvent::Error { message, .. }) => {
                    eprintln!("Error: {message}");
                    break;
                }
                None => break,
                _ => {}
            }
        }

        op_tx.send(EngineOp::Shutdown).await.ok();
        return Ok(());
    }

    // TUI mode
    runtime::run(
        op_tx,
        event_rx,
        model_name,
        runtime::RunConfig {
            runtime: cfg,
            global: global_cfg,
        },
        cli.session,
        slash_caps,
    )
    .await
}
