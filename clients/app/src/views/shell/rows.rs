//! A session's row in the sidebar (`app.md` §7, §13): its title edited in
//! place (`rows/renaming.rs`), and the delete that asks first
//! (`rows/selecting.rs`). The menu that opens on its `…` and
//! on a right click is `row_menu.rs`'s.
//!
//! The row is the memory capability's session, open or only saved. Rename
//! goes through `/title`'s own code (`agent::title`), so the TUI and an
//! editor read the same name; Delete asks once, with the TUI's words
//! (`agent::present::delete_session`, Delete / Keep), and is refused while a
//! turn of the session runs, because its save would bring it back
//! (`docs/design/sessions.md`). Close stops the agent of an open session and
//! leaves it saved; it is not delete. Archive puts a session away through
//! `agent::sessions::archive` and Restore takes it back through
//! `agent::sessions::restore` (`archiving.rs`), and the same menu code serves
//! the Archived view's row (Restore) and the view menu at the search. Pin and
//! Unpin are the memory capability's pin through `agent::sessions::pin`
//! (`lists/pinning.rs`). On a
//! row that is one of several selected (`rows/selecting.rs`) the menu is the
//! selection's: the same sheet, whose items name how many sessions they act on.

mod renaming;
pub(super) mod selecting;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, Bounds, Context, FocusHandle, Pixels, Subscription, Window};

use super::{Shell, Sidebar};
use crate::directory::{ArchivedRow, DirectoryEntry};
use crate::sessions;
pub(in crate::views) use renaming::Renaming;
use selecting::Selection;

/// The room the window keeps at its edges.
pub(super) const EDGE: f32 = 8.;

/// The handle a row's keys act on (`⏎` opens it, `F2` renames, `⌘⌫` asks to
/// delete, `⌘.` opens its menu, `↑` `↓` move between rows),
/// and the listeners that draw the row again when it gains or loses the
/// keyboard, which swaps its meta for its actions.
pub(in crate::views) struct RowFocus {
    pub(in crate::views) handle: FocusHandle,
    _in: Subscription,
    _out: Subscription,
}

/// The sidebar's rows (`app.md` §7): which are selected, the title edited in
/// one, the handle each row's keys act on, the order the keyboard moves
/// along, where each was laid out, and the one under the pointer.
#[derive(Default)]
pub struct Rows {
    /// The sessions selected in the sidebar (see [`selecting`]).
    selection: Selection,
    /// The title being edited in its row.
    renaming: Option<Renaming>,
    /// What a row's keys act on: a handle for each row, by its session's id
    /// (`open-n` for an open session that is not saved).
    focus: HashMap<String, RowFocus>,
    /// The row that takes the keyboard at the next frame.
    focus_next: Option<String>,
    /// The rows drawn, in order, by their keys: what `↑` and `↓` move along.
    order: Vec<String>,
    /// Where each row was last laid out, by the row's key: the menu hangs from
    /// its `…` button, which is at the row's right. Written while the sidebar
    /// is drawn.
    bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The row the pointer is on (its key, as [`row_key`] says): its meta
    /// gives way to its actions.
    hovered: Option<String>,
}

/// Where the keyboard went when it moved past the rows drawn.
enum Past {
    /// Before the first row: the search field.
    Top,
    /// After the last row: the composer.
    Bottom,
}

impl Rows {
    /// The sessions selected in the sidebar.
    #[must_use]
    pub const fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The title being edited, while one is.
    pub(in crate::views) fn renaming(&self) -> Option<&Renaming> {
        self.renaming.as_ref()
    }

    /// Where the rows are laid out, for the sidebar to write.
    pub(in crate::views) fn bounds(&self) -> Rc<RefCell<HashMap<String, Bounds<Pixels>>>> {
        Rc::clone(&self.bounds)
    }

    /// The rows drawn, in order, by their keys.
    #[cfg(test)]
    pub(super) fn order(&self) -> &[String] {
        &self.order
    }

    /// The keys of the rows that have a handle.
    #[cfg(test)]
    pub(super) fn handles(&self) -> impl Iterator<Item = &String> {
        self.focus.keys()
    }

    /// The row that takes the keyboard at the next frame.
    #[cfg(test)]
    pub(super) const fn focus_next(&self) -> Option<&String> {
        self.focus_next.as_ref()
    }

    /// The handle of the row `key`, once it has been drawn.
    pub(in crate::views) fn row_handle(&self, key: &str) -> Option<&FocusHandle> {
        self.focus.get(key).map(|focus| &focus.handle)
    }

    /// Whether the keyboard is on a row, or on a title edited in its row.
    fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus.values().any(|row| row.handle.is_focused(window))
            || self.renaming.as_ref().is_some_and(|renaming| {
                !renaming.in_strip()
                    && gpui_kit::Focusable::focus_handle(renaming.input.read(cx), cx)
                        .is_focused(window)
            })
    }

    /// The pointer is on the row `key`, or has left it; whether that changed
    /// the row under it.
    fn hover(&mut self, key: &str, on: bool) -> bool {
        let was = self.hovered.as_deref() == Some(key);
        if on && !was {
            self.hovered = Some(key.to_string());
            true
        } else if !on && was {
            self.hovered = None;
            true
        } else {
            false
        }
    }

    /// Whether the pointer is on the row `key`.
    pub(in crate::views) fn is_hovered(&self, key: &str) -> bool {
        self.hovered.as_deref() == Some(key)
    }

    /// The keyboard goes to the row of the saved session `id` at the next
    /// frame.
    fn focus_session_row(&mut self, id: &str) {
        self.focus_next = Some(id.to_string());
    }

    /// The keyboard goes to the first row.
    fn enter(&self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.order.first().and_then(|row| self.focus.get(row)) {
            window.focus(&focus.handle, cx);
        }
    }

    /// `esc` on a row: the selection goes first; whether there was one.
    fn escape(&mut self) -> bool {
        self.selection.clear()
    }

    /// The keyboard moves from the row `key` to the one `by` places after it
    /// (before, when negative), among the rows drawn; where it went instead
    /// when that is past them.
    fn move_focus(&self, key: &str, by: isize, window: &mut Window, cx: &mut App) -> Option<Past> {
        let at = self.order.iter().position(|row| row == key)?;
        // Before the first row is the search field; after the last, the
        // composer.
        if at == 0 && by < 0 {
            return Some(Past::Top);
        }
        if at + 1 == self.order.len() && by > 0 {
            return Some(Past::Bottom);
        }
        let to = at
            .saturating_add_signed(by)
            .min(self.order.len().saturating_sub(1));
        if let Some(focus) = self.order.get(to).and_then(|row| self.focus.get(row)) {
            window.focus(&focus.handle, cx);
        }
        None
    }

    /// The edit of a title ends, unsaved, when it is of one of `ids`.
    pub(super) fn drop_rename_of(&mut self, ids: &[String]) {
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| ids.iter().any(|id| id == renaming.id()))
        {
            self.renaming = None;
        }
    }
}

/// The key a row's handle is kept under: its session's id, or `open-n` for an
/// open session that is not saved yet.
pub(in crate::views) fn row_key(entry: &DirectoryEntry) -> String {
    entry
        .id
        .clone()
        .unwrap_or_else(|| format!("open-{}", entry.slot.unwrap_or_default()))
}

/// A section over the workspaces whose rows mirror theirs (`app.md` §7): each
/// of its rows is a session that is also drawn where it lives (its workspace,
/// or Pinned). Pinned is not one: a pinned session moves there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Mirror {
    /// What waits on you, newest activity first.
    NeedsYou,
}

/// The key the row of a session in a mirroring section is kept under: the
/// session's own row (in its workspace, or in Pinned) keeps [`row_key`], so a
/// session shown in Needs you too has two.
pub(in crate::views) fn mirror_key(mirror: Option<Mirror>, entry: &DirectoryEntry) -> String {
    match mirror {
        None => row_key(entry),
        Some(Mirror::NeedsYou) => format!("needs-{}", row_key(entry)),
    }
}

/// The key the Pinned section's heading is kept under: a stop of the
/// keyboard, as a workspace's header is.
pub(in crate::views) const PINNED_HEADER: &str = "pinned-heading";

/// A session's row as the sidebar draws it (see [`Shell::drawn_rows`]).
#[derive(Debug, Clone)]
pub(in crate::views) struct DrawnRow {
    /// The key its handle is kept under ([`mirror_key`]).
    pub key: String,
    /// The workspace that lists the session.
    pub group: usize,
    /// The section whose mirror of a session the row is, when it is one: its
    /// own row is drawn too.
    pub mirror: Option<Mirror>,
    /// The row is in the Pinned section: the pinned session's own row.
    pub pinned: bool,
    pub entry: DirectoryEntry,
}

/// The key the strip's title's bounds are kept under.
pub(in crate::views) const STRIP_TITLE: &str = "strip-title";

/// The key the strip's project chip's bounds are kept under.
pub(in crate::views) const STRIP_PROJECT: &str = "strip-project";

/// The key a workspace header's handle and bounds are kept under.
pub(in crate::views) fn group_key(at: usize) -> String {
    format!("group-{at}")
}

/// The key the view menu's button is kept under.
pub(in crate::views) const VIEW_MENU: &str = "view-menu";

/// The key the `+` at the search row's keyboard stop is kept under (By time:
/// a session in the workspace of the one in front).
pub(in crate::views) const NEW_BUTTON: &str = "search-new";

/// The key of the `← Back to sessions` row of the Archived view.
pub(in crate::views) const BACK: &str = "archived-back";

/// The key a row of the Archived view is kept under.
pub(in crate::views) fn archived_key(row: &ArchivedRow) -> String {
    format!("archived-{}", row.id)
}

impl Shell {
    /// The sidebar's rows.
    #[must_use]
    pub const fn rows(&self) -> &Rows {
        &self.rows
    }

    /// The session rows `sidebar` draws, in the order it draws them, with
    /// what hides a row taken out: Needs you's mirrors first (a collapsed
    /// workspace still has its waiting rows there), then the pinned sessions'
    /// rows unless Pinned is collapsed, then each workspace's
    /// rows, or each day group's in the By time view, but none of a collapsed
    /// workspace or of what a list's fold hides. The one place
    /// "the rows drawn" is enumerated: the keyboard's stops, `⌘1…9` and the
    /// selection all derive from it. The Archived view's rows are
    /// [`Shell::archived_view`]'s.
    pub(in crate::views) fn drawn_rows(&self, sidebar: &Sidebar) -> Vec<DrawnRow> {
        let drawn = |group: usize, entry: &DirectoryEntry, mirror: Option<Mirror>| DrawnRow {
            key: mirror_key(mirror, entry),
            group,
            mirror,
            pinned: false,
            entry: entry.clone(),
        };
        let mut rows: Vec<DrawnRow> = sidebar
            .needs
            .iter()
            .map(|(at, entry)| drawn(*at, entry, Some(Mirror::NeedsYou)))
            .collect();
        if !self.lists.pinned_collapsed() {
            rows.extend(sidebar.pinned.iter().map(|(at, entry)| DrawnRow {
                pinned: true,
                ..drawn(*at, entry, None)
            }));
        }
        if self.lists.time_shown() {
            for day in &sidebar.days {
                rows.extend(
                    day.shown()
                        .iter()
                        .map(|(at, entry)| drawn(*at, entry, None)),
                );
            }
        } else {
            for (at, listing) in &sidebar.groups {
                if !self.lists.groups[*at].collapsed {
                    rows.extend(listing.shown().iter().map(|entry| drawn(*at, entry, None)));
                }
            }
        }
        rows
    }

    /// Open what hides the row of the session `id`, so that it is in sight
    /// (the title edited in its row, the session that came to the front): the
    /// workspace's collapse and the list's fold, or in the By time view the day
    /// group's fold, or for a pinned session Pinned's collapse.
    pub(in crate::views) fn unfold_for(&mut self, id: &str, cx: &App) {
        let sidebar = self.sidebar(cx);
        // A pinned session's row is in Pinned, whichever the view.
        if sidebar
            .pinned
            .iter()
            .any(|(_, entry)| entry.id.as_deref() == Some(id))
        {
            self.lists.set_pinned_collapsed(false);
            return;
        }
        if self.lists.time_shown() {
            let hidden: Vec<sessions::Age> = sidebar
                .days
                .iter()
                .filter(|day| day.hides(id))
                .map(|day| day.age)
                .collect();
            self.lists.unfold_days(hidden);
            return;
        }
        for (at, listing) in &sidebar.groups {
            if listing.hides(id) {
                self.lists.groups[*at].show_all = true;
            }
            if listing
                .entries
                .iter()
                .any(|entry| entry.id.as_deref() == Some(id))
            {
                self.lists.reveal_group(*at);
            }
        }
    }

    // -- the row's keyboard ------------------------------------------------------

    /// A handle for each row drawn, and the keyboard to the one that asked
    /// for it (after a rename); read before the sidebar draws.
    pub(super) fn sync_row_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The selection is never more than the rows drawn.
        self.prune_selection(cx);
        // The stops in the order they are drawn: the view's button, Needs you's
        // rows, Pinned's heading and its rows, then each workspace's header
        // and its rows.
        let keys: Vec<String> = if self.lists.archived_shown() {
            // The Archived view: the way back, then its rows by time.
            [VIEW_MENU.to_string(), BACK.to_string()]
                .into_iter()
                .chain(
                    self.lists
                        .archived_view()
                        .iter()
                        .flat_map(|(_, rows)| rows.iter().map(archived_key)),
                )
                .collect()
        } else {
            let sidebar = self.sidebar(cx);
            let drawn = self.drawn_rows(&sidebar);
            let rows = |mirror: Option<Mirror>, pinned: bool, group: Option<usize>| {
                drawn
                    .iter()
                    .filter(move |row| {
                        row.mirror == mirror
                            && row.pinned == pinned
                            && group.is_none_or(|at| row.group == at)
                    })
                    .map(|row| row.key.clone())
                    .collect::<Vec<_>>()
            };
            // Pinned's heading, when it is drawn, and its rows.
            let pinned = (!sidebar.pinned.is_empty())
                .then(|| PINNED_HEADER.to_string())
                .into_iter()
                .chain(rows(None, true, None));
            if self.lists.time_shown() {
                // By time: the `+` and the view button, then Needs you's and
                // Pinned's, then every row; it has no headers.
                [NEW_BUTTON.to_string(), VIEW_MENU.to_string()]
                    .into_iter()
                    .chain(rows(Some(Mirror::NeedsYou), false, None))
                    .chain(pinned)
                    .chain(rows(None, false, None))
                    .collect()
            } else {
                std::iter::once(VIEW_MENU.to_string())
                    .chain(rows(Some(Mirror::NeedsYou), false, None))
                    .chain(pinned)
                    .chain(sidebar.groups.iter().flat_map(|(at, _)| {
                        std::iter::once(group_key(*at)).chain(rows(None, false, Some(*at)))
                    }))
                    .collect()
            }
        };
        self.rows.focus.retain(|key, _| keys.contains(key));
        self.rows.order.clone_from(&keys);
        for key in keys {
            if self.rows.focus.contains_key(&key) {
                continue;
            }
            let handle = cx.focus_handle();
            let focus = RowFocus {
                _in: cx.on_focus_in(&handle, window, |_, _, cx| cx.notify()),
                _out: cx.on_focus_out(&handle, window, |_, _, _, cx| cx.notify()),
                handle,
            };
            self.rows.focus.insert(key, focus);
        }
        // A sheet over the window keeps the keyboard it has.
        if let Some(key) = self.rows.focus_next.take().filter(|_| self.sheet.is_none()) {
            if let Some(focus) = self.rows.focus.get(&key) {
                window.focus(&focus.handle, cx);
            }
        }
    }

    /// The keyboard moves from the row `key` to the one `by` places after it
    /// (before, when negative), among the rows drawn.
    pub(in crate::views) fn move_row_focus(
        &mut self,
        key: &str,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.rows.move_focus(key, by, window, cx) {
            Some(Past::Top) => self.search.focus(window, cx),
            Some(Past::Bottom) => self.leave_rows(cx),
            None => {}
        }
    }

    /// The keyboard goes from the search field to the first row (`⇥` or `↓`).
    pub(in crate::views) fn enter_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.enter(window, cx);
    }

    /// The keyboard goes back to the session's composer.
    pub(in crate::views) fn leave_rows(&mut self, cx: &mut Context<Self>) {
        self.keyboard.give_back();
        cx.notify();
    }

    /// `esc` on a row: the selection goes first, and the keyboard leaves the
    /// rows second.
    pub(in crate::views) fn escape_rows(&mut self, cx: &mut Context<Self>) {
        if self.rows.escape() {
            cx.notify();
        } else {
            self.leave_rows(cx);
        }
    }

    /// The pointer is on the row `key`, or has left it.
    pub(in crate::views) fn hover_row(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        if self.rows.hover(key, on) {
            cx.notify();
        }
    }

    /// The keyboard goes to the row of the saved session `id` at the next
    /// frame: its `enter` renames it, `⌘⌫` asks to delete it.
    pub fn focus_session_row(&mut self, id: &str, cx: &mut Context<Self>) {
        self.rows.focus_session_row(id);
        cx.notify();
    }

    /// Whether the keyboard is on the row `key` (a test asks).
    #[must_use]
    pub fn row_is_focused(&self, key: &str, window: &Window) -> bool {
        self.rows
            .row_handle(key)
            .is_some_and(|handle| handle.is_focused(window))
    }

    /// Whether the keyboard is on a row, or on a title edited in its row.
    pub(super) fn keyboard_in_rows(&self, window: &Window, cx: &App) -> bool {
        self.rows.has_keyboard(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::selecting::Pickable;
    use super::Rows;

    #[test]
    fn the_rows_keep_the_pointer_and_the_next_focus_and_esc_takes_the_selection_first() {
        let mut rows = Rows::default();
        assert!(rows.hover("a", true), "the pointer comes onto a row");
        assert!(!rows.hover("a", true), "and stays");
        assert!(rows.is_hovered("a") && !rows.is_hovered("b"));
        assert!(!rows.hover("b", false), "leaving a row it is not on");
        assert!(rows.hover("a", false));
        assert!(!rows.is_hovered("a"));

        rows.focus_session_row("s1");
        assert_eq!(rows.focus_next(), Some(&"s1".to_string()));

        assert!(!rows.escape(), "nothing selected: the keyboard leaves");
        let order = [
            Pickable {
                key: "a".to_string(),
                id: Some("s1".to_string()),
            },
            Pickable {
                key: "b".to_string(),
                id: Some("s2".to_string()),
            },
        ];
        rows.selection.select_all(&order);
        assert!(rows.escape(), "the selection goes first");
        assert!(rows.selection().is_empty());
        rows.drop_rename_of(&["s1".to_string()]);
        assert!(rows.renaming().is_none());
    }
}
