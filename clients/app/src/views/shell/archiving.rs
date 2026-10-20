//! Putting sessions away and bringing them back (`app.md` §7, §13): Archive on
//! a row, in the strip's menu and on `⇧⌘A`, Archive all done on a workspace's
//! header, Restore in the Archived view, and the view itself.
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
use std::path::Path;
use std::sync::Arc;

use gpui_kit::{Context, Window};

use super::closing::{sessions, Ask, Closing};
use super::Shell;
use crate::directory::{self, View};

/// What many archives came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
fn archived_words(outcomes: &[agent::sessions::Outcome]) -> String {
    use agent::sessions::Outcome;
    if let Some(trouble) = outcomes
        .iter()
        .find(|outcome| !matches!(outcome, Outcome::Archived(_)))
    {
        return trouble.words().to_string();
    }
    match outcomes {
        [one] => one.words().to_string(),
        many => format!("Archived {}", sessions(many.len())),
    }
}

impl Shell {
    /// The Archived view is the one drawn: it is the chosen view, and the
    /// sidebar is wide enough to draw it (the rail is not).
    pub(in crate::views) fn archived_shown(&self) -> bool {
        self.view == View::Archived && !self.compact
    }

    /// Show `view` in the sidebar's column. The Archived view brings the
    /// sidebar back if it was hidden and leaves the search, whose results
    /// would hide it; the lists are read again.
    pub fn show_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.view = view;
        if view == View::Archived {
            self.sidebar_hidden = false;
            self.clear_search(window, cx);
            self.refresh_groups(cx);
        }
        cx.notify();
    }

    /// `esc` on a row of the Archived view, or its `← Back to sessions`: the
    /// column lists the workspaces again and the keyboard goes back to the
    /// session.
    pub fn leave_archived(&mut self, cx: &mut Context<Self>) {
        self.view = View::Workspaces;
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

    /// Archive the saved session `id`. Refused, with the SDK's notice, while a
    /// turn of it runs or waits. An open session is closed first and its row
    /// leaves the column at once; the agent is stopped before the mark is set
    /// (its last save is done), and the lists are read again after.
    pub fn archive_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let in_use = self.session_in_use(id, cx);
        let mut stops = Vec::new();
        if !in_use {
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
            self.away(&[id.to_string()]);
        }
        let (fleet, memory, wanted) = (env.fleet.clone(), Arc::clone(&env.memory), id.to_string());
        let archived = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            agent::sessions::archive_current(memory.as_ref(), Some(&wanted), in_use).await
        });
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let said = match archived.await {
                Ok(outcome) => outcome.words().to_string(),
                Err(failed) => agent::present::session_archive_failed(true, &failed.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.moving.remove(&id);
                shell.say(&said, cx);
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// Take the sessions `ids` out of the column now: the lists meanwhile
    /// leave them out until the change is made.
    fn away(&mut self, ids: &[String]) {
        for id in ids {
            self.moving.insert(id.clone());
            for group in &mut self.groups {
                group.saved.retain(|row| row.id != *id);
            }
        }
    }

    /// Restore the archived session `id`: back in its workspace's list. The
    /// words are the SDK's.
    pub fn restore_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        self.moving.insert(id.to_string());
        for group in &mut self.groups {
            group.archived.retain(|row| row.id != id);
        }
        cx.notify();
        let (memory, wanted) = (Arc::clone(&env.memory), id.to_string());
        let restored = env.bridge.run(async move {
            agent::sessions::archive(memory.as_ref(), &wanted, false, false).await
        });
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let said = match restored.await {
                Ok(outcome) => outcome.words().to_string(),
                Err(failed) => agent::present::session_archive_failed(false, &failed.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.moving.remove(&id);
                shell.say(&said, cx);
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// Open a row of the Archived view: the column lists the workspaces again
    /// and the session opens, which restores it (and says so).
    pub fn open_archived(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.view = View::Workspaces;
        self.open_session(id, None, window, cx);
        cx.notify();
    }

    /// Archive all done, on the header of the workspace at `group`: asks once,
    /// on the Close ask's card, how many of its sessions are idle (running or
    /// waiting ones stay) and archives them on the answer.
    pub fn archive_all_done(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.groups.get(group) else {
            return;
        };
        let (key, name) = (found.key.clone(), found.name());
        let entries = self
            .all_entries(cx)
            .into_iter()
            .find(|(at, _)| *at == group)
            .map(|(_, entries)| entries)
            .unwrap_or_default();
        let count = directory::archivable(&entries).len();
        if count == 0 {
            self.say(&format!("Nothing to archive in {name}."), cx);
            return;
        }
        let staying = entries
            .iter()
            .filter(|entry| entry.id.is_some() && entry.state.busy())
            .count();
        let mut body = "They leave the sidebar and stay saved: search finds them and Archived \
                        brings them back."
            .to_string();
        if staying > 0 {
            let _ = write!(body, " {} in use stays.", sessions(staying));
        }
        let ask = Ask {
            what: Closing::ArchiveAll(key),
            title: format!("Archive {}?", sessions(count)),
            body,
            yes: "Archive",
            no: "Keep",
        };
        self.put_up(ask, window, cx);
    }

    /// The answer was Archive: the workspace's idle sessions are closed, the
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
        let Some(env) = self.env.clone() else {
            return;
        };
        // Read again, not as the ask counted them: a turn may have started
        // while the card was up.
        let entries = self
            .all_entries(cx)
            .into_iter()
            .find(|(at, _)| *at == group)
            .map(|(_, entries)| entries)
            .unwrap_or_default();
        let idle = directory::archivable(&entries);
        let ids: Vec<String> = idle.iter().filter_map(|entry| entry.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let mut places: Vec<usize> = idle.iter().filter_map(|entry| entry.slot).collect();
        places.sort_unstable();
        let front_goes = places.contains(&self.front);
        self.away(&ids);
        let stops = if places.is_empty() {
            Vec::new()
        } else {
            self.take_slots(&places, window, cx)
        };
        if front_goes {
            let path = self.groups[group].path.clone();
            self.new_session(path, window, cx);
        }
        self.after_close(cx);
        let (fleet, memory, wanted) = (env.fleet.clone(), Arc::clone(&env.memory), ids.clone());
        let archived = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            let mut outcomes = Vec::new();
            for id in &wanted {
                outcomes.push(agent::sessions::archive(memory.as_ref(), id, true, false).await);
            }
            outcomes
        });
        cx.spawn(async move |this, cx| {
            let said = match archived.await {
                Ok(outcomes) => archived_words(&outcomes),
                Err(failed) => agent::present::session_archive_failed(true, &failed.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                for id in &ids {
                    shell.moving.remove(id);
                }
                shell.say(&said, cx);
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }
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
    fn the_first_thing_that_went_wrong_is_what_is_said() {
        let outcomes = [
            Outcome::Archived("Archived a".into()),
            Outcome::Failed("Could not archive b: disk full".into()),
            Outcome::Said("Session c not found".into()),
        ];
        assert_eq!(archived_words(&outcomes), "Could not archive b: disk full");
    }
}
