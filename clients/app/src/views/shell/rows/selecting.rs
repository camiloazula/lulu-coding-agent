//! Selecting sessions in the sidebar and acting on several together (`app.md`
//! §7, §13): `⌘`-click adds or takes off a row, `⇧`-click selects from the row
//! last clicked, `⇧↓` `⇧↑` extend from the row the keyboard is on, `⌘A`
//! selects every row drawn and `esc` clears; then the row's menu archives,
//! closes or deletes them together (restores them, in the Archived view).
//!
//! The selection is kept by session id, in the order it was made, and is
//! never more than the rows drawn: a session that leaves the lists, a fold
//! or a collapsed workspace that hides it, a search, another view and the rail
//! all take it out of the selection, so nothing is done to a row you cannot
//! see. Only a saved session (a row with an id) can be selected, and a session
//! shown twice (Needs you's mirror and its workspace's row) is selected once
//! and drawn selected in both. A `⇧` range runs over the rows as drawn, the
//! mirror and the row each a place of their own, from the row (not the
//! session) last clicked, and replaces the range before it; the rows toggled
//! with `⌘` stay.
//!
//! Every action names its sessions when the menu opens and clears the
//! selection when it is chosen. What it does to each one is the single
//! session's own path: Archive and Archive all done share one function
//! (`archiving.rs`), Close is the Close path, Delete asks once on the Close
//! ask's card, and Restore is Restore's.
//!
//! The rows picked, and deleting a row or the rows picked, are both here:
//! the selection's flows on the window, then Delete, of one session
//! (`delete_session`) and of several (`delete_many`).

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::{App, Context, Window};

use crate::views::shell::archiving::{
    self,
    words::{delete_body, deleted_words},
};
use crate::views::shell::closing::{in_use_stay, sessions, Ask, Closing};
use crate::views::shell::rows::archived_key;
use crate::views::shell::trees::{self, Departure, Removal};
use crate::views::shell::Shell;

/// The sessions selected in the sidebar, by id, in the order they were
/// selected, with the row a range grows from. Never more than the rows drawn
/// ([`Self::prune`]); what is done to them is the window's (`archiving.rs`,
/// `closing.rs`, `rows.rs`).
#[derive(Debug, Default)]
pub struct Selection {
    /// The selected sessions, by id, in the order they were selected.
    ids: Vec<String>,
    /// The row a `⇧`-click or `⇧↓` selects from: the one last clicked or
    /// toggled, by its row key (a session shown twice has two).
    anchor: Option<String>,
    /// The ids the last `⇧` range added to the selection (those the `⌘`-toggled
    /// rows did not already hold): the next range takes them off first.
    ranged: Vec<String>,
}

/// The sessions a menu is for when it is opened on one of several selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Picked {
    /// Their ids, in the order they were selected.
    pub ids: Vec<String>,
    /// How many of them are open in the window: what Close is offered for.
    pub open: usize,
}

/// A row a selection may be made over: its key, and the id of its session
/// when it is saved.
pub(in crate::views::shell) struct Pickable {
    pub(in crate::views::shell) key: String,
    pub(in crate::views::shell) id: Option<String>,
}

impl Selection {
    /// The ids of the selected sessions, in the order they were selected.
    #[must_use]
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// Whether the session `id` is selected: its row is drawn so.
    #[must_use]
    pub fn holds(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.ids.iter().any(|picked| picked == id))
    }

    /// Nothing is selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Take out of the selection what is not in `drawn`, the rows the sidebar
    /// draws.
    pub(in crate::views::shell) fn prune(&mut self, drawn: Vec<Pickable>) {
        let drawn: HashSet<String> = drawn.into_iter().filter_map(|row| row.id).collect();
        self.ids.retain(|id| drawn.contains(id));
        self.ranged.retain(|id| drawn.contains(id));
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(in crate::views::shell) fn clear(&mut self) -> bool {
        let had = !self.ids.is_empty();
        self.ids.clear();
        self.ranged.clear();
        self.anchor = None;
        had
    }

    /// A plain click on the row `key`: the selection goes, and the row is
    /// where a `⇧`-click selects from. Whether there was a selection.
    pub(in crate::views::shell) fn click(&mut self, key: &str) -> bool {
        let had = self.clear();
        self.anchor = Some(key.to_string());
        had
    }

    /// `⌘`-click on the row `key` of the session `id`: it joins the selection,
    /// or leaves it; the row is where a `⇧`-click selects from, and the range
    /// before it is the selection's own from now on. Whether it changed:
    /// nothing does when `order` has no row of `id`.
    pub(in crate::views::shell) fn toggle(
        &mut self,
        key: &str,
        id: &str,
        order: &[Pickable],
    ) -> bool {
        if order.iter().all(|row| row.id.as_deref() != Some(id)) {
            return false;
        }
        if self.holds(Some(id)) {
            self.ids.retain(|picked| picked != id);
        } else {
            self.ids.push(id.to_string());
        }
        self.ranged.clear();
        self.anchor = Some(key.to_string());
        true
    }

    /// Make the rows `from` to `to` of `order` the selection's range: what the
    /// range before held and the `⌘`-toggled rows did not is taken off, and
    /// every saved row from one to the other joins. A range replaces the one
    /// before it, as Finder's does.
    fn select_range(&mut self, order: &[Pickable], from: usize, to: usize) {
        let before = std::mem::take(&mut self.ranged);
        self.ids.retain(|id| !before.contains(id));
        for row in &order[from.min(to)..=from.max(to)] {
            if let Some(id) = row.id.as_ref().filter(|id| !self.holds(Some(id))) {
                self.ids.push(id.clone());
                self.ranged.push(id.clone());
            }
        }
    }

    /// `⇧`-click on the row `key`: the range from the row last clicked to this
    /// one, as drawn in `order`, is selected, and replaces the range before
    /// it. With no row clicked yet it selects the row alone. Whether it
    /// changed: nothing does when `order` has no row `key`.
    pub(in crate::views::shell) fn select_to(&mut self, key: &str, order: &[Pickable]) -> bool {
        let Some(to) = order.iter().position(|row| row.key == key) else {
            return false;
        };
        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| order.iter().position(|row| row.key == anchor));
        let from = from.unwrap_or_else(|| {
            self.anchor = Some(key.to_string());
            to
        });
        self.select_range(order, from, to);
        true
    }

    /// `⌘A` on a row: every row of `order`.
    pub(in crate::views::shell) fn select_all(&mut self, order: &[Pickable]) {
        for id in order.iter().filter_map(|row| row.id.as_ref()) {
            if !self.holds(Some(id)) {
                self.ids.push(id.clone());
            }
        }
        self.ranged.clear();
        if self.anchor.is_none() {
            self.anchor = order.first().map(|row| row.key.clone());
        }
    }

    /// `⇧↓` and `⇧↑` on the row at `at` of `order`: the keyboard moves `by`
    /// rows, to the next that has a saved session, and the range from the row
    /// the selection grows from to it is selected, replacing the range before
    /// it (so `⇧↑` after `⇧↓` shrinks). With nothing selected the row the
    /// keyboard is on is where it grows from. On a row not saved yet, with
    /// nothing to extend, the keyboard moves on without selecting it. The
    /// place in `order` the keyboard moves to, if there is one.
    pub(in crate::views::shell) fn extend(
        &mut self,
        at: usize,
        by: isize,
        order: &[Pickable],
    ) -> Option<usize> {
        let saved = |row: &Pickable| row.id.is_some();
        let target = if by < 0 {
            (0..at).rev().find(|to| saved(&order[*to]))
        } else {
            (at + 1..order.len()).find(|to| saved(&order[*to]))
        };
        let from = self.anchor.as_deref().filter(|_| !self.ids.is_empty());
        let from = from.and_then(|anchor| order.iter().position(|row| row.key == anchor));
        match from {
            Some(from) => self.select_range(order, from, target.unwrap_or(at)),
            // Nothing to extend from a row that cannot be selected.
            None if !saved(&order[at]) => {}
            None => {
                self.anchor = Some(order[at].key.clone());
                self.select_range(order, at, target.unwrap_or(at));
            }
        }
        target
    }
}

impl Shell {
    // -- the selection ---------------------------------------------------

    /// The rows a selection may be made over, in the order they are drawn
    /// (`drawn_rows`, or the Archived view's rows): each row by its key, with
    /// the id of its session when it is saved. Needs you's mirror of a session
    /// and its row in the workspace are two entries with one id. Nothing in
    /// the search's results.
    fn selectable(&self, cx: &App) -> Vec<Pickable> {
        if !self.search.query().trim().is_empty() {
            return Vec::new();
        }
        if self.lists.archived_shown() {
            return self
                .lists
                .archived_view()
                .iter()
                .flat_map(|(_, rows)| rows.iter())
                .map(|row| Pickable {
                    key: archived_key(row),
                    id: Some(row.id.clone()),
                })
                .collect();
        }
        self.drawn_rows(&self.sidebar(cx))
            .into_iter()
            .map(|row| Pickable {
                key: row.key,
                id: row.entry.id,
            })
            .collect()
    }

    /// Take out of the selection what the sidebar does not draw as a row any
    /// more: read before each frame.
    pub(in crate::views::shell) fn prune_selection(&mut self, cx: &App) {
        if self.rows.selection.is_empty() {
            return;
        }
        let drawn = self.selectable(cx);
        self.rows.selection.prune(drawn);
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(in crate::views) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.rows.selection.clear();
        if had {
            cx.notify();
        }
        had
    }

    /// A plain click on the row `key` ([`Selection::click`]).
    pub(in crate::views) fn click_row(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.rows.selection.click(key) {
            cx.notify();
        }
    }

    /// `⌘`-click on the row `key` of the session `id` ([`Selection::toggle`]).
    pub(in crate::views) fn toggle_selected(
        &mut self,
        key: &str,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let order = self.selectable(cx);
        if self.rows.selection.toggle(key, id, &order) {
            cx.notify();
        }
    }

    /// `⇧`-click on the row `key` ([`Selection::select_to`]).
    pub(in crate::views) fn select_to(&mut self, key: &str, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        if self.rows.selection.select_to(key, &order) {
            cx.notify();
        }
    }

    /// `⌘A` on a row: every row drawn.
    pub(in crate::views) fn select_all(&mut self, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        self.rows.selection.select_all(&order);
        cx.notify();
    }

    /// `⇧↓` and `⇧↑` on the row `key` ([`Selection::extend`]): the keyboard
    /// moves to the row the selection grew to.
    pub(in crate::views) fn extend_selection(
        &mut self,
        key: &str,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.selectable(cx);
        let Some(at) = order.iter().position(|row| row.key == key) else {
            return;
        };
        let target = self.rows.selection.extend(at, by, &order);
        if let Some(handle) = target.and_then(|to| self.rows.row_handle(&order[to].key)) {
            window.focus(handle, cx);
        }
        cx.notify();
    }

    /// What a menu opened on the session `id` is for: the whole selection when
    /// `id` is one of two or more selected, else the row alone.
    pub(in crate::views) fn picked_for(&self, id: Option<&str>, cx: &App) -> Option<Picked> {
        let selected = self.rows.selection.ids();
        if selected.len() < 2 || !self.rows.selection.holds(id) {
            return None;
        }
        let open = selected
            .iter()
            .filter(|id| self.sessions.of_id(id, cx).is_some())
            .count();
        Some(Picked {
            ids: selected.to_vec(),
            open,
        })
    }

    /// `⌘⌫` on a row: the selection's delete when the row is one of several
    /// selected, else the row's.
    pub(in crate::views) fn delete_row(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.picked_for(Some(id), cx) {
            Some(picked) => self.delete_many(picked.ids, window, cx),
            None => self.delete_session(id, window, cx),
        }
    }

    /// Delete N…: asks once, on the Close ask's card, and only its button
    /// deletes. A session in use is refused, counted in the ask, and left out.
    pub(in crate::views::shell) fn delete_many(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_selection(cx);
        let (idle, staying) = self.split_in_use(&ids, cx);
        if idle.is_empty() {
            if staying > 0 {
                self.say(&in_use_stay(staying), cx);
            }
            return;
        }
        // What the sidebar calls each, else its saved or archived name: an open
        // session saved since the lists were read is still its first message.
        let entries = self.all_entries(cx);
        let titles: Vec<String> = idle
            .iter()
            .map(|id| {
                entries
                    .iter()
                    .flat_map(|(_, listed)| listed)
                    .find(|entry| entry.id.as_deref() == Some(id))
                    .map(|entry| entry.title.clone())
                    .or_else(|| self.lists.title_of_saved(id))
                    .unwrap_or_else(|| id.clone())
            })
            .collect();
        let ask = Ask {
            title: format!("Delete {}?", sessions(idle.len())),
            body: delete_body(&titles, staying),
            what: Closing::DeleteMany(idle),
            yes: "Delete",
            no: "Keep",
        };
        self.closing.put_up(ask, window, cx);
    }

    /// The answer was Delete: a turn may have started while the card was up,
    /// so those in use are counted again and left out; the others are
    /// deleted as one is, with the worktrees as Archive all done leaves them.
    pub(in crate::views::shell) fn delete_many_now(
        &mut self,
        ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (idle, staying) = self.split_in_use(ids, cx);
        if staying > 0 {
            self.say(&in_use_stay(staying), cx);
        }
        if idle.is_empty() {
            return;
        }
        let Some(env) = self.env.clone() else {
            return;
        };
        let trees = self.trees_of(&idle, cx);
        let leaving = self.leave_window(&idle, trees, window, cx);
        let (fleet, memory) = (env.fleet.clone(), Arc::clone(&env.memory));
        let archiving::Leaving {
            ids,
            stops,
            trees,
            open,
        } = leaving;
        let wanted = ids.clone();
        let deleted = env.bridge.run(async move {
            // The agents are stopped (their last save done) before their
            // sessions go, or that save would bring them back.
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            let mut outcomes = Vec::new();
            for id in &wanted {
                outcomes.push(agent::sessions::delete(memory.as_ref(), id, false).await);
            }
            let all = outcomes
                .iter()
                .all(|outcome| matches!(outcome, agent::sessions::SessionChange::Deleted(_)));
            let trouble = if all {
                trees::leave_all(Arc::clone(&memory), trees, open).await
            } else {
                None
            };
            (outcomes, trouble)
        });
        cx.spawn(async move |this, cx| {
            let (said, trouble) = match deleted.await {
                Ok((outcomes, trouble)) => (deleted_words(&outcomes), trouble),
                Err(failed) => (
                    agent::present::session_delete_failed(&failed.to_string()),
                    None,
                ),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.lists.end_change(&ids);
                shell.say(&said, cx);
                if let Some(trouble) = trouble {
                    shell.say(&trouble, cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    // -- delete ----------------------------------------------------------------

    /// Delete the saved session `id` after one question, in the TUI's words
    /// (Delete / Keep): refused, with a notice, while a turn of it runs.
    pub fn delete_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_in_use(id, cx) {
            self.say(&agent::present::session_in_use(id), cx);
            return;
        }
        let detail = self.lists.title_of_saved(id).unwrap_or_default();
        let ask = Ask {
            what: Closing::Delete(id.to_string()),
            title: format!("{}?", agent::present::delete_session(id)),
            body: detail,
            yes: "Delete",
            no: "Keep",
        };
        self.closing.put_up(ask, window, cx);
    }

    /// Whether a turn of the open session saved as `id` runs or waits on you:
    /// its save would bring a deleted session back, and a session in use is
    /// not put away under the person using it.
    pub(in crate::views::shell) fn session_in_use(&self, id: &str, cx: &App) -> bool {
        self.sessions
            .of_id(id, cx)
            .is_some_and(|at| self.sessions.open[at].session_view.read(cx).state().busy())
    }

    /// The answer was Delete: stop the session's agent if it is open (so
    /// that its last save is done), then delete it through the memory
    /// capability.
    pub(in crate::views::shell) fn delete_now(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The turn may have started while the question was up.
        if self.session_in_use(id, cx) {
            self.say(&agent::present::session_in_use(id), cx);
            return;
        }
        // A session in a worktree leaves it: removed when nothing in it is
        // uncommitted, else after you say (`trees.rs`).
        self.decide_tree(id, Departure::Delete, window, cx);
    }

    /// Delete the session `id`, its worktree (if it had one) to be removed as
    /// `removal` says once the session is gone.
    pub(in crate::views::shell) fn delete_run(
        &mut self,
        id: &str,
        removal: Option<Removal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The turn may have started while a question was up.
        if self.session_in_use(id, cx) {
            self.say(&agent::present::session_in_use(id), cx);
            return;
        }
        let Some(env) = self.env.clone() else {
            return;
        };
        self.rows.drop_rename_of(&[id.to_string()]);
        self.lists.begin_change(&[id.to_string()]);
        let stops = match self.sessions.of_id(id, cx) {
            Some(at) => self.leave_session(at, window, cx),
            None => Vec::new(),
        };
        let (fleet, memory, wanted) = (env.fleet.clone(), Arc::clone(&env.memory), id.to_string());
        // The agent is stopped (its last save done) before the session goes,
        // or that save would bring it back; the SDK says what came of it.
        let deleted = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            let outcome = agent::sessions::delete(memory.as_ref(), &wanted, false).await;
            // The worktree goes with the session; the branch stays.
            let freed = match (&outcome, removal) {
                (agent::sessions::SessionChange::Deleted(_), Some(removal)) => {
                    trees::discard(removal).await
                }
                _ => None,
            };
            (outcome, freed)
        });
        let gone = id.to_string();
        cx.spawn(async move |this, cx| {
            let (said, freed) = match deleted.await {
                Ok((outcome, freed)) => (outcome.words().to_string(), freed),
                Err(failed) => (
                    agent::present::session_delete_failed(&failed.to_string()),
                    None,
                ),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.lists.end_change(&[gone]);
                shell.say(&said, cx);
                if let Some(freed) = freed {
                    shell.say(&freed, cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(keys: &[(&str, Option<&str>)]) -> Vec<Pickable> {
        keys.iter()
            .map(|(key, id)| Pickable {
                key: (*key).to_string(),
                id: id.map(str::to_string),
            })
            .collect()
    }

    /// A table of steps over the rows `a b - c d` (`-` a session not saved
    /// yet), and the selection after each.
    #[test]
    fn a_selection_grows_by_toggles_and_ranges_and_never_past_the_rows() {
        let order = rows(&[
            ("a", Some("a")),
            ("b", Some("b")),
            ("open-1", None),
            ("c", Some("c")),
            ("d", Some("d")),
        ]);
        let mut selection = Selection::default();
        assert!(!selection.click("a"), "nothing was selected");
        assert!(selection.toggle("c", "c", &order));
        assert_eq!(selection.ids(), ["c"]);
        assert!(!selection.toggle("x", "x", &order), "no such row");
        assert!(selection.select_to("d", &order));
        assert_eq!(selection.ids(), ["c", "d"], "from the row toggled");
        assert!(selection.select_to("b", &order));
        assert_eq!(selection.ids(), ["c", "b"], "the range before is replaced");
        assert!(!selection.select_to("x", &order));
        assert!(selection.holds(Some("b")) && !selection.holds(Some("d")));
        assert!(!selection.holds(None));
        assert_eq!(
            selection.extend(1, 1, &order),
            Some(3),
            "over the row not saved"
        );
        assert_eq!(selection.ids(), ["c"]);
        selection.prune(rows(&[("a", Some("a")), ("b", Some("b"))]));
        assert!(selection.is_empty(), "c is not drawn");
        assert_eq!(selection.extend(2, 1, &order), Some(3));
        assert!(selection.is_empty(), "nothing extends from a row not saved");
        assert_eq!(selection.extend(0, -1, &order), None);
        assert_eq!(selection.ids(), ["a"], "the row the keyboard is on");
        selection.select_all(&order);
        assert_eq!(selection.ids(), ["a", "b", "c", "d"]);
        assert!(selection.clear());
        assert!(!selection.clear());
    }
}
