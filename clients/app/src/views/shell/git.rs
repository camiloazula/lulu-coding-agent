//! Where each folder the sidebar lists stands with git (`app.md` §7, §13): the
//! state a session's row shows at its right end.
//!
//! The state of a row is the state of the folder its session works in: a
//! worktree's own folder, else the workspace's, so sessions that share a folder
//! share the state. The shell keeps one entry for each folder
//! ([`GitReads`]) and reads it with `agent::worktree::status` (one `git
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

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::worktree::{WorktreeRefusal, WorktreeStatus};
use gpui_kit::Context;

use super::{Env, Shell};
use crate::directory::GitMap;

/// How often the window, while it is in front, reads every folder again.
const GIT_EVERY: Duration = Duration::from_secs(20);

/// How many folders are read at the same time: a window with many worktrees
/// does not start a `git` for each at once.
const READS_AT_ONCE: usize = 3;

/// A folder the sidebar can show the state of, with the workspace whose branch
/// it is measured against when its branch has no upstream (none for a
/// workspace's own folder).
pub(super) type Folder = (PathBuf, Option<PathBuf>);

/// What a read of a folder came to: its state, or none when it is not a
/// repository; an error when the read did not answer.
type Read = Result<Result<Option<WorktreeStatus>, WorktreeRefusal>, crate::bridge::Failed>;

/// Where each folder the sidebar lists stands with git, as last read, and the
/// reads under way.
#[derive(Debug)]
pub struct GitReads {
    /// Each folder's state; a folder with no entry is unread or not a
    /// repository.
    states: GitMap,
    /// The folders being read now.
    reading: HashSet<PathBuf>,
    /// The folders asked for again while they were being read.
    again: HashSet<PathBuf>,
    /// Lets [`READS_AT_ONCE`] reads run together.
    gate: Arc<tokio::sync::Semaphore>,
}

impl GitReads {
    /// Nothing read yet.
    pub(super) fn new() -> Self {
        Self {
            states: GitMap::new(),
            reading: HashSet::new(),
            again: HashSet::new(),
            gate: Arc::new(tokio::sync::Semaphore::new(READS_AT_ONCE)),
        }
    }

    /// Each folder's state, as last read.
    #[must_use]
    pub fn states(&self) -> &GitMap {
        &self.states
    }

    /// Of `folders`, those that have no state yet and are not being read: a
    /// worktree whose row has just come into the list.
    pub(super) fn unread(&self, folders: Vec<Folder>) -> Vec<Folder> {
        folders
            .into_iter()
            .filter(|(folder, _)| {
                !self.states.contains_key(folder) && !self.reading.contains(folder)
            })
            .collect()
    }

    /// Read every one of `folders`, the ones the sidebar lists, again.
    pub(super) fn refresh(
        &mut self,
        folders: Vec<Folder>,
        env: Option<&Env>,
        cx: &mut Context<Shell>,
    ) {
        // A workspace that was closed takes its folders' states with it.
        self.states
            .retain(|known, _| folders.iter().any(|(folder, _)| folder == known));
        for (folder, workspace) in folders {
            self.read(folder, workspace, env, cx);
        }
    }

    /// Read those of `folders` that have no state and are not being read:
    /// after a list of saved sessions landed or came back from Archived,
    /// which may bring a worktree the sidebar had not listed.
    pub(super) fn read_unread(
        &mut self,
        folders: Vec<Folder>,
        env: Option<&Env>,
        cx: &mut Context<Shell>,
    ) {
        for (folder, workspace) in folders {
            if !self.states.contains_key(&folder) && !self.reading.contains(&folder) {
                self.read(folder, workspace, env, cx);
            }
        }
    }

    /// Read `folder` off the window's thread, unless a read of it is running
    /// (it is run again when that one lands). The read lands on
    /// [`Self::landed`].
    pub(super) fn read(
        &mut self,
        folder: PathBuf,
        workspace: Option<PathBuf>,
        env: Option<&Env>,
        cx: &mut Context<Shell>,
    ) {
        let Some(env) = env.cloned() else {
            return;
        };
        if !self.reading.insert(folder.clone()) {
            self.again.insert(folder);
            return;
        }
        let (wanted, base, gate) = (folder.clone(), workspace, Arc::clone(&self.gate));
        let read = env.bridge.run(async move {
            let _turn = gate.acquire().await;
            tokio::task::spawn_blocking(move || agent::worktree::status(&wanted, base.as_deref()))
                .await
                .unwrap_or_else(|_| Err(WorktreeRefusal::Failed("the read stopped".into())))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |shell, cx| {
                let listed = shell.git_folders();
                let (changed, again) = shell.git.landed(&folder, read, &listed);
                if changed {
                    cx.notify();
                }
                if again {
                    shell.refresh_git_in(&folder, cx);
                }
            });
        })
        .detach();
    }

    /// The read of `folder` came to `read`, the sidebar listing `listed`:
    /// whether that changed what the sidebar shows, and whether the folder was
    /// asked for again meanwhile. A read that did not answer (git missing, too
    /// slow, stopped) says nothing and the entry stays; one that answered "no
    /// repository here" removes it. A folder the sidebar no longer lists (its
    /// workspace closed meanwhile) is not given one.
    fn landed(&mut self, folder: &Path, read: Read, listed: &[Folder]) -> (bool, bool) {
        self.reading.remove(folder);
        let mut changed = false;
        if let Ok(Ok(status)) = read {
            let listed = listed.iter().any(|(known, _)| known == folder);
            changed = (status.is_none() || listed) && self.set(folder, status);
        }
        (changed, self.again.remove(folder))
    }

    /// `folder` stands as `status` says (none: it is not a repository, or is
    /// gone). Whether that changed what the sidebar shows.
    pub(super) fn set(&mut self, folder: &Path, status: Option<WorktreeStatus>) -> bool {
        match status {
            Some(status) => {
                self.states.insert(folder.to_path_buf(), status.clone()) != Some(status)
            }
            None => self.states.remove(folder).is_some(),
        }
    }

    /// Read every folder every [`GIT_EVERY`] while the window is in front.
    pub(super) fn watch(env: Option<&Env>, cx: &mut Context<Shell>) {
        if env.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(GIT_EVERY).await;
            let more = this.update(cx, |shell, cx| {
                if shell.window_in_front() {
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

impl Shell {
    /// Every folder a row can show the state of, each with the workspace whose
    /// branch it is measured against when its branch has no upstream (none for
    /// a workspace's own folder): the workspaces, the worktrees of the open
    /// sessions and those of the saved ones.
    fn git_folders(&self) -> Vec<Folder> {
        let mut found: Vec<Folder> = Vec::new();
        let mut add = |folder: &Path, workspace: Option<&Path>| {
            if !found.iter().any(|(known, _)| known == folder) {
                found.push((folder.to_path_buf(), workspace.map(Path::to_path_buf)));
            }
        };
        for group in &self.lists.groups {
            add(&group.path, None);
        }
        for group in &self.lists.groups {
            for tree in group.saved.iter().filter_map(|row| row.tree.as_ref()) {
                add(&tree.folder, Some(&group.path));
            }
        }
        for slot in &self.sessions.open {
            if let (Some(tree), Some(group)) = (&slot.tree, self.lists.groups.get(slot.group)) {
                add(&tree.folder, Some(&group.path));
            }
        }
        found
    }

    /// The folders the sidebar lists that have no state yet and are not being
    /// read: a worktree whose row has just come into the list.
    #[must_use]
    pub fn unread_git_folders(&self) -> Vec<PathBuf> {
        self.git
            .unread(self.git_folders())
            .into_iter()
            .map(|(folder, _)| folder)
            .collect()
    }

    /// The folder the open session `at` works in, as the sidebar lists it (its
    /// worktree's, else its workspace's, in the spelling the list keeps).
    #[must_use]
    pub fn git_folder_of(&self, at: usize) -> Option<PathBuf> {
        let slot = self.sessions.open.get(at)?;
        slot.tree.as_ref().map_or_else(
            || {
                self.lists
                    .groups
                    .get(slot.group)
                    .map(|group| group.path.clone())
            },
            |tree| Some(tree.folder.clone()),
        )
    }

    /// Read every folder again.
    pub(in crate::views) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let folders = self.git_folders();
        self.git.refresh(folders, self.env.as_ref(), cx);
    }

    /// Read the folders that have no state and are not being read
    /// ([`GitReads::read_unread`]).
    pub(in crate::views) fn read_unread_git(&mut self, cx: &mut Context<Self>) {
        let folders = self.git_folders();
        self.git.read_unread(folders, self.env.as_ref(), cx);
    }

    /// Read the folder `folder` again, when the sidebar lists it.
    pub fn refresh_git_in(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let found = self
            .git_folders()
            .into_iter()
            .find(|(known, _)| known == folder);
        if let Some((folder, workspace)) = found {
            self.git.read(folder, workspace, self.env.as_ref(), cx);
        }
    }

    /// Read the folder of the open session `at` again: a turn began or ended in
    /// it.
    pub(in crate::views) fn refresh_git_of_open_session(
        &mut self,
        at: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = self.git_folder_of(at) {
            self.refresh_git_in(&folder, cx);
        }
    }

    /// Read the folder of the session whose `SessionView` entity is `session`
    /// again: a commit was made in it. The session says who it is, not where:
    /// the folder it names may be spelled otherwise than the sidebar's.
    pub fn refresh_git_of_session(&mut self, session: gpui_kit::EntityId, cx: &mut Context<Self>) {
        if let Some(at) = self
            .sessions
            .open
            .iter()
            .position(|slot| slot.session_view.entity_id() == session)
        {
            self.refresh_git_of_open_session(at, cx);
        }
    }

    /// `folder` stands as `status` says (none: it is not a repository, or is
    /// gone). Whether that changed what the sidebar shows; for a scripted
    /// window, which reads nothing, this is how a test gives a folder its
    /// state.
    pub fn set_git(&mut self, folder: &Path, status: Option<WorktreeStatus>) -> bool {
        self.git.set(folder, status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(branch: &str) -> WorktreeStatus {
        WorktreeStatus {
            branch: Some(branch.to_string()),
            changed: 0,
            ahead: 0,
        }
    }

    /// What a read that lands does to the states: a change of state is told,
    /// the same state is not, a folder no longer listed is given none, a read
    /// that did not answer leaves the entry, and "no repository" removes it.
    #[test]
    fn a_read_that_lands_changes_the_state_of_a_listed_folder_only() {
        let (one, two) = (PathBuf::from("/a"), PathBuf::from("/b"));
        let listed: Vec<Folder> = vec![(one.clone(), None)];
        let mut git = GitReads::new();
        assert_eq!(git.unread(listed.clone()), listed);
        assert_eq!(
            git.landed(&one, Ok(Ok(Some(clean("main")))), &listed),
            (true, false)
        );
        assert!(git.unread(listed.clone()).is_empty());
        assert_eq!(
            git.landed(&one, Ok(Ok(Some(clean("main")))), &listed),
            (false, false)
        );
        assert_eq!(
            git.landed(&two, Ok(Ok(Some(clean("main")))), &listed),
            (false, false)
        );
        assert!(!git.states().contains_key(&two), "not listed");
        let failed = Ok(Err(WorktreeRefusal::Failed("slow".into())));
        assert_eq!(git.landed(&one, failed, &listed), (false, false));
        assert_eq!(git.states().get(&one), Some(&clean("main")));
        assert_eq!(git.landed(&one, Ok(Ok(None)), &[]), (true, false));
        assert!(git.states().is_empty());
        assert!(!git.set(&one, None), "gone already");
    }
}
