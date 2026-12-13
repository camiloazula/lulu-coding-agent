//! Putting sessions away and bringing them back (`app.md` §7, §13): Archive on
//! a row, in the strip's menu and on `⇧⌘A`, Archive all done on a workspace's
//! header, Restore in the Archived view, and the views of the column.
//!
//! Archive is the memory capability's (`SessionMeta::archived`) and what it
//! says is `agent::sessions`': the words of every outcome and the refusal
//! while a turn of the session runs or waits, which the TUI's `/archive` gives
//! too. What is the window's is what follows: an open session is closed first,
//! by the Close path (`closing.rs`; it asks nothing of a session that is
//! idle), its row leaves the column at once, and the lists are read again once
//! the change is made. Opening an archived session restores it (the agent's
//! `LoadSession` does it, and says so).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{App, Context, Window};

use super::closing::{in_use_stay, sessions, Ask, Closing};
use super::trees::{self, Departure, Removal};
use super::Shell;
use crate::directory::{self, View};
use crate::sessions::SessionRow;

/// What many archives came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
fn archived_words(outcomes: &[agent::sessions::Outcome]) -> String {
    many_words(
        outcomes,
        |outcome| matches!(outcome, agent::sessions::Outcome::Archived(_)),
        "Archived",
    )
}

/// What many sessions' `done` outcomes came to, in one line: the SDK's own
/// words for one, `verb` and how many for several, and the first outcome that
/// is not `done` when there is one.
pub(super) fn many_words(
    outcomes: &[agent::sessions::Outcome],
    done: impl Fn(&agent::sessions::Outcome) -> bool,
    verb: &str,
) -> String {
    if let Some(trouble) = outcomes.iter().find(|outcome| !done(outcome)) {
        return trouble.words().to_string();
    }
    match outcomes {
        [one] => one.words().to_string(),
        many => format!("{verb} {}", sessions(many.len())),
    }
}

/// The sessions of a batch that leaves the window (archived, or deleted) and
/// what it needs once they are gone.
pub(super) struct Leaving {
    /// The sessions.
    pub ids: Vec<String>,
    /// The agents of those that were open, to stop first.
    pub stops: Vec<tokio::sync::mpsc::Sender<agent::AgentOp>>,
    /// Their worktrees, each once, as `(workspace, name)`.
    pub trees: Vec<(PathBuf, String)>,
    /// The worktrees the sessions still open work in.
    pub open: Vec<(PathBuf, String)>,
}

impl Shell {
    /// The Archived view is the one drawn: it is the chosen view, and the
    /// sidebar draws it.
    pub(in crate::views) fn archived_shown(&self) -> bool {
        self.view == View::Archived
    }

    /// The By time view is the one drawn.
    pub(in crate::views) fn time_shown(&self) -> bool {
        self.view == View::Time
    }

    /// Show `view` in the sidebar's column. Every view brings the sidebar back
    /// if it was hidden and leaves the search, whose results would hide it; the
    /// Archived view reads its lists. A way of grouping is kept between
    /// launches, the Archived view is not. By time has no headers, so a
    /// workspace may have been collapsed under the session in front: coming
    /// back to By workspace opens its workspace, and its row is in sight.
    pub fn show_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.clear_selection(cx);
        if view == View::Workspaces && self.view != View::Workspaces {
            let front = self.open.get(self.front);
            let pinned = front
                .and_then(|slot| slot.ws.read(cx).current.clone())
                .is_some_and(|id| self.is_pinned(&id));
            // A pinned session's row is in Pinned, not in its workspace.
            if let Some(group) = front.map(|slot| slot.group).filter(|_| !pinned) {
                self.reveal_group(group);
            }
        }
        self.view = view;
        if let Some(by) = view.group_by() {
            self.group_by = by;
        }
        self.keep_soon(cx);
        self.dock.show();
        self.clear_search(window, cx);
        if view == View::Archived {
            self.refresh_groups(cx);
        }
        cx.notify();
    }

    /// `esc` on a row of the Archived view, or its `← Back to sessions`: the
    /// column lists the sessions as it was grouped (by workspace or by time)
    /// and the keyboard goes back to the session.
    pub fn leave_archived(&mut self, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.view = View::of(self.group_by);
        self.leave_rows(cx);
    }

    /// `⇧⌘A`: the session in front is put away.
    pub fn archive_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.front().and_then(|ws| ws.read(cx).current.clone());
        match id {
            Some(id) => self.archive_session(&id, window, cx),
            // Nothing is saved to put away yet: the SDK's words.
            None => self.say(agent::present::ARCHIVE_NOTHING_SAVED, cx),
        }
    }

    /// Whether the session `id` is in one of the lists the window has read.
    fn is_listed(&self, id: &str) -> bool {
        self.groups
            .iter()
            .flat_map(|group| group.saved.iter().chain(&group.archived))
            .any(|row| row.id == id)
    }

    /// Archive the saved session `id`. Refused, with the SDK's notice, while a
    /// turn of it runs or waits. An open session is closed first and its row
    /// leaves the column at once; the agent is stopped before the mark is set
    /// (its last save is done), and the lists are read again after. A session
    /// no list holds (its id was reserved and nothing saved, a first turn that
    /// failed) is closed only if the store has it.
    pub fn archive_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_in_use(id, cx) {
            self.archive_checked(id, None, window, cx);
            return;
        }
        // A session in a worktree leaves it: removed when nothing in it is
        // uncommitted, else after you say (`trees.rs`); then it is archived.
        self.decide_tree(id, Departure::Archive, window, cx);
    }

    /// Archive the session `id`, its worktree (if it had one) to be removed as
    /// `removal` says once the session is put away.
    pub(super) fn archive_checked(
        &mut self,
        id: &str,
        removal: Option<Removal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let in_use = self.session_in_use(id, cx);
        if in_use || self.is_listed(id) {
            self.archive_now(id, in_use, removal, window, cx);
            return;
        }
        let (memory, wanted) = (Arc::clone(&env.memory), id.to_string());
        let saved = env
            .bridge
            .run(async move { memory.session_meta(&wanted).await.is_some() });
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await.unwrap_or(false);
            let _ = this.update_in(cx, |shell, window, cx| {
                if saved {
                    shell.archive_now(&id, false, removal, window, cx);
                } else {
                    shell.say(agent::present::ARCHIVE_NOTHING_SAVED, cx);
                }
            });
        })
        .detach();
    }

    /// Close the open session `id` (unless `in_use`: the SDK then says why not)
    /// and archive it; its worktree is removed after, as `removal` says.
    fn archive_now(
        &mut self,
        id: &str,
        in_use: bool,
        removal: Option<Removal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let ids = [id.to_string()];
        let mut stops = Vec::new();
        if !in_use {
            self.begin_change(&ids);
            if let Some(at) = self.slot_of_id(id, cx) {
                stops = self.leave_session(at, window, cx);
            }
            if self
                .renaming
                .as_ref()
                .is_some_and(|renaming| renaming.id() == id)
            {
                self.renaming = None;
            }
            self.away(&ids);
        }
        let (fleet, memory, wanted) = (env.fleet.clone(), Arc::clone(&env.memory), id.to_string());
        let archived = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            let outcome =
                agent::sessions::archive_current(memory.as_ref(), Some(&wanted), in_use).await;
            // The worktree goes with the session once it is put away, its
            // agent stopped; the branch stays.
            let freed = match (&outcome, removal) {
                (agent::sessions::Outcome::Archived(_), Some(removal)) if !in_use => {
                    trees::discard(removal).await
                }
                _ => None,
            };
            (outcome, freed)
        });
        cx.spawn(async move |this, cx| {
            let (said, freed) = match archived.await {
                Ok((outcome, freed)) => (outcome.words().to_string(), freed),
                Err(failed) => (
                    agent::present::session_archive_failed(true, &failed.to_string()),
                    None,
                ),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.end_change(&ids);
                shell.say(&said, cx);
                if let Some(freed) = freed {
                    shell.say(&freed, cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// Take the sessions `ids` out of the column now: the lists meanwhile
    /// leave them out until the change is made.
    fn away(&mut self, ids: &[String]) {
        for group in &mut self.groups {
            group.saved.retain(|row| !ids.contains(&row.id));
        }
    }

    /// Restore the archived session `id`: back in its workspace's list. The
    /// words are the SDK's.
    pub fn restore_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.restore_sessions(&[id.to_string()], cx);
    }

    /// Restore the archived sessions `ids`: each is back in its workspace's
    /// list. The words are the SDK's for one, and `Restored N sessions` for
    /// several (or the first thing that went wrong).
    pub(super) fn restore_sessions(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        self.begin_change(ids);
        for group in &mut self.groups {
            group.archived.retain(|row| !ids.contains(&row.id));
        }
        cx.notify();
        let (memory, wanted, ids) = (Arc::clone(&env.memory), ids.to_vec(), ids.to_vec());
        let restored = env.bridge.run(async move {
            let mut outcomes = Vec::new();
            for id in &wanted {
                outcomes.push(agent::sessions::archive(memory.as_ref(), id, false, false).await);
            }
            outcomes
        });
        cx.spawn(async move |this, cx| {
            let said = match restored.await {
                Ok(outcomes) => many_words(
                    &outcomes,
                    |outcome| matches!(outcome, agent::sessions::Outcome::Restored(_)),
                    "Restored",
                ),
                Err(failed) => agent::present::session_archive_failed(false, &failed.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.end_change(&ids);
                shell.say(&said, cx);
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// Open a row of the Archived view: the column lists the sessions again
    /// and the session opens, which restores it (and says so).
    pub fn open_archived(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.view = View::of(self.group_by);
        self.open_session(id, None, window, cx);
        cx.notify();
    }

    /// Every session of the workspace at `group` that is not archived, newest
    /// first, off the window's thread: not the newest few the sidebar lists,
    /// so that Archive all done counts and archives them all, the ones the
    /// fold hides and the ones past the sidebar's limit.
    fn read_every_session(
        &self,
        group: usize,
        cx: &Context<Self>,
    ) -> Option<gpui_kit::Task<Option<Vec<SessionRow>>>> {
        let env = self.env.clone()?;
        let path = self.groups.get(group)?.path.clone();
        let (memory, wanted) = (Arc::clone(&env.memory), path);
        let listed = env.bridge.run(async move {
            agent::sessions::workspace_sessions_up_to(
                |n| agent::sessions::listed(memory.as_ref(), n, false),
                &wanted,
                usize::MAX,
            )
            .await
        });
        let clock = self.clock;
        Some(cx.spawn(async move |_, _| {
            let listed = listed.await.ok()?;
            Some(crate::sessions::rows(listed, clock.now_utc(), clock.zone()))
        }))
    }

    /// The sessions of the workspace at `group` as the sidebar would list them
    /// if it listed every one: `rows` with what is open in it.
    fn every_entry(&self, group: usize, rows: &[SessionRow], cx: &App) -> Vec<directory::Entry> {
        let opens = self.opens(cx);
        let folder = self
            .groups
            .get(group)
            .map_or(Path::new(""), |found| found.path.as_path());
        directory::entries(
            folder,
            self.git.states(),
            rows,
            &self.opens_in(&opens, group),
            Some(self.front),
        )
    }

    /// Archive all done, on the header of the workspace at `group`: asks once,
    /// on the Close ask's card, how many of its sessions are idle (running or
    /// waiting ones stay) and archives them on the answer.
    pub fn archive_all_done(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.groups.get(group) else {
            return;
        };
        let key = found.key.clone();
        let Some(read) = self.read_every_session(group, cx) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let Some(rows) = read.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.ask_to_archive_all(&key, &rows, window, cx);
            });
        })
        .detach();
    }

    fn ask_to_archive_all(
        &mut self,
        key: &Path,
        rows: &[SessionRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = directory::position_of(&self.groups, key) else {
            return;
        };
        let name = self.groups[group].name.clone();
        let entries = self.every_entry(group, rows, cx);
        let count = directory::archivable(&entries).len();
        if count == 0 {
            self.say(&format!("Nothing to archive in {name}."), cx);
            return;
        }
        let staying = entries
            .iter()
            .filter(|entry| entry.id.is_some() && entry.state.busy())
            .count();
        let ask = Ask {
            what: Closing::ArchiveAll(key.to_path_buf()),
            title: format!("Archive {}?", sessions(count)),
            body: archive_all_body(staying),
            yes: "Archive",
            no: "Keep",
        };
        self.closing.put_up(ask, window, cx);
    }

    /// The answer was Archive: the workspace's sessions are read again (a turn
    /// may have started while the card was up), the idle ones closed, the
    /// window lands on an empty session of the workspace when the one in front
    /// went, and each is archived through the SDK.
    pub(super) fn archive_all_now(
        &mut self,
        key: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = directory::position_of(&self.groups, key) else {
            return;
        };
        let Some(read) = self.read_every_session(group, cx) else {
            return;
        };
        let key = key.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let Some(rows) = read.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.archive_all(&key, &rows, window, cx);
            });
        })
        .detach();
    }

    fn archive_all(
        &mut self,
        key: &Path,
        rows: &[SessionRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = directory::position_of(&self.groups, key) else {
            return;
        };
        let entries = self.every_entry(group, rows, cx);
        let idle = directory::archivable(&entries);
        let ids: Vec<String> = idle.iter().filter_map(|entry| entry.id.clone()).collect();
        // The worktrees of these sessions, as the rows know them: the sessions
        // past the sidebar's list are in no list the window holds.
        let trees: Vec<(PathBuf, String)> = idle
            .iter()
            .filter_map(|entry| agent::worktree::of_cwd(&entry.tree.as_ref()?.folder))
            .collect();
        self.archive_batch(ids, trees, 0, window, cx);
    }

    /// Put the sessions `ids` away together, as Archive all done and Archive N
    /// do: the open ones close, the window lands on an empty session of the
    /// workspace when the one in front was among them, and each is archived
    /// through the SDK. A batch is not asked about each worktree: those of
    /// `trees` with nothing uncommitted and no other session in them are
    /// removed, and the rest are kept and counted in the notice. `staying` is
    /// how many sessions in use were left out, and is said after the rest.
    pub(super) fn archive_batch(
        &mut self,
        ids: Vec<String>,
        trees: Vec<(PathBuf, String)>,
        staying: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        if ids.is_empty() {
            if staying > 0 {
                self.say(&in_use_stay(staying), cx);
            }
            return;
        }
        let Leaving {
            ids,
            stops,
            trees,
            open,
        } = self.leave_window(&ids, trees, window, cx);
        let (fleet, memory, wanted) = (env.fleet.clone(), Arc::clone(&env.memory), ids.clone());
        let archived = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            let mut outcomes = Vec::new();
            for id in &wanted {
                outcomes.push(agent::sessions::archive(memory.as_ref(), id, true, false).await);
            }
            // Only once every session is put away.
            let all = outcomes
                .iter()
                .all(|outcome| matches!(outcome, agent::sessions::Outcome::Archived(_)));
            let trouble = if all {
                trees::leave_all(Arc::clone(&memory), trees, open).await
            } else {
                None
            };
            (outcomes, trouble)
        });
        cx.spawn(async move |this, cx| {
            let (said, trouble) = match archived.await {
                Ok((outcomes, trouble)) => (archived_words(&outcomes), trouble),
                Err(failed) => (
                    agent::present::session_archive_failed(true, &failed.to_string()),
                    None,
                ),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.end_change(&ids);
                shell.say(&said, cx);
                if let Some(trouble) = trouble {
                    shell.say(&trouble, cx);
                }
                if staying > 0 {
                    shell.say(&in_use_stay(staying), cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// The sessions `ids` leave the window: their rows go from the lists at
    /// once, the open ones are taken out (and the window lands on an empty
    /// session of the workspace when the one in front is among them, as
    /// closing the last one does), and what is left to do once their agents
    /// are stopped comes back.
    pub(super) fn leave_window(
        &mut self,
        ids: &[String],
        mut trees: Vec<(PathBuf, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Leaving {
        trees.sort();
        trees.dedup();
        let mut places: Vec<usize> = ids
            .iter()
            .filter_map(|id| self.slot_of_id(id, cx))
            .collect();
        places.sort_unstable();
        let front_goes = places.contains(&self.front);
        let landing_group = self.open.get(self.front).map(|slot| slot.group);
        let landing = landing_group
            .and_then(|group| self.groups.get(group))
            .map(|group| group.path.clone());
        // Which workspaces are collapsed is the person's: the one the window
        // lands in opens, and no other does for the session that is in front
        // on the way there.
        let collapsed: Vec<bool> = self.groups.iter().map(|group| group.collapsed).collect();
        self.begin_change(ids);
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| ids.iter().any(|id| id == renaming.id()))
        {
            self.renaming = None;
        }
        self.away(ids);
        let stops = if places.is_empty() {
            Vec::new()
        } else {
            self.take_slots(&places, window, cx)
        };
        if let Some(path) = landing.filter(|_| front_goes) {
            self.new_session(path, window, cx);
            for (at, was) in collapsed.into_iter().enumerate() {
                if Some(at) != landing_group {
                    if let Some(group) = self.groups.get_mut(at) {
                        group.collapsed = was;
                    }
                }
            }
            self.keep_soon(cx);
        }
        self.after_close(cx);
        // The sessions still open (a running one stays) keep the worktrees they
        // work in.
        let open = self.open_trees(None);
        Leaving {
            ids: ids.to_vec(),
            stops,
            trees,
            open,
        }
    }

    /// The worktrees the sessions `ids` are in, as `(workspace, name)`;
    /// `leave_window` takes each once.
    pub(super) fn trees_of(&self, ids: &[String], cx: &App) -> Vec<(PathBuf, String)> {
        ids.iter()
            .filter_map(|id| self.worktree_of(id, cx))
            .collect()
    }

    /// Of `ids`, the sessions a turn runs or waits in, and the others.
    pub(super) fn split_in_use(&self, ids: &[String], cx: &App) -> (Vec<String>, usize) {
        let (busy, idle): (Vec<&String>, Vec<&String>) =
            ids.iter().partition(|id| self.session_in_use(id, cx));
        (idle.into_iter().cloned().collect(), busy.len())
    }

    /// Archive N: nothing is asked (Archived brings them back). A session in
    /// use stays and is counted; the others go as Archive all done sends them.
    pub(super) fn archive_many(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_selection(cx);
        let (idle, staying) = self.split_in_use(&ids, cx);
        let trees = self.trees_of(&idle, cx);
        self.archive_batch(idle, trees, staying, window, cx);
    }

    /// Restore N, in the Archived view: each is back in its workspace's list.
    pub(super) fn restore_many(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.restore_sessions(ids, cx);
    }
}

/// What the Archive all done ask says under its title: where the sessions go
/// and, when some are in use, that they stay.
fn archive_all_body(staying: usize) -> String {
    let mut body = "They leave the sidebar and stay saved: search finds them and Archived \
                    brings them back."
        .to_string();
    if staying > 0 {
        let _ = write!(body, " {}", in_use_stay(staying));
    }
    body
}

#[cfg(test)]
mod tests {
    use agent::sessions::Outcome;

    use super::*;

    #[test]
    fn one_archive_says_the_sdks_words_and_many_say_how_many() {
        let one = [Outcome::Archived("Archived fix the bridge".into())];
        assert_eq!(archived_words(&one), "Archived fix the bridge");
        let many = [
            Outcome::Archived("Archived a".into()),
            Outcome::Archived("Archived b".into()),
        ];
        assert_eq!(archived_words(&many), "Archived 2 sessions");
    }

    #[test]
    fn the_ask_says_how_many_sessions_in_use_stay_in_the_right_number() {
        assert!(archive_all_body(0).ends_with("brings them back."));
        assert!(archive_all_body(1).ends_with(" 1 session in use stays."));
        assert!(archive_all_body(2).ends_with(" 2 sessions in use stay."));
    }

    #[test]
    fn the_first_thing_that_went_wrong_is_what_is_said() {
        let outcomes = [
            Outcome::Archived("Archived a".into()),
            Outcome::Failed("Could not archive b: disk full".into()),
            Outcome::Said("Session c not found".into()),
        ];
        assert_eq!(archived_words(&outcomes), "Could not archive b: disk full");
    }
}
