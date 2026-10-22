//! Selecting sessions in the sidebar and acting on several together (`app.md`
//! §7, §13): `⌘`-click adds or takes off a row, `⇧`-click selects from the row
//! last clicked, `⇧↓` `⇧↑` extend from the row the keyboard is on, `⌘A`
//! selects every row drawn and `esc` clears; then the row's menu archives,
//! closes or deletes them together (restores them, in the Archived view).
//!
//! The selection is kept by session id, in the order it was made, and is
//! never more than the rows drawn: a session that leaves the lists, a fold
//! that hides it, a search, another view and the rail all take it out of the
//! selection, so nothing is done to a row you cannot see. Only a saved session
//! (a row with an id) can be selected, and a session shown twice (Needs you's
//! mirror and its workspace's row) is selected once and drawn selected in
//! both.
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
use super::{archived_key, needs_key, row_key, Shell};

/// The sessions a menu is for when it is opened on one of several selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Picked {
    /// Their ids, in the order they were selected.
    pub ids: Vec<String>,
    /// How many of them are open in the window: what Close is offered for.
    pub open: usize,
}

/// How many titles the Delete ask names before `and N more`.
const NAMED: usize = 3;

/// What Close says when it is done: how many closed and how many stay.
fn closed_words(closed: usize, staying: usize) -> String {
    match (closed, staying) {
        (0, staying) => in_use_stay(staying),
        (closed, 0) => format!("Closed {}", sessions(closed)),
        (closed, staying) => {
            let verb = if staying == 1 { "stays" } else { "stay" };
            format!("Closed {}; {staying} in use {verb}.", sessions(closed))
        }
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

    /// The rows a selection may hold, in the order they are drawn: the id of
    /// each saved session once and the key of the row that draws it first
    /// (Needs you's mirror comes before its workspace's row). Nothing in the
    /// rail, the search's results, or a row the fold hides.
    fn selectable(&self, cx: &App) -> Vec<(String, String)> {
        if self.compact || !self.search.query.trim().is_empty() {
            return Vec::new();
        }
        let mut rows: Vec<(String, String)> = Vec::new();
        if self.archived_shown() {
            for (_, group) in self.archived_view() {
                rows.extend(group.iter().map(|row| (row.id.clone(), archived_key(row))));
            }
            return rows;
        }
        let sidebar = self.sidebar(cx);
        let mut seen = HashSet::new();
        let mut add = |entry: &crate::directory::Entry, key: String| {
            if let Some(id) = entry.id.as_ref().filter(|id| seen.insert((*id).clone())) {
                rows.push((id.clone(), key));
            }
        };
        for (_, entry) in &sidebar.needs {
            add(entry, needs_key(entry));
        }
        if self.time_shown() {
            for day in &sidebar.days {
                for (_, entry) in day.shown() {
                    add(entry, row_key(entry));
                }
            }
        } else {
            for (_, listing) in &sidebar.groups {
                for entry in listing.shown() {
                    add(entry, row_key(entry));
                }
            }
        }
        rows
    }

    /// Take out of the selection what the sidebar does not draw as a row any
    /// more: read before each frame.
    pub(super) fn prune_selection(&mut self, cx: &App) {
        if self.selection.is_empty() {
            return;
        }
        let drawn: HashSet<String> = self.selectable(cx).into_iter().map(|(id, _)| id).collect();
        self.selection.retain(|id| drawn.contains(id));
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(in crate::views) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = !self.selection.is_empty();
        self.selection.clear();
        self.anchor = None;
        if had {
            cx.notify();
        }
        had
    }

    /// A plain click on a row: the selection goes, and the row is where a
    /// `⇧`-click selects from.
    pub(in crate::views) fn click_row(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.anchor = id.map(str::to_string);
    }

    /// `⌘`-click: the session `id` joins the selection, or leaves it; it is
    /// where a `⇧`-click selects from.
    pub(in crate::views) fn toggle_selected(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selectable(cx).iter().all(|(row, _)| row != id) {
            return;
        }
        if self.is_selected(Some(id)) {
            self.selection.retain(|picked| picked != id);
        } else {
            self.selection.push(id.to_string());
        }
        self.anchor = Some(id.to_string());
        cx.notify();
    }

    /// `⇧`-click: every row from the one last clicked to `id`, as drawn, joins
    /// the selection. With no row clicked yet it selects `id` alone.
    pub(in crate::views) fn select_to(&mut self, id: &str, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        let Some(to) = order.iter().position(|(row, _)| row == id) else {
            return;
        };
        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| order.iter().position(|(row, _)| row == anchor));
        let Some(from) = from else {
            self.anchor = Some(id.to_string());
            if !self.is_selected(Some(id)) {
                self.selection.push(id.to_string());
            }
            cx.notify();
            return;
        };
        let (low, high) = (from.min(to), from.max(to));
        for (row, _) in &order[low..=high] {
            if !self.is_selected(Some(row)) {
                self.selection.push(row.clone());
            }
        }
        cx.notify();
    }

    /// `⌘A` on a row: every row drawn.
    pub(in crate::views) fn select_all(&mut self, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        for (row, _) in &order {
            if !self.is_selected(Some(row)) {
                self.selection.push(row.clone());
            }
        }
        if self.anchor.is_none() {
            self.anchor = order.first().map(|(row, _)| row.clone());
        }
        cx.notify();
    }

    /// `⇧↓` and `⇧↑` on the row of the session `id`: it joins the selection
    /// first, then the keyboard moves `by` rows among those that can be
    /// selected and that row joins too.
    pub(in crate::views) fn extend_selection(
        &mut self,
        id: Option<&str>,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = id else {
            return;
        };
        let order = self.selectable(cx);
        let Some(at) = order.iter().position(|(row, _)| row == id) else {
            return;
        };
        if self.selection.is_empty() || self.anchor.is_none() {
            self.anchor = Some(id.to_string());
        }
        if !self.is_selected(Some(id)) {
            self.selection.push(id.to_string());
        }
        if let Some((row, key)) = at.checked_add_signed(by).and_then(|to| order.get(to)) {
            if !self.is_selected(Some(row)) {
                self.selection.push(row.clone());
            }
            if let Some(handle) = self.row_handle(key) {
                window.focus(handle, cx);
            }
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

    /// The name of a session in the lists, saved or archived: its id when no
    /// list has it.
    fn title_listed(&self, id: &str) -> String {
        self.groups
            .iter()
            .flat_map(|group| group.saved.iter().chain(&group.archived))
            .find(|row| row.id == id)
            .map_or_else(|| id.to_string(), |row| row.title.clone())
    }

    /// The worktrees the sessions `ids` are in, as `(workspace, name)`, each
    /// once.
    fn trees_of(&self, ids: &[String], cx: &App) -> Vec<(PathBuf, String)> {
        let mut found: Vec<(PathBuf, String)> = ids
            .iter()
            .filter_map(|id| self.worktree_of(id, cx))
            .collect();
        found.sort();
        found.dedup();
        found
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
        let titles: Vec<String> = idle.iter().map(|id| self.title_listed(id)).collect();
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
        assert_eq!(closed_words(2, 1), "Closed 2 sessions; 1 in use stays.");
        assert_eq!(closed_words(1, 2), "Closed 1 session; 2 in use stay.");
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
