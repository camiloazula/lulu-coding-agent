//! A row's menu (`app.md` §7, §13): what it offers for its row, a workspace's
//! header, the view button, the strip's title and project chip, or a
//! selection, in what words, and how big its sheet is; and the menu that is
//! open, with the keyboard on one of its items. Opening one (where it hangs,
//! the keys it listens for) and what an item does are the window's
//! (`rows.rs`); its sheet is drawn by `rows::layer`.

use std::path::{Path, PathBuf};

use gpui_kit::{Pixels, Point, Subscription};

use super::closing::sessions;
use super::rows::Mirror;
use super::selecting::Picked;
use crate::directory::View;
use crate::icons::Chrome;
use crate::theme::{space, Slot, TextSize};

/// What a menu's width holds besides its words, at any text size: the
/// sheet's border (2) and padding (10), an item's padding (18), its icon (14)
/// and the gap after it (9). The view menu's tick comes out of its words'
/// room, which its short words leave.
const FRAME: f32 = 53.;
/// The room for a menu's words at the default text size: 180 px wide.
const WORDS: f32 = 127.;
/// A workspace header's menu holds `New session in a worktree` (about 162 px
/// at the default size): 219 px wide.
const HEADER_WORDS: f32 = 166.;
/// The project chip's menu holds `Switch project` and, when it is disabled,
/// why (`only before the first message`): 300 px wide.
const CHIP_WORDS: f32 = 247.;
/// The separator's height and the sheet's padding; an item is a control tall
/// (`space::control`).
const SEPARATOR: f32 = 11.;
pub(super) const PADDING: f32 = 5.;
/// What the menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Item {
    Rename,
    /// Pin the session: the Pinned section lists it, in pin order.
    Pin,
    /// Take the session's pin off.
    Unpin,
    Reveal,
    CopyId,
    /// Put the session away: out of the lists, kept and searchable.
    Archive,
    /// An archived session's menu: back into its workspace's list.
    Restore,
    /// Stop an open session's agent; the session stays saved.
    Close,
    Delete,
    /// A workspace header's menu: a session in the workspace.
    NewSession,
    /// A workspace header's menu: a session in a worktree of its own.
    NewWorktree,
    /// A workspace header's menu, and the strip's project chip's: the dialog
    /// of its project, to edit it (or create it, for a folder no project has).
    EditProject,
    /// The strip's project chip's menu: another project for the session, which
    /// has said nothing yet; the popover of the welcome's setup row.
    SwitchProject,
    /// A workspace header's menu: archive the workspace's idle sessions.
    ArchiveAll,
    /// A workspace header's menu: close the workspace and its sessions.
    CloseWorkspace,
    /// The view menu: the column lists the workspaces and their sessions.
    ViewWorkspaces,
    /// The view menu: the column lists every workspace's sessions by time.
    ViewTime,
    /// The view menu: the column lists the archived sessions alone.
    ViewArchived,
    /// The menu of a selection: put the selected sessions away.
    ArchiveSelected,
    /// The menu of a selection: stop the agents of those that are open.
    CloseSelected,
    /// The menu of a selection, in the Archived view: back into the lists.
    RestoreSelected,
    /// The menu of a selection: delete the selected sessions, after one ask.
    DeleteSelected,
}

impl Item {
    /// The words on the item. A selection's items name their verb alone here;
    /// [`Self::label`] says how many sessions they act on.
    pub(in crate::views) const fn words(self) -> &'static str {
        match self {
            Self::Rename => "Rename",
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::Reveal => "Reveal folder",
            Self::EditProject => "Edit project…",
            Self::SwitchProject => "Switch project",
            Self::CopyId => "Copy session id",
            Self::Archive => "Archive",
            Self::Restore => "Restore",
            Self::Close => "Close",
            Self::Delete => "Delete…",
            Self::NewSession => "New session",
            Self::NewWorktree => "New session in a worktree",
            Self::ArchiveAll => "Archive all done",
            Self::CloseWorkspace => "Close project",
            Self::ViewWorkspaces => View::Workspaces.words(),
            Self::ViewTime => View::Time.words(),
            Self::ViewArchived => View::Archived.words(),
            Self::ArchiveSelected => "Archive",
            Self::CloseSelected => "Close",
            Self::RestoreSelected => "Restore",
            Self::DeleteSelected => "Delete…",
        }
    }

    /// The words on the item in the menu of `target`: its own, or for a
    /// selection's the verb and how many sessions it acts on (`Archive 3
    /// sessions`, `Close 2 sessions`, `Delete 3 sessions…`).
    pub(in crate::views) fn label(self, target: &Target) -> String {
        let Some(picked) = &target.selection else {
            return self.words().to_string();
        };
        match self {
            Self::ArchiveSelected | Self::RestoreSelected => {
                format!("{} {}", self.words(), sessions(picked.ids.len()))
            }
            // Only the open ones close.
            Self::CloseSelected => format!("{} {}", self.words(), sessions(picked.open)),
            Self::DeleteSelected => {
                format!("Delete {}…", sessions(picked.ids.len()))
            }
            _ => self.words().to_string(),
        }
    }

    /// The view this item of the view menu shows.
    pub(super) const fn view(self) -> Option<View> {
        match self {
            Self::ViewWorkspaces => Some(View::Workspaces),
            Self::ViewTime => Some(View::Time),
            Self::ViewArchived => Some(View::Archived),
            _ => None,
        }
    }

    pub(super) const fn chrome(self) -> Chrome {
        match self {
            Self::Rename => Chrome::Edit,
            Self::Pin => Chrome::Pin,
            Self::Unpin => Chrome::Unpin,
            Self::Reveal => Chrome::Folder,
            Self::EditProject => Chrome::Edit,
            Self::SwitchProject => Chrome::FolderOpen,
            Self::CopyId => Chrome::Copy,
            Self::Archive | Self::ArchiveAll | Self::ViewArchived | Self::ArchiveSelected => {
                Chrome::Archive
            }
            Self::Restore | Self::RestoreSelected => Chrome::Restore,
            Self::Close | Self::CloseWorkspace | Self::CloseSelected => Chrome::Remove,
            Self::Delete | Self::DeleteSelected => Chrome::Delete,
            Self::NewSession => Chrome::Add,
            Self::NewWorktree => Chrome::Branch,
            Self::ViewWorkspaces => Chrome::Folder,
            Self::ViewTime => Chrome::Time,
        }
    }

    /// Destructive, so `err`; it is the only one that is.
    pub(super) const fn danger(self) -> bool {
        matches!(self, Self::Delete | Self::DeleteSelected)
    }

    /// The items after the separator: what ends a session's place in the
    /// window or on disk, what puts a workspace's sessions away, and the view
    /// that is not a way of listing the workspaces.
    pub(super) const fn ends(self) -> bool {
        matches!(
            self,
            Self::Close
                | Self::Delete
                | Self::DeleteSelected
                | Self::ArchiveAll
                | Self::CloseWorkspace
                | Self::ViewArchived
        )
    }
}

/// The row a menu is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Target {
    /// The folder of the workspace it is listed under, resolved
    /// (`Group::key`): what it finds the workspace by when an item is chosen,
    /// as the workspaces above it may close meanwhile. None for the view
    /// menu, which is under none.
    pub(super) folder: Option<PathBuf>,
    /// The target is the workspace's header, not a session's row.
    pub(super) workspace: bool,
    /// The menu is the strip's, on the title of the session in front: Rename
    /// edits the title there, since the sidebar's row may be hidden.
    pub(super) strip: bool,
    /// The target is a row of the Archived view: Restore, not Archive.
    pub(super) archived: bool,
    /// The target is the view menu at the search field.
    pub(super) view: bool,
    /// The menu is the strip's project chip's: Switch project, Edit project…
    /// and Reveal folder, of the session in front's project. It says why
    /// Switch project is disabled, when it is.
    pub(super) chip: Option<Chip>,
    /// The row is a mirror of a session (in Needs you): its title is edited
    /// in the session's own row, so the menu offers no Rename.
    pub(super) mirror: Option<Mirror>,
    /// The session is pinned: the menu offers Unpin, not Pin.
    pub(super) pinned: bool,
    /// The row is one of two or more selected: the menu is the selection's.
    pub(super) selection: Option<Picked>,
    /// The id it is saved under; none until its first message is saved.
    pub(super) id: Option<String>,
    /// Which open session it is (its key), when it is open.
    pub(super) key: Option<u64>,
    pub(in crate::views) title: String,
}

/// What the strip's project chip's menu knows besides its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Chip {
    /// Why Switch project is disabled; `None` while the session has said
    /// nothing, when it works.
    pub(in crate::views) why_not: Option<&'static str>,
}

/// Said by the chip's menu once the session's first message is sent: a
/// session works in the folders it started with, and cannot change them.
pub(in crate::views) const SWITCH_AFTER_FIRST: &str = "only before the first message";

/// The menu while it is open.
pub(super) struct Menu {
    pub(super) target: Target,
    /// The row key it hangs from (see [`row_key`]): which of a session's rows
    /// the menu is for, when it is drawn more than once (Needs you, Pinned).
    pub(super) key: String,
    /// Where it was asked to hang, in the window: its top-left corner, or its
    /// top-right one when `right` (a menu hung from a button by its right
    /// edge keeps that edge on the button as its width follows the text size).
    /// It is drawn where [`placed`] keeps it in the window at the size in force.
    pub(super) at: Point<Pixels>,
    /// `at` is the sheet's top-right corner.
    pub(super) right: bool,
    /// The item the keyboard is on.
    pub(super) cur: usize,
}

/// A key of the open menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Up,
    Down,
    Choose,
    Leave,
}

/// The items offered for `target`: an unsaved session can be revealed and
/// closed and nothing more, since there is no session on disk to name,
/// copy, archive or delete yet.
pub(super) fn items(target: &Target) -> Vec<Item> {
    if target.chip.is_some() {
        return vec![Item::SwitchProject, Item::EditProject, Item::Reveal];
    }
    if target.view {
        return vec![Item::ViewWorkspaces, Item::ViewTime, Item::ViewArchived];
    }
    if target.workspace {
        return vec![
            Item::NewSession,
            Item::NewWorktree,
            Item::Reveal,
            Item::EditProject,
            Item::ArchiveAll,
            Item::CloseWorkspace,
        ];
    }
    if let Some(picked) = &target.selection {
        if target.archived {
            return vec![Item::RestoreSelected, Item::DeleteSelected];
        }
        let mut out = vec![Item::ArchiveSelected];
        if picked.open > 0 {
            out.push(Item::CloseSelected);
        }
        out.push(Item::DeleteSelected);
        return out;
    }
    if target.archived {
        return vec![Item::Restore, Item::Reveal, Item::CopyId, Item::Delete];
    }
    let mut out = Vec::new();
    if target.id.is_some() {
        let pin = if target.pinned {
            Item::Unpin
        } else {
            Item::Pin
        };
        out.extend(
            [Item::Rename, pin, Item::Reveal, Item::CopyId, Item::Archive]
                .into_iter()
                .filter(|item| !(target.mirror.is_some() && *item == Item::Rename)),
        );
    } else {
        out.push(Item::Reveal);
    }
    // The strip's title menu is about the session; the folder is the project
    // chip's to reveal.
    if target.strip {
        out.retain(|item| *item != Item::Reveal);
    }
    if target.key.is_some() {
        out.push(Item::Close);
    }
    if target.id.is_some() {
        out.push(Item::Delete);
    }
    out
}

/// The menu's width at the text `size`: its frame, and its words' room grown
/// as far as `Ui` text has, so the longest item stays inside the sheet.
pub(super) fn menu_width(target: &Target, size: TextSize) -> f32 {
    let words = if target.chip.is_some() {
        CHIP_WORDS
    } else if target.workspace {
        HEADER_WORDS
    } else {
        WORDS
    };
    FRAME + words * Slot::Ui.size_at(size) / Slot::Ui.size_at(TextSize::DEFAULT)
}

/// The menu's height: its items, the separator, the padding both sides.
pub(super) fn menu_height(target: &Target, size: TextSize) -> f32 {
    let list = items(target);
    let separator = list.iter().any(|item| item.ends()) && list.iter().any(|item| !item.ends());
    PADDING * 2. + space::control(size) * list.len() as f32 + if separator { SEPARATOR } else { 0. }
}

/// The menu of a row while it is open, and the listener for its keys, up
/// while it is.
#[derive(Default)]
pub struct RowMenus {
    menu: Option<Menu>,
    keys: Option<Subscription>,
}

impl RowMenus {
    /// Whether the menu is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The menu that is open.
    pub(super) fn menu(&self) -> Option<&Menu> {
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
    pub(super) fn put_up(&mut self, menu: Menu, keys: Subscription) {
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
    pub(super) fn step(&mut self, step: Step) -> bool {
        let Some(menu) = self.menu.as_mut() else {
            return false;
        };
        let count = items(&menu.target).len().max(1);
        match step {
            Step::Up => menu.cur = (menu.cur + count - 1) % count,
            Step::Down => menu.cur = (menu.cur + 1) % count,
            Step::Choose | Step::Leave => {}
        }
        true
    }

    /// The item the keyboard is on in the open menu.
    pub(super) fn current(&self) -> Option<Item> {
        let menu = self.menu.as_ref()?;
        items(&menu.target).get(menu.cur).copied()
    }

    /// The target of the open menu.
    pub(super) fn target(&self) -> Option<&Target> {
        self.menu.as_ref().map(|menu| &menu.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: Option<&str>, key: Option<u64>) -> Target {
        Target {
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
        assert!(!menus.is_open() && !menus.step(Step::Down) && menus.current().is_none());
        assert!(menus.words().is_empty() && !menus.close());
        let mut header = target(None, None);
        header.workspace = true;
        header.folder = Some(PathBuf::from("/c"));
        menus.menu = Some(Menu {
            target: header,
            key: "group-2".to_string(),
            at: Point::default(),
            right: true,
            cur: 0,
        });
        assert!(menus.is_open() && menus.is_for_workspace(Path::new("/c")));
        assert!(!menus.is_for_workspace(Path::new("/b")));
        assert!(menus.is_in(Path::new("/c")) && !menus.is_in(Path::new("/b")));
        assert!(!menus.is_for("group-2"), "a header is not a row");
        assert!(!menus.is_for_view() && !menus.is_for_project());
        assert_eq!(menus.words()[0], "New session");
        assert_eq!(menus.current(), Some(Item::NewSession));
        assert!(menus.step(Step::Up));
        assert_eq!(menus.current(), Some(Item::CloseWorkspace), "round the top");
        assert!(menus.step(Step::Down) && menus.step(Step::Down));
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
                Some(View::Workspaces),
                Some(View::Time),
                Some(View::Archived)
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
        assert!(
            (menu_height(&view, TextSize::DEFAULT) - (10. + 3. * 28. + 11.)).abs() < f32::EPSILON
        );
    }
    fn selected(ids: &[&str], open: usize) -> Target {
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
            (menu_height(&two_open, TextSize::DEFAULT) - (10. + 3. * 28. + 11.)).abs()
                < f32::EPSILON
        );
    }
}
