//! Where each folder the sidebar lists stands with git (`app.md` §7, §13): the
//! state a session's row shows at its right end.
//!
//! The state of a row is the state of the folder its session works in: a
//! worktree's own folder, else the workspace's, so sessions that share a folder
//! share the state. The shell keeps one entry for each folder
//! ([`Shell::git`]) and reads it with `agent::worktree::status` (one `git
//! status`, stopped after five seconds) on the bridge's runtime, never on the
//! window's thread and never while drawing. A folder is read once at a time: a
//! read asked for while one runs is run again when it lands, so a change made
//! meanwhile is not missed; and no more than [`READS_AT_ONCE`] run together.
//! The shell is told (and redrawn) only when a folder's state changed. A folder
//! that is not a repository or is gone has no entry; one whose read did not
//! answer in time keeps the entry it had.
//!
//! A folder is read when a session is opened, when the window comes to the
//! front, when a turn starts or ends in a session of it, after a commit from
//! the review pane, when a list of saved sessions lands that has a worktree not
//! read yet, and every [`GIT_EVERY`] while the window is in front.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::worktree::Status;
use gpui_kit::{Context, EntityId};

use super::Shell;

/// How often the window, while it is in front, reads every folder again.
const GIT_EVERY: Duration = Duration::from_secs(20);

/// How many folders are read at the same time: a window with many worktrees
/// does not start a `git` for each at once.
pub(super) const READS_AT_ONCE: usize = 3;

impl Shell {
    /// Every folder a row can show the state of, each with the workspace whose
    /// branch it is measured against when its branch has no upstream (none for
    /// a workspace's own folder): the workspaces, the worktrees of the open
    /// sessions and those of the saved ones.
    fn git_folders(&self) -> Vec<(PathBuf, Option<PathBuf>)> {
        let mut found: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let mut add = |folder: &Path, workspace: Option<&Path>| {
            if !found.iter().any(|(known, _)| known == folder) {
                found.push((folder.to_path_buf(), workspace.map(Path::to_path_buf)));
            }
        };
        for group in &self.groups {
            add(&group.path, None);
        }
        for group in &self.groups {
            for tree in group.saved.iter().filter_map(|row| row.tree.as_ref()) {
                add(&tree.folder, Some(&group.path));
            }
        }
        for slot in &self.open {
            if let (Some(tree), Some(group)) = (&slot.tree, self.groups.get(slot.group)) {
                add(&tree.folder, Some(&group.path));
            }
        }
        found
    }

    /// The folders the sidebar lists that have no state yet and are not being
    /// read: a worktree whose row has just come into the list.
    #[must_use]
    pub fn unread_git_folders(&self) -> Vec<PathBuf> {
        self.git_folders()
            .into_iter()
            .map(|(folder, _)| folder)
            .filter(|folder| !self.git.contains_key(folder) && !self.git_reading.contains(folder))
            .collect()
    }

    /// The folder the open session `at` works in, as the sidebar lists it (its
    /// worktree's, else its workspace's, in the spelling the list keeps).
    #[must_use]
    pub fn git_folder_of(&self, at: usize) -> Option<PathBuf> {
        let slot = self.open.get(at)?;
        slot.tree.as_ref().map_or_else(
            || self.groups.get(slot.group).map(|group| group.path.clone()),
            |tree| Some(tree.folder.clone()),
        )
    }

    /// Read every folder again.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let folders = self.git_folders();
        // A workspace that was closed takes its folders' states with it.
        self.git
            .retain(|known, _| folders.iter().any(|(folder, _)| folder == known));
        for (folder, workspace) in folders {
            self.read_git(folder, workspace, cx);
        }
    }

    /// Read the folders that have no state and are not being read: after a list
    /// of saved sessions landed or came back from Archived, which may bring a
    /// worktree the sidebar had not listed.
    pub(super) fn read_unread_git(&mut self, cx: &mut Context<Self>) {
        for (folder, workspace) in self.git_folders() {
            if !self.git.contains_key(&folder) && !self.git_reading.contains(&folder) {
                self.read_git(folder, workspace, cx);
            }
        }
    }

    /// Read the folder `folder` again, when the sidebar lists it.
    pub fn refresh_git_in(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let found = self
            .git_folders()
            .into_iter()
            .find(|(known, _)| known == folder);
        if let Some((folder, workspace)) = found {
            self.read_git(folder, workspace, cx);
        }
    }

    /// Read the folder of the open session `at` again: a turn began or ended in
    /// it.
    pub(super) fn refresh_git_of_slot(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(folder) = self.git_folder_of(at) {
            self.refresh_git_in(&folder, cx);
        }
    }

    /// Read the folder of the session whose workspace entity is `session`
    /// again: a commit was made in it. The session says who it is, not where:
    /// the folder it names may be spelled otherwise than the sidebar's.
    pub fn refresh_git_of_session(&mut self, session: EntityId, cx: &mut Context<Self>) {
        if let Some(at) = self
            .open
            .iter()
            .position(|slot| slot.ws.entity_id() == session)
        {
            self.refresh_git_of_slot(at, cx);
        }
    }

    /// Read `folder` off the window's thread, unless a read of it is running
    /// (it is run again when that one lands).
    fn read_git(&mut self, folder: PathBuf, workspace: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        if !self.git_reading.insert(folder.clone()) {
            self.git_again.insert(folder);
            return;
        }
        let (wanted, base, gate) = (folder.clone(), workspace, Arc::clone(&self.git_gate));
        let read = env.bridge.run(async move {
            let _turn = gate.acquire().await;
            tokio::task::spawn_blocking(move || agent::worktree::status(&wanted, base.as_deref()))
                .await
                .unwrap_or_else(|_| {
                    Err(agent::worktree::Refusal::Failed("the read stopped".into()))
                })
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |shell, cx| {
                shell.git_reading.remove(&folder);
                // A read that did not answer (git missing, too slow, stopped)
                // says nothing and the entry stays; one that answered "no
                // repository here" removes it. A folder the sidebar no longer
                // lists (its workspace closed meanwhile) is not given one.
                if let Ok(Ok(status)) = read {
                    let listed = shell
                        .git_folders()
                        .iter()
                        .any(|(known, _)| *known == folder);
                    if (status.is_none() || listed) && shell.set_git(&folder, status) {
                        cx.notify();
                    }
                }
                if shell.git_again.remove(&folder) {
                    shell.refresh_git_in(&folder, cx);
                }
            });
        })
        .detach();
    }

    /// `folder` stands as `status` says (none: it is not a repository, or is
    /// gone). Whether that changed what the sidebar shows; for a scripted
    /// window, which reads nothing, this is how a test gives a folder its
    /// state.
    pub fn set_git(&mut self, folder: &Path, status: Option<Status>) -> bool {
        match status {
            Some(status) => self.git.insert(folder.to_path_buf(), status.clone()) != Some(status),
            None => self.git.remove(folder).is_some(),
        }
    }

    /// Read every folder every [`GIT_EVERY`] while the window is in front.
    pub(super) fn watch_git(&mut self, cx: &mut Context<Self>) {
        if self.env.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(GIT_EVERY).await;
            let more = this.update(cx, |shell, cx| {
                if shell.active {
                    shell.refresh_git(cx);
                }
            });
            if more.is_err() {
                break;
            }
        })
        .detach();
    }
}
