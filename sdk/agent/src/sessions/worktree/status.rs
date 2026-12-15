//! Where a folder stands with git, for a frontend that shows it beside a
//! session: the branch, how many files are changed and not committed, and how
//! many commits are not pushed. One `git status` reads the first two and, when
//! the branch has an upstream, the third; a branch with none is measured
//! against its workspace's own branch, since a worktree's branch is the work
//! to ship. Offline: nothing here touches a remote.
//!
//! Like the rest of the module it runs `git` and blocks: a caller on an async
//! runtime asks from a blocking thread. A read is stopped after [`LIMIT`]
//! (a repository on a stuck volume would hold its thread for good), and says so
//! apart from "there is no repository here".

use std::path::Path;
use std::time::Duration;

use super::manage::run_within;
use super::WorktreeRefusal;

/// The longest a read of one folder may take.
const LIMIT: Duration = Duration::from_secs(5);

/// Where a folder stands with git (see [`status`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStatus {
    /// The branch it is on; none when `HEAD` is detached.
    pub branch: Option<String>,
    /// Files changed and not committed, untracked ones included.
    pub changed: usize,
    /// Commits the branch has that its upstream does not or, with no
    /// upstream, that the workspace's own branch does not.
    pub ahead: usize,
}

/// How a [`WorktreeStatus`] reads at a glance: one state, uncommitted changes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeStanding {
    /// Nothing uncommitted and nothing to push.
    Clean,
    /// Something is changed and not committed.
    Dirty,
    /// Committed everything, and some commits are not pushed.
    Ahead,
}

impl WorktreeStatus {
    /// The state the folder is in: a change not committed outranks commits not
    /// pushed, which only count once the folder is clean.
    #[must_use]
    pub const fn standing(&self) -> WorktreeStanding {
        if self.changed > 0 {
            WorktreeStanding::Dirty
        } else if self.ahead > 0 {
            WorktreeStanding::Ahead
        } else {
            WorktreeStanding::Clean
        }
    }
}

/// Where `folder` stands with git: `Ok(None)` when it is not a folder (any
/// more) or not in a repository, which is the answer ("no state"); an error
/// when git could not be asked or did not answer in time ([`LIMIT`]), which is
/// no answer, so a caller keeps what it knew. `workspace` is the folder of the
/// workspace whose branch a branch with no upstream is measured against: pass
/// it for a worktree, and none for the workspace's own folder, whose branch
/// with no upstream is ahead of nothing.
///
/// Untracked files are counted one by one (`--untracked-files=all`), as
/// [`super::changes`] lists them. It takes no lock on the repository
/// (`GIT_OPTIONAL_LOCKS`), so it can run while the person works in it.
///
/// # Errors
/// [`WorktreeRefusal::NoGit`], or [`WorktreeRefusal::Failed`] for a read that ran past its time.
pub fn status(
    folder: &Path,
    workspace: Option<&Path>,
) -> Result<Option<WorktreeStatus>, WorktreeRefusal> {
    status_within(folder, workspace, LIMIT)
}

fn status_within(
    folder: &Path,
    workspace: Option<&Path>,
    limit: Duration,
) -> Result<Option<WorktreeStatus>, WorktreeRefusal> {
    if !folder.is_dir() {
        return Ok(None);
    }
    let output = run_within(
        folder,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            // Whatever `status.aheadBehind` says, the counts are asked for.
            "--ahead-behind",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        limit,
    )?;
    if !output.status.success() {
        return Ok(None);
    }
    let read = read(&String::from_utf8_lossy(&output.stdout));
    let ahead = match read.ahead {
        Some(ahead) => ahead,
        None => match workspace {
            Some(workspace) => beyond(folder, workspace, limit)?,
            None => 0,
        },
    };
    Ok(Some(WorktreeStatus {
        branch: read.branch,
        changed: read.changed,
        ahead,
    }))
}

/// What `git status --porcelain=v2 --branch` said.
#[derive(Debug, PartialEq, Eq)]
struct Read {
    branch: Option<String>,
    changed: usize,
    /// Commits ahead of the upstream, when the branch has one that exists.
    ahead: Option<usize>,
}

fn read(text: &str) -> Read {
    let mut read = Read {
        branch: None,
        changed: 0,
        ahead: None,
    };
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            read.branch = (head != "(detached)").then(|| head.to_string());
        } else if let Some(counts) = line.strip_prefix("# branch.ab ") {
            read.ahead = counts
                .split_whitespace()
                .find_map(|word| word.strip_prefix('+'))
                .and_then(|ahead| ahead.parse().ok());
        } else if !line.starts_with('#') && !line.is_empty() {
            // One line for each changed file: ordinary (`1`), renamed or copied
            // (`2`), unmerged (`u`) and untracked (`?`).
            read.changed += 1;
        }
    }
    read
}

/// How many commits the folder's `HEAD` has that the branch the workspace is on
/// does not; none when that branch is unknown (detached) or git cannot say.
///
/// # Errors
/// As [`status`]: git could not be asked, or ran out of time.
fn beyond(folder: &Path, workspace: &Path, limit: Duration) -> Result<usize, WorktreeRefusal> {
    let own = run_within(workspace, &["branch", "--show-current"], limit)?;
    let base = String::from_utf8_lossy(&own.stdout).trim().to_string();
    if !own.status.success() || base.is_empty() {
        return Ok(0);
    }
    let counted = run_within(
        folder,
        &[
            "rev-list",
            "--count",
            &format!("refs/heads/{base}..HEAD"),
            "--",
        ],
        limit,
    )?;
    if !counted.status.success() {
        return Ok(0);
    }
    Ok(String::from_utf8_lossy(&counted.stdout)
        .trim()
        .parse()
        .unwrap_or(0))
}

#[cfg(test)]
mod tests;
