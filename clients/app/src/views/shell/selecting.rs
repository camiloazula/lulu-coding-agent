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

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Context, Window};

use super::closing::{in_use_stay, sessions, Ask, Closing};
use super::{archived_key, Shell};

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
struct Pickable {
    key: String,
    id: Option<String>,
}

/// How many titles the Delete ask names before `and N more`.
const NAMED: usize = 3;

/// What Close says when it is done: how many closed and how many stay.
fn closed_words(closed: usize, staying: usize) -> String {
    match (closed, staying) {
        (0, staying) => in_use_stay(staying),
        (closed, 0) => format!("Closed {}", sessions(closed)),
        (closed, staying) => format!("Closed {}; {}", sessions(closed), in_use_stay(staying)),
    }
}

/// The words under the title of the Delete ask: the first few titles, then how
/// many more, and how many sessions in use stay.
fn delete_body(titles: &[String], staying: usize) -> String {
    let mut body = titles
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if titles.len() > NAMED {
        let _ = write!(body, " and {} more", titles.len() - NAMED);
    }
    if staying > 0 {
        let _ = write!(body, ". {}", in_use_stay(staying));
    }
    body
}

impl Shell {
    /// The ids of the selected sessions, in the order they were selected.
    #[must_use]
    pub fn selected_ids(&self) -> &[String] {
        &self.selection
    }

    /// Whether the session `id` is selected: its row is drawn so.
    pub(in crate::views) fn is_selected(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.selection.iter().any(|picked| picked == id))
    }

    /// The rows a selection may be made over, in the order they are drawn
    /// (`drawn_rows`, or the Archived view's rows): each row by its key, with
    /// the id of its session when it is saved. Needs you's mirror of a session
    /// and its row in the workspace are two entries with one id. Nothing in
    /// the rail or the search's results.
    fn selectable(&self, cx: &App) -> Vec<Pickable> {
        if self.compact || !self.search.query.trim().is_empty() {
            return Vec::new();
        }
        if self.archived_shown() {
            return self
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
    pub(super) fn prune_selection(&mut self, cx: &App) {
        if self.selection.is_empty() {
            return;
        }
        let drawn: HashSet<String> = self
            .selectable(cx)
            .into_iter()
            .filter_map(|row| row.id)
            .collect();
        self.selection.retain(|id| drawn.contains(id));
        self.ranged.retain(|id| drawn.contains(id));
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(in crate::views) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = !self.selection.is_empty();
        self.selection.clear();
        self.ranged.clear();
        self.anchor = None;
        if had {
            cx.notify();
        }
        had
    }

    /// A plain click on the row `key`: the selection goes, and the row is
    /// where a `⇧`-click selects from.
    pub(in crate::views) fn click_row(&mut self, key: &str, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.anchor = Some(key.to_string());
    }

    /// `⌘`-click on the row `key` of the session `id`: it joins the selection,
    /// or leaves it; the row is where a `⇧`-click selects from, and the range
    /// before it is the selection's own from now on.
    pub(in crate::views) fn toggle_selected(
        &mut self,
        key: &str,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .selectable(cx)
            .iter()
            .all(|row| row.id.as_deref() != Some(id))
        {
            return;
        }
        if self.is_selected(Some(id)) {
            self.selection.retain(|picked| picked != id);
        } else {
            self.selection.push(id.to_string());
        }
        self.ranged.clear();
        self.anchor = Some(key.to_string());
        cx.notify();
    }

    /// Make the rows `from` to `to` of `order` the selection's range: what the
    /// range before held and the `⌘`-toggled rows did not is taken off, and
    /// every saved row from one to the other joins. A range replaces the one
    /// before it, as Finder's does.
    fn select_range(&mut self, order: &[Pickable], from: usize, to: usize) {
        let before = std::mem::take(&mut self.ranged);
        self.selection.retain(|id| !before.contains(id));
        for row in &order[from.min(to)..=from.max(to)] {
            if let Some(id) = row.id.as_ref().filter(|id| !self.is_selected(Some(id))) {
                self.selection.push(id.clone());
                self.ranged.push(id.clone());
            }
        }
    }

    /// `⇧`-click on the row `key`: the range from the row last clicked to this
    /// one, as drawn, is selected, and replaces the range before it. With no
    /// row clicked yet it selects the row alone.
    pub(in crate::views) fn select_to(&mut self, key: &str, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        let Some(to) = order.iter().position(|row| row.key == key) else {
            return;
        };
        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| order.iter().position(|row| row.key == anchor));
        let from = from.unwrap_or_else(|| {
            self.anchor = Some(key.to_string());
            to
        });
        self.select_range(&order, from, to);
        cx.notify();
    }

    /// `⌘A` on a row: every row drawn.
    pub(in crate::views) fn select_all(&mut self, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        for id in order.iter().filter_map(|row| row.id.as_ref()) {
            if !self.is_selected(Some(id)) {
                self.selection.push(id.clone());
            }
        }
        self.ranged.clear();
        if self.anchor.is_none() {
            self.anchor = order.first().map(|row| row.key.clone());
        }
        cx.notify();
    }

    /// `⇧↓` and `⇧↑` on the row `key`: the keyboard moves `by` rows, to the
    /// next that has a saved session, and the range from the row the
    /// selection grows from to it is selected, replacing the range before it
    /// (so `⇧↑` after `⇧↓` shrinks). With nothing selected the row the
    /// keyboard is on is where it grows from. On a row not saved yet, with
    /// nothing to extend, the keyboard moves on without selecting it.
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
        let saved = |row: &Pickable| row.id.is_some();
        let target = if by < 0 {
            (0..at).rev().find(|to| saved(&order[*to]))
        } else {
            (at + 1..order.len()).find(|to| saved(&order[*to]))
        };
        let from = self
            .anchor
            .as_deref()
            .filter(|_| !self.selection.is_empty());
        let from = from.and_then(|anchor| order.iter().position(|row| row.key == anchor));
        match from {
            Some(from) => self.select_range(&order, from, target.unwrap_or(at)),
            // Nothing to extend from a row that cannot be selected.
            None if !saved(&order[at]) => {}
            None => {
                self.anchor = Some(key.to_string());
                self.select_range(&order, at, target.unwrap_or(at));
            }
        }
        if let Some(handle) = target.and_then(|to| self.row_handle(&order[to].key)) {
            window.focus(handle, cx);
        }
        cx.notify();
    }

    /// What a menu opened on the session `id` is for: the whole selection when
    /// `id` is one of two or more selected, else the row alone.
    pub(in crate::views) fn picked_for(&self, id: Option<&str>, cx: &App) -> Option<Picked> {
        if self.selection.len() < 2 || !self.is_selected(id) {
            return None;
        }
        let open = self
            .selection
            .iter()
            .filter(|id| self.slot_of_id(id, cx).is_some())
            .count();
        Some(Picked {
            ids: self.selection.clone(),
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

    /// The worktrees the sessions `ids` are in, as `(workspace, name)`;
    /// `leave_window` takes each once.
    fn trees_of(&self, ids: &[String], cx: &App) -> Vec<(PathBuf, String)> {
        ids.iter()
            .filter_map(|id| self.worktree_of(id, cx))
            .collect()
    }

    /// Of `ids`, the sessions a turn runs or waits in, and the others.
    fn split_in_use(&self, ids: &[String], cx: &App) -> (Vec<String>, usize) {
        let (busy, idle): (Vec<&String>, Vec<&String>) =
            ids.iter().partition(|id| self.session_in_use(id, cx));
        (idle.into_iter().cloned().collect(), busy.len())
    }

    // -- the actions -----------------------------------------------------------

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

    /// Close N: the open ones that are idle close, through the Close path and
    /// without asking; one in use stays and is counted.
    pub(super) fn close_many(
        &mut self,
        ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_selection(cx);
        let mut keys = Vec::new();
        let mut staying = 0;
        for id in ids {
            let Some(slot) = self.slot_of_id(id, cx).map(|at| &self.open[at]) else {
                continue;
            };
            if slot.ws.read(cx).state().busy() {
                staying += 1;
            } else {
                keys.push(slot.key);
            }
        }
        let closed = keys.len();
        for key in keys {
            self.drop_session(key, window, cx);
        }
        self.say(&closed_words(closed, staying), cx);
    }

    /// Delete N…: asks once, on the Close ask's card, and only its button
    /// deletes. A session in use is refused, counted in the ask, and left out.
    pub(super) fn delete_many(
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
                    .or_else(|| self.title_of_saved(id))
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
        self.put_up(ask, window, cx);
    }

    /// The answer was Delete: a turn may have started while the card was up,
    /// so those in use are counted again and left out; the others are
    /// deleted as one is, with the worktrees as Archive all done leaves them.
    pub(super) fn delete_many_now(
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
        let super::archiving::Leaving {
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
                .all(|outcome| matches!(outcome, agent::sessions::Outcome::Deleted(_)));
            let trouble = if all {
                super::trees::leave_all(Arc::clone(&memory), trees, open).await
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
                shell.end_change(&ids);
                shell.say(&said, cx);
                if let Some(trouble) = trouble {
                    shell.say(&trouble, cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// Restore N, in the Archived view: each is back in its workspace's list.
    pub(super) fn restore_many(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.restore_sessions(ids, cx);
    }
}

/// What many deletes came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
fn deleted_words(outcomes: &[agent::sessions::Outcome]) -> String {
    super::archiving::many_words(
        outcomes,
        |outcome| matches!(outcome, agent::sessions::Outcome::Deleted(_)),
        "Deleted",
    )
}

#[cfg(test)]
mod tests {
    use agent::sessions::Outcome;

    use super::*;

    #[test]
    fn close_says_how_many_closed_and_how_many_in_use_stay() {
        assert_eq!(closed_words(2, 0), "Closed 2 sessions");
        assert_eq!(closed_words(1, 0), "Closed 1 session");
        assert_eq!(
            closed_words(2, 1),
            "Closed 2 sessions; 1 session in use stays."
        );
        assert_eq!(
            closed_words(1, 2),
            "Closed 1 session; 2 sessions in use stay."
        );
        assert_eq!(closed_words(0, 2), "2 sessions in use stay.");
    }

    #[test]
    fn the_delete_ask_names_three_titles_and_counts_the_rest() {
        let titles: Vec<String> = ["A", "B", "C", "D", "E"]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(delete_body(&titles[..2], 0), "A, B");
        assert_eq!(delete_body(&titles[..3], 0), "A, B, C");
        assert_eq!(delete_body(&titles, 0), "A, B, C and 2 more");
        assert_eq!(
            delete_body(&titles[..2], 1),
            "A, B. 1 session in use stays."
        );
    }

    #[test]
    fn many_deletes_say_how_many_and_the_first_thing_that_went_wrong() {
        let two = [
            Outcome::Deleted("Session a deleted".into()),
            Outcome::Deleted("Session b deleted".into()),
        ];
        assert_eq!(deleted_words(&two), "Deleted 2 sessions");
        assert_eq!(deleted_words(&two[..1]), "Session a deleted");
        let trouble = [
            Outcome::Deleted("Session a deleted".into()),
            Outcome::Failed("Could not delete b".into()),
        ];
        assert_eq!(deleted_words(&trouble), "Could not delete b");
    }
}
