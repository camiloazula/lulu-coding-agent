//! `lulu --worktree`: the session runs in a git worktree of its own, made
//! from the folder `lulu` was started in (`docs/design/tui.md` §9.16, the
//! `lulu --worktree` paragraph). The checkout, the branch and the words are
//! the SDK's (`agent::worktree`), the app's New session in a worktree gets the
//! same from the same functions; this is only the terminal's way in: the
//! process moves into the worktree before anything reads the working
//! directory, so the session's tools, shell, project config, welcome and saved
//! `cwd` are all the worktree's.

use std::path::{Path, PathBuf};

/// Why `lulu --worktree` could not start in a worktree of its own.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WorktreeError {
    /// The SDK would not make the worktree, in its words.
    #[error(transparent)]
    Refused(agent::worktree::WorktreeRefusal),
    /// The folder lulu started in cannot be read.
    #[error("cannot read the working directory: {error}")]
    WorkingDirectory { error: std::io::Error },
    /// The worktree was made and the process cannot move into it.
    #[error("cannot enter {}: {error}", .folder.display())]
    Enter {
        folder: PathBuf,
        error: std::io::Error,
    },
}

/// Make a worktree of `workspace` under a fresh name, and say where it is.
pub(crate) fn make(workspace: &Path) -> Result<agent::worktree::Worktree, WorktreeError> {
    agent::worktree::add(workspace, &agent::worktree::fresh_name()).map_err(WorktreeError::Refused)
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
pub(crate) fn enter() -> Result<agent::worktree::Worktree, WorktreeError> {
    let cwd = std::env::current_dir().map_err(|error| WorktreeError::WorkingDirectory { error })?;
    let made = make(&cwd)?;
    std::env::set_current_dir(&made.folder).map_err(|error| WorktreeError::Enter {
        folder: made.folder.clone(),
        error,
    })?;
    Ok(made)
}

/// When `lulu` ends: a worktree this run made for a session that saved
/// nothing is nobody's, so it goes (a clean one, with its branch); one a
/// session was saved in stays, as does one touched by hand, which is said.
/// The process leaves the folder first, since it is in it.
pub(crate) async fn leave_if_empty(
    made: Option<&agent::worktree::Worktree>,
    memory: &dyn agent::capabilities_core::SessionMemory,
) {
    let Some((workspace, name)) = made.and_then(|made| agent::worktree::of_cwd(&made.folder))
    else {
        return;
    };
    let _ = std::env::set_current_dir(&workspace);
    let outcome = settle(&workspace, &name, memory).await;
    // A worktree with a session in it staying is the ordinary end of a run:
    // only one kept for what is in it, or a failure, is said.
    if matches!(
        outcome,
        agent::worktree::LeaveOutcome::Kept(_) | agent::worktree::LeaveOutcome::Failed(_)
    ) {
        if let Some(words) = agent::worktree::summary(&[outcome]) {
            eprintln!("lulu: {}", crate::sanitize::sanitize_text(&words));
        }
    }
}

/// [`leave_if_empty`] without the working directory: what leaving the worktree
/// `name` of `workspace` comes to when a session saved in it keeps it.
async fn settle(
    workspace: &Path,
    name: &str,
    memory: &dyn agent::capabilities_core::SessionMemory,
) -> agent::worktree::LeaveOutcome {
    let saved = agent::worktree::used_elsewhere(memory, workspace, name, &[]).await;
    let (workspace, name) = (workspace.to_path_buf(), name.to_string());
    tokio::task::spawn_blocking(move || agent::worktree::abandon(&workspace, &name, saved))
        .await
        .unwrap_or_else(|error| {
            agent::worktree::LeaveOutcome::Failed(agent::worktree::WorktreeRefusal::Failed(
                error.to_string(),
            ))
        })
}

#[cfg(test)]
mod tests;
