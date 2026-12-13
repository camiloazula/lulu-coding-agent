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
//! `agent::sessions::archive` (`archiving.rs`), and the same menu code serves
//! the Archived view's ro (Restore) and the view menu at the search. Pin and
//! Unpin are the memory capability's pin through `agent::sessions::pin`
//! (`pinning.rs`). On a
//! row that is one of several selected (`selecting.rs`) the menu is the
//! selection's: the same sheet, whose items name how many sessions they act on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use agent::capabilities_core::tidy_title;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, AppContext as _, Bounds, BoxShadow, ClipboardItem, Context,
    Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

use super::closing::{in_use_stay, sessions, Ask, Closing};
use super::row_menu::{
    items, menu_height, menu_width, Chip, Item, Menu, Step, Target, PADDING, SWITCH_AFTER_FIRST,
};
use super::selecting::{delete_body, deleted_words, Picked};
use super::trees::{self, Departure, Removal};
use super::{Shell, Sidebar};
use crate::directory::{ArchivedRow, Entry, View};
use crate::icons::Chrome;
use crate::sessions;
use crate::theme::{space, tokens, Slot, TextSize, Tokens, Type as _};

/// How far the `…` button's right edge is inside its row's.
const BUTTON_EDGE: f32 = 4.;
/// The room the window keeps at its edges.
const EDGE: f32 = 8.;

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

/// The key a row's handle is kept under: its session's id, or `open-n` for an
/// open session that is not saved yet.
pub(in crate::views) fn row_key(entry: &Entry) -> String {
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
pub(in crate::views) fn mirror_key(mirror: Option<Mirror>, entry: &Entry) -> String {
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
pub(in crate::views) struct Drawn {
    /// The key its handle is kept under ([`mirror_key`]).
    pub key: String,
    /// The workspace that lists the session.
    pub group: usize,
    /// The section whose mirror of a session the row is, when it is one: its
    /// own row is drawn too.
    pub mirror: Option<Mirror>,
    /// The row is in the Pinned section: the pinned session's own row.
    pub pinned: bool,
    pub entry: Entry,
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
    /// Where the rows are laid out, for the sidebar to write.
    pub(in crate::views) fn row_bounds(&self) -> Rc<RefCell<HashMap<String, Bounds<Pixels>>>> {
        Rc::clone(&self.row_bounds)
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
    pub(in crate::views) fn drawn_rows(&self, sidebar: &Sidebar) -> Vec<Drawn> {
        let drawn = |group: usize, entry: &Entry, mirror: Option<Mirror>| Drawn {
            key: mirror_key(mirror, entry),
            group,
            mirror,
            pinned: false,
            entry: entry.clone(),
        };
        let mut rows: Vec<Drawn> = sidebar
            .needs
            .iter()
            .map(|(at, entry)| drawn(*at, entry, Some(Mirror::NeedsYou)))
            .collect();
        if !self.pinned_collapsed {
            rows.extend(sidebar.pinned.iter().map(|(at, entry)| Drawn {
                pinned: true,
                ..drawn(*at, entry, None)
            }));
        }
        if self.time_shown() {
            for day in &sidebar.days {
                rows.extend(
                    day.shown()
                        .iter()
                        .map(|(at, entry)| drawn(*at, entry, None)),
                );
            }
        } else {
            for (at, listing) in &sidebar.groups {
                if !self.groups[*at].collapsed {
                    rows.extend(listing.shown().iter().map(|entry| drawn(*at, entry, None)));
                }
            }
        }
        rows
    }

    /// Open the workspace at `at` if it is collapsed, so its rows are drawn.
    pub(in crate::views) fn reveal_group(&mut self, at: usize) {
        if let Some(group) = self.groups.get_mut(at) {
            group.collapsed = false;
        }
    }

    /// The title being edited, while one is.
    pub(in crate::views) fn renaming(&self) -> Option<&Renaming> {
        self.renaming.as_ref()
    }

    /// The row `entry`, listed under the workspace at `group`, as a menu's
    /// target.
    fn target_of(&self, group: usize, entry: &Entry) -> Target {
        Target {
            group,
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
                .and_then(|at| self.open.get(at))
                .map(|slot| slot.key),
            title: entry.title.clone(),
        }
    }

    /// Open the view menu (By workspace, By time, Archived), hung from its button at
    /// the search field's right, or at the pointer.
    pub fn open_view_menu(
        &mut self,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = Target {
            group: 0,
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
        let mut target = Target {
            group: row.group,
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
        let front = self.front;
        let found = self.find_entry(cx, |entry| entry.current);
        let Some((group, entry)) = found.filter(|_| front < self.open.len()) else {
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
        let Some(slot) = self.open.get(self.front) else {
            return;
        };
        let (group, key) = (slot.group, slot.key);
        let Some(found) = self.groups.get(group) else {
            return;
        };
        let why_not = (!self.still_empty(key, cx)).then_some(SWITCH_AFTER_FIRST);
        let target = Target {
            group,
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
        let Some(found) = self.groups.get(group) else {
            return;
        };
        let target = Target {
            group,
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
        entry: &Entry,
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
        target: Target,
        key: String,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (at, right) = pointer.map_or_else(
            || {
                self.row_bounds.borrow().get(&key).map_or(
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
                "escape" => Step::Leave,
                "up" => Step::Up,
                "down" => Step::Down,
                "enter" => Step::Choose,
                _ => return,
            };
            let _ = this.update(cx, |shell, cx| shell.menu_key(step, window, cx));
            cx.stop_propagation();
        });
        let menu = Menu {
            target,
            key,
            at,
            right,
            cur: 0,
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

    fn menu_key(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Step::Up | Step::Down => {
                if self.menus.step(step) {
                    cx.notify();
                }
            }
            Step::Choose => {
                if let Some(item) = self.menus.current() {
                    self.choose(item, window, cx);
                }
            }
            Step::Leave => self.close_menu(cx),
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
        match (item, target.id.as_deref()) {
            (Item::SwitchProject, _) => self.switch_front_project(window, cx),
            (Item::Rename, Some(id)) if target.strip => {
                self.rename_session_in_strip(id, window, cx);
            }
            (Item::Rename, Some(id)) => self.rename_session(id, window, cx),
            (Item::Reveal, _) => {
                if let Some(group) = self.groups.get(target.group) {
                    cx.reveal_path(&group.path);
                }
            }
            (Item::CopyId, Some(id)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
                self.say("Copied the session id.", cx);
            }
            (Item::Close, _) => {
                if let Some(at) = target.key.and_then(|key| self.slot_of_key(key)) {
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
            (Item::ArchiveAll, _) => self.archive_all_done(target.group, window, cx),
            (Item::ViewWorkspaces, _) => self.show_view(View::Workspaces, window, cx),
            (Item::ViewTime, _) => self.show_view(View::Time, window, cx),
            (Item::ViewArchived, _) => self.show_view(View::Archived, window, cx),
            (Item::NewSession, _) => {
                if let Some(path) = self
                    .groups
                    .get(target.group)
                    .map(|group| group.path.clone())
                {
                    self.new_session(path, window, cx);
                }
            }
            (Item::NewWorktree, _) => {
                if let Some(path) = self
                    .groups
                    .get(target.group)
                    .map(|group| group.path.clone())
                {
                    self.new_worktree_session(path, window, cx);
                }
            }
            (Item::CloseWorkspace, _) => self.close_workspace(target.group, window, cx),
            (Item::EditProject, _) => self.edit_project(target.group, window, cx),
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
            self.pinned_collapsed = false;
            return;
        }
        if self.time_shown() {
            let hidden: Vec<sessions::Age> = sidebar
                .days
                .iter()
                .filter(|day| day.hides(id))
                .map(|day| day.age)
                .collect();
            self.unfolded_days.extend(hidden);
            return;
        }
        for (at, listing) in &sidebar.groups {
            if listing.hides(id) {
                self.groups[*at].show_all = true;
            }
            if listing
                .entries
                .iter()
                .any(|entry| entry.id.as_deref() == Some(id))
            {
                self.reveal_group(*at);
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
        let Some(title) = self.title_of_saved(id).or_else(|| {
            let at = self.slot_of_id(id, cx)?;
            Some(self.title_of_slot(at, cx))
        }) else {
            return;
        };
        self.renaming = None;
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
        self.renaming = Some(Renaming {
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
                if let Some(renaming) = self.renaming.as_mut() {
                    renaming.focused = true;
                }
            }
            InputEvent::Blur => {
                if self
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
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        self.focus_row = Some(renaming.id.clone());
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
            for group in &mut self.groups {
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
                    Ok(Err(why)) => shell.say(&why, cx),
                    // Taken back: said, since no row shows a change at once.
                    Ok(Ok(said)) if said == agent::present::TITLE_CLEARED => shell.say(&said, cx),
                    _ => {}
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// The name of the saved session `id`, archived or not: what its row says.
    pub(super) fn title_of_saved(&self, id: &str) -> Option<String> {
        self.groups
            .iter()
            .flat_map(|group| group.saved.iter().chain(&group.archived))
            .find(|row| row.id == id)
            .map(|row| row.title.clone())
    }

    // -- delete ----------------------------------------------------------------

    /// Delete the saved session `id` after one question, in the TUI's words
    /// (Delete / Keep): refused, with a notice, while a turn of it runs.
    pub fn delete_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_in_use(id, cx) {
            self.say(&agent::present::session_in_use(id), cx);
            return;
        }
        let detail = self.title_of_saved(id).unwrap_or_default();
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
        self.slot_of_id(id, cx)
            .is_some_and(|at| self.open[at].ws.read(cx).state().busy())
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
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| renaming.id == id)
        {
            self.renaming = None;
        }
        self.begin_change(&[id.to_string()]);
        let stops = match self.slot_of_id(id, cx) {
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
                (agent::sessions::Outcome::Deleted(_), Some(removal)) => {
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
                shell.end_change(&[gone]);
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
        let keys: Vec<String> = if self.archived_shown() {
            // The Archived view: the way back, then its rows by time.
            [VIEW_MENU.to_string(), BACK.to_string()]
                .into_iter()
                .chain(
                    self.archived_view()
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
            if self.time_shown() {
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
        self.row_focus.retain(|key, _| keys.contains(key));
        self.row_order.clone_from(&keys);
        for key in keys {
            if self.row_focus.contains_key(&key) {
                continue;
            }
            let handle = cx.focus_handle();
            let focus = RowFocus {
                _in: cx.on_focus_in(&handle, window, |_, _, cx| cx.notify()),
                _out: cx.on_focus_out(&handle, window, |_, _, _, cx| cx.notify()),
                handle,
            };
            self.row_focus.insert(key, focus);
        }
        // A sheet over the window keeps the keyboard it has.
        if let Some(key) = self.focus_row.take().filter(|_| self.sheet.is_none()) {
            if let Some(focus) = self.row_focus.get(&key) {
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
        let Some(at) = self.row_order.iter().position(|row| row == key) else {
            return;
        };
        // Before the first row is the search field; after the last, the
        // composer.
        if at == 0 && by < 0 {
            self.search.focus(window, cx);
            return;
        }
        if at + 1 == self.row_order.len() && by > 0 {
            self.leave_rows(cx);
            return;
        }
        let to = at
            .saturating_add_signed(by)
            .min(self.row_order.len().saturating_sub(1));
        if let Some(focus) = self
            .row_order
            .get(to)
            .and_then(|row| self.row_focus.get(row))
        {
            window.focus(&focus.handle, cx);
        }
    }

    /// The keyboard goes from the search field to the first row (`⇥` or `↓`).
    pub(in crate::views) fn enter_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self
            .row_order
            .first()
            .and_then(|row| self.row_focus.get(row))
        {
            window.focus(&focus.handle, cx);
        }
    }

    /// The keyboard goes back to the session's composer.
    pub(in crate::views) fn leave_rows(&mut self, cx: &mut Context<Self>) {
        self.refocus = true;
        cx.notify();
    }

    /// `esc` on a row: the selection goes first, and the keyboard leaves the
    /// rows second.
    pub(in crate::views) fn escape_rows(&mut self, cx: &mut Context<Self>) {
        if !self.clear_selection(cx) {
            self.leave_rows(cx);
        }
    }

    /// The pointer is on the row `key`, or has left it.
    pub(in crate::views) fn hover_row(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        let was = self.hovered_row.as_deref() == Some(key);
        if on && !was {
            self.hovered_row = Some(key.to_string());
            cx.notify();
        } else if !on && was {
            self.hovered_row = None;
            cx.notify();
        }
    }

    /// Whether the pointer is on the row `key`.
    pub(in crate::views) fn is_hovered(&self, key: &str) -> bool {
        self.hovered_row.as_deref() == Some(key)
    }

    /// The keyboard goes to the row of the saved session `id` at the next
    /// frame: its `enter` renames it, `⌘⌫` asks to delete it.
    pub fn focus_session_row(&mut self, id: &str, cx: &mut Context<Self>) {
        self.focus_row = Some(id.to_string());
        cx.notify();
    }

    /// Whether the keyboard is on the row `key` (a test asks).
    #[must_use]
    pub fn row_is_focused(&self, key: &str, window: &Window) -> bool {
        self.row_handle(key)
            .is_some_and(|handle| handle.is_focused(window))
    }

    /// The handle of the row `key`, once it has been drawn.
    pub(in crate::views) fn row_handle(&self, key: &str) -> Option<&FocusHandle> {
        self.row_focus.get(key).map(|focus| &focus.handle)
    }

    /// What a menu opened on the session `id` is for: the whole selection when
    /// `id` is one of two or more selected, else the row alone.
    pub(in crate::views) fn picked_for(&self, id: Option<&str>, cx: &App) -> Option<Picked> {
        let selected = self.selection.ids();
        if selected.len() < 2 || !self.selection.holds(id) {
            return None;
        }
        let open = selected
            .iter()
            .filter(|id| self.slot_of_id(id, cx).is_some())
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
                .all(|outcome| matches!(outcome, agent::sessions::Outcome::Deleted(_)));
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
}

/// Where the menu of `target` is drawn when it was asked to hang at `at` (its
/// top-right corner when `right`): as near as it fits in a window of `bounds`
/// with `EDGE` to spare, its width and height taken at the text `size` now in
/// force (a size changed under an open menu makes it wider and taller, and a
/// menu hung by its right edge keeps that edge).
fn placed(
    at: Point<Pixels>,
    right: bool,
    target: &Target,
    bounds: Size<Pixels>,
    size: TextSize,
) -> Point<Pixels> {
    let (width, height) = (menu_width(target, size), menu_height(target, size));
    let left = if right { at.x - px(width) } else { at.x };
    point(
        left.min(bounds.width - px(width + EDGE)).max(px(EDGE)),
        at.y.min(bounds.height - px(height + EDGE)).max(px(EDGE)),
    )
}

/// The menu over the window: a sheet at the point it was asked at, kept
/// inside the window.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn layer(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let menu = shell.menus.menu()?;
    let t = *tokens(cx);
    let at = placed(
        menu.at,
        menu.right,
        &menu.target,
        window.bounds().size,
        t.size,
    );
    let list = items(&menu.target);
    let cur = menu.cur;
    let mut sheet = v_flex()
        .id("row-menu")
        .test_support()
        .absolute()
        .left(at.x)
        .top(at.y)
        .w(px(menu_width(&menu.target, t.size)))
        .p(px(PADDING))
        .rounded(px(8.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(Slot::Ui, &t);
    for (at, item) in list.iter().copied().enumerate() {
        if item.ends() && at > 0 && !list[at - 1].ends() {
            sheet = sheet.child(
                div()
                    .h(px(1.))
                    .mx(px(4.))
                    .my(px(5.))
                    .bg(t.line)
                    .into_any_element(),
            );
        }
        let checked = item.view() == Some(shell.view);
        let line = Line {
            item,
            label: item.label(&menu.target),
            current: at == cur,
            checked,
            why_not: (item == Item::SwitchProject)
                .then(|| menu.target.chip.as_ref().and_then(|chip| chip.why_not))
                .flatten(),
        };
        sheet = sheet.child(menu_item(at, line, &t, cx));
    }
    // A press anywhere else closes it (and goes on to what it pressed).
    Some(
        sheet
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| shell.close_menu(cx)))
            .into_any_element(),
    )
}

/// One line of the menu: its item, its words, and how it is drawn.
struct Line {
    item: Item,
    label: String,
    /// The keyboard is on it.
    current: bool,
    /// It is the view the column shows.
    checked: bool,
    /// It is disabled, for this reason.
    why_not: Option<&'static str>,
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn menu_item(at: usize, line: Line, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let Line {
        item,
        label,
        current,
        checked,
        why_not,
    } = line;
    let (raised, err, muted, text, hint) = (t.raised, t.err, t.muted, t.text, t.hint);
    let paint = if why_not.is_some() {
        muted
    } else if item.danger() {
        err
    } else {
        text
    };
    h_flex()
        .id(("menu-item", at))
        .test_support()
        .aria_label(SharedString::from(match why_not {
            Some(why) => format!("{label}, disabled: {why}"),
            None => label.clone(),
        }))
        .h(px(space::control(t.size)))
        .px(px(9.))
        .gap(px(9.))
        .items_center()
        .rounded(px(5.))
        .when(why_not.is_none(), gpui_kit::Styled::cursor_pointer)
        .text_color(paint)
        .when(current, |row| row.bg(raised))
        .hover(move |row| row.bg(raised))
        .child(
            item.chrome()
                .painted(if item.danger() { err } else { muted }),
        )
        .child(
            div()
                .id(("menu-words", at))
                .test_support()
                .flex_1()
                .child(label),
        )
        .children(why_not.map(|why| {
            div()
                .id(("menu-why", at))
                .test_support()
                .slot(Slot::Meta, t)
                .text_color(hint)
                .child(why)
        }))
        .when(checked, |row| row.child(Chrome::Checked.painted(t.accent)))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.choose(item, window, cx);
        }))
}
