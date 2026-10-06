//! Where `lulu` keeps its config, sessions and logs: `--home <PATH>`, else
//! `LULU_HOME`, else `~/.lulu`.
//!
//! The choice is the client's: it is made once, first thing in `main`, before
//! anything reads a location, and handed to the config crate's single seam
//! (`StorageDirs::set_lulu_home_override`). The SDK reads neither the flag nor
//! the environment. Only what lived under `~/.lulu` moves: the workspace's own
//! `.lulu/` (project config, offload) and the global skill roots stay where
//! they are, so a sandbox can still read the user's skills.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// The home the run asked for, absolute, or `None` for the default. `flag` is
/// `--home`, `env` the value of `LULU_HOME` (empty counts as unset), `cwd`
/// where relative paths start. An empty flag is an error.
pub(crate) fn requested(
    flag: Option<&Path>,
    env: Option<OsString>,
    cwd: &Path,
) -> Result<Option<PathBuf>, String> {
    let chosen = match flag {
        Some(path) if path.as_os_str().is_empty() => {
            return Err("--home needs a path".to_string());
        }
        Some(path) => Some(path.to_path_buf()),
        None => env.filter(|value| !value.is_empty()).map(PathBuf::from),
    };
    Ok(chosen.map(|path| absolute(&path, cwd)))
}

/// `path` made absolute against `cwd`, without touching the disk (it need not
/// exist) and with `.` and `..` folded lexically (a symlink in the path is not
/// resolved first, which differs from the OS only for `link/../x`).
fn absolute(path: &Path, cwd: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let mut folded = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other.as_os_str()),
        }
    }
    folded
}

/// Create `root` (owner-only, like `~/.lulu`) or find it usable: a clear error
/// when it is a file or cannot be created.
pub(crate) fn prepare(root: &Path) -> Result<(), String> {
    if root.exists() && !root.is_dir() {
        return Err(format!(
            "the Lulu home {} exists and is not a directory",
            root.display()
        ));
    }
    agent::StorageDirs::at(root)
        .create()
        .map_err(|error| format!("cannot use {} as the Lulu home: {error}", root.display()))
}

/// Choose the home for this process: resolve, create, set the config seam.
/// Called once, before any other location is read.
pub(crate) fn apply(flag: Option<&Path>) -> Result<(), String> {
    // A relative path needs the working directory; without one it is an error,
    // not a guess.
    let cwd = std::env::current_dir()
        .map_err(|error| format!("cannot read the working directory: {error}"))?;
    let Some(root) = requested(flag, std::env::var_os("LULU_HOME"), &cwd)? else {
        return Ok(());
    };
    prepare(&root)?;
    agent::StorageDirs::set_lulu_home_override(root).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
