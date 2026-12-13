//! The window over several sessions (`app.md` §13): the sidebar, the session
//! in front, the notifications of the others, and what is kept between
//! launches.
//!
//! Each open session is a [`SessionView`] of its own with an agent of its own
//! ([`Fleet`]), so what runs in one runs on while another is in front, and
//! switching loses nothing: the queue, the pane, the composer's text, the
//! facts and a question are all that session's. A session is still the memory
//! capability's. The shell lists its saved ones, opens one by starting an
//! agent in its folder and putting its turns back, and adds nothing to what is
//! saved.
//!
//! Nothing here answers a question for you. A question in a session that is
//! not in front is announced (a card in the window, or the system's
//! notification when the window is behind); only a press on Allow once or Deny
//! answers it, and only the very question the notification was about.

mod announce;
mod archiving;
mod arranging;
mod closing;
mod draw;
mod front_views;
mod git;
mod keeping;
mod lists;
mod menu_layer;
mod open;
mod pinning;
mod project;
mod recent;
mod row_menu;
mod rows;
mod search;
mod selecting;
mod sheet;
mod starting;
mod top_row;
mod trees;

pub use announce::Announcements;
pub use arranging::Dock;
pub use closing::PendingClose;
pub use front_views::FrontViews;
pub use git::GitReads;
use keeping::Keeper;
pub use lists::SessionLists;
pub(super) use menu_layer::layer as menu_layer;
pub use open::OpenSessions;
use open::{Glance, Resume, Starting};
pub use project::ProjectDialog;
pub use recent::FrontHistory;
pub use row_menu::RowMenus;
pub use rows::Rows;
pub(super) use rows::{
    archived_key, group_key, mirror_key, Mirror, Renaming, BACK, NEW_BUTTON, PINNED_HEADER,
    STRIP_PROJECT, STRIP_TITLE, VIEW_MENU,
};
pub(super) use search::Hit;
pub use selecting::Selection;
pub(super) use sheet::{
    help_up, in_main_window, open_help, open_settings, search_field, settings_up, Close,
    SECTIONS_WIDTH,
};
pub use top_row::TopRow;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::SessionMemory;
use gpui_kit::component::input::InputState;
use gpui_kit::component::TITLE_BAR_HEIGHT;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, MouseButton, Subscription, Window,
};

use self::search::Search;
use super::{sidebar, Link, SessionView};
use crate::bridge::Bridge;
use crate::clock::Clock;
use crate::directory::{self, Group};
use crate::fleet::{Fleet, Started};
use crate::keymap::{Act, Do};
use crate::notify::{self, Action, Poster};
use crate::project_dialog::Draft;
use crate::sessions::SessionRow;
use crate::settings::Saver;
use crate::window_state::WindowState;

/// The target of what the window's top rows log of the pointer: each press
/// and release there, each window move, each toggle heard. Off unless the
/// logger's `level` asks for it: `info,lulu_app::pointer=debug` writes it to
/// `~/.lulu/logs`.
pub(crate) const POINTER_LOG: &str = "lulu_app::pointer";

/// The light on a running session's title moves a letter at each tick (80 ms);
/// after it has crossed the title it rests this many ticks and one more (see
/// `glint::head`), about three seconds, before it sweeps the title again.
const GLINT_REST: usize = 40;
/// How long the window waits after a change before it keeps its state.
const KEEP_AFTER: Duration = Duration::from_millis(400);

/// What starts agents and reads sessions: absent in a window of scripted
/// sessions (a test's).
#[derive(Clone)]
pub struct Env {
    pub fleet: Fleet,
    pub bridge: Bridge,
    pub memory: Arc<dyn SessionMemory>,
    pub saver: Arc<Saver>,
    /// Where the window's state is kept between launches; `None` keeps none.
    pub state_path: Option<PathBuf>,
}

/// What the sidebar draws (`app.md` §7): the Needs you section and the Pinned
/// section, each row with the workspace it is listed under, then every
/// workspace's list, or in the By time view every workspace's rows under the
/// day groups.
pub(super) struct Sidebar {
    pub needs: Vec<(usize, directory::Entry)>,
    /// The Pinned section's rows, in pin order, whether it is collapsed or not.
    pub pinned: Vec<(usize, directory::Entry)>,
    pub groups: Vec<(usize, directory::Listing)>,
    /// The By time view's day groups; empty unless that view is the one drawn.
    pub days: Vec<directory::Day>,
}

/// Where the keyboard goes when nothing else asks for it: back to the front
/// session's composer, or to the window itself.
struct Keyboard {
    /// The keyboard when nothing in the window has it, as when every
    /// workspace is closed: the window's keys still reach the shell.
    keys: FocusHandle,
    /// The front session's composer takes the keyboard at the next frame.
    refocus: bool,
}

impl Keyboard {
    /// The front session's composer takes the keyboard at the next frame.
    const fn give_back(&mut self) {
        self.refocus = true;
    }

    /// Whether the front session's composer takes the keyboard now: once.
    const fn take_refocus(&mut self) -> bool {
        std::mem::replace(&mut self.refocus, false)
    }

    /// The window's own handle, for when nothing else has the keyboard.
    const fn keys(&self) -> &FocusHandle {
        &self.keys
    }
}

/// The window's root view.
pub struct Shell {
    env: Option<Env>,
    /// What the sidebar lists, and how (see [`lists`]).
    lists: SessionLists,
    /// The sessions open in the window (see [`open`]).
    sessions: OpenSessions,
    /// What was announced of the sessions not in front (see [`announce`]).
    announcements: Announcements,
    /// The sessions that were in front, by their keys as open sessions (see
    /// [`recent`]).
    history: FrontHistory,
    /// A close that waits for your word (see [`closing`]).
    closing: PendingClose,
    /// The Create project or Edit project dialog (see [`project`]).
    project_dialog: ProjectDialog,
    /// Where each folder the sidebar lists stands with git (see [`git`]).
    git: GitReads,
    /// What the window keeps between launches (see [`keeping`]).
    keeper: Keeper,
    /// Where the sidebar is and how wide (see [`arranging`]).
    dock: Dock,
    /// The menu of a row, while it is open (see [`row_menu`]).
    menus: RowMenus,
    /// The sidebar's rows: selected, renamed, focused (see [`rows`]).
    rows: Rows,
    /// Settings or Help over the window, while one is up (see [`sheet`]).
    sheet: Option<sheet::Sheet>,
    /// The top rows' press, and what they asked of the window (see
    /// [`top_row`]).
    top: TopRow,
    /// The sidebar's search (see [`search`]).
    search: Search,
    clock: Clock,
    /// Where the keyboard goes when nothing else asks for it.
    keyboard: Keyboard,
    /// The views that follow the session in front (see [`front_views`]).
    views: FrontViews,
    /// How many times the shell was drawn: a test reads it against the
    /// running line's and the session's.
    renders: u64,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    /// The window over nothing yet: sessions are adopted as they start.
    pub fn new(
        env: Option<Env>,
        kept: WindowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions"));
        let subscriptions = Self::listen(&input, window, cx);
        let lists = SessionLists::from_kept(&kept, &global_of(env.as_ref()));
        let mut this = Self {
            dock: Dock::from_kept(&kept),
            sheet: None,
            menus: RowMenus::default(),
            rows: Rows::default(),
            top: TopRow::default(),
            lists,
            env,
            sessions: OpenSessions::default(),
            announcements: Announcements::new(window.is_window_active()),
            history: FrontHistory::default(),
            git: GitReads::new(),
            closing: PendingClose::default(),
            project_dialog: ProjectDialog::default(),
            keeper: Keeper::new(kept),
            search: Search::new(input),
            clock: Clock::default(),
            keyboard: Keyboard {
                keys: cx.focus_handle(),
                refocus: false,
            },
            views: FrontViews::new(cx),
            renders: 0,
            _subscriptions: subscriptions,
        };
        this.watch_branches(cx);
        GitReads::watch(this.env.as_ref(), cx);
        this.watch_reloads(cx);
        this
    }

    /// What the window hears: the search field, its activation and its size,
    /// the app's quit, the sheets it hosts, and the answers to its
    /// notifications.
    fn listen(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe_in(input, window, Self::on_search_input),
            cx.observe_window_activation(window, |shell, window, cx| {
                shell.activation(window.is_window_active(), cx);
            }),
            cx.observe_window_bounds(window, |shell, window, cx| {
                let size = window.bounds().size;
                shell
                    .keeper
                    .set_size((size.width.as_f32(), size.height.as_f32()));
                shell.keep_soon(cx);
            }),
            // What this launch posted does not outlive it.
            cx.on_app_quit(|shell, cx| {
                shell.announcements.dismiss_all(cx);
                shell.abandon_empty_trees(cx);
                async {}
            }),
        ];
        Self::host_sheets(window, cx);
        let weak = cx.weak_entity();
        let handle = window.window_handle();
        cx.on_system_notification_response(move |response, app| {
            let Some((session, kind)) = notify::parse_tag(&response.tag) else {
                return;
            };
            let Some(action) = Action::of_response(response.action_id.as_deref()) else {
                return;
            };
            let weak = weak.clone();
            let _ = handle.update(app, move |_, window, app| {
                let _ = weak.update(app, |shell, cx| {
                    shell.respond(session, kind, action, window, cx);
                });
            });
        });
        subscriptions.shrink_to_fit();
        subscriptions
    }

    /// A window over one scripted session, listed under its folder with the
    /// saved sessions it was given ([`SessionView::set_sessions`]).
    pub fn scripted(
        workspace: Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(None, WindowState::default(), window, cx);
        let (path, rows) = workspace.read_with(cx, |ws, _| {
            (ws.folder().to_path_buf(), ws.scripted_rows().to_vec())
        });
        this.lists.group_at(&path, this.env.as_ref()).saved = rows;
        this.adopt(workspace, path, window, cx);
        this
    }

    /// A window over one scripted session, as an entity: what a test opens.
    pub fn over(workspace: Entity<SessionView>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self::scripted(workspace, window, cx))
    }

    /// List `path` as a workspace with these saved sessions and this branch;
    /// for a scripted window, whose sidebar is not read from the memory
    /// capability.
    pub fn set_saved(&mut self, path: &Path, rows: Vec<SessionRow>, branch: Option<String>) {
        let group = self.lists.group_at(path, self.env.as_ref());
        group.saved = rows;
        group.branch = branch;
    }

    /// List `path`'s archived sessions; for a scripted window, as
    /// [`Self::set_saved`].
    pub fn set_archived(&mut self, path: &Path, rows: Vec<SessionRow>) {
        self.lists.group_at(path, self.env.as_ref()).archived = rows;
    }

    /// Hold the clocks still, so a render reads the same on every run.
    pub fn hold_clock_still(&mut self) {
        self.clock = Clock::Still;
    }

    /// Show notifications through `poster` instead of the system (a test's).
    pub fn set_poster(&mut self, poster: Box<dyn Poster>) {
        self.announcements.set_poster(poster);
    }

    /// Say the window is, or is not, in front; for a scripted window (a
    /// headless one reports what it likes).
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.activation(active, cx);
    }

    // -- what is open ---------------------------------------------------

    /// The sessions open in the window.
    #[must_use]
    pub const fn sessions(&self) -> &OpenSessions {
        &self.sessions
    }

    /// The pane of the session in front opens on its Changes tab.
    pub(super) fn open_front_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(front) = self.sessions.front().cloned() {
            front.update(cx, |ws, cx| ws.open_changes(window, cx));
        }
    }

    /// The workspace the session in front is listed under.
    #[must_use]
    pub fn front_group(&self) -> Option<&Group> {
        self.sessions
            .open
            .get(self.sessions.front_index())
            .and_then(|slot| self.lists.groups.get(slot.group))
    }

    /// What the sidebar lists, and how.
    #[must_use]
    pub const fn lists(&self) -> &SessionLists {
        &self.lists
    }

    /// What was announced of the sessions not in front.
    #[must_use]
    pub fn announcements(&self) -> &Announcements {
        &self.announcements
    }

    /// Whether the window is in front.
    #[must_use]
    pub fn window_in_front(&self) -> bool {
        self.announcements.is_active()
    }

    /// The close that waits for your word, if one does.
    #[must_use]
    pub fn closing(&self) -> &PendingClose {
        &self.closing
    }

    /// The project dialog, while it is up.
    #[must_use]
    pub fn project_dialog(&self) -> &ProjectDialog {
        &self.project_dialog
    }

    /// The menu of a row, while it is open.
    #[must_use]
    pub fn menus(&self) -> &RowMenus {
        &self.menus
    }

    /// The top rows' press, and what they asked of the window.
    #[must_use]
    pub const fn top(&self) -> &TopRow {
        &self.top
    }

    // -- the sidebar's place ---------------------------------------------

    /// Where the sidebar is and how wide.
    #[must_use]
    pub fn dock(&self) -> &Dock {
        &self.dock
    }

    /// The keyboard is on something the sidebar draws: a row, its search, or
    /// a row's title being edited.
    fn keyboard_in_sidebar(&self, window: &Window, cx: &App) -> bool {
        let field = |input: &Entity<InputState>| {
            gpui_kit::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
        };
        self.keyboard_in_rows(window, cx) || field(self.search.input())
    }

    /// Every workspace's sessions in one list each, newest activity first
    /// (`app.md` §7): open or saved, nothing sorted by whether an agent is
    /// loaded.
    pub(super) fn all_entries(&self, cx: &App) -> Vec<(usize, Vec<directory::Entry>)> {
        let opens = self.sessions.opens(&self.lists, cx);
        self.lists
            .groups
            .iter()
            .enumerate()
            .map(|(at, group)| {
                let here = self.sessions.opens_in(&opens, at);
                (
                    at,
                    directory::entries(
                        &group.path,
                        self.git.states(),
                        &group.saved,
                        &here,
                        Some(self.sessions.front_index()),
                    ),
                )
            })
            .collect()
    }

    /// What the sidebar draws: the Needs you section on top, the Pinned
    /// section under it, then each workspace's list with the fold as it stands.
    pub(super) fn sidebar(&self, cx: &App) -> Sidebar {
        let all = self.all_entries(cx);
        let names: Vec<&str> = self
            .lists
            .groups
            .iter()
            .map(|group| group.name.as_str())
            .collect();
        let needs = directory::needs_you(
            all.iter()
                .map(|(at, entries)| (*at, names[*at], entries.as_slice())),
        );
        let pinned = directory::pinned(
            all.iter()
                .map(|(at, entries)| (*at, names[*at], entries.as_slice())),
        );
        let days = if self.lists.time_shown() {
            directory::by_time(
                all.iter()
                    .map(|(at, entries)| (*at, names[*at], entries.as_slice())),
                self.lists.unfolded_days(),
                self.clock.now_utc(),
                self.clock.zone(),
            )
        } else {
            Vec::new()
        };
        let groups = all
            .into_iter()
            .map(|(at, entries)| {
                (
                    at,
                    directory::listing(entries, self.lists.groups[at].show_all),
                )
            })
            .collect();
        Sidebar {
            needs,
            pinned,
            groups,
            days,
        }
    }

    /// The row that `wanted` accepts, with the workspace it is listed under,
    /// hidden by a fold or a collapse or not.
    pub(super) fn find_entry(
        &self,
        cx: &App,
        wanted: impl Fn(&directory::Entry) -> bool,
    ) -> Option<(usize, directory::Entry)> {
        self.all_entries(cx).into_iter().find_map(|(at, entries)| {
            entries
                .into_iter()
                .find(|entry| wanted(entry))
                .map(|entry| (at, entry))
        })
    }

    /// The rows the sidebar draws, in the order `⌘1…9` counts them: what is on
    /// screen (each workspace's, or each day group's, in the order drawn),
    /// never a mirror (Needs you's, Pinned's). A collapsed workspace draws
    /// no rows, so it has no numbers.
    pub(super) fn numbered_rows(&self, cx: &App) -> Vec<directory::Entry> {
        self.drawn_rows(&self.sidebar(cx))
            .into_iter()
            .filter(|row| row.mirror.is_none())
            .map(|row| row.entry)
            .collect()
    }

    // -- opening sessions -----------------------------------------------

    /// The views that follow the session in front.
    #[must_use]
    pub const fn views(&self) -> &FrontViews {
        &self.views
    }

    /// How many times the shell has been drawn.
    #[must_use]
    pub const fn renders(&self) -> u64 {
        self.renders
    }

    /// The folder `⌘N` and the `+` at the search row start a session in: the
    /// one in front's, else the first workspace's; none with no workspace
    /// open (a folder is asked for then).
    #[must_use]
    pub fn new_session_folder(&self, _cx: &App) -> Option<PathBuf> {
        let front = self.sessions.in_front().map(|slot| slot.group);
        self.lists.new_session_folder(front)
    }

    /// The branch the strip shows (`app.md` §5): the front session's own, a
    /// worktree's, else its workspace's (the one the sidebar's header shows).
    #[must_use]
    pub fn front_branch(&self) -> Option<String> {
        let slot = self.sessions.in_front()?;
        match &slot.tree {
            Some(tree) => tree.branch.clone(),
            None => self.lists.groups.get(slot.group)?.branch.clone(),
        }
    }

    /// Open another folder as a project (`⌘O`, the sidebar's Open project…):
    /// the project dialog (`project.rs`) in its Open mode, with no folder
    /// chosen and the keyboard on Choose…, so the way to a project of one
    /// main folder and others is in view; the quick path is `⌘O`, `enter`,
    /// a folder picked, `enter`. With the dialog already up, `⌘O` is Choose…:
    /// the platform's chooser for the main folder.
    pub fn choose_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_dialog.opening() {
            self.choose_project_folder(project::Pick::Main, window, cx);
        } else {
            self.open_project_dialog(Draft::opening(), window, cx);
        }
    }

    fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(front) = self.sessions.front().cloned() {
            front.update(cx, |ws, cx| ws.notice(text.to_string(), cx));
        }
    }

    // -- the acts -------------------------------------------------------

    /// Do what a key, a menu item, the palette or a button asked for. Whether
    /// the window took it: with no session in front, an act only a session
    /// does is nobody's here, and goes on to the app's own ([`on_app_action`]
    /// quits, opens Help and Settings and closes the window).
    ///
    /// [`on_app_action`]: super::on_app_action
    pub fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match act {
            Act::NewSession => match self.new_session_folder(cx) {
                Some(path) => self.new_session(path, window, cx),
                None => self.choose_workspace(window, cx),
            },
            Act::NewWorktreeSession => self.new_worktree_session_here(window, cx),
            Act::OpenWorkspace => self.choose_workspace(window, cx),
            Act::CreateProject => self.create_project(window, cx),
            Act::EditProject => self.edit_front_project(window, cx),
            // The project dialog is the top of the window while it is up.
            Act::CloseTop if self.project_dialog.is_up() => self.close_project_dialog(window, cx),
            Act::SearchSessions => self.focus_search(window, cx),
            Act::Switch(n) => self.switch_nth(usize::from(n), window, cx),
            // A close that asked is answered by the key that asked again; the
            // workspace's own key, with a session's ask up, asks about the
            // workspace instead.
            Act::CloseWorkspace if self.closing.about_a_session() => {
                self.widen_close_to_workspace(window, cx);
            }
            // A question about deleting, or about archiving many, is answered
            // by its button alone: a close key keeps the sessions.
            Act::CloseTop | Act::CloseSession | Act::CloseWorkspace
                if self.closing.of_the_button() =>
            {
                self.answer_close(false, window, cx);
            }
            Act::CloseTop | Act::CloseSession | Act::CloseWorkspace if self.closing.is_up() => {
                self.answer_close(true, window, cx);
            }
            Act::CloseTop if self.menus.is_open() => self.close_menu(cx),
            // With the keyboard on a sidebar row the session does not hear
            // the key: it takes it once this update is over (it asks the
            // window whether a close waits, which this update holds).
            Act::CloseTop => {
                let Some(front) = self.sessions.front().cloned() else {
                    return false;
                };
                window.defer(cx, move |window, cx| {
                    front.update(cx, |ws, cx| ws.run(Act::CloseTop, window, cx));
                });
            }
            Act::ArchiveSession => self.archive_front(window, cx),
            Act::PinSession => self.pin_front(true, cx),
            Act::UnpinSession => self.pin_front(false, cx),
            Act::View(view) => self.show_view(view, window, cx),
            Act::RecentNext => self.cycle_recent(1, window, cx),
            Act::RecentPrevious => self.cycle_recent(-1, window, cx),
            Act::Go(way) => self.go(way, window, cx),
            Act::CloseSession => self.close_front_session(window, cx),
            Act::CloseWorkspace => self.close_front_workspace(window, cx),
            Act::ToggleSidebar => {
                self.dock.toggle();
                tracing::debug!(
                    target: POINTER_LOG,
                    hidden = self.dock.is_hidden(),
                    "the sidebar's toggle was heard"
                );
                self.keep_soon(cx);
                cx.notify();
            }
            Act::TextSize(step) => self.step_text(step, window, cx),
            other => {
                let Some(front) = self.sessions.front().cloned() else {
                    return false;
                };
                front.update(cx, |ws, cx| ws.run(other, window, cx));
            }
        }
        true
    }

    // -- the sessions that were in front --------------------------------

    /// The sessions that were in front.
    #[must_use]
    pub fn history(&self) -> &FrontHistory {
        &self.history
    }

    // -- where the folders stand with git --------------------------------

    // -- the sidebar's search --------------------------------------------

    /// The sidebar's search.
    pub(in crate::views) fn search(&self) -> &Search {
        &self.search
    }

    /// `⌘1…9`: the session in the sidebar's `n`th place, opened if it is
    /// only saved.
    fn switch_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.numbered_rows(cx).into_iter().nth(n.saturating_sub(1)) else {
            return;
        };
        match (entry.slot, entry.id) {
            (Some(at), _) => self.switch_to(at, window, cx),
            (None, Some(id)) => self.open_session(&id, None, window, cx),
            (None, None) => {}
        }
    }

    fn on_do(&mut self, action: &Do, window: &mut Window, cx: &mut Context<Self>) {
        if !self.run(action.0, window, cx) {
            cx.propagate();
        }
    }

    // -- the sidebar's lists --------------------------------------------

    // -- pins --------------------------------------------------------------

    /// What the window writes before it draws, in this order: the count of
    /// its draws, the sidebar's width, the keyboard taken back from where it
    /// was stranded or a sheet, what the session in front is handed, the
    /// rows' focus handles, and the keyboard of last resort. The sidebar's
    /// width, for the draw.
    fn before_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        self.renders += 1;
        self.dock.set_width(window.bounds().size.width.as_f32());
        let width = self.dock.width();
        // The sidebar went away with the keyboard on it: the keyboard is on
        // nothing drawn, so a key, or a button that asks for what a key does
        // (the strip's Show sidebar), would be heard by the window's root
        // alone, never by the shell. The session in front takes it back.
        let stranded = !self.dock.drawn() && self.keyboard_in_sidebar(window, cx);
        if stranded {
            self.keyboard.give_back();
        }
        // A sheet has the keyboard: the session in front takes it back when
        // the sheet is gone.
        let refocus = self.sheet.is_none() && self.keyboard.take_refocus();
        if let Some(front) = self.sessions.front().cloned() {
            // What its welcome's setup row says of where it is, read here
            // because the session cannot read the others while it draws.
            let setup = self.setup();
            front.update(cx, |ws, cx| {
                // The session is drawn from its own cache (`draw.rs`): what the
                // shell hands it draws it again only when it changes.
                if ws.welcome.set_setup(setup) {
                    cx.notify();
                }
                ws.set_sidebar_width(width, cx);
                if refocus {
                    ws.composer_takes_keyboard(window, cx);
                }
            });
        }
        self.sync_row_focus(window, cx);
        // Nothing has the keyboard (the last workspace closed with it): a key,
        // or a button that asks for what a key does, would be heard by the
        // window's root alone, never by the shell under it.
        if window.focused(cx).is_none() || (stranded && self.sessions.front().is_none()) {
            window.focus(self.keyboard.keys(), cx);
        }
        width
    }

    // -- what is kept between launches ------------------------------------

    /// Log a press or a release that lands on the window's top rows, with what
    /// decides whether it is heard: a drag the window holds, the keyboard as
    /// the last input (no hover then), a top row's press still held, and
    /// whether the sidebar is hidden.
    fn log_top_row(
        &self,
        what: &'static str,
        button: MouseButton,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        window: &Window,
        cx: &App,
    ) {
        if at.y >= TITLE_BAR_HEIGHT {
            return;
        }
        tracing::debug!(
            target: POINTER_LOG,
            ?button,
            ?at,
            dragging = cx.has_active_drag(),
            keyboard_last = window.last_input_was_keyboard(),
            top_pressed = self.top.pressed(),
            sidebar_hidden = self.dock.is_hidden(),
            "{what} on a top row"
        );
    }
}

/// The user's own config, whose projects name the workspaces: none in a
/// window of scripted sessions, whose workspaces are named by their folders.
fn global_of(env: Option<&Env>) -> agent::Config {
    env.map_or_else(agent::Config::default, |env| env.saver.global())
}

#[cfg(test)]
mod tests;
