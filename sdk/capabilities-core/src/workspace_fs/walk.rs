use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ignore::overrides::OverrideBuilder;
use ignore::{Walk, WalkBuilder};

use super::git;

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
    /// Whether the walk goes into a linked worktree of the repository the
    /// walk is in. Such a worktree below the root is another checkout of the
    /// same repository, so by default (`false`) it is neither yielded nor
    /// entered; the root itself is always walked, whatever it is. A worktree
    /// of any other repository is walked, and so is every folder when the
    /// root is in no repository, is unreadable, or is in a bare repository's
    /// folder (nothing is hidden). A one-level listing sets this so that it
    /// still names the folder.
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

    // Which ignore files above the root count. The ignore crate applies those
    // of every parent folder up to `/`, and with `require_git(false)` never
    // stops at a repository: a session's worktree at
    // `<repo>/.lulu/worktrees/<name>` sits under `.lulu/.gitignore` (`*`), and
    // a workspace under `~` sits under the dotfiles' `~/.gitignore`, so the
    // walk would find nothing. What filters a walk is the workspace and, when
    // it is inside a git working tree, the folders up to that tree's top,
    // where git's own rules stop:
    //
    // - Inside a working tree, below its top: apply the parents, and
    //   `require_git(true)` makes the crate stop after the first folder that
    //   holds a `.git`.
    // - Anywhere else (the top itself, a worktree's root, a folder in no
    //   repository): apply no parent. A folder in no repository still honours
    //   its own `.gitignore` files, so `require_git` stays off.
    //
    // With the standard filters off no ignore file is read, so nothing is
    // looked up.
    let below_top = options.standard_filters && git::is_below_repository_top(root);

    let mut builder = WalkBuilder::new(root);
    builder
        .follow_links(false)
        .standard_filters(options.standard_filters)
        // Workspaces do not have to be Git repositories. Apply any
        // `.gitignore` files they contain even when no `.git` directory is
        // present; the ignore crate otherwise silently skips those rules.
        .require_git(below_top)
        .parents(below_top)
        .hidden(!options.include_hidden)
        .max_depth(options.max_depth);

    // The repository the walk is in, found once: a linked worktree of it
    // below the root is hidden (`git::is_worktree_of`).
    let repository = if options.enter_worktrees {
        None
    } else {
        git::common_git_dir(root)
    };
    // One filter holds both checks: the builder keeps a single closure.
    if !options.skip_names.is_empty() || repository.is_some() {
        let skipped: Arc<HashSet<String>> = Arc::new(options.skip_names.iter().cloned().collect());
        builder.filter_entry(move |entry| {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| skipped.contains(name))
            {
                return false;
            }
            // `ignore` does not call the filter for the root today; the rule
            // must not depend on that.
            entry.depth() == 0
                || !entry.file_type().is_some_and(|kind| kind.is_dir())
                || repository
                    .as_deref()
                    .is_none_or(|common| !git::is_worktree_of(entry.path(), common))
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
