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
use super::Refusal;

/// The longest a read of one folder may take.
const LIMIT: Duration = Duration::from_secs(5);

/// Where a folder stands with git (see [`status`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The branch it is on; none when `HEAD` is detached.
    pub branch: Option<String>,
    /// Files changed and not committed, untracked ones included.
    pub changed: usize,
    /// Commits the branch has that its upstream does not or, with no
    /// upstream, that the workspace's own branch does not.
    pub ahead: usize,
}

/// How a [`Status`] reads at a glance: one state, uncommitted changes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Nothing uncommitted and nothing to push.
    Clean,
    /// Something is changed and not committed.
    Dirty,
    /// Committed everything, and some commits are not pushed.
    Ahead,
}

impl Status {
    /// The state the folder is in: a change not committed outranks commits not
    /// pushed, which only count once the folder is clean.
    #[must_use]
    pub const fn standing(&self) -> Standing {
        if self.changed > 0 {
            Standing::Dirty
        } else if self.ahead > 0 {
            Standing::Ahead
        } else {
            Standing::Clean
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
/// [`Refusal::NoGit`], or [`Refusal::Failed`] for a read that ran past its time.
pub fn status(folder: &Path, workspace: Option<&Path>) -> Result<Option<Status>, Refusal> {
    status_within(folder, workspace, LIMIT)
}

fn status_within(
    folder: &Path,
    workspace: Option<&Path>,
    limit: Duration,
) -> Result<Option<Status>, Refusal> {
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
    Ok(Some(Status {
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
fn beyond(folder: &Path, workspace: &Path, limit: Duration) -> Result<usize, Refusal> {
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
mod tests {
    use super::*;

    /// A command that ends after `limit` is killed and says it did not end;
    /// one that ends in time is read whole.
    #[cfg(unix)]
    #[test]
    fn a_command_that_runs_past_its_limit_is_stopped() {
        use std::process::Command;
        use std::time::Instant;

        let started = Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("30");
        let stopped =
            super::super::manage::output_within(slow, Duration::from_millis(200)).unwrap();
        assert!(stopped.is_none(), "stopped, not waited for");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "killed at its limit, not at the end of the sleep"
        );

        let mut quick = Command::new("echo");
        quick.arg("done");
        let output = super::super::manage::output_within(quick, Duration::from_secs(10))
            .unwrap()
            .expect("it ended in time");
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "done");
    }

    #[test]
    fn a_missing_program_is_an_error_and_a_gone_folder_is_no_state() {
        let mut missing = std::process::Command::new("lulu-no-such-program");
        missing.arg("x");
        assert!(super::super::manage::output_within(missing, Duration::from_secs(1)).is_err());
        let gone = Path::new("/lulu/no/such/folder");
        assert_eq!(status_within(gone, None, Duration::from_secs(1)), Ok(None));
    }

    /// The lines git prints for `--porcelain=v2 --branch`, as the file's own
    /// docs list them: a header with the branch (and its upstream and counts),
    /// then one line for each changed file, whatever its kind.
    #[test]
    fn the_porcelain_text_gives_the_branch_the_counts_and_one_file_to_a_line() {
        let text = "# branch.oid 1234abcd\n\
            # branch.head main\n\
            # branch.upstream origin/main\n\
            # branch.ab +3 -1\n\
            1 .M N... 100644 100644 100644 aaa bbb src/a b.rs\n\
            2 R. N... 100644 100644 100644 aaa bbb R100 new name.rs\told name.rs\n\
            u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\n\
            ? notes with spaces.txt\n";
        assert_eq!(
            read(text),
            Read {
                branch: Some("main".to_string()),
                changed: 4,
                ahead: Some(3),
            }
        );
        // No commit yet: git says `(initial)`; nothing has an upstream.
        let fresh = "# branch.oid (initial)\n# branch.head main\n";
        assert_eq!(
            read(fresh),
            Read {
                branch: Some("main".to_string()),
                changed: 0,
                ahead: None,
            }
        );
        // Detached: no branch. An upstream that is gone has no counts.
        let detached = "# branch.oid abc\n# branch.head (detached)\n";
        assert_eq!(read(detached).branch, None);
        let gone = "# branch.oid abc\n# branch.head topic\n# branch.upstream origin/topic\n";
        assert_eq!(
            read(gone).ahead,
            None,
            "no counts for an upstream that is gone"
        );
    }
}
