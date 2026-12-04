use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ignore::overrides::OverrideBuilder;
use ignore::{Walk, WalkBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkEntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone)]
pub struct WalkEntry {
    pub path: PathBuf,
    pub relative: PathBuf,
    pub kind: WalkEntryKind,
    pub len: u64,
}

#[derive(Debug, Clone)]
pub struct WalkOptions {
    pub max_depth: Option<usize>,
    pub max_entries: Option<usize>,
    pub standard_filters: bool,
    pub include_hidden: bool,
    pub skip_names: Vec<String>,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    /// Whether the walk goes into a linked git worktree below its root. A
    /// nested worktree is another session's checkout of the same repository,
    /// so by default (`false`) it is neither yielded nor entered; the root
    /// itself is always walked, whatever it is. A one-level listing sets this
    /// so that it still names the folder.
    pub enter_worktrees: bool,
}

impl Default for WalkOptions {
    fn default() -> Self {
        Self {
            max_depth: None,
            max_entries: None,
            standard_filters: true,
            include_hidden: false,
            skip_names: Vec::new(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            enter_worktrees: false,
        }
    }
}

/// The most of a `.git` file [`is_linked_worktree`] reads.
const DOT_GIT_BYTES: u64 = 4096;

/// Whether `dir` is the top of a git linked worktree: `dir/.git` is a regular
/// file (not a symlink, not a folder) whose first line is `gitdir: <path>`
/// with `<path>` inside a folder named `worktrees`, where git lays a linked
/// worktree's admin folder (`<common git dir>/worktrees/<name>`). A submodule
/// points into `modules/` and does not match. The target need not exist: a
/// stale worktree is still a checkout. Any read error is `false`.
#[must_use]
pub fn is_linked_worktree(dir: &Path) -> bool {
    use std::io::Read as _;
    let dot_git = dir.join(".git");
    let Ok(metadata) = std::fs::symlink_metadata(&dot_git) else {
        return false;
    };
    if !metadata.file_type().is_file() {
        return false;
    }
    let mut head = Vec::new();
    let Ok(file) = std::fs::File::open(&dot_git) else {
        return false;
    };
    if file.take(DOT_GIT_BYTES).read_to_end(&mut head).is_err() {
        return false;
    }
    let head = String::from_utf8_lossy(&head);
    let Some(first) = head.lines().next() else {
        return false;
    };
    let Some(target) = first.trim().strip_prefix("gitdir:") else {
        return false;
    };
    Path::new(target.trim())
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "worktrees")
}

pub struct WorkspaceWalk {
    inner: Walk,
    root: PathBuf,
    remaining: usize,
}

impl Iterator for WorkspaceWalk {
    type Item = std::io::Result<WalkEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.remaining > 0 {
            let entry = match self.inner.next()? {
                Ok(entry) => entry,
                Err(error) => {
                    return Some(Err(std::io::Error::other(error.to_string())));
                }
            };
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            // Never expose or descend through symlinks. WalkBuilder also has
            // follow_links(false); this check covers symlink file entries.
            if file_type.is_symlink() {
                continue;
            }
            let kind = if file_type.is_file() {
                WalkEntryKind::File
            } else if file_type.is_dir() {
                WalkEntryKind::Directory
            } else {
                continue;
            };
            let path = entry.into_path();
            let relative = if self.root.is_file() {
                path.file_name().map(PathBuf::from).unwrap_or_default()
            } else {
                path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf()
            };
            let len = if kind == WalkEntryKind::File {
                match std::fs::symlink_metadata(&path) {
                    Ok(metadata) if !metadata.file_type().is_symlink() => metadata.len(),
                    Ok(_) => continue,
                    Err(error) => return Some(Err(error)),
                }
            } else {
                0
            };
            self.remaining -= 1;
            return Some(Ok(WalkEntry {
                path,
                relative,
                kind,
                len,
            }));
        }
        None
    }
}

/// Build the canonical gitignore-aware, no-follow workspace walker. Consumers
/// configure policy (depth, entry bound, globs, hidden names) but never handle
/// symlink traversal themselves.
pub fn walk_nofollow(root: &Path, options: &WalkOptions) -> std::io::Result<WorkspaceWalk> {
    let metadata = std::fs::symlink_metadata(root)?;
    if metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("workspace walk root is a symlink: {}", root.display()),
        ));
    }

    let mut builder = WalkBuilder::new(root);
    builder
        .follow_links(false)
        .standard_filters(options.standard_filters)
        // Workspaces do not have to be Git repositories. Apply any
        // `.gitignore` files they contain even when no `.git` directory is
        // present; the ignore crate otherwise silently skips those rules.
        .require_git(false)
        .hidden(!options.include_hidden)
        .max_depth(options.max_depth);

    // One filter holds both checks: the builder keeps a single closure.
    if !options.skip_names.is_empty() || !options.enter_worktrees {
        let skipped: Arc<HashSet<String>> = Arc::new(options.skip_names.iter().cloned().collect());
        let enter_worktrees = options.enter_worktrees;
        builder.filter_entry(move |entry| {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| skipped.contains(name))
            {
                return false;
            }
            enter_worktrees
                || entry.depth() == 0
                || !entry.file_type().is_some_and(|kind| kind.is_dir())
                || !is_linked_worktree(entry.path())
        });
    }

    if !options.include_globs.is_empty() || !options.exclude_globs.is_empty() {
        let mut overrides = OverrideBuilder::new(root);
        for glob in &options.include_globs {
            overrides
                .add(glob)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        }
        for glob in &options.exclude_globs {
            overrides
                .add(&format!("!{glob}"))
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        }
        builder.overrides(
            overrides
                .build()
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?,
        );
    }

    Ok(WorkspaceWalk {
        inner: builder.build(),
        root: root.to_path_buf(),
        remaining: options.max_entries.unwrap_or(usize::MAX),
    })
}
