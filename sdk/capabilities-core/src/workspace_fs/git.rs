//! What the walker and the workspace context need to know of a git
//! repository's layout: which repository a folder is in, whether a nested
//! folder is another checkout of it, and the two facts of `[core]` that say a
//! repository has no working tree of its own. Every read goes through this
//! module's no-follow helpers and is bounded; anything unreadable answers "not
//! known", which the callers treat as "not a worktree".

use std::io::Read as _;
use std::path::{Path, PathBuf};

use super::{metadata_nofollow, open_nofollow};

/// The most of a `.git` pointer or a `commondir` file that is read.
const POINTER_BYTES: u64 = 4096;

/// The most of a repository's `config` that is read.
const CONFIG_BYTES: u64 = 64 * 1024;

/// The text of the regular file at `path`, at most `limit` bytes. A symlink,
/// a FIFO, a folder or any read error is `None`: the file is checked as a
/// regular file before it is opened (a FIFO would block the open) and again on
/// the open handle.
fn read_regular_nofollow(path: &Path, limit: u64) -> Option<String> {
    if !metadata_nofollow(path, "git").ok()?.is_file() {
        return None;
    }
    let file = open_nofollow(path, true, false, false, false).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The folder a `.git` file names on its first line, `gitdir: <path>`, with a
/// relative path resolved against the folder holding the file. `None` when
/// `.git` is not a regular file or does not read like that.
fn gitdir_pointer(dot_git: &Path) -> Option<PathBuf> {
    let text = read_regular_nofollow(dot_git, POINTER_BYTES)?;
    let target = Path::new(text.lines().next()?.trim().strip_prefix("gitdir:")?.trim());
    if target.as_os_str().is_empty() {
        return None;
    }
    Some(match dot_git.parent() {
        Some(holder) if target.is_relative() => holder.join(target),
        _ => target.to_path_buf(),
    })
}

/// The common git directory of the repository a folder at `root` is in, or
/// `None` when a walk there should hide nothing: no repository, anything
/// unreadable, or a bare repository (it has no working tree, so what sits
/// beside its `worktrees` folder is not a duplicate of anything walked).
///
/// The nearest `.git` from `root` upwards (from its parent when `root` is a
/// file) decides. A folder is that repository's common git directory itself;
/// a `gitdir:` file names the git directory of a linked worktree, whose
/// `commondir` leads on to the common one, or of a submodule or a
/// `--separate-git-dir` checkout, which is its own.
pub(super) fn common_git_dir(root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let start = if root.is_dir() {
        Some(root.as_path())
    } else {
        root.parent()
    };
    for holder in start?.ancestors() {
        let dot_git = holder.join(".git");
        match std::fs::symlink_metadata(&dot_git) {
            Ok(meta) if meta.is_dir() => {
                let common = dot_git.canonicalize().ok()?;
                return (!git_core_config(&common).bare).then_some(common);
            }
            Ok(meta) if meta.is_file() => {
                let admin = gitdir_pointer(&dot_git)?.canonicalize().ok()?;
                return match read_regular_nofollow(&admin.join("commondir"), POINTER_BYTES) {
                    Some(text) => {
                        let common = Path::new(text.lines().next()?.trim());
                        if common.as_os_str().is_empty() {
                            return None;
                        }
                        admin.join(common).canonicalize().ok()
                    }
                    None => Some(admin),
                };
            }
            Ok(_) => return None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

/// Whether `dir` is a linked worktree of the repository whose common git
/// directory is `common`: its `.git` is a regular file `gitdir: <G>`, `<G>`
/// exists, and it is `<common>/worktrees/<name>`, which is where git puts
/// every linked worktree's admin folder. A pointer whose target is gone cannot
/// be shown to be this repository's and is not one.
pub(super) fn is_worktree_of(dir: &Path, common: &Path) -> bool {
    let Some(target) = gitdir_pointer(&dir.join(".git")) else {
        return false;
    };
    // Cheap test first: most folders with a `.git` file are not worktrees.
    if target.parent().and_then(Path::file_name) != Some("worktrees".as_ref()) {
        return false;
    }
    let Ok(admin) = target.canonicalize() else {
        return false;
    };
    let Some(worktrees) = admin.parent() else {
        return false;
    };
    worktrees.file_name() == Some("worktrees".as_ref()) && worktrees.parent() == Some(common)
}

/// What a repository's `config` says in its `[core]` section about having a
/// working tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GitCoreConfig {
    /// `bare` is true: `bare`, or `bare = true|yes|on|1` in any case.
    pub bare: bool,
    /// `worktree` is set: the working tree is somewhere other than beside the
    /// git directory.
    pub worktree: bool,
}

/// The facts of `[core]` in `<git_dir>/config` that say whether the folder
/// above `git_dir` is its checkout. Section and key names are
/// case-insensitive, `[core "x"]` is not `[core]`, `#` and `;` start comments,
/// a later `bare` overrides an earlier one, and includes are not followed.
/// An unreadable config is `bare = false, worktree = false`.
#[must_use]
pub fn git_core_config(git_dir: &Path) -> GitCoreConfig {
    let mut found = GitCoreConfig::default();
    let Some(text) = read_regular_nofollow(&git_dir.join("config"), CONFIG_BYTES) else {
        return found;
    };
    let mut in_core = false;
    for line in text.lines() {
        let mut rest = without_comment(line).trim();
        if let Some(header) = rest.strip_prefix('[') {
            let Some((name, after)) = header.split_once(']') else {
                in_core = false;
                continue;
            };
            in_core = name.eq_ignore_ascii_case("core");
            rest = after.trim();
        }
        if !in_core || rest.is_empty() {
            continue;
        }
        let (key, value) = match rest.split_once('=') {
            Some((key, value)) => (key.trim(), Some(value.trim().trim_matches('"'))),
            None => (rest, None),
        };
        if key.eq_ignore_ascii_case("bare") {
            found.bare = value.is_none_or(|value| {
                ["true", "yes", "on", "1"]
                    .iter()
                    .any(|truthy| value.eq_ignore_ascii_case(truthy))
            });
        } else if key.eq_ignore_ascii_case("worktree") {
            found.worktree = true;
        }
    }
    found
}

/// `line` up to the first `#` or `;` that is not inside double quotes.
fn without_comment(line: &str) -> &str {
    let mut quoted = false;
    for (at, ch) in line.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted => return &line[..at],
            _ => {}
        }
    }
    line
}
