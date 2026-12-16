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

use anyhow::Result;
use args::{Cli, Command};

#[tokio::main]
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
        eprintln!("lulu: {}", sanitize::sanitize_text(&error.to_string()));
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

    // ACP mode: hand the agent to the stdio protocol adapter and never touch
    // the terminal. Editors spawn `lulu acp` and speak JSON-RPC over stdin/
    // stdout; telemetry already logs to a file (no stdout layer), so the
    // protocol stream stays clean.
    if matches!(cli.command, Some(Command::Acp)) {
        return modes::acp::run(started, termination).await;
    }

    // One-shot mode kept out of runtime::run because it's a text-only drain
    // loop that doesn't touch the TUI terminal at all — separating it keeps
    // runtime::run focused on the interactive path.
    if let Some(text) = cli.one_shot {
        return modes::one_shot::run(
            started,
            text,
            cli.permission_mode,
            made_worktree,
            termination,
        )
        .await;
    }

    modes::tui::run(started, cli.session, made_worktree, termination).await
}
