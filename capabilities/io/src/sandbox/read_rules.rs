//! What a plan hides from reads: the secrets under `$HOME`, the links a
//! command could have planted, and the folders read around them.

use std::path::PathBuf;

use capabilities_core::sandbox::HIDDEN_IN_HOME;

use super::{canonical, LaunchError, PlanInput};

/// The first link on the way to `path` (the path itself included) that is
/// not the system's: any link not owned by root, which a command could have
/// made in this run or in an earlier approved one. The system's own links
/// (`/tmp`, `/var`, `/etc` on macOS) are root's. A user's own dotfile links
/// are refused too, which fails safe: the approval runs without the grant.
pub(super) fn planted_link(path: &std::path::Path) -> Option<PathBuf> {
    let mut walked = PathBuf::new();
    for part in path.components() {
        walked.push(part);
        let Ok(meta) = std::fs::symlink_metadata(&walked) else {
            continue;
        };
        if meta.file_type().is_symlink() && !owned_by_root(&meta) {
            return Some(walked);
        }
    }
    None
}

#[cfg(unix)]
fn owned_by_root(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    meta.uid() == 0
}

#[cfg(not(unix))]
fn owned_by_root(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Files inside a hidden folder a command still reads: what `ssh` checks a
/// server against and how it reaches it, so `git push` over SSH works (the
/// key itself is the agent's, through `SSH_AUTH_SOCK`).
pub(crate) const READABLE_IN_HOME: &[&str] =
    &[".ssh/known_hosts", ".ssh/known_hosts2", ".ssh/config"];

/// The most read rules a Linux plan lists before it refuses: the reads of a
/// disk without its hidden paths are one per entry beside them.
pub(super) const MAX_READ_RULES: usize = 1_000;

/// The hidden paths and the readable files inside them, for `input`'s home,
/// and the Lulu home, which holds lulu's own keys and sessions.
pub(super) fn hidden_paths(input: &PlanInput<'_>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut hidden: Vec<PathBuf> = Vec::new();
    let mut readable = Vec::new();
    let push = |hidden: &mut Vec<PathBuf>, path: PathBuf| {
        // Both spellings: as named, and where a link sends it (Landlock
        // compares where it lands; `~/.ssh -> /data/keys` must hide the keys).
        for spelling in [path.clone(), canonical(&path)] {
            if spelling.is_absolute() && !hidden.contains(&spelling) {
                hidden.push(spelling);
            }
        }
    };
    // `$HOME` and the account's own home, which differ under a tool that sets
    // `HOME` elsewhere: the real keys are the account's.
    let homes = [input.home.clone(), input.account_home.clone()];
    for home in homes
        .into_iter()
        .flatten()
        .filter(|home| home.is_absolute())
    {
        let home = canonical(&home);
        for path in HIDDEN_IN_HOME {
            push(&mut hidden, home.join(path));
        }
        for path in READABLE_IN_HOME {
            let path = home.join(path);
            // A plain file only: a link named `known_hosts` could point at a key.
            let plain =
                std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file());
            if plain && !readable.contains(&path) {
                readable.push(path);
            }
        }
    }
    if let Some(lulu_home) = &input.lulu_home {
        push(&mut hidden, lulu_home.clone());
    }
    (hidden, readable)
}

/// What a command may read of `root` with `hidden` left out: every folder
/// and file under it that holds no hidden path, as few as cover it, plus the
/// `readable` files. A folder that holds one is split into its entries, down
/// to the hidden path, which is skipped. A folder created later beside a
/// hidden path is not readable; that is accepted.
///
/// # Errors
/// When the list would pass [`MAX_READ_RULES`].
pub(crate) fn reads_without(
    root: &std::path::Path,
    hidden: &[PathBuf],
    readable: &[PathBuf],
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), LaunchError> {
    let mut dirs = Vec::new();
    let mut files: Vec<PathBuf> = readable.to_vec();
    let mut stack = vec![root.to_path_buf()];
    // A link back to a folder already walked (`~/me -> ~`) is walked once.
    let mut walked: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if !walked.insert(canonical(&dir)) {
            continue;
        }
        let entries = std::fs::read_dir(&dir).map_err(|error| LaunchError::Unlistable {
            dir: dir.clone(),
            error,
        })?;
        for entry in entries.flatten() {
            let path = entry.path();
            // Where the entry lands, a link followed: `/bin -> usr/bin`.
            let landed = dunce::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if hidden.contains(&path) || hidden.contains(&landed) {
                continue;
            }
            let holds_hidden = hidden
                .iter()
                .any(|hidden| hidden.starts_with(&path) || hidden.starts_with(&landed));
            let inside_hidden = hidden.iter().any(|hidden| landed.starts_with(hidden));
            if inside_hidden {
                continue;
            }
            let file_type = entry.file_type().ok();
            let is_link = file_type.is_some_and(|kind| kind.is_symlink());
            let is_dir = if is_link {
                landed.is_dir()
            } else {
                file_type.is_some_and(|kind| kind.is_dir())
            };
            if holds_hidden && is_dir {
                // Walk where it lands, so its entries are named as they are.
                stack.push(landed);
            } else if is_dir {
                dirs.push(path);
            } else if landed.is_file() {
                files.push(path);
            }
            if dirs.len() + files.len() > MAX_READ_RULES {
                return Err(LaunchError::TooManyReads);
            }
        }
    }
    Ok((dirs, files))
}
