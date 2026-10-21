//! `lulu --worktree`: the session runs in a git worktree of its own, made
//! from the folder `lulu` was started in (`docs/design/tui.md`, "Starting in a
//! worktree"). The checkout, the branch and the words are the SDK's
//! (`agent::worktree`), the app's New session in a worktree gets the same from
//! the same functions; this is only the terminal's way in: the process moves
//! into the worktree before anything reads the working directory, so the
//! session's tools, shell, project config, welcome and saved `cwd` are all the
//! worktree's.

use std::path::Path;

/// Make a worktree of `workspace` under a fresh name, and say where it is.
pub(crate) fn make(workspace: &Path) -> Result<agent::worktree::Worktree, String> {
    agent::worktree::add(workspace, &agent::worktree::fresh_name())
        .map_err(|refusal| refusal.words())
}

/// The line `lulu` prints before the terminal takes over: `worktree
/// lulu/ab12cd34 at /repo/.lulu/worktrees/ab12cd34`.
pub(crate) fn announced(made: &agent::worktree::Worktree) -> String {
    format!(
        "worktree {} at {}",
        made.branch.as_deref().unwrap_or("(detached)"),
        made.folder.display()
    )
}

/// Make a worktree of the working directory and move the process into it.
pub(crate) fn enter() -> Result<agent::worktree::Worktree, String> {
    let cwd = std::env::current_dir()
        .map_err(|error| format!("cannot read the working directory: {error}"))?;
    let made = make(&cwd)?;
    std::env::set_current_dir(&made.folder)
        .map_err(|error| format!("cannot enter {}: {error}", made.folder.display()))?;
    Ok(made)
}

#[cfg(test)]
mod tests;
