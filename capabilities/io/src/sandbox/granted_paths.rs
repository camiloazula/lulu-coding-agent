//! The paths a plan grants beyond the sources: a build's caches in `$HOME`,
//! the system's write folders, and a source's git folders.

use std::path::PathBuf;

/// Folders under `$HOME` a build writes, measured by running a build, `git`
/// and `npm` inside the sandbox (`docs/design/sandbox.md`, "Folders a build
/// writes"). Not `~/.cargo/bin` nor `~/.rustup`: a program written there runs
/// outside the sandbox later, which is the user's call (`!cmd`).
pub(crate) const HOME_CACHES: &[&str] = &[
    ".cargo/registry",
    ".cargo/git",
    ".npm",
    ".cache",
    #[cfg(target_os = "macos")]
    "Library/Caches",
    #[cfg(target_os = "macos")]
    "Library/Logs",
];

/// Folders outside `$HOME` every command may write: the temp folders.
#[cfg(target_os = "macos")]
pub(super) const SYSTEM_WRITE_DIRS: &[&str] = &["/tmp", "/private/tmp", "/dev"];
#[cfg(not(target_os = "macos"))]
pub(super) const SYSTEM_WRITE_DIRS: &[&str] = &["/tmp", "/dev/pts", "/dev/shm"];

/// Device files every command may write, where a folder grant is too wide.
#[cfg(target_os = "macos")]
pub(super) const SYSTEM_WRITE_FILES: &[&str] = &[];
#[cfg(not(target_os = "macos"))]
pub(super) const SYSTEM_WRITE_FILES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full"];

/// The parts of a git directory that make git run a program: its config
/// (`core.fsmonitor`, `core.hooksPath`, filters, aliases) and its hooks.
pub(super) const GIT_RUNS: &[&str] = &["config", "hooks"];

/// A path as the file system names it, or as given when it is not there.
pub(super) fn canonical(path: &std::path::Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The git directories behind `source`, each `(dir, writable)`: its own
/// `.git` folder (writable as part of the source), or, for a linked worktree
/// (`.git` is a file), its `gitdir` and the repository's common directory,
/// which lie outside the source and which git writes objects and refs to.
///
/// A `.git` file is text anyone can write, so it is trusted only when git's
/// own back-link agrees: the `gitdir` is `<common>/worktrees/<name>`, its
/// `commondir` names that `<common>`, a `.git` folder, and its `gitdir` file
/// names this very `.git` file. A command cannot make that link where it may
/// not already write (the repository is outside the sandbox), so a `.git`
/// file that points anywhere else grants nothing.
pub(super) fn git_dirs(source: &std::path::Path) -> Vec<(PathBuf, bool)> {
    let dot_git = source.join(".git");
    if dot_git.is_dir() {
        return vec![(dot_git, false)];
    }
    linked_worktree(&dot_git)
        .map(|(gitdir, common)| vec![(gitdir, true), (common, true)])
        .unwrap_or_default()
}

/// The `(gitdir, common)` a `.git` file names, when git's back-link agrees.
fn linked_worktree(dot_git: &std::path::Path) -> Option<(PathBuf, PathBuf)> {
    let text = std::fs::read_to_string(dot_git).ok()?;
    let named = text.lines().find_map(|line| line.strip_prefix("gitdir:"))?;
    let gitdir = dot_git.parent()?.join(named.trim()).canonicalize().ok()?;
    let worktrees = gitdir.parent()?;
    let common = worktrees.parent()?;
    let shaped = worktrees.file_name()? == "worktrees" && common.file_name()? == ".git";
    let commondir = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let named_common = gitdir.join(commondir.trim()).canonicalize().ok()?;
    let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    // Relative to the folder that holds it when the worktree was added with
    // relative paths (`extensions.relativeWorktrees`); absolute otherwise.
    let back = gitdir.join(back.trim()).canonicalize().ok()?;
    let linked = back == dot_git.canonicalize().ok()?;
    (shaped && named_common == common && common.is_dir() && linked)
        .then(|| (gitdir.clone(), common.to_path_buf()))
}

/// Each worktree's own config (`config.worktree`) of a common directory: it
/// can name a program too, once the repository allows it.
pub(super) fn worktree_configs(git_dir: &std::path::Path) -> Vec<PathBuf> {
    let mut configs = vec![git_dir.join("config.worktree")];
    if let Ok(entries) = std::fs::read_dir(git_dir.join("worktrees")) {
        for entry in entries.flatten() {
            configs.push(entry.path().join("config.worktree"));
        }
    }
    configs
}
