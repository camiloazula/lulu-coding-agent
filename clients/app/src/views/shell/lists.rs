//! The sidebar's lists (`app.md` §7): each workspace's saved and archived
//! sessions and its branch, as the window last read them, which view of them
//! the column shows, and what is folded or collapsed.
//!
//! The lists are read off the window's thread from the memory capability
//! (`sessions::lists`), one read of the store for every workspace. A read
//! lands only while it is current ([`directory::Fence`]), and leaves out the
//! sessions on their way between the lists.

pub(super) mod pinning;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::SessionMeta;
use gpui_kit::Context;

use super::{global_of, Env, Shell};
use crate::clock::{Clock, Zone};
use crate::directory::{self, GroupBy, SidebarList, WorkspaceGroup};
use crate::sessions::{self, SessionRow, Tree};
use crate::window_state::WindowState;

/// How often the sidebar reads each workspace's branch again.
const BRANCH_EVERY: Duration = Duration::from_secs(5);

/// What the window lists in the sidebar, and how.
pub struct SessionLists {
    /// The workspaces in the sidebar, in order, with what was read of each.
    pub(super) groups: Vec<WorkspaceGroup>,
    /// Sessions on their way between the lists (being archived or restored):
    /// a list read meanwhile leaves them out, so a row does not come back for
    /// the moment between the read and the change.
    moving: HashSet<String>,
    /// Which reads of the lists are current (see [`directory::Fence`]).
    fence: directory::Fence,
    /// Which list the column shows (see [`directory::SidebarList`]).
    view: SidebarList,
    /// How the column groups the sessions, kept between launches: what the
    /// column goes back to from the Archived view.
    group_by: GroupBy,
    /// The By time view's day groups whose fold is open. Not kept.
    unfolded_days: HashSet<sessions::Age>,
    /// The Pinned section is collapsed to its heading. Kept between launches.
    pinned_collapsed: bool,
}

impl SessionLists {
    /// The lists over `groups`, grouped and collapsed as `kept` says.
    pub(super) fn new(groups: Vec<WorkspaceGroup>, kept: &WindowState) -> Self {
        Self {
            groups,
            moving: HashSet::new(),
            fence: directory::Fence::default(),
            view: SidebarList::of(kept.group_by),
            group_by: kept.group_by,
            unfolded_days: HashSet::new(),
            pinned_collapsed: kept.pinned_collapsed,
        }
    }

    /// The lists of the workspaces `kept` names that are still folders, each
    /// collapsed as it was, named as `global_cfg`'s projects say.
    pub(super) fn from_kept(kept: &WindowState, global_cfg: &agent::Config) -> Self {
        let groups = kept
            .workspaces
            .iter()
            .filter(|path| path.is_dir())
            .cloned()
            .map(|path| {
                let mut group = WorkspaceGroup::new(path, global_cfg);
                // As `workspaces` is kept, so is which of them were collapsed.
                group.collapsed = kept.collapsed.contains(&group.path);
                group
            })
            .collect();
        Self::new(groups, kept)
    }

    /// The workspaces in the sidebar.
    #[must_use]
    pub fn groups(&self) -> &[WorkspaceGroup] {
        &self.groups
    }

    /// Which list the column shows.
    #[must_use]
    pub const fn view(&self) -> SidebarList {
        self.view
    }

    /// How the column groups the sessions.
    pub(super) const fn group_by(&self) -> GroupBy {
        self.group_by
    }

    /// The Archived view is the one drawn: it is the chosen view, and the
    /// sidebar draws it.
    pub(in crate::views) fn archived_shown(&self) -> bool {
        self.view == SidebarList::Archived
    }

    /// The By time view is the one drawn.
    pub(in crate::views) fn time_shown(&self) -> bool {
        self.view == SidebarList::Time
    }

    /// The column shows `view`; a way of grouping is kept as the one the
    /// Archived view goes back to.
    pub(super) fn set_view(&mut self, view: SidebarList) {
        self.view = view;
        if let Some(by) = view.group_by() {
            self.group_by = by;
        }
    }

    /// The column lists the sessions as it was grouped, leaving the Archived
    /// view.
    pub(super) fn back_from_archived(&mut self) {
        self.view = SidebarList::of(self.group_by);
    }

    /// The By time view's day groups whose fold is open.
    pub(super) const fn unfolded_days(&self) -> &HashSet<sessions::Age> {
        &self.unfolded_days
    }

    /// The place of the group for `path`, added if it is new. It resolves the
    /// path, once: this is for a folder just chosen or met, never for drawing.
    pub(super) fn group_index(&mut self, path: &Path, env: Option<&Env>) -> usize {
        directory::position(&self.groups, path).unwrap_or_else(|| {
            let global = global_of(env);
            self.groups
                .push(WorkspaceGroup::new(path.to_path_buf(), &global));
            self.groups.len() - 1
        })
    }

    /// The group for `path`, added if it is new ([`Self::group_index`]).
    pub(super) fn group_at(&mut self, path: &Path, env: Option<&Env>) -> &mut WorkspaceGroup {
        let at = self.group_index(path, env);
        &mut self.groups[at]
    }

    // -- folds and collapses ---------------------------------------------

    /// `▸ N more` or `▾ Show fewer` on the workspace at `at`; whether there is
    /// one.
    pub(super) fn toggle_fold(&mut self, at: usize) -> bool {
        let Some(group) = self.groups.get_mut(at) else {
            return false;
        };
        group.show_all = !group.show_all;
        true
    }

    /// The workspace at `at` collapses to its header, or opens again; whether
    /// there is one.
    pub(super) fn toggle_collapse(&mut self, at: usize) -> bool {
        let Some(group) = self.groups.get_mut(at) else {
            return false;
        };
        group.collapsed = !group.collapsed;
        true
    }

    /// Collapse the workspace at `at`, or open it; whether that changed it.
    pub(super) fn set_collapsed(&mut self, at: usize, collapsed: bool) -> bool {
        self.groups
            .get(at)
            .is_some_and(|group| group.collapsed != collapsed)
            && self.toggle_collapse(at)
    }

    /// The Pinned section collapses to its heading, or opens again.
    pub(super) const fn toggle_pinned_collapse(&mut self) {
        self.pinned_collapsed = !self.pinned_collapsed;
    }

    /// Collapse the Pinned section, or open it; whether that changed it.
    pub(super) const fn set_pinned_collapsed(&mut self, collapsed: bool) -> bool {
        if self.pinned_collapsed == collapsed {
            return false;
        }
        self.toggle_pinned_collapse();
        true
    }

    /// Whether the Pinned section is collapsed to its heading.
    #[must_use]
    pub const fn pinned_collapsed(&self) -> bool {
        self.pinned_collapsed
    }

    /// `▸ N more` or `▾ Show fewer` on a day group of the By time view.
    pub(super) fn toggle_day(&mut self, age: sessions::Age) {
        if !self.unfolded_days.remove(&age) {
            self.unfolded_days.insert(age);
        }
    }

    /// The day groups `ages` open their folds.
    pub(super) fn unfold_days(&mut self, ages: impl IntoIterator<Item = sessions::Age>) {
        self.unfolded_days.extend(ages);
    }

    /// Open the workspace at `at` if it is collapsed, so its rows are drawn.
    pub(super) fn reveal_group(&mut self, at: usize) {
        if let Some(group) = self.groups.get_mut(at) {
            group.collapsed = false;
        }
    }

    /// Put the workspace at `from` where the one at `to` is, the ones between
    /// moving over by one; where each place went, when it moved.
    pub(super) fn move_group(&mut self, from: usize, to: usize) -> Option<impl Fn(usize) -> usize> {
        let count = self.groups.len();
        if from == to || from >= count || to >= count {
            return None;
        }
        let place = move |at: usize| match at {
            at if at == from => to,
            at if from < to && (from + 1..=to).contains(&at) => at - 1,
            at if to < from && (to..from).contains(&at) => at + 1,
            at => at,
        };
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        Some(place)
    }

    // -- what the lists hold ---------------------------------------------

    /// The Archived view: the open workspaces' archived sessions by time.
    pub(in crate::views) fn archived_view(
        &self,
    ) -> Vec<(sessions::Age, Vec<directory::ArchivedRow>)> {
        let names: Vec<&str> = self
            .groups
            .iter()
            .map(|group| group.name.as_str())
            .collect();
        directory::archived(
            self.groups
                .iter()
                .enumerate()
                .map(|(at, group)| (at, names[at], group.archived.as_slice())),
        )
    }

    /// The folder `⌘N` and the `+` at the search row start a session in: that
    /// of the workspace at `front`, else the first workspace's.
    pub(super) fn new_session_folder(&self, front: Option<usize>) -> Option<PathBuf> {
        // The workspace's, never a worktree's: a session in a worktree is
        // listed under its workspace and the next one starts there.
        front
            .and_then(|at| self.groups.get(at))
            .or_else(|| self.groups.first())
            .map(|group| group.path.clone())
    }

    /// Whether the session `id` is pinned, as the lists last read it.
    #[must_use]
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pin_state(id) == Some(true)
    }

    /// Whether the saved session `id` is pinned, as the lists last read it;
    /// `None` for a session they do not list (not saved yet).
    #[must_use]
    pub fn pin_state(&self, id: &str) -> Option<bool> {
        pinning::pin_state(&self.groups, id)
    }

    /// The name of the saved session `id`, archived or not: what its row says.
    pub(super) fn title_of_saved(&self, id: &str) -> Option<String> {
        self.groups
            .iter()
            .flat_map(|group| group.saved.iter().chain(&group.archived))
            .find(|row| row.id == id)
            .map(|row| row.title.clone())
    }

    /// Whether the session `id` is in one of the lists the window has read.
    pub(super) fn is_listed(&self, id: &str) -> bool {
        self.groups
            .iter()
            .flat_map(|group| group.saved.iter().chain(&group.archived))
            .any(|row| row.id == id)
    }

    /// Take the sessions `ids` out of the column now: the lists meanwhile
    /// leave them out until the change is made.
    pub(super) fn away(&mut self, ids: &[String]) {
        for group in &mut self.groups {
            group.saved.retain(|row| !ids.contains(&row.id));
        }
    }

    /// Sessions are on their way between the lists, or being deleted: the
    /// lists read meanwhile leave them out.
    pub(super) fn begin_change(&mut self, ids: &[String]) {
        self.moving.extend(ids.iter().cloned());
    }

    /// The change to `ids` is made: the reads issued before it are out of date
    /// and the ones to come see it.
    pub(super) fn end_change(&mut self, ids: &[String]) {
        for id in ids {
            self.moving.remove(id);
        }
        self.fence.settle();
    }

    /// Which reads of the lists are current.
    #[cfg(test)]
    pub(super) const fn fence(&mut self) -> &mut directory::Fence {
        &mut self.fence
    }

    /// The sessions on their way between the lists.
    #[cfg(test)]
    pub(super) const fn moving(&self) -> &HashSet<String> {
        &self.moving
    }

    // -- reading the lists -----------------------------------------------

    /// Read each workspace's sessions, those put away when `archived`, else
    /// the others (`agent::sessions::listed` is the one place that tells
    /// them). A result is dropped when a change was made since the read was
    /// issued or a newer read of the list landed first ([`directory::Fence`]),
    /// and leaves out the sessions on their way
    /// between the lists. Every workspace's list comes from one read of the
    /// store ([`sessions::lists`]), however many folders the sidebar has.
    /// Once a read lands, the open sessions are told their pins and the new
    /// folders are read with git.
    pub(super) fn read(
        &mut self,
        archived: bool,
        env: &Env,
        clock: Clock,
        cx: &mut Context<Shell>,
    ) {
        if self.groups.is_empty() {
            return;
        }
        let stamp = self.fence.issue();
        let paths: Vec<PathBuf> = self.groups.iter().map(|group| group.path.clone()).collect();
        let (memory, wanted) = (Arc::clone(&env.memory), paths.clone());
        let listed = env
            .bridge
            .run(async move { sessions::lists(memory.as_ref(), &wanted, archived).await });
        cx.spawn(async move |this, cx| {
            let Ok(lists) = listed.await else {
                return;
            };
            let when = (clock.now_utc(), clock.zone());
            let _ = this.update(cx, |shell, cx| {
                if !shell.lists.land(stamp, &paths, lists, archived, when) {
                    return;
                }
                if !archived {
                    shell.share_pins(cx);
                }
                // A worktree that came into the list is read now, not at the
                // next round.
                shell.read_unread_git(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A read issued at `stamp` of the workspaces at `paths` came back with
    /// `lists`: each list that is still current takes it, as of `when`;
    /// whether any did.
    fn land(
        &mut self,
        stamp: u64,
        paths: &[PathBuf],
        lists: Vec<Vec<SessionMeta>>,
        archived: bool,
        when: (chrono::DateTime<chrono::Utc>, Zone),
    ) -> bool {
        let (now, zone) = when;
        let mut landed = false;
        for (path, listed) in paths.iter().zip(lists) {
            if !self.fence.lands(stamp, path, archived) {
                continue;
            }
            let Some(at) = directory::position(&self.groups, path) else {
                continue;
            };
            let mut rows: Vec<SessionRow> = sessions::rows(listed, now, zone)
                .into_iter()
                .filter(|row| !self.moving.contains(&row.id))
                .collect();
            // A worktree's branch is read apart (below): the one known
            // stays until the next reading.
            let known = if archived {
                &self.groups[at].archived
            } else {
                &self.groups[at].saved
            };
            sessions::carry_branches(known, &mut rows);
            if archived {
                self.groups[at].archived = rows;
            } else {
                self.groups[at].saved = rows;
            }
            landed = true;
        }
        landed
    }

    /// Read each worktree's branch, those of the open sessions (`open`) and
    /// those of the saved rows, as the workspace-context capability does: a
    /// title renames the branch and `git switch` changes it, neither of which
    /// the window is told.
    fn refresh_tree_branches<'a>(
        &'a self,
        open: impl Iterator<Item = &'a Tree>,
        env: &Env,
        cx: &mut Context<Shell>,
    ) {
        let mut folders: Vec<PathBuf> = open
            .chain(
                self.groups
                    .iter()
                    .flat_map(|group| group.saved.iter().chain(&group.archived))
                    .filter_map(|row| row.tree.as_ref()),
            )
            .map(|tree| tree.folder.clone())
            .collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            let wanted = folder.clone();
            let read = env.bridge.run(async move {
                lulu_sdk::capabilities::workspace_context::git_branch(&wanted).await
            });
            cx.spawn(async move |this, cx| {
                let Ok(branch) = read.await else {
                    return;
                };
                let _ = this.update(cx, |shell, cx| shell.set_tree_branch(&folder, branch, cx));
            })
            .detach();
        }
    }

    /// The worktree at `folder` is on `branch` (none when `HEAD` is detached or
    /// the folder is gone): the open sessions in it (`open`) and the rows say
    /// so; whether any changed.
    pub(super) fn set_tree_branch<'a>(
        &'a mut self,
        open: impl Iterator<Item = &'a mut Tree>,
        folder: &Path,
        branch: Option<String>,
    ) -> bool {
        let mut changed = false;
        let trees = open
            .chain(
                self.groups
                    .iter_mut()
                    .flat_map(|group| group.saved.iter_mut().chain(group.archived.iter_mut()))
                    .filter_map(|row| row.tree.as_mut()),
            )
            .filter(|tree| tree.folder == folder);
        for tree in trees {
            if tree.branch != branch {
                tree.branch.clone_from(&branch);
                changed = true;
            }
        }
        changed
    }

    /// Read each workspace's branch as the workspace-context capability does,
    /// and each worktree's, the open sessions' (`open`) among them.
    pub(super) fn refresh_branches<'a>(
        &'a self,
        open: impl Iterator<Item = &'a Tree>,
        env: &Env,
        cx: &mut Context<Shell>,
    ) {
        self.refresh_tree_branches(open, env, cx);
        for group in &self.groups {
            let path = group.path.clone();
            let wanted = path.clone();
            let read = env.bridge.run(async move {
                lulu_sdk::capabilities::workspace_context::git_branch(&wanted).await
            });
            cx.spawn(async move |this, cx| {
                let Ok(branch) = read.await else {
                    return;
                };
                let _ = this.update(cx, |shell, cx| {
                    let lists = &mut shell.lists;
                    if let Some(at) = directory::position(&lists.groups, &path) {
                        if lists.groups[at].branch != branch {
                            lists.groups[at].branch = branch;
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
    }
}

impl Shell {
    /// Put the workspace at `from` where the one at `to` is, the ones
    /// between moving over by one. The open sessions' places follow it; an
    /// agent on its way is named by its folder, not its place.
    pub fn move_workspace(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let Some(place) = self.lists.move_group(from, to) else {
            return;
        };
        for slot in &mut self.sessions.open {
            slot.group = place(slot.group);
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// `▸ N more` or `▾ Show fewer`: the workspace at `at` lists every session,
    /// or the newest few. Not kept between launches.
    pub fn toggle_fold(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.lists.toggle_fold(at) {
            cx.notify();
        }
    }

    /// The workspace at `at` collapses to its header (its rows and its fold
    /// row are not drawn), or opens again. Kept between launches.
    pub fn toggle_collapse(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.lists.toggle_collapse(at) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// Collapse the workspace at `at` to its header, or open it again, as the
    /// keyboard's `←` and `→` on its header do; nothing when it is so already.
    pub fn set_collapsed(&mut self, at: usize, collapsed: bool, cx: &mut Context<Self>) {
        if self.lists.set_collapsed(at, collapsed) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The Pinned section collapses to its heading, or opens again. Kept
    /// between launches.
    pub fn toggle_pinned_collapse(&mut self, cx: &mut Context<Self>) {
        self.lists.toggle_pinned_collapse();
        self.keep_soon(cx);
        cx.notify();
    }

    /// Collapse the Pinned section, or open it, as `←` and `→` on its heading
    /// do; nothing when it is so already.
    pub fn set_pinned_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.lists.set_pinned_collapsed(collapsed) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// `▸ N more` or `▾ Show fewer` on a day group of the By time view. Not
    /// kept between launches.
    pub fn toggle_day(&mut self, age: sessions::Age, cx: &mut Context<Self>) {
        self.lists.toggle_day(age);
        cx.notify();
    }

    /// Read each workspace's saved sessions and branch again, off the
    /// window's thread. The archived sessions are read too, but only while the
    /// Archived view is shown (the only thing that draws them): they cost a
    /// read of the store of their own.
    pub fn refresh_groups(&mut self, cx: &mut Context<Self>) {
        self.name_groups();
        let Some(env) = self.env.clone() else {
            return;
        };
        self.lists.read(false, &env, self.clock, cx);
        if self.lists.archived_shown() {
            self.lists.read(true, &env, self.clock, cx);
        }
        self.refresh_branches(cx);
    }

    /// The worktree at `folder` is on `branch` (none when `HEAD` is detached or
    /// the folder is gone): the sessions in it say so.
    pub fn set_tree_branch(
        &mut self,
        folder: &Path,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .sessions
            .open
            .iter_mut()
            .filter_map(|slot| slot.tree.as_mut());
        if self.lists.set_tree_branch(open, folder, branch) {
            cx.notify();
        }
    }

    /// Read each workspace's branch, and each worktree's, as the
    /// workspace-context capability does.
    pub(super) fn refresh_branches(&self, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let open = self
            .sessions
            .open
            .iter()
            .filter_map(|slot| slot.tree.as_ref());
        self.lists.refresh_branches(open, &env, cx);
    }

    /// Keep the branches live while the app runs.
    pub(super) fn watch_branches(&mut self, cx: &mut Context<Self>) {
        if self.env.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BRANCH_EVERY).await;
            let more = this.update(cx, |shell, cx| {
                if shell.window_in_front() {
                    shell.refresh_branches(cx);
                }
            });
            if more.is_err() {
                break;
            }
        })
        .detach();
    }

    /// Pin the saved session `id` (`pinned`), or take its pin off: the row
    /// moves at once, and the lists are read again once the pin is made (see
    /// [`pinning`]).
    pub fn pin_session(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        pinning::mark(&mut self.lists.groups, id, pinned);
        self.share_pins(cx);
        cx.notify();
        let Some(env) = self.env.clone() else {
            return;
        };
        pinning::write(id, pinned, &env, cx);
    }

    /// The palette's Pin and Unpin: the session in front, or, with nothing
    /// saved yet, the SDK's words to send a message first.
    pub fn pin_front(&mut self, pinned: bool, cx: &mut Context<Self>) {
        let id = self
            .sessions
            .front()
            .and_then(|session_view| session_view.read(cx).current.clone());
        match id {
            Some(id) => self.pin_session(&id, pinned, cx),
            None => self.say(agent::present::PIN_NOTHING_SAVED, cx),
        }
    }

    /// Hand each open session whether it is pinned, as the lists say now:
    /// what its palette offers (Pin, Unpin, or nothing before it is saved).
    pub(in crate::views) fn share_pins(&self, cx: &mut Context<Self>) {
        for slot in &self.sessions.open {
            let id = slot.session_view.read(cx).current.clone();
            let pinned = id.and_then(|id| self.lists.pin_state(&id));
            slot.session_view
                .update(cx, |session_view, cx| session_view.set_pinned(pinned, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SessionLists;
    use crate::directory::SidebarList;
    use crate::sessions::Age;
    use crate::window_state::WindowState;

    #[test]
    fn the_lists_fold_collapse_and_move_their_workspaces() {
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let mut lists = SessionLists::new(Vec::new(), &WindowState::default());
        let first = lists.group_index(folders[0].path(), None);
        let second = lists.group_index(folders[1].path(), None);
        assert_eq!((first, second), (0, 1));
        assert_eq!(lists.group_index(folders[0].path(), None), 0, "met again");

        assert!(lists.toggle_fold(0) && lists.groups()[0].show_all);
        assert!(!lists.toggle_fold(5), "no workspace there");
        assert!(lists.set_collapsed(1, true) && lists.groups()[1].collapsed);
        assert!(!lists.set_collapsed(1, true), "collapsed already");
        lists.reveal_group(1);
        assert!(!lists.groups()[1].collapsed);
        assert!(lists.set_pinned_collapsed(true) && lists.pinned_collapsed());
        assert!(!lists.set_pinned_collapsed(true));
        lists.toggle_day(Age::Today);
        assert!(lists.unfolded_days().contains(&Age::Today));
        lists.toggle_day(Age::Today);
        assert!(lists.unfolded_days().is_empty());

        let place = lists.move_group(0, 1).expect("both are there");
        assert_eq!((place(0), place(1)), (1, 0));
        assert_eq!(lists.groups()[1].path, folders[0].path());
        assert!(lists.move_group(1, 1).is_none() && lists.move_group(0, 2).is_none());

        lists.set_view(SidebarList::Time);
        assert!(lists.time_shown());
        lists.set_view(SidebarList::Archived);
        assert!(lists.archived_shown());
        lists.back_from_archived();
        assert_eq!(lists.view(), SidebarList::Time, "the grouping it came from");
        assert_eq!(
            lists.new_session_folder(None),
            Some(lists.groups()[0].path.clone())
        );
    }
}
