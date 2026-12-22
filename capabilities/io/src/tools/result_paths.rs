//! How the search tools write the files and directories their results name.
//!
//! The engine finds a file relative to the directory it searched, which is the
//! only form it can know. The model never sees that form: it reads a path out
//! of a result and sends it to the next call, and the file tools start a
//! relative path at the primary workspace root. So every result writes a place
//! as the path those tools take (`capabilities_core::workspace_fs::ToolSpelling`):
//! relative to the primary root when the place is under it, absolute otherwise.
//! This is the one place that rule is applied; a formatter turns an engine path
//! into a result path with [`ResultPaths::name`], and nothing else in the
//! tools decides how a path reads.
//!
//! The conversion is at formatting and not in the engine because the engine
//! (and `format::is_test_context`, which opens the file) works on engine-relative
//! paths and knows no workspace (the `[test]` mark reads a file's path from the
//! workspace root that holds it, see [`ResultPaths::is_test_context`]), and
//! because a remedy computes its places
//! (the directories to narrow to) from engine-relative paths, where "one level
//! under the deepest directory that holds every match" holds whichever side of
//! the primary root's edge a search reaches.

use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{slash_spelled, ToolSpelling};

/// The search root of one call, and how a path found under it is written.
pub(crate) struct ResultPaths {
    root: PathBuf,
    /// What an engine-relative path is relative to: the search root, or its
    /// folder when the search root is a file.
    base: PathBuf,
    spelling: ToolSpelling,
    /// How a path reads from each workspace root, the primary first: a file
    /// is judged for `[test]` by its path from the root that holds it.
    holders: Vec<ToolSpelling>,
}

impl ResultPaths {
    /// `root` is the search root as `resolve_path_in` gave it; the primary root
    /// is the first of `workspace` (the current directory with none, as
    /// `resolve_path_in` reads it).
    pub(crate) fn new(workspace: &[PathBuf], root: &Path) -> Self {
        let roots: Vec<PathBuf> = if workspace.is_empty() {
            vec![std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))]
        } else {
            workspace.to_vec()
        };
        let holders: Vec<ToolSpelling> = roots.iter().map(|dir| ToolSpelling::new(dir)).collect();
        Self {
            root: root.to_path_buf(),
            base: crate::search::strip_base(root).to_path_buf(),
            spelling: ToolSpelling::new(&roots[0]),
            holders,
        }
    }

    /// The search root.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The search root as a result writes it (`scanned_root`, `folders`).
    pub(crate) fn root_spelled(&self) -> String {
        slash_spelled(&self.root)
    }

    /// `rel`, a path relative to the search root as the engine finds it, as a
    /// path the file tools take. `""` and `"."` are the search root itself.
    pub(crate) fn name(&self, rel: &str) -> String {
        if rel.is_empty() || rel == "." {
            self.spelling.of(&self.base)
        } else {
            self.spelling.of(&self.base.join(rel))
        }
    }

    /// The path that rules 1 and 2 of `format::is_test_context` (a `tests`
    /// segment, a test file's name) judge a hit's file by: its path from the
    /// workspace root that holds it (the primary root's is the path the result
    /// shows), so that a file is judged the same whichever folder was searched;
    /// a file under no root is judged by `rel`, the path from the search root.
    /// An absolute path is never judged: a folder named `tests` above the
    /// project would mark every file under it.
    fn judged_path(&self, rel: &str) -> String {
        let file = if rel.is_empty() || rel == "." {
            self.base.clone()
        } else {
            self.base.join(rel)
        };
        self.holders
            .iter()
            .map(|holder| holder.of(&file))
            .find(|from_root| !Path::new(from_root).is_absolute())
            .unwrap_or_else(|| rel.to_string())
    }

    /// Whether the hit at `line` of `rel`, a path relative to the search root
    /// as the engine finds it, is in test code (`format::is_test_context`).
    /// The file is opened from where the engine found it.
    pub(crate) fn is_test_context(
        &self,
        rel: &str,
        line: usize,
        cfg_test_cache: &mut std::collections::HashMap<String, Option<usize>>,
    ) -> bool {
        crate::format::is_test_context(
            &self.root,
            rel,
            &self.judged_path(rel),
            line,
            cfg_test_cache,
        )
    }
}

/// `path`, from `/`, as an absolute path of this system: on Windows, on a
/// drive.
#[cfg(test)]
pub(crate) fn on_drive(path: &str) -> String {
    let drive = if cfg!(windows) && path.starts_with('/') {
        "C:"
    } else {
        ""
    };
    format!("{drive}{path}")
}

#[cfg(test)]
mod tests;

/// What a model does with a result: it reads a path out of it and sends it to
/// the next call. Each test searches or maps through the real tool, then hands
/// a path to the real `read` exactly as the result wrote it, and gets the file
/// the result meant. A decoy file with the path the engine alone knew
/// (`agent/lib.rs`, relative to the searched `sdk`) sits at the workspace root,
/// so a path that is only right from the search root reads the wrong file.
#[cfg(test)]
mod round_trip;
