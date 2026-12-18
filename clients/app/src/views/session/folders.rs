//! Where a session works: the folder it works in, and the folders its
//! agent started with.

use std::path::PathBuf;

use crate::views::SessionView;

/// Where a session works: its folder, and the folders its agent started
/// with.
pub(in crate::views) struct Folders {
    /// The folder the session works in.
    workspace: PathBuf,
    /// The folders the session's agent started with (the project's, the
    /// workspace first): the `@` list reads these, not the file's present
    /// word.
    run_folders: Vec<PathBuf>,
}

impl Folders {
    /// The session works in `workspace`; its agent's folders are not known
    /// yet.
    pub(in crate::views) const fn new(workspace: PathBuf) -> Self {
        Self {
            workspace,
            run_folders: Vec::new(),
        }
    }

    /// The folder the session works in.
    pub(in crate::views) fn folder(&self) -> &std::path::Path {
        &self.workspace
    }

    /// The folders the session's agent started with, the workspace first.
    pub(in crate::views) fn run_folders(&self) -> &[PathBuf] {
        &self.run_folders
    }

    /// The session's agent started with `folders`.
    pub(in crate::views) fn set_run_folders(&mut self, folders: Vec<PathBuf>) {
        self.run_folders = folders;
    }
}

impl SessionView {
    /// The folder the session works in.
    #[must_use]
    pub fn folder(&self) -> &std::path::Path {
        self.folders.folder()
    }
}
