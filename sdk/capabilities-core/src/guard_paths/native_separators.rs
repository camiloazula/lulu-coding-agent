//! A path as a person or an editor on this platform is shown it.

use std::path::{Path, PathBuf};

/// `path` with `\` throughout on Windows, whichever separator it was given in:
/// a tool spells a path with `/`. Elsewhere `path` is kept as it is.
#[must_use]
pub fn native_separators(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.components().collect()
    } else {
        path.to_path_buf()
    }
}
