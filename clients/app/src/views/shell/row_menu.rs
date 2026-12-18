//! A row's menu (`app.md` §7, §13): what it offers for its row, a workspace's
//! header, the view button, the strip's title and project chip, or a
//! selection, in what words, and how big its sheet is; and the menu that is
//! open, with the keyboard on one of its items; opening one (where it hangs,
//! the keys it listens for) and what an item does. Its sheet is drawn by
//! `row_menu::layer`.

mod items;
pub(super) mod layer;

use std::path::{Path, PathBuf};

use gpui_kit::{point, px, ClipboardItem, Context, Pixels, Point, Subscription, Window};

use super::rows::{
    archived_key, group_key, mirror_key, Mirror, EDGE, STRIP_PROJECT, STRIP_TITLE, VIEW_MENU,
};
use super::Shell;
use crate::directory::{self, ArchivedRow, DirectoryEntry, SidebarList};
use crate::keymap;
use crate::keymap::MenuKey;
pub(super) use items::{items, menu_height, menu_width, RowMenu, PADDING};
pub(in crate::views) use items::{Chip, Item, MenuTarget, SWITCH_AFTER_FIRST};

/// How far the `…` button's right edge is inside its row's.
const BUTTON_EDGE: f32 = 4.;

/// The session row a menu opens for: `entry`, listed under the workspace at
/// `group`, drawn in the section `mirror` names (none: in its workspace).
pub(in crate::views) struct MenuRow<'a> {
    pub(in crate::views) group: usize,
    pub(in crate::views) entry: &'a DirectoryEntry,
    pub(in crate::views) mirror: Option<Mirror>,
}

/// The menu of a row while it is open, and the listener for its keys, up
/// while it is.
#[derive(Default)]
pub struct RowMenus {
    menu: Option<RowMenu>,
    keys: Option<Subscription>,
}

impl RowMenus {
    /// Whether the menu is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The menu that is open.
    pub(super) fn menu(&self) -> Option<&RowMenu> {
        self.menu.as_ref()
    }

    /// The items of the open menu, in order.
    #[must_use]
    pub fn words(&self) -> Vec<String> {
        self.menu
            .as_ref()
            .map(|menu| {
                items(&menu.target)
                    .into_iter()
                    .map(|item| item.label(&menu.target))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the open menu is the one of the row drawn under `key`. Asked
    /// of a row's key only: the view menu's and the project chip's keys are
    /// not rows, and nobody asks.
    pub(in crate::views) fn is_for(&self, key: &str) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| !menu.target.workspace && !menu.target.strip && menu.key == key)
    }

    /// Whether the view menu is the open one.
    pub(in crate::views) fn is_for_view(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.target.view)
    }

    /// Whether the strip's project chip's menu is the open one.
    #[must_use]
    pub fn is_for_project(&self) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.target.chip.is_some())
    }

    /// Whether the open menu is the one of the workspace whose folder,
    /// resolved, is `key`.
    pub(in crate::views) fn is_for_workspace(&self, key: &Path) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.target.workspace && menu.target.folder.as_deref() == Some(key))
    }

    /// Whether the open menu's target is listed under the workspace whose
    /// folder, resolved, is `key`.
    pub(super) fn is_in(&self, key: &Path) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.target.folder.as_deref() == Some(key))
    }

    /// The words of the open menu's disabled items, each with its reason:
    /// what a test reads of Switch project after the first message.
    #[must_use]
    pub fn disabled(&self) -> Vec<(String, String)> {
        self.menu
            .as_ref()
            .and_then(|menu| {
                let why = menu.target.chip.as_ref()?.why_not?;
                Some(vec![(
                    Item::SwitchProject.words().to_string(),
                    why.to_string(),
                )])
            })
            .unwrap_or_default()
    }

    /// `menu` is open, its keys heard by `keys`.
    pub(super) fn put_up(&mut self, menu: RowMenu, keys: Subscription) {
        self.keys = Some(keys);
        self.menu = Some(menu);
    }

    /// Close the menu; whether one was open.
    pub(super) fn close(&mut self) -> bool {
        if self.menu.take().is_some() {
            self.keys = None;
            return true;
        }
        false
    }

    /// `↑` or `↓` on the open menu: the keyboard moves to the item before or
    /// after, round the ends. Whether a menu was open to move in.
    pub(super) fn step(&mut self, step: MenuKey) -> bool {
        let Some(menu) = self.menu.as_mut() else {
            return false;
        };
        let count = items(&menu.target).len().max(1);
        match step {
            MenuKey::Up => menu.current = (menu.current + count - 1) % count,
            MenuKey::Down => menu.current = (menu.current + 1) % count,
            MenuKey::Choose | MenuKey::Leave => {}
        }
        true
    }

    /// The item the keyboard is on in the open menu.
    pub(super) fn current(&self) -> Option<Item> {
        let menu = self.menu.as_ref()?;
        items(&menu.target).get(menu.current).copied()
    }

    /// The target of the open menu.
    pub(super) fn target(&self) -> Option<&MenuTarget> {
        self.menu.as_ref().map(|menu| &menu.target)
    }
}

impl Shell {
    /// The menu of a row, while it is open.
    #[must_use]
    pub fn menus(&self) -> &RowMenus {
        &self.menus
    }
}

impl Shell {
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

    /// Open the menu of `row`: of its row in the section `mirror` names, else
    /// of its row in its workspace. At the pointer when `pointer` is given (a
    /// right click), else hung from the row's `…` button, its right edge on the
    /// button's (it covers the row's meta, which the button replaced).
    pub(in crate::views) fn open_menu(
        &mut self,
        row: MenuRow<'_>,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MenuRow {
            group,
            entry,
            mirror,
        } = row;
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
                let laid = self.rows.bounds().borrow().get(&key).copied();
                laid.map_or((point(px(EDGE), px(EDGE)), false), |row| {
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
                })
            },
            |at| (at, false),
        );
        let (this, own) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != own || key.modifiers.modified() {
                return;
            }
            let Some(step) = keymap::menu_key(key) else {
                return;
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
            let row = MenuRow {
                group,
                entry: &entry,
                mirror: None,
            };
            self.open_menu(row, None, window, cx);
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
}

#[cfg(test)]
mod tests;
