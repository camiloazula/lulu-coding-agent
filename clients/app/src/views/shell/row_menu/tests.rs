//! A row's menu: the keyboard, what each kind of row offers, its height, a selection's.

use std::path::PathBuf;

use gpui_kit::Point;

use super::*;
use crate::directory::SidebarList;
use crate::theme::TextSize;
use crate::views::shell::rows::selecting::Picked;
use crate::views::shell::rows::Mirror;

fn target(id: Option<&str>, key: Option<u64>) -> MenuTarget {
    MenuTarget {
        folder: None,
        workspace: false,
        strip: false,
        archived: false,
        view: false,
        chip: None,
        mirror: None,
        pinned: false,
        selection: None,
        id: id.map(str::to_string),
        key,
        title: "A session".to_string(),
    }
}

/// A table of steps over an open menu, and what it says after each.
#[test]
fn the_keyboard_steps_round_the_open_menu_and_a_close_ends_it() {
    let mut menus = RowMenus::default();
    assert!(!menus.is_open() && !menus.step(MenuKey::Down) && menus.current().is_none());
    assert!(menus.words().is_empty() && !menus.close());
    let mut header = target(None, None);
    header.workspace = true;
    header.folder = Some(PathBuf::from("/c"));
    menus.menu = Some(RowMenu {
        target: header,
        key: "group-2".to_string(),
        at: Point::default(),
        right: true,
        current: 0,
    });
    assert!(menus.is_open() && menus.is_for_workspace(Path::new("/c")));
    assert!(!menus.is_for_workspace(Path::new("/b")));
    assert!(menus.is_in(Path::new("/c")) && !menus.is_in(Path::new("/b")));
    assert!(!menus.is_for("group-2"), "a header is not a row");
    assert!(!menus.is_for_view() && !menus.is_for_project());
    assert_eq!(menus.words()[0], "New session");
    assert_eq!(menus.current(), Some(Item::NewSession));
    assert!(menus.step(MenuKey::Up));
    assert_eq!(menus.current(), Some(Item::CloseWorkspace), "round the top");
    assert!(menus.step(MenuKey::Down) && menus.step(MenuKey::Down));
    assert_eq!(menus.current(), Some(Item::NewWorktree));
    assert!(menus.disabled().is_empty());
    assert!(menus.close());
    assert!(!menus.is_open() && menus.target().is_none());
}

#[test]
fn a_saved_session_offers_the_board_s_items_and_an_open_one_a_close_above_delete() {
    assert_eq!(
        items(&target(Some("s-1"), None)),
        [
            Item::Rename,
            Item::Pin,
            Item::Reveal,
            Item::CopyId,
            Item::Archive,
            Item::Delete
        ]
    );
    assert_eq!(
        items(&target(Some("s-1"), Some(3))),
        [
            Item::Rename,
            Item::Pin,
            Item::Reveal,
            Item::CopyId,
            Item::Archive,
            Item::Close,
            Item::Delete
        ],
        "Archive is between Copy session id and Close"
    );
}

#[test]
fn a_pinned_session_offers_unpin_where_pin_was() {
    let mut pinned = target(Some("s-1"), None);
    pinned.pinned = true;
    assert_eq!(items(&pinned)[..2], [Item::Rename, Item::Unpin]);
    assert_eq!(Item::Unpin.words(), "Unpin");
    assert_eq!(Item::Pin.words(), "Pin");
}

#[test]
fn the_mirror_of_a_session_in_needs_you_has_no_rename() {
    let mut mirror = target(Some("s-1"), Some(3));
    mirror.mirror = Some(Mirror::NeedsYou);
    assert_eq!(
        items(&mirror),
        [
            Item::Pin,
            Item::Reveal,
            Item::CopyId,
            Item::Archive,
            Item::Close,
            Item::Delete
        ],
        "the title is edited in the row of its workspace"
    );
}

#[test]
fn a_session_not_saved_yet_can_only_be_revealed_and_closed() {
    assert_eq!(
        items(&target(None, Some(1))),
        [Item::Reveal, Item::Close],
        "there is nothing on disk to name, copy, archive or delete"
    );
}

#[test]
fn a_workspace_header_archives_its_idle_sessions_after_the_separator() {
    let mut header = target(None, None);
    header.workspace = true;
    assert_eq!(
        items(&header),
        [
            Item::NewSession,
            Item::NewWorktree,
            Item::Reveal,
            Item::EditProject,
            Item::ArchiveAll,
            Item::CloseWorkspace
        ]
    );
    assert_eq!(Item::EditProject.words(), "Edit project…");
    assert!(!Item::EditProject.ends(), "before the separator");
    assert_eq!(Item::NewWorktree.words(), "New session in a worktree");
    assert_eq!(Item::ArchiveAll.words(), "Archive all done");
    assert!(Item::ArchiveAll.ends() && !Item::NewSession.ends());
}

#[test]
fn an_archived_row_restores_and_the_view_menu_lists_the_views() {
    let mut archived = target(Some("s-1"), None);
    archived.archived = true;
    assert_eq!(
        items(&archived),
        [Item::Restore, Item::Reveal, Item::CopyId, Item::Delete]
    );
    let mut view = target(None, None);
    view.view = true;
    assert_eq!(
        items(&view),
        [Item::ViewWorkspaces, Item::ViewTime, Item::ViewArchived]
    );
    assert_eq!(
        [Item::ViewWorkspaces, Item::ViewTime, Item::ViewArchived].map(Item::view),
        [
            Some(SidebarList::Workspaces),
            Some(SidebarList::Time),
            Some(SidebarList::Archived)
        ]
    );
    assert_eq!(Item::Archive.view(), None);
    assert!(
        Item::ViewArchived.ends() && !Item::ViewWorkspaces.ends() && !Item::ViewTime.ends(),
        "a separator between the two ways of grouping and Archived"
    );
}

#[test]
fn only_delete_is_in_err() {
    let danger: Vec<_> = [
        Item::Rename,
        Item::Reveal,
        Item::CopyId,
        Item::Archive,
        Item::Restore,
        Item::Close,
        Item::Delete,
        Item::ArchiveAll,
    ]
    .into_iter()
    .filter(|item| item.danger())
    .collect();
    assert_eq!(danger, [Item::Delete]);
    assert_eq!(Item::Delete.words(), "Delete…");
}

#[test]
fn the_menu_is_as_tall_as_its_items_and_one_separator() {
    let saved = menu_height(&target(Some("s"), None), TextSize::DEFAULT);
    assert!((saved - (10. + 6. * 28. + 11.)).abs() < f32::EPSILON);
    let unsaved = menu_height(&target(None, Some(1)), TextSize::DEFAULT);
    assert!((unsaved - (10. + 2. * 28. + 11.)).abs() < f32::EPSILON);
    let mut view = target(None, None);
    view.view = true;
    assert!((menu_height(&view, TextSize::DEFAULT) - (10. + 3. * 28. + 11.)).abs() < f32::EPSILON);
}
fn selected(ids: &[&str], open: usize) -> MenuTarget {
    let mut picked = target(Some(ids[0]), None);
    picked.selection = Some(Picked {
        ids: ids.iter().map(ToString::to_string).collect(),
        open,
    });
    picked
}

#[test]
fn a_selections_menu_counts_its_sessions_and_closes_only_those_open() {
    let none_open = selected(&["a", "b", "c"], 0);
    assert_eq!(
        items(&none_open),
        [Item::ArchiveSelected, Item::DeleteSelected],
        "no Close when none is open"
    );
    let two_open = selected(&["a", "b", "c"], 2);
    assert_eq!(
        items(&two_open),
        [
            Item::ArchiveSelected,
            Item::CloseSelected,
            Item::DeleteSelected
        ]
    );
    let words: Vec<String> = items(&two_open)
        .into_iter()
        .map(|item| item.label(&two_open))
        .collect();
    assert_eq!(
        words,
        [
            "Archive 3 sessions",
            "Close 2 sessions",
            "Delete 3 sessions…"
        ]
    );
    let mut archived = selected(&["a", "b"], 0);
    archived.archived = true;
    let words: Vec<String> = items(&archived)
        .into_iter()
        .map(|item| item.label(&archived))
        .collect();
    assert_eq!(words, ["Restore 2 sessions", "Delete 2 sessions…"]);
    // A row alone has its own words.
    assert_eq!(Item::Archive.label(&target(Some("s"), None)), "Archive");
}

#[test]
fn only_the_selections_delete_is_after_the_separator_and_in_err() {
    assert!(Item::DeleteSelected.ends() && Item::DeleteSelected.danger());
    assert!(!Item::ArchiveSelected.ends() && !Item::CloseSelected.ends());
    assert!(!Item::RestoreSelected.ends());
    assert!(!Item::ArchiveSelected.danger() && !Item::CloseSelected.danger());
    let two_open = selected(&["a", "b"], 1);
    assert!(
        (menu_height(&two_open, TextSize::DEFAULT) - (10. + 3. * 28. + 11.)).abs() < f32::EPSILON
    );
}
