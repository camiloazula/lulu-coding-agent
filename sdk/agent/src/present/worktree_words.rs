//! The words for a session's worktree: creating, keeping and removing it.

/// A worktree was asked for and `git` is not installed.
pub const WORKTREE_NO_GIT: &str = "A worktree needs git, and git was not found.";

/// A read of a folder's git state ran past its time and was stopped.
pub const GIT_TOO_SLOW: &str = "git took too long and was stopped.";

/// A worktree was asked for in a folder that is not in a git repository.
pub const WORKTREE_NOT_A_REPOSITORY: &str =
    "A worktree needs a git repository; this folder is not in one.";

/// A worktree was asked for in a repository with no commit: there is no
/// `HEAD` to start from.
pub const WORKTREE_NO_COMMIT: &str =
    "A worktree starts from a commit, and this repository has none yet.";

/// A session leaves its worktree and another session still works in it.
pub const WORKTREE_IN_USE: &str = "The worktree stays: another session still works in it.";

/// A worktree's folder is gone, so `git` cannot be asked anything in it.
#[must_use]
pub fn worktree_folder_gone(folder: &str) -> String {
    format!("{folder} is gone.")
}

/// `2 worktrees with uncommitted files kept`: what a batch of leavings did not
/// remove, because it does not ask.
#[must_use]
pub fn worktrees_kept(count: usize) -> String {
    match count {
        1 => "1 worktree with uncommitted files kept".to_string(),
        n => format!("{n} worktrees with uncommitted files kept"),
    }
}

/// `2 worktrees kept: other sessions work in them`.
#[must_use]
pub fn worktrees_in_use(count: usize) -> String {
    match count {
        1 => "1 worktree kept: another session works in it".to_string(),
        n => format!("{n} worktrees kept: other sessions work in them"),
    }
}

/// The terminal's question about a deleted session's worktree that has files
/// not committed (`enter` deletes it, `esc` keeps it): `Delete the worktree of
/// 3fa2c1?`
#[must_use]
pub fn worktree_delete_question(session_id: &str) -> String {
    format!("Delete the worktree of {session_id}?")
}

/// The title has nothing a branch can be named after.
pub const WORKTREE_NO_NAME: &str = "The title has no letters or digits to name a branch with.";

/// A worktree of this name is there already.
#[must_use]
pub fn worktree_exists(name: &str) -> String {
    format!("A worktree named {name} is there already.")
}

/// The branch of a session's worktree is not one lulu made, so it keeps its
/// name.
#[must_use]
pub fn worktree_not_ours(branch: &str) -> String {
    format!("The worktree is on {branch}, which lulu did not make; the branch keeps its name.")
}

/// The branch has commits of its own, so it keeps its name.
#[must_use]
pub fn worktree_has_commits(branch: &str) -> String {
    format!("{branch} has commits of its own; the branch keeps its name.")
}

/// The branch was pushed, so it keeps its name.
#[must_use]
pub fn worktree_pushed(branch: &str) -> String {
    format!("{branch} was pushed; the branch keeps its name.")
}

/// A branch of the name the title would give is there already.
#[must_use]
pub fn worktree_taken(branch: &str) -> String {
    format!("A branch named {branch} is there already; the worktree's keeps its name.")
}

/// `git` could not make, rename or remove a worktree, for `why`.
#[must_use]
pub fn worktree_failed(why: &str) -> String {
    format!("Worktree failed: {why}")
}

/// A `!cmd` was typed in a session whose folder is gone: nothing ran.
#[must_use]
pub fn shell_folder_gone(folder: &str) -> String {
    format!("The folder of this session is gone ({folder}); the command was not run.")
}

/// A saved session ran in a worktree whose folder is gone: it runs in the
/// project's folder now.
#[must_use]
pub fn worktree_gone(folder: &str) -> String {
    format!("The worktree of this session is gone ({folder}); it runs in the project's folder.")
}

/// A session's worktree was removed; its branch stays.
#[must_use]
pub fn worktree_removed(branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("Removed the worktree; {branch} is kept."),
        None => "Removed the worktree.".to_string(),
    }
}

/// What a worktree with uncommitted changes asks before it goes, under the
/// ask's title: the files (`lines` are `git status --porcelain`'s, the first
/// few named) and that the branch is kept.
#[must_use]
pub fn worktree_uncommitted(lines: &[String]) -> String {
    const NAMED: usize = 3;
    let names: Vec<&str> = lines
        .iter()
        .take(NAMED)
        .map(|line| line.get(3..).unwrap_or(line).trim())
        .collect();
    let tail = match lines.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Uncommitted: {}{tail}. Remove deletes them; the branch is kept.",
        names.join(", ")
    )
}
