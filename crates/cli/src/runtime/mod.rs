//! Public TUI entry point — set up terminal, spin the run loop, tear down.

use std::io::stdout;
use std::sync::Arc;

use anyhow::Result;
use config::Config;
use engine::{EngineEvent, EngineOp};
use tokio::sync::mpsc;

use crate::app::{App, SlashCap};
use crate::events::run_loop;

pub(crate) mod banner;
pub(crate) mod terminal;

pub(crate) struct RunConfig {
    pub(crate) runtime: Arc<Config>,
    pub(crate) global: Config,
}

pub(crate) async fn run(
    op_tx: mpsc::Sender<EngineOp>,
    mut event_rx: mpsc::Receiver<EngineEvent>,
    model_name: String,
    config: RunConfig,
    initial_session: Option<String>,
    slash_caps: Vec<SlashCap>,
) -> Result<()> {
    // Restore the terminal on panic before the default hook prints — a
    // panic under raw mode would otherwise leave the shell unusable.
    terminal::install_panic_hook();
    // Same restore on a terminating signal (SIGTERM/SIGHUP/SIGINT), which
    // bypasses both teardown and the panic hook — otherwise `kill`ing lulu
    // leaves the keyboard emitting raw `CSI … u` escape sequences.
    terminal::install_signal_restore();
    let mut terminal = terminal::setup(stdout())?;
    // Push the banner into ratatui-managed scrollback above the viewport.
    // Doing this AFTER setup (via insert_before) instead of writing to stdout
    // before TUI init means the banner participates in viewport-resize
    // bookkeeping: when chrome grows upward and claims rows that used to
    // hold banner content, those rows get scrolled into native scrollback
    // rather than wiped, so the logo is preserved (scroll up to see it).
    terminal::insert_before(
        &mut terminal,
        banner::banner_lines(&config.runtime, &model_name),
    )?;
    // terminal::setup seeds an initial inline viewport; events::run_loop
    // recomputes it before each draw via `set_viewport_area`.

    let mut app = App::new(
        model_name,
        config.runtime,
        Arc::new(config.global),
        initial_session,
        slash_caps,
    );

    let result = run_loop(&mut terminal, &mut app, &op_tx, &mut event_rx).await;

    terminal::teardown(&mut terminal)?;

    result
}
