//! Public TUI entry point — set up terminal, spin the run loop, tear down.

use std::future::Future;
use std::io::stdout;
use std::path::PathBuf;
use std::sync::Arc;

use agent::Config;
use agent::{AgentEvent, AgentOp};
use anyhow::Result;
use tokio::sync::mpsc;

use crate::app::{App, CapabilityHandles};
use crate::events::run_loop;

pub(crate) mod terminal;
pub(crate) mod welcome;

pub(crate) struct RunConfig {
    pub(crate) runtime: Arc<Config>,
    pub(crate) global: Config,
    /// Where provider keys are kept (the OS keyring), fetched at boot into
    /// `runtime` and `global` and written by the Model tab.
    pub(crate) credentials: Arc<dyn agent::credentials::CredentialStore>,
    /// One-time notices from the boot (an ignored `api_key:` line, the keyring
    /// warnings), shown as system messages when the TUI starts.
    pub(crate) notices: Vec<String>,
    pub(crate) workspace_dirs: Arc<[PathBuf]>,
    pub(crate) capabilities: CapabilityHandles,
    /// The workspace's languages, most files first, for the welcome block.
    pub(crate) languages: Vec<String>,
    /// The model the session starts on.
    pub(crate) model: Option<agent::ModelRef>,
    /// The session to resume, if any.
    pub(crate) initial_session: Option<String>,
    /// The agent's slash commands (skills' and plugins' among them).
    pub(crate) slash_commands: Vec<agent::SlashCommandSpec>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RunOutcome {
    Completed,
    Signalled(terminal::TerminationSignal),
}

impl RunOutcome {
    pub(crate) const fn exit_code(self) -> u8 {
        match self {
            Self::Completed => 0,
            Self::Signalled(signal) => signal.exit_code(),
        }
    }
}

pub(crate) async fn run(
    op_tx: mpsc::Sender<AgentOp>,
    mut event_rx: mpsc::Receiver<AgentEvent>,
    config: RunConfig,
    termination: impl Future<Output = terminal::TerminationSignal>,
) -> Result<RunOutcome> {
    // Restore the terminal on panic before the default hook prints — a
    // panic under raw mode would otherwise leave the shell unusable.
    terminal::install_panic_hook();
    let mut terminal = terminal::setup(stdout(), &config.runtime.ui)?;
    let mut app = App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: config.model,
        cfg: config.runtime,
        global_cfg: Arc::new(config.global),
        session_id: config.initial_session,
        slash_commands: config.slash_commands,
        workspace_dirs: config.workspace_dirs,
        capabilities: config.capabilities,
    });
    app.settings
        .config_writer
        .set_credentials(config.credentials);
    for notice in config.notices {
        crate::slash::sys_msg(&mut app, notice);
    }
    announce_resumed(&mut app);
    print_resumed(&mut app).await;
    // Every step row and the question card shorten paths against the one
    // workspace root the TUI scans.
    crate::turn::step::set_workspace_root(&app.composer.fp_root);
    // Push the welcome block into ratatui-managed scrollback above the
    // viewport. Doing this AFTER setup (via insert_before) instead of
    // writing to stdout before TUI init means the block participates in
    // viewport-resize bookkeeping: when chrome grows upward and claims rows
    // that used to hold it, those rows get scrolled into native scrollback
    // rather than wiped (scroll up to see it).
    app.welcome = welcome::Welcome::gather(&app, config.languages);
    let width = terminal.size().map_or(80, |area| area.width as usize);
    if let Err(error) = terminal::insert_before(&mut terminal, app.welcome.lines(width)) {
        return finish_with_teardown(Err(error.into()), terminal::teardown(&mut terminal));
    }
    // terminal::setup seeds an initial inline viewport; events::run_loop
    // recomputes it before each draw via `set_viewport_area`.

    let result = run_until_termination(
        run_loop(&mut terminal, &mut app, &op_tx, &mut event_rx),
        termination,
    )
    .await;
    // Restore the user's terminal before App drops its config writer or any
    // other frontend-owned resource. Signal exits take the minimal no-clear
    // path so cosmetic viewport I/O cannot hold raw mode open.
    let teardown = if matches!(result, Ok(RunOutcome::Signalled(_))) {
        terminal::teardown_after_signal()
    } else {
        terminal::teardown(&mut terminal)
    };
    drop(app);

    finish_with_teardown(result, teardown)
}

/// A session opened with `--session` is loaded before the terminal starts, so
/// no `/resume` load notice follows: it says here what the TUI shows of it.
fn announce_resumed(app: &mut App) {
    if let Some(id) = app.session_id.clone() {
        crate::slash::sys_msg(app, agent::present::session_loaded(&id));
    }
}

/// A session opened with `--session` prints its last turns under its notice,
/// as a `/resume` load does (§9.4).
async fn print_resumed(app: &mut App) {
    let Some(id) = app.session_id.clone() else {
        return;
    };
    let memory = Arc::clone(&app.settings.capabilities.memory);
    let saved = crate::scrollback::resume::Saved::read(memory.as_ref(), &id).await;
    crate::scrollback::resume::print_saved(app, &saved);
}

fn finish_with_teardown(run: Result<RunOutcome>, teardown: Result<()>) -> Result<RunOutcome> {
    match (run, teardown) {
        (Ok(outcome), Ok(())) => Ok(outcome),
        (Ok(outcome @ RunOutcome::Signalled(_)), Err(error)) => {
            tracing::warn!(%error, "terminal teardown failed after signal");
            Ok(outcome)
        }
        (Ok(RunOutcome::Completed), Err(error)) => Err(error),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(teardown_error)) => {
            tracing::warn!(%teardown_error, "terminal teardown also failed");
            Err(error)
        }
    }
}

async fn run_until_termination(
    run: impl Future<Output = Result<()>>,
    termination: impl Future<Output = terminal::TerminationSignal>,
) -> Result<RunOutcome> {
    tokio::select! {
        biased;
        result = run => result.map(|()| RunOutcome::Completed),
        signal = termination => Ok(RunOutcome::Signalled(signal)),
    }
}

#[cfg(test)]
mod tests;
