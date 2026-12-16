//! A session's row in the sidebar (`app.md` §7, §13): the menu that opens on
//! its `…` and on a right click, its title edited in place, and the delete
//! that asks first.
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
//! (`pinning.rs`). On a
//! row that is one of several selected (`selecting.rs`) the menu is the
//! selection's: the same sheet, whose items name how many sessions they act on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use agent::capabilities_core::tidy_title;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    point, px, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Pixels,
    Point, Subscription, Window,
};

use super::archiving::{delete_body, deleted_words};
use super::closing::{in_use_stay, sessions, Ask, Closing};
use super::row_menu::{Chip, Item, MenuKey, MenuTarget, RowMenu, SWITCH_AFTER_FIRST};
use super::selecting::{Pickable, Picked, Selection};
use super::trees::{self, Departure, Removal};
use super::{Shell, Sidebar};
use crate::directory::{self, ArchivedRow, DirectoryEntry, SidebarList};
use crate::sessions;

/// How far the `…` button's right edge is inside its row's.
const BUTTON_EDGE: f32 = 4.;
/// The room the window keeps at its edges.
pub(super) const EDGE: f32 = 8.;

/// A title being edited in its row.
pub(in crate::views) struct Renaming {
    id: String,
    /// What the row said when the edit began: an edit that ends as it began
    /// saves nothing (so the first-message default is never frozen as a name).
    original: String,
    /// The edit is in the strip's title, not in the sidebar's row.
    in_strip: bool,
    pub(in crate::views) input: Entity<InputState>,
    /// The field has had the keyboard: losing it after that leaves the edit
    /// (before that it is only not drawn yet).
    focused: bool,
    _events: Subscription,
}

impl Renaming {
    pub(in crate::views) fn id(&self) -> &str {
        &self.id
    }

    /// Whether the field is in the strip's title.
    pub(in crate::views) const fn in_strip(&self) -> bool {
        self.in_strip
    }
}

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
    /// The sessions selected in the sidebar (see [`super::selecting`]).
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
                !renaming.in_strip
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
            .is_some_and(|renaming| ids.contains(&renaming.id))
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

    /// The row `entry`, listed under the workspace at `group`, as a menu's
    /// target.
    fn target_of(&self, group: usize, entry: &DirectoryEntry) -> MenuTarget {
        MenuTarget {
            folder: self.folder_at(group),
            workspace: false,
            strip: false,
            archived: false,
            view: false,
            chip: None,
            mirror: None,
            pinned: entry.pinned.is_some(),
            selection: None,
            id: entry.id.clone(),
            key: entry
                .slot
                .and_then(|at| self.sessions.open.get(at))
                .map(|slot| slot.key),
            title: entry.title.clone(),
        }
    }

    /// The folder, resolved, of the workspace at `group`: what a menu's
    /// target finds it by.
    fn folder_at(&self, group: usize) -> Option<PathBuf> {
        self.lists.groups.get(group).map(|found| found.key.clone())
    }

    /// Open the view menu (By workspace, By time, Archived), hung from its button at
    /// the search field's right, or at the pointer.
    pub fn open_view_menu(
        &mut self,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = MenuTarget {
            folder: None,
            workspace: false,
            strip: false,
            archived: false,
            view: true,
            chip: None,
            mirror: None,
            pinned: false,
            selection: None,
            id: None,
            key: None,
            title: "View".to_string(),
        };
        self.show_menu(target, VIEW_MENU.to_string(), pointer, window, cx);
    }

    /// Open the menu of a row of the Archived view: at the pointer when
    /// `pointer` is given, else hung from the row's `…`.
    pub(in crate::views) fn open_archived_menu(
        &mut self,
        row: &ArchivedRow,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut target = MenuTarget {
            folder: self.folder_at(row.group),
            workspace: false,
            strip: false,
            archived: true,
            view: false,
            chip: None,
            mirror: None,
            pinned: false,
            selection: None,
            id: Some(row.id.clone()),
            key: None,
            title: row.title.clone(),
        };
        target.selection = self.picked_for(Some(&row.id), cx);
        self.show_menu(target, archived_key(row), pointer, window, cx);
    }

    /// Open the menu of the session in front, hung from the strip's title.
    pub(in crate::views) fn open_front_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = self.sessions.front_index();
        let found = self.find_entry(cx, |entry| entry.current);
        let Some((group, entry)) = found.filter(|_| front < self.sessions.open.len()) else {
            return;
        };
        let mut target = self.target_of(group, &entry);
        target.strip = true;
        self.show_menu(target, STRIP_TITLE.to_string(), None, window, cx);
    }

    /// Open the menu of the project chip in the strip, hung from it: Switch
    /// project (disabled, with its reason, once the session in front has said
    /// something), Edit project… and Reveal folder, all of the session in
    /// front's project.
    pub fn open_project_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.sessions.in_front() else {
            return;
        };
        let (group, key) = (slot.group, slot.key);
        let Some(found) = self.lists.groups.get(group) else {
            return;
        };
        let why_not = (!self.still_empty(key, cx)).then_some(SWITCH_AFTER_FIRST);
        let target = MenuTarget {
            folder: Some(found.key.clone()),
            workspace: false,
            strip: false,
            archived: false,
            view: false,
            chip: Some(Chip { why_not }),
            mirror: None,
            pinned: false,
            selection: None,
            id: None,
            key: None,
            title: found.name.clone(),
        };
        self.show_menu(target, STRIP_PROJECT.to_string(), None, window, cx);
    }

    /// Open the menu of the workspace at `group`: at the pointer when
    /// `pointer` is given, else hung from its header's `…`.
    pub fn open_group_menu(
        &mut self,
        group: usize,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.lists.groups.get(group) else {
            return;
        };
        let target = MenuTarget {
            folder: Some(found.key.clone()),
            workspace: true,
            strip: false,
            archived: false,
            view: false,
            chip: None,
            mirror: None,
            pinned: false,
            selection: None,
            id: None,
            key: None,
            title: found.name.clone(),
        };
        // `RowMenu::key` is `group_key`, not a row's: harmless, `is_for` skips workspaces.
        self.show_menu(target, group_key(group), pointer, window, cx);
    }

    /// Open the menu of `entry`: of its row in the section `mirror` names, else
    /// of its row in its workspace. At the pointer when `pointer` is given (a
    /// right click), else hung from the row's `…` button, its right edge on the
    /// button's (it covers the row's meta, which the button replaced).
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(in crate::views) fn open_menu(
        &mut self,
        group: usize,
        entry: &DirectoryEntry,
        mirror: Option<Mirror>,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut target = self.target_of(group, entry);
        target.mirror = mirror;
        target.selection = self.picked_for(entry.id.as_deref(), cx);
        let key = mirror_key(mirror, entry);
        self.show_menu(target, key, pointer, window, cx);
    }

    /// Show the menu of `target`, hung from the bounds recorded for `key`
    /// unless a pointer says where.
    fn show_menu(
        &mut self,
        target: MenuTarget,
        key: String,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (at, right) = pointer.map_or_else(
            || {
                self.rows.bounds.borrow().get(&key).map_or(
                    (point(px(EDGE), px(EDGE)), false),
                    |row| {
                        // The strip's title and project chip: the sheet
                        // starts at their left.
                        if key == STRIP_TITLE || key == STRIP_PROJECT {
                            return (point(row.left(), row.bottom() + px(4.)), false);
                        }
                        // The view menu's button: the sheet ends where it does.
                        if key == VIEW_MENU {
                            return (point(row.right(), row.bottom() + px(4.)), true);
                        }
                        // The 22 px button ends 4 px inside the row's right
                        // edge and is centred in it: the sheet starts under
                        // the row, its right edge on the button's. A workspace
                        // header's `…` has the new-session button (24 px and a
                        // gap of 8) after it.
                        let inset = if key.starts_with("group-") {
                            BUTTON_EDGE + 32.
                        } else {
                            BUTTON_EDGE
                        };
                        (point(row.right() - px(inset), row.bottom()), true)
                    },
                )
            },
            |at| (at, false),
        );
        let (this, own) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != own || key.modifiers.modified() {
                return;
            }
            let step = match key.key.as_str() {
                "escape" => MenuKey::Leave,
                "up" => MenuKey::Up,
                "down" => MenuKey::Down,
                "enter" => MenuKey::Choose,
                _ => return,
            };
            let _ = this.update(cx, |shell, cx| shell.menu_key(step, window, cx));
            cx.stop_propagation();
        });
        let menu = RowMenu {
            target,
            key,
            at,
            right,
            current: 0,
        };
        self.menus.put_up(menu, keys);
        cx.notify();
    }

    /// Open the menu of the saved or open session `id`, hung from its row's
    /// `…` button: what the keyboard asks for, and a test.
    pub fn open_menu_of(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.find_entry(cx, |entry| entry.id.as_deref() == Some(id));
        if let Some((group, entry)) = found {
            self.open_menu(group, &entry, None, None, window, cx);
        }
    }

    /// Close the menu.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menus.close() {
            cx.notify();
        }
    }

    fn menu_key(&mut self, step: MenuKey, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            MenuKey::Up | MenuKey::Down => {
                if self.menus.step(step) {
                    cx.notify();
                }
            }
            MenuKey::Choose => {
                if let Some(item) = self.menus.current() {
                    self.choose(item, window, cx);
                }
            }
            MenuKey::Leave => self.close_menu(cx),
        }
    }

    /// Do what `item` of the open menu says.
    pub(in crate::views) fn choose(
        &mut self,
        item: Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.menus.target().cloned() else {
            return;
        };
        // A disabled item says why and leaves the menu up.
        if item == Item::SwitchProject
            && target
                .chip
                .as_ref()
                .is_some_and(|chip| chip.why_not.is_some())
        {
            return;
        }
        self.close_menu(cx);
        // The workspace the menu was opened under, where it is now: a close
        // while the menu was up may have moved it, or taken it.
        let group = target
            .folder
            .as_deref()
            .and_then(|key| directory::position_of(&self.lists.groups, key));
        let path = group
            .and_then(|at| self.lists.groups.get(at))
            .map(|found| found.path.clone());
        match (item, target.id.as_deref()) {
            (Item::SwitchProject, _) => self.switch_front_project(window, cx),
            (Item::Rename, Some(id)) if target.strip => {
                self.rename_session_in_strip(id, window, cx);
            }
            (Item::Rename, Some(id)) => self.rename_session(id, window, cx),
            (Item::Reveal, _) => {
                if let Some(path) = path {
                    cx.reveal_path(&path);
                }
            }
            (Item::CopyId, Some(id)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
                self.say("Copied the session id.", cx);
            }
            (Item::Close, _) => {
                if let Some(at) = target.key.and_then(|key| self.sessions.of_key(key)) {
                    self.close_session(at, window, cx);
                }
            }
            (Item::Delete, Some(id)) => self.delete_session(id, window, cx),
            (Item::Archive, Some(id)) => self.archive_session(id, window, cx),
            (Item::Pin, Some(id)) => self.pin_session(id, true, cx),
            (Item::Unpin, Some(id)) => self.pin_session(id, false, cx),
            (Item::ArchiveSelected, _) => {
                if let Some(picked) = target.selection {
                    self.archive_many(picked.ids, window, cx);
                }
            }
            (Item::CloseSelected, _) => {
                if let Some(picked) = target.selection {
                    self.close_many(&picked.ids, window, cx);
                }
            }
            (Item::RestoreSelected, _) => {
                if let Some(picked) = target.selection {
                    self.restore_many(&picked.ids, cx);
                }
            }
            (Item::DeleteSelected, _) => {
                if let Some(picked) = target.selection {
                    self.delete_many(picked.ids, window, cx);
                }
            }
            (Item::Restore, Some(id)) => self.restore_session(id, cx),
            (Item::ArchiveAll, _) => {
                if let Some(at) = group {
                    self.archive_all_done(at, window, cx);
                }
            }
            (Item::ViewWorkspaces, _) => self.show_view(SidebarList::Workspaces, window, cx),
            (Item::ViewTime, _) => self.show_view(SidebarList::Time, window, cx),
            (Item::ViewArchived, _) => self.show_view(SidebarList::Archived, window, cx),
            (Item::NewSession, _) => {
                if let Some(path) = path {
                    self.new_session(path, window, cx);
                }
            }
            (Item::NewWorktree, _) => {
                if let Some(path) = path {
                    self.new_worktree_session(path, window, cx);
                }
            }
            (Item::CloseWorkspace, _) => {
                if let Some(at) = group {
                    self.close_workspace(at, window, cx);
                }
            }
            (Item::EditProject, _) => {
                if let Some(at) = group {
                    self.edit_project(at, window, cx);
                }
            }
            _ => {}
        }
    }

    // -- rename --------------------------------------------------------------

    /// Edit the title of the saved session `id` in its row: the title becomes
    /// a field, `⏎` saves it as `/title` would, `esc` leaves it as it was.
    pub fn rename_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_rename(id, false, window, cx);
    }

    /// [`Self::rename_session`], the field in the strip's title: asked from
    /// the strip's menu, where the sidebar's row may be hidden.
    pub fn rename_session_in_strip(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_rename(id, true, window, cx);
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

    fn begin_rename(
        &mut self,
        id: &str,
        in_strip: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A session whose first save has landed but is not in the list yet is
        // still called what its open row says.
        let Some(title) = self.lists.title_of_saved(id).or_else(|| {
            let at = self.sessions.of_id(id, cx)?;
            Some(self.sessions.title_of(at, &self.lists, cx))
        }) else {
            return;
        };
        self.rows.renaming = None;
        if !in_strip {
            self.unfold_for(id, cx);
        }
        let original = title.clone();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(title, window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, Self::on_rename_input);
        self.rows.renaming = Some(Renaming {
            id: id.to_string(),
            original,
            in_strip,
            input,
            focused: false,
            _events: events,
        });
        cx.notify();
    }

    fn on_rename_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => self.finish_rename(true, window, cx),
            InputEvent::Focus => {
                if let Some(renaming) = self.rows.renaming.as_mut() {
                    renaming.focused = true;
                }
            }
            InputEvent::Blur => {
                if self
                    .rows
                    .renaming
                    .as_ref()
                    .is_some_and(|renaming| renaming.focused)
                {
                    self.finish_rename(false, window, cx);
                }
            }
            InputEvent::Change => {}
        }
    }

    /// Leave the edit: save the words when `save`, and give the keyboard back
    /// to the row.
    pub fn finish_rename(&mut self, save: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.rows.renaming.take() else {
            return;
        };
        self.rows.focus_next = Some(renaming.id.clone());
        if save {
            let words = renaming.input.read(cx).value().to_string();
            match tidy_title(&words) {
                // As it began: nothing to save.
                Some(title) if title == renaming.original => {}
                Some(_) => self.save_title(&renaming.id, &words, cx),
                // Emptied: the session is called its first message again.
                None => self.save_title(&renaming.id, agent::present::TITLE_CLEAR_FLAG, cx),
            }
        }
        cx.notify();
    }

    /// Name the saved session `id` what `words` say, through the SDK's
    /// `/title`; the row says it at once and the lists are read again after.
    pub fn save_title(&mut self, id: &str, words: &str, cx: &mut Context<Self>) {
        // A name shows at once; taking it back shows when the list is read.
        if let Some(title) = tidy_title(words).filter(|_| {
            !words
                .trim()
                .eq_ignore_ascii_case(agent::present::TITLE_CLEAR_FLAG)
        }) {
            for group in &mut self.lists.groups {
                for row in group.saved.iter_mut().filter(|row| row.id == id) {
                    row.title.clone_from(&title);
                }
            }
        }
        cx.notify();
        let Some(env) = self.env.clone() else {
            return;
        };
        let (memory, id, words) = (Arc::clone(&env.memory), id.to_string(), words.to_string());
        let named = env
            .bridge
            .run(async move { agent::title::set(memory.as_ref(), Some(&id), &words).await });
        cx.spawn(async move |this, cx| {
            let said = named.await;
            let _ = this.update(cx, |shell, cx| {
                match said {
                    Ok(Err(why)) => shell.say(&why.to_string(), cx),
                    // Taken back: said, since no row shows a change at once.
                    Ok(Ok(said)) if said == agent::present::TITLE_CLEARED => shell.say(&said, cx),
                    _ => {}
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
    pub(super) fn session_in_use(&self, id: &str, cx: &App) -> bool {
        self.sessions
            .of_id(id, cx)
            .is_some_and(|at| self.sessions.open[at].session_view.read(cx).state().busy())
    }

    /// The answer was Delete: stop the session's agent if it is open (so
    /// that its last save is done), then delete it through the memory
    /// capability.
    pub(super) fn delete_now(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn delete_run(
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
        self.rows.drop_rename_of(&[id.to_string()]);
        self.lists.begin_change(&[id.to_string()]);
        let stops = match self.sessions.of_id(id, cx) {
            Some(at) => self.leave_session(at, window, cx),
            None => Vec::new(),
        };
        let Some(env) = self.env.clone() else {
            return;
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
    pub(super) fn prune_selection(&mut self, cx: &App) {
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
}

#[cfg(test)]
mod tests {
    use super::super::selecting::Pickable;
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
