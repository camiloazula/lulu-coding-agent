//! Making, listing, renaming and removing a worktree, and the runs of `git` under them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use capabilities_core::program_path::no_window;
use capabilities_core::SessionMemory;

use super::{
    branch_for, folder_of, of_cwd, same_folder, valid_name, Worktree, WorktreeRefusal,
    BRANCH_PREFIX, EXCLUDE_LINE,
};
use crate::present;

// -- git ---------------------------------------------------------------------

/// What `git` printed on success, without its final newline.
pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String, WorktreeRefusal> {
    let output = run(dir, args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    } else {
        Err(WorktreeRefusal::Failed(reason(&output)))
    }
}

/// Whether `git` succeeded; its refusal to run is the only error.
fn git_ok(dir: &Path, args: &[&str]) -> Result<bool, WorktreeRefusal> {
    Ok(run(dir, args)?.status.success())
}

/// `git args` to run in `dir`.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        // A read that refreshes the index (`git status`) does not take the
        // repository's lock, so it never makes the person's own git wait.
        .env("GIT_OPTIONAL_LOCKS", "0")
        // lulu runs git on its own (the app's git state, every 20 s); a
        // repository's `core.fsmonitor` is a program, and lulu runs none of
        // a repository's programs.
        .args(["-c", "core.fsmonitor=false"])
        .args(args);
    no_window(&mut command);
    command
}

/// `current_dir` on a folder that is gone fails like a missing program does.
fn require_folder(dir: &Path) -> Result<(), WorktreeRefusal> {
    if dir.is_dir() {
        Ok(())
    } else {
        Err(WorktreeRefusal::Failed(present::worktree_folder_gone(
            &dir.to_string_lossy(),
        )))
    }
}

fn spawn_refusal(error: &std::io::Error) -> WorktreeRefusal {
    if error.kind() == std::io::ErrorKind::NotFound {
        WorktreeRefusal::NoGit
    } else {
        WorktreeRefusal::Failed(error.to_string())
    }
}

fn run(dir: &Path, args: &[&str]) -> Result<Output, WorktreeRefusal> {
    require_folder(dir)?;
    command(dir, args)
        .output()
        .map_err(|error| spawn_refusal(&error))
}

/// [`run`] that is stopped after `limit`: for what a frontend asks while the
/// person works, over a repository that may be slow or stuck (a network volume,
/// a hung filter). A run past the limit is killed and refused.
pub(super) fn run_within(
    dir: &Path,
    args: &[&str],
    limit: Duration,
) -> Result<Output, WorktreeRefusal> {
    require_folder(dir)?;
    match output_within(command(dir, args), limit) {
        Ok(Some(output)) => Ok(output),
        Ok(None) => Err(WorktreeRefusal::Failed(present::GIT_TOO_SLOW.to_string())),
        Err(error) => Err(spawn_refusal(&error)),
    }
}

/// What `command` printed, or none when it had not ended after `limit` (it is
/// killed and waited for). The pipes are read on threads of their own, so a
/// command that prints more than a pipe holds does not wait for a reader that
/// is not there.
pub(super) fn output_within(
    mut command: Command,
    limit: Duration,
) -> std::io::Result<Option<Output>> {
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

/// The first line git complained with.
fn reason(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("git failed");
    line.strip_prefix("fatal: ").unwrap_or(line).to_string()
}

/// The repository's own folder (`.git` of the main checkout), absolute.
fn common_dir(workspace: &Path) -> Result<PathBuf, WorktreeRefusal> {
    let found = run(
        workspace,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if !found.status.success() {
        return Err(WorktreeRefusal::NotARepository);
    }
    Ok(PathBuf::from(
        String::from_utf8_lossy(&found.stdout).trim().to_string(),
    ))
}

/// Make sure the repository ignores `.lulu/`, writing it to its exclude file
/// (never to a file the project tracks) when it does not already.
fn ensure_ignored(workspace: &Path, common: &Path) -> Result<(), WorktreeRefusal> {
    let probe = folder_of(Path::new(""), "probe");
    let probe = probe.to_string_lossy();
    if git_ok(workspace, &["check-ignore", "-q", &probe])? {
        return Ok(());
    }
    let file = common.join("info").join("exclude");
    let io =
        |error: std::io::Error| WorktreeRefusal::Failed(format!("{}: {error}", file.display()));
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(EXCLUDE_LINE);
    text.push('\n');
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&file, text).map_err(io)
}

// -- making, listing, removing -------------------------------------------------

/// Make the worktree `name` of `workspace`: `git worktree add -b lulu/<name>
/// <workspace>/.lulu/worktrees/<name> HEAD`, then writing `.lulu/` to the
/// repository's exclude file if it does not ignore it.
///
/// # Errors
/// [`WorktreeRefusal::NoGit`] without git, [`WorktreeRefusal::NotARepository`] outside one,
/// [`WorktreeRefusal::Exists`] when the folder is there, [`WorktreeRefusal::NoCommit`] in a
/// repository with no commit, [`WorktreeRefusal::Failed`] with git's own words
/// otherwise.
pub fn add(workspace: &Path, name: &str) -> Result<Worktree, WorktreeRefusal> {
    if !valid_name(name) {
        return Err(WorktreeRefusal::Failed(format!(
            "`{name}` is not a usable name"
        )));
    }
    let common = common_dir(workspace)?;
    let folder = folder_of(workspace, name);
    if folder.exists() {
        return Err(WorktreeRefusal::Exists(name.to_string()));
    }
    if !git_ok(workspace, &["rev-parse", "--verify", "-q", "HEAD"])? {
        return Err(WorktreeRefusal::NoCommit);
    }
    let branch = branch_for(name);
    git(
        workspace,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &branch,
            &folder.to_string_lossy(),
            "HEAD",
        ],
    )?;
    // Written once the worktree is made, so a refusal leaves the repository as
    // it was. Failing to write it only leaves the worktrees showing as
    // untracked files, which is not worth undoing the worktree for.
    if let Err(refusal) = ensure_ignored(workspace, &common) {
        tracing::warn!(%refusal, "the repository does not ignore .lulu/");
    }
    Ok(Worktree {
        name: name.to_string(),
        folder,
        branch: Some(branch),
    })
}

/// The worktrees of `workspace`: those git lists under
/// `<workspace>/.lulu/worktrees/`, in the order it lists them. Empty outside a
/// repository or without git.
#[must_use]
pub fn list(workspace: &Path) -> Vec<Worktree> {
    let Ok(listing) = git(workspace, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    let root = dunce::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut found = Vec::new();
    for block in listing.split("\n\n") {
        let mut folder = None;
        let mut branch = None;
        for line in block.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                folder = Some(PathBuf::from(path));
            } else if let Some(name) = line.strip_prefix("branch refs/heads/") {
                branch = Some(name.to_string());
            }
        }
        let Some(folder) = folder else {
            continue;
        };
        if let Some((owner, name)) = of_cwd(&folder) {
            if owner == root && folder == folder_of(&root, &name) {
                found.push(Worktree {
                    name,
                    folder,
                    branch,
                });
            }
        }
    }
    found
}

/// Remove the worktree `name` of `workspace`: its folder and git's record of
/// it, never its branch. Without `force` a worktree with uncommitted changes
/// is refused; `force` removes it with them. A folder that is gone already
/// only has git's record dropped.
///
/// # Errors
/// [`WorktreeRefusal::Failed`] with git's words, or [`WorktreeRefusal::NoGit`].
pub fn remove(workspace: &Path, name: &str, force: bool) -> Result<(), WorktreeRefusal> {
    if !valid_name(name) {
        return Err(WorktreeRefusal::Failed(format!(
            "`{name}` is not a usable name"
        )));
    }
    let folder = folder_of(workspace, name);
    if !folder.exists() {
        git(workspace, &["worktree", "prune"])?;
        return Ok(());
    }
    let folder = folder.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&folder);
    git(workspace, &args).map(|_| ())
}

/// The branch the worktree `name` is on now; none when it is detached or the
/// folder is not a worktree.
#[must_use]
pub fn current_branch(workspace: &Path, name: &str) -> Option<String> {
    let current = git(&folder_of(workspace, name), &["branch", "--show-current"]).ok()?;
    (!current.is_empty()).then_some(current)
}

// -- the branch follows the title --------------------------------------------

/// How many commits `branch` has that no other branch has: the work that
/// exists nowhere else.
fn own_commits(dir: &Path, branch: &str) -> Result<usize, WorktreeRefusal> {
    let count = git(
        dir,
        &[
            "rev-list",
            "--count",
            branch,
            "--not",
            &format!("--exclude={branch}"),
            "--branches",
            "--remotes",
        ],
    )?;
    Ok(count.parse().unwrap_or(0))
}

/// Whether `branch` has a remote-tracking branch of its name or an upstream.
fn pushed(dir: &Path, branch: &str) -> Result<bool, WorktreeRefusal> {
    let tracking = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("refs/remotes/*/{branch}"),
        ],
    )?;
    Ok(!tracking.is_empty()
        || git_ok(
            dir,
            &["config", "--get", &format!("branch.{branch}.remote")],
        )?)
}

/// Rename the branch of the worktree `name` to `lulu/<slug>` (`slug` is the
/// title's, [`slug`](super::slug)) and say the new name. Allowed while the branch is one
/// this module made, has no commit of its own and is not pushed: the work, if
/// there were any, would no longer be where the person left it. The same
/// name is a no-op.
///
/// # Errors
/// The [`WorktreeRefusal`] that says why the branch stays as it is.
pub fn rename_branch(workspace: &Path, name: &str, slug: &str) -> Result<String, WorktreeRefusal> {
    if !valid_name(slug) {
        return Err(WorktreeRefusal::NoName);
    }
    let folder = folder_of(workspace, name);
    let current = git(&folder, &["branch", "--show-current"])?;
    if !current.starts_with(BRANCH_PREFIX) {
        return Err(WorktreeRefusal::NotOurs(current));
    }
    let target = branch_for(slug);
    if target == current {
        return Ok(target);
    }
    if own_commits(&folder, &current)? > 0 {
        return Err(WorktreeRefusal::HasCommits(current));
    }
    if pushed(&folder, &current)? {
        return Err(WorktreeRefusal::Pushed(current));
    }
    if git_ok(
        &folder,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{target}"),
        ],
    )? {
        return Err(WorktreeRefusal::Taken(target));
    }
    git(&folder, &["branch", "-m", &current, &target])?;
    Ok(target)
}

// -- leaving -------------------------------------------------------------------

/// The lines of `git status` for the worktree `name`: what is changed and not
/// committed, untracked files included, whatever the person's git config says
/// (`status.showUntrackedFiles`, submodule settings). Empty when it is clean.
/// Files git ignores are not in it: removing the worktree takes them too.
///
/// # Errors
/// [`WorktreeRefusal::Failed`] when the folder is not a worktree.
pub fn changes(workspace: &Path, name: &str) -> Result<Vec<String>, WorktreeRefusal> {
    let status = git(
        &folder_of(workspace, name),
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    Ok(status.lines().map(str::to_string).collect())
}

/// Whether another session works in the worktree `name` of `workspace`: a
/// saved session, not archived and not `except`, whose folder is in it. The
/// open sessions of a window are the window's to add: it knows them before
/// they are saved.
pub async fn used_elsewhere(
    memory: &dyn SessionMemory,
    workspace: &Path,
    name: &str,
    except: &[String],
) -> bool {
    memory
        .list_sessions(usize::MAX)
        .await
        .into_iter()
        .any(|meta| {
            !meta.archived
                && !except.contains(&meta.id)
                && of_cwd(Path::new(&meta.cwd))
                    .is_some_and(|(owner, found)| found == name && same_folder(&owner, workspace))
        })
}
