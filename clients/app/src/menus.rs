//! The menu bar (`docs/design/app.md` §6): the app's own items and the key
//! of each one, which the system shows beside the item because the item asks
//! for the same [`Act`] the key does ([`crate::keymap`]). The commands are
//! listed by the palette and Help, not by a menu of their own.
//!
//! [`model`] is the bar as data, for the test that walks the keymap;
//! [`menus`] turns it into what GPUI hands the system.

use agent::commands::Builtin;
use gpui_kit::{Menu, MenuItem};

use crate::directory::SidebarList;
use crate::history::Way;
use crate::keymap::{Act, Do, TextStep};
use crate::APP_NAME;

/// One entry of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item { name: String, act: Act },
    Submenu { name: String, items: Vec<MenuEntry> },
    Separator,
}

/// One menu of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuModel {
    pub name: String,
    pub items: Vec<MenuEntry>,
}

/// An item under the one name its act has.
fn item(act: Act) -> MenuEntry {
    MenuEntry::Item {
        name: act.name(),
        act,
    }
}

/// An item the platform names its own way (`Settings…`, `Quit Lulu`).
fn titled(name: impl Into<String>, act: Act) -> MenuEntry {
    MenuEntry::Item {
        name: name.into(),
        act,
    }
}

/// The name a command carries in the palette and Help: the command as it is
/// typed.
#[must_use]
pub fn command_name(builtin: Builtin) -> String {
    Act::Command(builtin).name()
}

/// The commands the window offers: every builtin the terminal alone does not
/// keep (`/expand` acts on what the terminal draws); `/project` is the
/// window's too, and opens its dialog.
pub fn commands() -> impl Iterator<Item = Builtin> {
    Builtin::ALL
        .into_iter()
        .filter(|builtin| builtin.scope().in_app())
}

/// The bar: the app's menu, File, View, Help.
#[must_use]
pub fn model() -> Vec<MenuModel> {
    let menu = |name: &str, items: Vec<MenuEntry>| MenuModel {
        name: name.to_string(),
        items,
    };
    vec![
        menu(
            APP_NAME,
            vec![
                item(Act::About),
                MenuEntry::Separator,
                titled("Settings…", Act::Command(Builtin::Settings)),
                MenuEntry::Separator,
                titled(format!("Quit {APP_NAME}"), Act::Command(Builtin::Exit)),
            ],
        ),
        menu(
            "File",
            vec![
                item(Act::NewSession),
                item(Act::NewWorktreeSession),
                item(Act::OpenWorkspace),
                item(Act::CreateProject),
                item(Act::SearchSessions),
                MenuEntry::Submenu {
                    name: "Sessions".to_string(),
                    items: (1..=9).map(|n| item(Act::Switch(n))).collect(),
                },
                item(Act::RecentNext),
                item(Act::RecentPrevious),
                item(Act::Go(Way::Back)),
                item(Act::Go(Way::Forward)),
                MenuEntry::Separator,
                item(Act::AttachFiles),
                MenuEntry::Separator,
                item(Act::ArchiveSession),
                MenuEntry::Separator,
                item(Act::CloseTop),
                item(Act::CloseWorkspace),
            ],
        ),
        menu(
            "View",
            vec![
                item(Act::Palette),
                MenuEntry::Separator,
                item(Act::ToggleSidebar),
                item(Act::ReviewPane),
                item(Act::Terminal),
                item(Act::TraceView),
                item(Act::Commit),
                MenuEntry::Separator,
                item(Act::TextSize(TextStep::Larger)),
                item(Act::TextSize(TextStep::Smaller)),
                item(Act::TextSize(TextStep::Reset)),
                MenuEntry::Separator,
                item(Act::View(SidebarList::Workspaces)),
                item(Act::View(SidebarList::Time)),
                item(Act::View(SidebarList::Archived)),
                MenuEntry::Separator,
                item(Act::CycleMode),
            ],
        ),
        menu(
            "Help",
            vec![titled(
                format!("{APP_NAME} Keys and Commands"),
                Act::Command(Builtin::Keys),
            )],
        ),
    ]
}

/// The name of the first item that asks for `act`.
#[must_use]
pub fn name_of(act: Act) -> Option<String> {
    fn find(entries: &[MenuEntry], act: Act) -> Option<String> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Item { name, act: found } if *found == act => Some(name.clone()),
            MenuEntry::Submenu { items, .. } => find(items, act),
            _ => None,
        })
    }
    model().iter().find_map(|menu| find(&menu.items, act))
}

/// Every [`Act`] some item of `entries` asks for.
fn collect(entries: &[MenuEntry], into: &mut Vec<Act>) {
    for entry in entries {
        match entry {
            MenuEntry::Item { act, .. } => into.push(*act),
            MenuEntry::Submenu { items, .. } => collect(items, into),
            MenuEntry::Separator => {}
        }
    }
}

/// Every [`Act`] the bar offers.
#[must_use]
pub fn acts() -> Vec<Act> {
    let mut acts = Vec::new();
    for menu in model() {
        collect(&menu.items, &mut acts);
    }
    acts
}

fn native(entries: Vec<MenuEntry>) -> Vec<MenuItem> {
    entries
        .into_iter()
        .map(|entry| match entry {
            MenuEntry::Item { name, act } => MenuItem::action(name, Do(act)),
            MenuEntry::Submenu { name, items } => MenuItem::submenu(Menu {
                name: name.into(),
                items: native(items),
                disabled: false,
            }),
            MenuEntry::Separator => MenuItem::separator(),
        })
        .collect()
}

/// The bar as GPUI hands it to the system.
#[must_use]
pub fn menus() -> Vec<Menu> {
    model()
        .into_iter()
        .map(|menu| Menu {
            name: menu.name.into(),
            items: native(menu.items),
            disabled: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bar lists no commands of its own: a command is an item only where
    /// the platform names it (Settings…, Quit) or Help opens it.
    #[test]
    fn the_bar_offers_only_the_platforms_commands() {
        let commands: Vec<Act> = acts()
            .into_iter()
            .filter(|act| matches!(act, Act::Command(_)))
            .collect();
        assert_eq!(
            commands,
            [
                Act::Command(Builtin::Settings),
                Act::Command(Builtin::Exit),
                Act::Command(Builtin::Keys),
            ]
        );
    }

    #[test]
    fn the_window_offers_every_command_but_the_terminals() {
        for builtin in Builtin::ALL {
            assert_eq!(
                commands().any(|offered| offered == builtin),
                builtin.scope().in_app(),
                "{}",
                builtin.name()
            );
        }
    }

    #[test]
    fn the_file_and_view_menus_offer_archive_and_the_sidebars_views() {
        let items = |name: &str| -> Vec<String> {
            let menu = model().into_iter().find(|menu| menu.name == name).unwrap();
            menu.items
                .iter()
                .filter_map(|entry| match entry {
                    MenuEntry::Item { name, .. } => Some(name.clone()),
                    _ => None,
                })
                .collect()
        };
        assert!(items("File").contains(&"Archive session".to_string()));
        let view = items("View");
        assert!(view.contains(&"By project".to_string()));
        assert!(view.contains(&"By time".to_string()));
        assert!(view.contains(&"Archived".to_string()));
        assert!(acts().contains(&Act::View(SidebarList::Archived)));
        assert!(acts().contains(&Act::View(SidebarList::Time)));
        assert!(items("File").contains(&"Next recent session".to_string()));
        assert!(items("File").contains(&"Previous recent session".to_string()));
        assert!(items("File").contains(&"Back".to_string()));
        assert!(items("File").contains(&"Forward".to_string()));
    }

    #[test]
    fn the_bar_reaches_gpui() {
        let bar = menus();
        assert_eq!(
            bar.iter()
                .map(|menu| menu.name.as_ref())
                .collect::<Vec<_>>(),
            [APP_NAME, "File", "View", "Help"]
        );
    }
}
