//! A row's menu (`app.md` §7, §13): what it offers for its row, a workspace's
//! header, the view button, the strip's title and project chip, or a
//! selection, in what words, and how big its sheet is; and the menu that is
//! open, with the keyboard on one of its items. Opening one (where it hangs,
//! the keys it listens for) and what an item does are the window's
//! (`rows.rs`); its sheet is drawn by `rows::layer`.

mod items;
pub(super) mod layer;

use std::path::Path;

use gpui_kit::Subscription;

use super::Shell;
use crate::keymap::MenuKey;
pub(super) use items::{items, menu_height, menu_width, RowMenu, PADDING};
pub(in crate::views) use items::{Chip, Item, MenuTarget, SWITCH_AFTER_FIRST};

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

    /// Whether the open menu is the one of the row drawn under `key`.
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

#[cfg(test)]
mod tests;
