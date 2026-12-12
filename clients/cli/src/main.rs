//! The `lulu` binary: its modules, and `main`, which starts the agent and
//! dispatches to the TUI, ACP, a subcommand or a one-shot run.

mod app;
mod args;
mod aside;
mod engine_check;
mod events;
mod format;
mod glyph;
mod home;
mod key_source;
mod keymap;
mod keys_forget;
mod keys_set;
mod markdown;
mod modes;
mod panels;
mod plugin_command;
#[cfg(test)]
mod registration;
mod runtime;
mod sanitize;
mod scrollback;
mod shutdown;
mod slash;
#[cfg(test)]
mod source_scan;
mod startup;
mod theme;
mod tui;
mod turn;
mod ui_text;
mod worktree;

use agent::AgentOp;
use anyhow::{anyhow, Result};
use args::{Cli, Command};
use modes::one_shot::{one_shot_session, run_one_shot, set_one_shot_permission_mode};
use modes::tui::{spawn_languages_walk, welcome_languages};
use shutdown::{
    await_application_shutdown, hard_exit, log_cleanup_error, run_headless_until_termination,
};

#[tokio::main]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
async fn main() -> Result<std::process::ExitCode> {
    // First, before anything reads an argument or a file: in launcher mode
    // this process is a sandboxed command's (`capability_io::sandbox`) and
    // never returns from here.
    capability_io::sandbox::enter();
    let cli = Cli::parse_validated();
    if let Some(code) = startup::early::before_home(&cli) {
        return Ok(code);
    }
    // The home is chosen before anything reads a location (the config file,
    // the sessions, the logs): the flag, else `LULU_HOME`, else `~/.lulu`.
    if let Err(error) = home::apply(cli.home.as_deref()) {
        eprintln!("lulu: {}", sanitize::sanitize_text(&error));
        return Ok(std::process::ExitCode::from(2));
    }
    if let Some(code) = startup::early::without_agent(&cli).await {
        return Ok(code);
    }
    let made_worktree = match startup::place::enter_worktree(&cli).await? {
        Ok(made) => made,
        Err(code) => return Ok(code),
    };
    // Register all terminating signals before startup can create background
    // capability resources. The stream is threaded through every frontend so
    // ACP, one-shot, pre-TUI setup, and the interactive terminal all converge
    // on awaited Agent teardown instead of taking the OS default exit path.
    let mut termination = runtime::terminal::TerminationSignals::install();
    if let Some(code) = startup::early::engine_check(&cli).await? {
        return Ok(code);
    }

    let started = match startup::start(&cli, &mut termination).await? {
        Ok(started) => started,
        Err(code) => return Ok(code),
    };
    let startup::Started {
        op_tx,
        mut event_rx,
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
        ..
    } = started;

    // ACP mode: hand the agent to the stdio protocol adapter and never touch
    // the terminal. Editors spawn `lulu acp` and speak JSON-RPC over stdin/
    // stdout; telemetry already logs to a file (no stdout layer), so the
    // protocol stream stays clean.
    if matches!(cli.command, Some(Command::Acp)) {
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
        return match outcome {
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
        };
    }

    // One-shot mode kept in main.rs (not runtime::run) because it's a
    // text-only drain loop that doesn't touch the TUI terminal at all —
    // separating it keeps runtime::run focused on the interactive path.
    if let Some(text) = cli.one_shot {
        // One-time key notices go to stderr, never into the answer on stdout.
        for notice in &key_notices {
            eprintln!("{notice}");
        }
        let permission_mode = cli.permission_mode;
        let outcome = run_headless_until_termination(
            async {
                let session_id = one_shot_session(loaded_session, &op_tx, &workspace_dirs).await;
                // The process ends with this prompt: a background job the
                // model leaves running is stopped with the turn.
                op_tx
                    .send(AgentOp::OneShot {
                        session_id: session_id.clone(),
                    })
                    .await
                    .map_err(|_| anyhow!("the agent stopped before the prompt was sent"))?;
                if let Some(mode) = permission_mode {
                    set_one_shot_permission_mode(&op_tx, &session_id, mode).await?;
                }
                run_one_shot(&op_tx, &mut event_rx, session_id, text).await
            },
            termination.recv(),
        )
        .await;
        let initial_signal = outcome.as_ref().err().copied();
        let (cleanup_outcome, cleanup_signal) =
            await_application_shutdown(agent_task, None, &mut termination, initial_signal).await;
        worktree::leave_if_empty(made_worktree.as_ref(), session_memory.as_ref()).await;
        return match outcome {
            Ok(outcome) => {
                if let Err(error) = outcome {
                    log_cleanup_error(cleanup_outcome);
                    return Err(error);
                }
                if let Some(signal) = cleanup_signal {
                    log_cleanup_error(cleanup_outcome);
                    hard_exit(signal.exit_code());
                }
                cleanup_outcome?;
                Ok(std::process::ExitCode::SUCCESS)
            }
            Err(signal) => {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code())
            }
        };
    }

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
        model,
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
        },
        cli.session,
        slash_commands,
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
