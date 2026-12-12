//! A session in a worktree of its own, decided once for every frontend that
//! offers one (the app's New session in a worktree, the terminal's
//! `lulu --worktree`): the checkout under `<workspace>/.lulu/worktrees/<name>`
//! on a branch `lulu/<name>`, the branch's rename from the session's title,
//! and what leaving the worktree needs to ask.
//!
//! Two sessions in one folder edit the same files; a worktree is the unit of
//! parallel work (`docs/design/app.md` §7, `docs/design/sessions.md`). The
//! session's `cwd` is the worktree, so the memory capability lists it under
//! that path and [`workspace_of`] says which workspace it belongs to. Nothing
//! here asks a model: the title is what the branch is about.
//!
//! Every function runs `git` and blocks: a caller on an async runtime asks
//! from a blocking thread.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use capabilities_core::SessionMemory;

use crate::present;

mod git;
mod status;

pub use git::{add, changes, current_branch, list, remove, rename_branch, used_elsewhere};
use git::{reason, run};
pub use status::{status, Standing, Status};

/// The folders under a workspace that hold its worktrees, in order.
const FOLDERS: [&str; 2] = [".lulu", "worktrees"];
/// What a branch this module makes begins with.
const BRANCH_PREFIX: &str = "lulu/";
/// The line the repository's exclude file gets, so that the worktrees are
/// never untracked files of the workspace.
const EXCLUDE_LINE: &str = ".lulu/";
/// The most characters of a title a branch name keeps.
const SLUG_MAX: usize = 40;
/// The characters of a fresh session's name.
const NAME_LEN: usize = 8;

/// A worktree of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// Its folder's name under `.lulu/worktrees`: what [`remove`] and
    /// [`rename_branch`] take.
    pub name: String,
    pub folder: PathBuf,
    /// The branch it is on; none when `HEAD` is detached.
    pub branch: Option<String>,
}

/// Why something was not done. The words are [`Self::words`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// `git` is not installed (or not on the path).
    NoGit,
    /// The folder is not in a git repository.
    NotARepository,
    /// The repository has no commit yet, so there is no `HEAD` to start from.
    NoCommit,
    /// A worktree of this name is already there.
    Exists(String),
    /// The branch is not one this module made (`lulu/…`): somebody switched it.
    NotOurs(String),
    /// The branch has a commit of its own, so renaming it would hide work.
    HasCommits(String),
    /// The branch was pushed, so renaming it would leave the remote's behind.
    Pushed(String),
    /// A branch of the new name is there already.
    Taken(String),
    /// The title has nothing a branch name can be made of.
    NoName,
    /// `git` said no, for this reason.
    Failed(String),
}

impl Refusal {
    /// The words of the refusal, for a notice.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::NoGit => present::WORKTREE_NO_GIT.to_string(),
            Self::NotARepository => present::WORKTREE_NOT_A_REPOSITORY.to_string(),
            Self::NoCommit => present::WORKTREE_NO_COMMIT.to_string(),
            Self::Exists(name) => present::worktree_exists(name),
            Self::NotOurs(branch) => present::worktree_not_ours(branch),
            Self::HasCommits(branch) => present::worktree_has_commits(branch),
            Self::Pushed(branch) => present::worktree_pushed(branch),
            Self::Taken(branch) => present::worktree_taken(branch),
            Self::NoName => present::WORKTREE_NO_NAME.to_string(),
            Self::Failed(why) => present::worktree_failed(why),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words())
    }
}

impl std::error::Error for Refusal {}

/// What leaving a session's worktree (archiving or deleting the session, or
/// closing one that never saved anything) comes to, before anything is done:
/// the one rule every frontend follows ([`plan`]). The worktree goes at once
/// when nothing is lost and nobody else is in it, else once the person says.
/// The branch is kept either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Clean: nothing is lost by removing the folder (the branch keeps every
    /// commit).
    Remove,
    /// Files changed and not committed: the lines of `git status`, which
    /// removing the worktree would lose. Ask.
    Ask(Vec<String>),
    /// Another session still works in this worktree: it stays, whatever it
    /// holds.
    InUse,
    /// The folder is gone already: only git's record of it is left.
    Gone,
    /// `git` could not say.
    Failed(Refusal),
}

/// What leaving a worktree did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The worktree is removed, its branch (here) kept. `asked`: the person
    /// was asked, so it is said; a silent removal is not.
    Removed { branch: Option<String>, asked: bool },
    /// Left where it is with this many files not committed: the person said
    /// keep, or a batch does not ask.
    Kept(usize),
    /// Left where it is: another session works in it.
    InUse,
    /// There was no folder; git's record of it is pruned.
    Gone,
    /// Not done, for this reason.
    Failed(Refusal),
}

impl Outcome {
    /// The words to say, when something is to be said: that a removal the
    /// person was asked about is done, that another session keeps the
    /// worktree, or why it failed. A silent removal, a gone folder and the
    /// person's own Keep say nothing.
    #[must_use]
    pub fn words(&self) -> Option<String> {
        match self {
            Self::Removed {
                branch,
                asked: true,
            } => Some(present::worktree_removed(branch.as_deref())),
            Self::InUse => Some(present::WORKTREE_IN_USE.to_string()),
            Self::Failed(refusal) => Some(refusal.words()),
            Self::Removed { asked: false, .. } | Self::Kept(_) | Self::Gone => None,
        }
    }
}

/// One line for what a batch of [`leave`]s did: how many worktrees were kept
/// with files not committed, how many because another session works in them,
/// and the first thing that failed. `None` when nothing is to be said.
#[must_use]
pub fn summary(outcomes: &[Outcome]) -> Option<String> {
    let kept = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Outcome::Kept(_)))
        .count();
    let in_use = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Outcome::InUse))
        .count();
    let failed = outcomes.iter().find_map(|outcome| match outcome {
        Outcome::Failed(refusal) => Some(refusal.words()),
        _ => None,
    });
    let parts: Vec<String> = [
        (kept > 0).then(|| present::worktrees_kept(kept)),
        (in_use > 0).then(|| present::worktrees_in_use(in_use)),
        failed,
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// How [`leave`] settles a worktree that has files not committed.
pub enum Answer<'a> {
    /// Ask the person: `true` removes the worktree with its files.
    Ask(&'a mut dyn FnMut(&[String]) -> bool),
    /// Do not ask (a batch): keep it.
    Keep,
}

// -- names and paths ---------------------------------------------------------

/// A name for a session's worktree not used yet: eight characters, the short
/// form of an id.
#[must_use]
pub fn fresh_name() -> String {
    let mut id = uuid::Uuid::new_v4().simple().to_string();
    id.truncate(NAME_LEN);
    id
}

/// The folder of the worktree `name` of `workspace`.
#[must_use]
pub fn folder_of(workspace: &Path, name: &str) -> PathBuf {
    let mut folder = workspace.to_path_buf();
    folder.extend(FOLDERS);
    folder.push(name);
    folder
}

/// The branch the worktree `name` starts on.
#[must_use]
pub fn branch_for(name: &str) -> String {
    format!("{BRANCH_PREFIX}{name}")
}

/// The workspace and the worktree's name for a session that ran in `cwd`: the
/// path has `.lulu/worktrees/<name>` in it, the workspace is what comes before
/// and the name is what comes after, whether `cwd` is the worktree's root or a
/// folder in it. The last such place wins, so a worktree of a worktree belongs
/// to the one it was made from. Nothing is read from disk, so a worktree whose
/// folder is gone is found too.
#[must_use]
pub fn of_cwd(cwd: &Path) -> Option<(PathBuf, String)> {
    let parts: Vec<Component> = cwd.components().collect();
    let at = parts.windows(3).rposition(|window| {
        window[0].as_os_str() == FOLDERS[0] && window[1].as_os_str() == FOLDERS[1]
    })?;
    if !matches!(parts[at + 2], Component::Normal(_)) {
        return None;
    }
    let name = parts[at + 2].as_os_str().to_str()?.to_string();
    let workspace: PathBuf = parts[..at].iter().collect();
    (!workspace.as_os_str().is_empty()).then_some((workspace, name))
}

/// Whether a session that ran in `cwd` belongs to `workspace`: it ran in a
/// worktree under `<workspace>/.lulu/worktrees/`. The folders are compared as
/// the file system names them where it can.
#[must_use]
pub fn belongs_to(cwd: &Path, workspace: &Path) -> bool {
    of_cwd(cwd).is_some_and(|(owner, _)| same_folder(&owner, workspace))
}

/// Whether `a` and `b` are one folder: compared as the file system names them
/// where both can be resolved (`/var/...` and `/private/var/...` on macOS are
/// one), as written where either cannot (a folder that is gone).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// A branch name made from a session's title: its words in lower case joined
/// by `-`, letters and digits only, at most [`SLUG_MAX`] characters. `None`
/// when the title has none (a title in an alphabet git would have to quote).
#[must_use]
pub fn slug(title: &str) -> Option<String> {
    let mut out = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(SLUG_MAX);
    let out = out.trim_matches('-');
    (!out.is_empty()).then(|| out.to_string())
}

/// Whether `name` can be a worktree's folder and a branch's tail: letters,
/// digits, `-` and `_`, and nothing else.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

// -- git ---------------------------------------------------------------------

/// What `git` printed on success, without its final newline.
fn git(dir: &Path, args: &[&str]) -> Result<String, Refusal> {
    let output = run(dir, args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    } else {
        Err(Refusal::Failed(reason(&output)))
    }
}

/// Whether `git` succeeded; its refusal to run is the only error.
fn git_ok(dir: &Path, args: &[&str]) -> Result<bool, Refusal> {
    Ok(run(dir, args)?.status.success())
}

/// What `command` printed, or none when it had not ended after `limit` (it is
/// killed and waited for). The pipes are read on threads of their own, so a
/// command that prints more than a pipe holds does not wait for a reader that
/// is not there.
fn output_within(mut command: Command, limit: Duration) -> std::io::Result<Option<Output>> {
    fn drain(
        pipe: Option<impl std::io::Read + Send + 'static>,
    ) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(Output {
                status,
                stdout: stdout.join().unwrap_or_default(),
                stderr: stderr.join().unwrap_or_default(),
            }));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What leaving the worktree `name` of `workspace` comes to. `in_use`: another
/// session works in it ([`used_elsewhere`], and the open sessions the caller
/// knows). It decides nothing is removed under that session; then a gone
/// folder; then whether anything would be lost: removing a clean worktree
/// loses nothing, since its branch is kept with every commit on it, and only
/// files changed and not committed are lost.
#[must_use]
pub fn plan(workspace: &Path, name: &str, in_use: bool) -> Plan {
    if in_use {
        return Plan::InUse;
    }
    if !folder_of(workspace, name).exists() {
        return Plan::Gone;
    }
    match changes(workspace, name) {
        Ok(lines) if lines.is_empty() => Plan::Remove,
        Ok(lines) => Plan::Ask(lines),
        Err(refusal) => Plan::Failed(refusal),
    }
}

/// A worktree a deleted session ran in, and what leaving it comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaving {
    pub workspace: PathBuf,
    pub name: String,
    pub plan: Plan,
}

/// What deleting a session that ran in `cwd` comes to for its worktree: none
/// when `cwd` is not in one ([`of_cwd`]), else [`plan`] for it. The worktree is
/// in use when a folder the caller works in (`working_in`: the terminal's own
/// folder, the editor's open threads) is in it, or another saved session
/// ([`used_elsewhere`]) is. `git` runs on a blocking thread.
pub async fn leaving(
    memory: &dyn SessionMemory,
    cwd: &Path,
    working_in: &[PathBuf],
) -> Option<Leaving> {
    let (workspace, name) = of_cwd(cwd)?;
    // A folder is the worktree's as it is spelled and as the file system
    // names it: a link into the worktree is, and so is a worktree whose
    // `.lulu` is itself a link.
    let here = working_in.iter().any(|folder| {
        std::iter::once(folder.clone())
            .chain(folder.canonicalize().ok())
            .any(|folder| {
                of_cwd(&folder)
                    .is_some_and(|(owner, found)| found == name && same_folder(&owner, &workspace))
            })
    });
    let in_use = here || used_elsewhere(memory, &workspace, &name, &[]).await;
    let (planned_in, planned_name) = (workspace.clone(), name.clone());
    let plan = tokio::task::spawn_blocking(move || plan(&planned_in, &planned_name, in_use))
        .await
        .unwrap_or_else(|failed| Plan::Failed(Refusal::Failed(failed.to_string())));
    Some(Leaving {
        workspace,
        name,
        plan,
    })
}

/// Remove the worktree `name`, with its uncommitted files when `force`; its
/// branch stays. `asked` says whether the person was asked, which decides
/// whether the [`Outcome`] has words.
#[must_use]
pub fn discard(workspace: &Path, name: &str, force: bool, asked: bool) -> Outcome {
    let branch = current_branch(workspace, name);
    match remove(workspace, name, force) {
        Ok(()) => Outcome::Removed { branch, asked },
        Err(refusal) => Outcome::Failed(refusal),
    }
}

/// Leave the worktree `name`: the one rule the terminal and the app share.
/// Another session in it keeps it; a gone folder has git's record pruned; a
/// clean worktree is removed without a word; one with files not committed is
/// removed only if `answer` says so, and kept with its files otherwise. The
/// branch is kept in every case.
pub fn leave(workspace: &Path, name: &str, in_use: bool, answer: Answer<'_>) -> Outcome {
    match plan(workspace, name, in_use) {
        Plan::Remove => discard(workspace, name, false, false),
        Plan::Ask(lines) => {
            let remove = match answer {
                Answer::Ask(ask) => ask(&lines),
                Answer::Keep => false,
            };
            if remove {
                discard(workspace, name, true, true)
            } else {
                Outcome::Kept(lines.len())
            }
        }
        Plan::InUse => Outcome::InUse,
        Plan::Gone => {
            let _ = remove(workspace, name, false);
            Outcome::Gone
        }
        Plan::Failed(refusal) => Outcome::Failed(refusal),
    }
}

/// A worktree made for a session that never saved anything (it was closed
/// empty, or its agent did not start): nothing in it is anyone's, so a clean
/// one goes, its branch with it, since the branch has no commit of its own;
/// `git branch -d` refuses a branch that has one. A worktree the person
/// touched by hand is kept and counted ([`Outcome::Kept`]).
pub fn abandon(workspace: &Path, name: &str, in_use: bool) -> Outcome {
    let outcome = leave(workspace, name, in_use, Answer::Keep);
    if matches!(outcome, Outcome::Removed { .. }) {
        let _ = git(workspace, &["branch", "-d", &branch_for(name)]);
    }
    outcome
}

#[cfg(test)]
mod tests;
