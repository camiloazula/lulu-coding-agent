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

use super::closing::{in_use_stay, sessions};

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
pub(super) struct Pickable {
    pub(super) key: String,
    pub(super) id: Option<String>,
}

/// How many titles the Delete ask names before `and N more`.
const NAMED: usize = 3;

/// What Close says when it is done: how many closed and how many stay.
pub(super) fn closed_words(closed: usize, staying: usize) -> String {
    match (closed, staying) {
        (0, staying) => in_use_stay(staying),
        (closed, 0) => format!("Closed {}", sessions(closed)),
        (closed, staying) => format!("Closed {}; {}", sessions(closed), in_use_stay(staying)),
    }
}

/// The words under the title of the Delete ask: the first few titles, then how
/// many more, and how many sessions in use stay.
pub(super) fn delete_body(titles: &[String], staying: usize) -> String {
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
    pub(super) fn prune(&mut self, drawn: Vec<Pickable>) {
        let drawn: HashSet<String> = drawn.into_iter().filter_map(|row| row.id).collect();
        self.ids.retain(|id| drawn.contains(id));
        self.ranged.retain(|id| drawn.contains(id));
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(super) fn clear(&mut self) -> bool {
        let had = !self.ids.is_empty();
        self.ids.clear();
        self.ranged.clear();
        self.anchor = None;
        had
    }

    /// A plain click on the row `key`: the selection goes, and the row is
    /// where a `⇧`-click selects from. Whether there was a selection.
    pub(super) fn click(&mut self, key: &str) -> bool {
        let had = self.clear();
        self.anchor = Some(key.to_string());
        had
    }

    /// `⌘`-click on the row `key` of the session `id`: it joins the selection,
    /// or leaves it; the row is where a `⇧`-click selects from, and the range
    /// before it is the selection's own from now on. Whether it changed:
    /// nothing does when `order` has no row of `id`.
    pub(super) fn toggle(&mut self, key: &str, id: &str, order: &[Pickable]) -> bool {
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
    pub(super) fn select_to(&mut self, key: &str, order: &[Pickable]) -> bool {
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
    pub(super) fn select_all(&mut self, order: &[Pickable]) {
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
    pub(super) fn extend(&mut self, at: usize, by: isize, order: &[Pickable]) -> Option<usize> {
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

/// What many deletes came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
pub(super) fn deleted_words(outcomes: &[agent::sessions::Outcome]) -> String {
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
