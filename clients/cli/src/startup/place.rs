//! Where the session runs: the worktree `--worktree` makes and enters.

use crate::sanitize;
use crate::startup::args::Cli;
use crate::startup::worktree;
use anyhow::{anyhow, Result};

/// Enter a worktree of its own when `--worktree` asks for one: the worktree
/// made, `None` without the flag, or the exit code of a refusal.
pub(crate) async fn enter_worktree(
    cli: &Cli,
) -> Result<Result<Option<agent::worktree::Worktree>, std::process::ExitCode>> {
    // `--worktree`: the session lives in a worktree of the folder lulu started
    // in, so the process moves there before anything reads the working
    // directory (the project config, the tools' workspace, the saved `cwd`).
    let mut made_worktree = None;
    if cli.worktree {
        match tokio::task::spawn_blocking(worktree::enter).await {
            Ok(Ok(made)) => {
                eprintln!(
                    "lulu: {}",
                    sanitize::sanitize_text(&worktree::announced(&made))
                );
                made_worktree = Some(made);
            }
            Ok(Err(refusal)) => {
                eprintln!("lulu: {}", sanitize::sanitize_text(&refusal.to_string()));
                return Ok(Err(std::process::ExitCode::from(2)));
            }
            Err(error) => return Err(anyhow!("making the worktree failed unexpectedly: {error}")),
        }
    }
    Ok(Ok(made_worktree))
}
