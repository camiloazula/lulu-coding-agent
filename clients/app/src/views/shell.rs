//! The window over several sessions (`app.md` §13): the sidebar, the session
//! in front, the notifications of the others, and what is kept between
//! launches.
//!
//! Each open session is a [`Workspace`] of its own with an agent of its own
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
mod git;
mod pinning;
mod project;
mod recent;
mod row_menu;
mod rows;
mod search;
mod selecting;
mod sheet;
mod trees;
mod welcome;

pub use announce::Announcements;
pub use arranging::Dock;
pub use closing::PendingClose;
pub use git::GitReads;
pub use project::ProjectDialogs;
pub use recent::FrontHistory;
pub use row_menu::RowMenus;
pub(super) use rows::{
    archived_key, group_key, layer as menu_layer, mirror_key, Mirror, Renaming, BACK, NEW_BUTTON,
    PINNED_HEADER, STRIP_PROJECT, STRIP_TITLE, VIEW_MENU,
};
pub(super) use search::Hit;
pub use selecting::Selection;
pub(super) use sheet::{
    help_up, in_main_window, open_help, open_settings, search_field, settings_up, Close,
    SECTIONS_WIDTH,
};

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::SessionMemory;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::TITLE_BAR_HEIGHT;
use gpui_kit::{
    div, App, AppContext as _, Bounds, ClickEvent, Context, Div, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render, Stateful, StyleRefinement,
    Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window, WindowControlArea,
};

use self::search::Search;
use self::selecting::Pickable;
use self::trees::Place;
use super::{settings, sidebar, strip, toast, Link, Tab, Workspace};
use crate::bridge::Bridge;
use crate::clock::Clock;
use crate::directory::{self, Group, GroupBy, Open, State};
use crate::fleet::{Fleet, Started};
use crate::history::Way;
use crate::keymap::{self, Act, Do};
use crate::notify::{self, Action, Poster};
use crate::platform::Platform;
use crate::project_dialog::Draft;
use crate::sessions::{self, SessionRow, Tree};
use crate::settings::Saver;
use crate::starters;
use crate::theme::{self, tokens, Type as _};
use crate::window_state::WindowState;

/// The target of what the window's top rows log of the pointer: each press
/// and release there, each window move, each toggle heard. Off unless the
/// logger's `level` asks for it: `info,lulu_app::pointer=debug` writes it to
/// `~/.lulu/logs`.
pub(crate) const POINTER_LOG: &str = "lulu_app::pointer";

/// How often the sidebar reads each workspace's branch again.
const BRANCH_EVERY: Duration = Duration::from_secs(5);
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

/// What of a session the shell watches, to see it change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Glance {
    state: State,
    id: Option<String>,
    title: String,
    question: Option<u64>,
    /// The pane's width, to the pixel: the window keeps it.
    pane: i32,
    /// Whether the pane is open and on which tab: kept too.
    pane_open: bool,
    pane_tab: Tab,
    /// The view its centre column shows: the strip's switch says it.
    view: super::View,
    /// How many times it was saved.
    saves: u32,
}

/// A session open in the window.
struct Slot {
    /// Stays with the session as the others come and go; notifications name
    /// it.
    key: u64,
    ws: Entity<Workspace>,
    /// The workspace group it is listed under, by its place in the list
    /// (groups are only ever added).
    group: usize,
    /// The worktree its agent works in, when it works in one of its
    /// workspace's (`agent::worktree`), with the branch last read from it.
    tree: Option<Tree>,
    last: Glance,
    /// Where the light stands on this session's title in the sidebar while its
    /// turn runs: the head of the glint (`glint::head`), none at rest and when
    /// no turn runs. The sidebar is drawn when it changes and for nothing else
    /// of the session's ticks (see `glow_of`).
    glow: Option<usize>,
    /// When it was opened: how new a session not saved yet is.
    opened: chrono::DateTime<chrono::Utc>,
    _watch: Subscription,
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

/// How a session is opened: by id, and perhaps at a turn that holds `find`.
#[derive(Debug, Clone)]
struct Resume {
    id: String,
    find: Option<String>,
}

/// An agent that is being started: the session it is for, so that asking again
/// before it is there starts nothing (two agents on one id would save under it
/// both, and the store keeps the last save).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Starting {
    /// A saved session, by id.
    Saved(String),
    /// A new session in the workspace of this folder (resolved), as it was
    /// after this many closes of it: a workspace's place in the list moves
    /// (it is dragged, others are closed), its folder does not, and a close
    /// ends the start that was on its way.
    New(PathBuf, u64),
    /// A new session in a worktree made for it, in the workspace of this
    /// folder (resolved), counted as [`Self::New`] is.
    NewTree(PathBuf, u64),
}

/// The window's root view.
pub struct Shell {
    env: Option<Env>,
    groups: Vec<Group>,
    open: Vec<Slot>,
    front: usize,
    next_key: u64,
    /// What was announced of the sessions not in front (see [`announce`]).
    notices: Announcements,
    /// Agents on their way (see [`Starting`]).
    starting: HashSet<Starting>,
    /// What a session on its way takes from the empty session it replaces
    /// (see [`welcome`]).
    carries: HashMap<Starting, welcome::Carry>,
    /// How many times each workspace (by its folder, resolved) was closed.
    closed: HashMap<PathBuf, u64>,
    /// Which list the column shows (see [`directory::View`]).
    view: directory::View,
    /// How the column groups the sessions, kept between launches: what the
    /// column goes back to from the Archived view.
    group_by: GroupBy,
    /// The By time view's day groups whose fold is open. Not kept.
    unfolded_days: HashSet<sessions::Age>,
    /// The Pinned section is collapsed to its heading. Kept between launches.
    pinned_collapsed: bool,
    /// The sessions that were in front, by the keys of their slots (see
    /// [`recent`]).
    history: FrontHistory,
    /// Sessions on their way between the lists (being archived or restored):
    /// a list read meanwhile leaves them out, so a row does not come back for
    /// the moment between the read and the change.
    moving: HashSet<String>,
    /// Which reads of the lists are current (see [`directory::Fence`]).
    fence: directory::Fence,
    /// Worktrees (workspace, name) whose sessions closed with nothing saved,
    /// until their agents are stopped and `trees::abandon_all` settles them.
    abandoning: Vec<(PathBuf, String)>,
    /// A close that waits for your word (see [`closing`]).
    closing: PendingClose,
    /// The Create project or Edit project dialog (see [`project`]).
    projects: ProjectDialogs,
    /// Where each folder the sidebar lists stands with git (see [`git`]).
    git: GitReads,
    kept: WindowState,
    /// The pane as the last launch left it, for the first session adopted.
    pane_to_restore: Option<(bool, Tab)>,
    size: Option<(f32, f32)>,
    /// Where the sidebar is and how wide (see [`arranging`]).
    dock: Dock,
    /// The menu of a row, while it is open (see [`row_menu`]).
    menus: RowMenus,
    /// The title being edited in its row.
    renaming: Option<Renaming>,
    /// What a row's keys act on: a handle for each row, by its session's id
    /// (`open-n` for an open session that is not saved).
    row_focus: HashMap<String, rows::RowFocus>,
    /// The row that takes the keyboard at the next frame.
    focus_row: Option<String>,
    /// The sessions selected in the sidebar (see [`selecting`]).
    selection: Selection,
    /// Settings or Help over the window, while one is up (see [`sheet`]).
    sheet: Option<sheet::Sheet>,
    /// A top row (the strip, or the sidebar's) is pressed: a move with the
    /// button held now drags the window.
    top_pressed: bool,
    /// How many double clicks on the strip asked the window to zoom.
    zoomed: u32,
    /// How many window moves a top row started.
    moved: u32,
    /// The rows drawn, in order, by their keys: what `↑` and `↓` move along.
    row_order: Vec<String>,
    /// Where each row was last laid out, by the row's key: the menu hangs from
    /// its `…` button, which is at the row's right. Written while the sidebar
    /// is drawn.
    row_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The row the pointer is on (its key, as [`rows::row_key`] says): its meta
    /// gives way to its actions.
    hovered_row: Option<String>,
    /// The sidebar's search (see [`search`]).
    search: Search,
    clock: Clock,
    /// The front session's composer takes the keyboard at the next frame.
    refocus: bool,
    /// The keyboard when nothing in the window has it, as when every
    /// workspace is closed: the window's keys still reach the shell.
    keys: FocusHandle,
    keeping: Option<Task<()>>,
    /// The running line over the centre column (`app.md` §7): a view of its
    /// own, following the session in front, mounted cached over the strip.
    line: Entity<super::run_line::RunLine>,
    /// The critter on the running line (`app.md` §5): a view of its own,
    /// following the session in front, mounted cached over it, so that its
    /// frames draw it and the shell, never the session.
    mark: Entity<super::live_mark::LiveMark>,
    /// The neurons under an empty session in front (`app.md` §9.16): a view
    /// of its own, following the session in front, mounted cached under it.
    neurons: Entity<super::neurons::Neurons>,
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
        let mut subscriptions = vec![
            cx.subscribe_in(&input, window, Self::on_search_input),
            cx.observe_window_activation(window, |shell, window, cx| {
                shell.activation(window.is_window_active(), cx);
            }),
            cx.observe_window_bounds(window, |shell, window, cx| {
                let size = window.bounds().size;
                shell.size = Some((size.width.as_f32(), size.height.as_f32()));
                shell.keep_soon(cx);
            }),
            // What this launch posted does not outlive it.
            cx.on_app_quit(|shell, cx| {
                shell.notices.dismiss_all(cx);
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
        let global = global_of(env.as_ref());
        let groups = kept
            .workspaces
            .iter()
            .filter(|path| path.is_dir())
            .cloned()
            .map(|path| {
                let mut group = Group::new(path, &global);
                // As `workspaces` is kept, so is which of them were collapsed.
                group.collapsed = kept.collapsed.contains(&group.path);
                group
            })
            .collect();
        let mut this = Self {
            dock: Dock::from_kept(&kept),
            sheet: None,
            menus: RowMenus::default(),
            renaming: None,
            row_focus: HashMap::new(),
            focus_row: None,
            selection: Selection::default(),
            top_pressed: false,
            zoomed: 0,
            moved: 0,
            row_order: Vec::new(),
            row_bounds: Rc::default(),
            hovered_row: None,
            size: kept.size,
            env,
            groups,
            open: Vec::new(),
            front: 0,
            next_key: 1,
            notices: Announcements::new(window.is_window_active()),
            starting: HashSet::new(),
            carries: HashMap::new(),
            closed: HashMap::new(),
            view: directory::View::of(kept.group_by),
            group_by: kept.group_by,
            unfolded_days: HashSet::new(),
            pinned_collapsed: kept.pinned_collapsed,
            history: FrontHistory::default(),
            moving: HashSet::new(),
            fence: directory::Fence::default(),
            git: GitReads::new(),
            abandoning: Vec::new(),
            closing: PendingClose::default(),
            projects: ProjectDialogs::default(),
            pane_to_restore: Some((kept.pane_open, kept.pane_tab)),
            kept,
            search: Search::new(input),
            clock: Clock::default(),
            refocus: false,
            keys: cx.focus_handle(),
            keeping: None,
            line: cx.new(|_| super::run_line::RunLine::new()),
            mark: cx.new(|_| super::live_mark::LiveMark::new()),
            neurons: cx.new(super::neurons::Neurons::new),
            renders: 0,
            _subscriptions: subscriptions,
        };
        this.watch_branches(cx);
        GitReads::watch(this.env.as_ref(), cx);
        this.watch_reloads(cx);
        this
    }

    /// A window over one scripted session, listed under its folder with the
    /// saved sessions it was given ([`Workspace::set_sessions`]).
    pub fn scripted(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(None, WindowState::default(), window, cx);
        let (path, rows) = workspace.read_with(cx, |ws, _| {
            (ws.folder().to_path_buf(), ws.scripted_rows().to_vec())
        });
        this.group_at(&path).saved = rows;
        this.adopt(workspace, path, window, cx);
        this
    }

    /// A window over one scripted session, as an entity: what a test opens.
    pub fn over(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self::scripted(workspace, window, cx))
    }

    /// List `path` as a workspace with these saved sessions and this branch;
    /// for a scripted window, whose sidebar is not read from the memory
    /// capability.
    pub fn set_saved(&mut self, path: &Path, rows: Vec<SessionRow>, branch: Option<String>) {
        let group = self.group_at(path);
        group.saved = rows;
        group.branch = branch;
    }

    /// List `path`'s archived sessions; for a scripted window, as
    /// [`Self::set_saved`].
    pub fn set_archived(&mut self, path: &Path, rows: Vec<SessionRow>) {
        self.group_at(path).archived = rows;
    }

    /// Hold the clocks still, so a render reads the same on every run.
    pub fn hold_clock_still(&mut self) {
        self.clock = Clock::Still;
    }

    /// Show notifications through `poster` instead of the system (a test's).
    pub fn set_poster(&mut self, poster: Box<dyn Poster>) {
        self.notices.set_poster(poster);
    }

    /// Say the window is, or is not, in front; for a scripted window (a
    /// headless one reports what it likes).
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.activation(active, cx);
    }

    // -- what is open ---------------------------------------------------

    /// The session in front.
    #[must_use]
    pub fn front(&self) -> Option<&Entity<Workspace>> {
        self.open.get(self.front).map(|slot| &slot.ws)
    }

    /// How many sessions are open.
    #[must_use]
    pub fn open_count(&self) -> usize {
        self.open.len()
    }

    /// The open session at `at`, in the order they were opened.
    #[must_use]
    pub fn session(&self, at: usize) -> Option<&Entity<Workspace>> {
        self.open.get(at).map(|slot| &slot.ws)
    }

    /// Which open session is in front.
    #[must_use]
    pub fn front_index(&self) -> usize {
        self.front
    }

    /// The pane of the session in front opens on its Changes tab.
    pub(super) fn open_front_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(front) = self.front().cloned() {
            front.update(cx, |ws, cx| ws.open_changes(window, cx));
        }
    }

    /// The workspace the session in front is listed under.
    #[must_use]
    pub fn front_group(&self) -> Option<&Group> {
        self.open
            .get(self.front)
            .and_then(|slot| self.groups.get(slot.group))
    }

    /// The workspaces in the sidebar.
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// What was announced of the sessions not in front.
    #[must_use]
    pub fn notices(&self) -> &Announcements {
        &self.notices
    }

    /// The close that waits for your word, if one does.
    #[must_use]
    pub fn closing(&self) -> &PendingClose {
        &self.closing
    }

    /// The project dialog, while it is up.
    #[must_use]
    pub fn projects(&self) -> &ProjectDialogs {
        &self.projects
    }

    /// The menu of a row, while it is open.
    #[must_use]
    pub fn menus(&self) -> &RowMenus {
        &self.menus
    }

    /// A top row is pressed (`true`) or let go: while it is, a move with the
    /// button held drags the window.
    fn press_top_row(&mut self, pressed: bool) {
        self.top_pressed = pressed;
    }

    /// The pointer moves over a top row. A press on it still held moves the
    /// window. A press whose release was never heard there is dropped: a move
    /// with no button down never starts a window move, which on macOS holds
    /// the pointer's events (no hover, no click) until the next release.
    fn drag_top_row(&mut self, event: &MouseMoveEvent, window: &mut Window) {
        if !std::mem::take(&mut self.top_pressed) {
            return;
        }
        if event.pressed_button == Some(MouseButton::Left) {
            tracing::debug!(
                target: POINTER_LOG,
                at = ?event.position,
                "a top row moves the window"
            );
            self.moved += 1;
            window.start_window_move();
        } else {
            tracing::debug!(
                target: POINTER_LOG,
                at = ?event.position,
                "a top row's press was let go elsewhere: no window move"
            );
        }
    }

    /// Log a press or a release that lands on the window's top rows, with what
    /// decides whether it is heard: a drag the window holds, the keyboard as
    /// the last input (no hover then), a top row's press still held.
    fn log_top_row(
        &self,
        what: &'static str,
        button: MouseButton,
        at: gpui_kit::Point<Pixels>,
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
            top_pressed = self.top_pressed,
            sidebar_hidden = self.dock.is_hidden(),
            "{what} on a top row"
        );
    }

    /// A top row is pressed and not yet let go.
    #[must_use]
    pub const fn top_row_pressed(&self) -> bool {
        self.top_pressed
    }

    /// The window's top rows, the strip and the sidebar's: a press there that
    /// moves moves the window, a double click zooms it. A press is the row's
    /// alone (what holds the row hears none, so `TitleBar`'s own move never
    /// starts), and a release anywhere ends it.
    pub(super) fn moves_window(row: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        row.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _: &MouseDownEvent, _, cx| {
                    shell.press_top_row(true);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|shell, _, _, _| shell.press_top_row(false)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|shell, _, _, _| shell.press_top_row(false)),
            )
            .on_mouse_down_out(cx.listener(|shell, _, _, _| shell.press_top_row(false)))
            .on_mouse_move(cx.listener(|shell, event: &MouseMoveEvent, window, _| {
                shell.drag_top_row(event, window);
            }))
            .on_double_click(cx.listener(|shell, _: &ClickEvent, window, _| shell.zoom(window)))
    }

    /// A double click on the strip: the window zooms (or minimizes, as the
    /// system's setting for the title bar says).
    pub(super) fn zoom(&mut self, window: &mut Window) {
        self.zoomed += 1;
        if Platform::current().follows_titlebar_setting() {
            window.titlebar_double_click();
        } else {
            window.zoom_window();
        }
    }

    /// How many double clicks on the strip asked the window to zoom.
    #[must_use]
    pub fn zoom_requests(&self) -> u32 {
        self.zoomed
    }

    /// How many window moves a top row started.
    #[must_use]
    pub const fn move_requests(&self) -> u32 {
        self.moved
    }

    /// Which list the column shows.
    #[must_use]
    pub fn view(&self) -> directory::View {
        self.view
    }

    // -- the sidebar's place ---------------------------------------------

    /// Where the sidebar is and how wide.
    #[must_use]
    pub fn dock(&self) -> &Dock {
        &self.dock
    }

    /// Close the floating sidebar, if it is open.
    pub(in crate::views) fn close_float(&mut self, cx: &mut Context<Self>) {
        if self.dock.close_float() {
            cx.notify();
        }
    }

    /// The sidebar's edge was pressed: a move now sets its width.
    pub(in crate::views) fn hold_sidebar_edge(&mut self) {
        self.dock.hold_edge();
    }

    /// Set the sidebar's width ([`Dock::drag_to`]), kept a moment later.
    fn set_sidebar_drag_width(&mut self, width: f32, room: f32, cx: &mut Context<Self>) {
        if self.dock.drag_to(width, room) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The most the sidebar may be in this window ([`Dock::room`]), beside
    /// the pane of the session in front.
    fn sidebar_room(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        let pane = self
            .front()
            .map(|ws| ws.read(cx))
            .filter(|ws| ws.pane_beside())
            .map_or(0., |ws| ws.pane_shown_width(viewport));
        Dock::room(viewport, pane)
    }

    /// The edge was double clicked: the sidebar goes back to its own width,
    /// or as near it as the room allows.
    pub(in crate::views) fn reset_sidebar_width(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let room = self.sidebar_room(window, cx);
        if self.dock.reset_width(room) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The pointer moved while the sidebar's edge is held
    /// ([`Dock::drag_edge`]): the sidebar is as wide as the pointer is from
    /// the window's left edge, leaving the transcript its room beside the
    /// pane.
    fn drag_sidebar_edge(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dock.drag_edge(event) {
            return;
        }
        let room = self.sidebar_room(window, cx);
        self.set_sidebar_drag_width(event.position.x.as_f32(), room, cx);
    }

    /// The pointer was let go: the sidebar's edge is dropped.
    fn drop_sidebar_edge(&mut self, cx: &mut Context<Self>) {
        if self.dock.drop_edge() {
            cx.notify();
        }
    }

    /// Put the workspace at `from` where the one at `to` is, the ones
    /// between moving over by one. The open sessions' places follow it; an
    /// agent on its way is named by its folder, not its place.
    pub fn move_workspace(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let count = self.groups.len();
        if from == to || from >= count || to >= count {
            return;
        }
        let place = |at: usize| match at {
            at if at == from => to,
            at if from < to && (from + 1..=to).contains(&at) => at - 1,
            at if to < from && (to..from).contains(&at) => at + 1,
            at => at,
        };
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        for slot in &mut self.open {
            slot.group = place(slot.group);
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// The keyboard is on something the sidebar draws: a row, its search, or
    /// a row's title being edited.
    fn keyboard_in_sidebar(&self, window: &Window, cx: &App) -> bool {
        let field = |input: &Entity<InputState>| {
            gpui_kit::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
        };
        self.row_focus
            .values()
            .any(|row| row.handle.is_focused(window))
            || field(self.search.input())
            || self
                .renaming
                .as_ref()
                .is_some_and(|renaming| !renaming.in_strip() && field(&renaming.input))
    }

    /// The state of every open session, for the badge and the sidebar.
    fn opens(&self, cx: &App) -> Vec<Open> {
        self.open
            .iter()
            .enumerate()
            .map(|(slot, open)| {
                let ws = open.ws.read(cx);
                Open {
                    slot,
                    id: ws.current.clone(),
                    title: self.title_of_slot(slot, cx),
                    state: ws.state(),
                    // A session not saved yet is as new as it was opened;
                    // one opened from the list keeps its place until its
                    // agent does something.
                    active: ws
                        .active_at()
                        .or_else(|| ws.current.is_none().then_some(open.opened)),
                    tree: open.tree.clone(),
                }
            })
            .collect()
    }

    /// What the open session `at` is called: the name its saved session was
    /// given, else its first message.
    pub(super) fn title_of_slot(&self, at: usize, cx: &App) -> String {
        let Some(slot) = self.open.get(at) else {
            return String::new();
        };
        let ws = slot.ws.read(cx);
        ws.current
            .as_deref()
            .and_then(|id| self.title_of_saved(id))
            .unwrap_or_else(|| ws.title())
    }

    /// The open sessions in the workspace at `at`.
    fn opens_in(&self, opens: &[Open], at: usize) -> Vec<Open> {
        opens
            .iter()
            .filter(|open| {
                self.open
                    .get(open.slot)
                    .is_some_and(|slot| slot.group == at)
            })
            .cloned()
            .collect()
    }

    /// Every workspace's sessions in one list each, newest activity first
    /// (`app.md` §7): open or saved, nothing sorted by whether an agent is
    /// loaded.
    pub(super) fn all_entries(&self, cx: &App) -> Vec<(usize, Vec<directory::Entry>)> {
        let opens = self.opens(cx);
        self.groups
            .iter()
            .enumerate()
            .map(|(at, group)| {
                let here = self.opens_in(&opens, at);
                (
                    at,
                    directory::entries(
                        &group.path,
                        self.git.states(),
                        &group.saved,
                        &here,
                        Some(self.front),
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
        let days = if self.time_shown() {
            directory::by_time(
                all.iter()
                    .map(|(at, entries)| (*at, names[*at], entries.as_slice())),
                &self.unfolded_days,
                self.clock.now_utc(),
                self.clock.zone(),
            )
        } else {
            Vec::new()
        };
        let groups = all
            .into_iter()
            .map(|(at, entries)| (at, directory::listing(entries, self.groups[at].show_all)))
            .collect();
        Sidebar {
            needs,
            pinned,
            groups,
            days,
        }
    }

    /// The Archived view: the open workspaces' archived sessions by time.
    pub(super) fn archived_view(&self) -> Vec<(sessions::Age, Vec<directory::ArchivedRow>)> {
        let names: Vec<&str> = self
            .groups
            .iter()
            .map(|group| group.name.as_str())
            .collect();
        directory::archived(
            self.groups
                .iter()
                .enumerate()
                .map(|(at, group)| (at, names[at], group.archived.as_slice())),
        )
    }

    // -- the selection ---------------------------------------------------

    /// The sessions selected in the sidebar.
    #[must_use]
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The rows a selection may be made over, in the order they are drawn
    /// (`drawn_rows`, or the Archived view's rows): each row by its key, with
    /// the id of its session when it is saved. Needs you's mirror of a session
    /// and its row in the workspace are two entries with one id. Nothing in
    /// the search's results.
    fn selectable(&self, cx: &App) -> Vec<Pickable> {
        if !self.search.query().trim().is_empty() {
            return Vec::new();
        }
        if self.archived_shown() {
            return self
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
        if self.selection.is_empty() {
            return;
        }
        let drawn = self.selectable(cx);
        self.selection.prune(drawn);
    }

    /// Clear the selection and the row it grows from; whether there was a
    /// selection to clear.
    pub(in crate::views) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.selection.clear();
        if had {
            cx.notify();
        }
        had
    }

    /// A plain click on the row `key` ([`Selection::click`]).
    pub(in crate::views) fn click_row(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.selection.click(key) {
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
        if self.selection.toggle(key, id, &order) {
            cx.notify();
        }
    }

    /// `⇧`-click on the row `key` ([`Selection::select_to`]).
    pub(in crate::views) fn select_to(&mut self, key: &str, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        if self.selection.select_to(key, &order) {
            cx.notify();
        }
    }

    /// `⌘A` on a row: every row drawn.
    pub(in crate::views) fn select_all(&mut self, cx: &mut Context<Self>) {
        let order = self.selectable(cx);
        self.selection.select_all(&order);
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
        let target = self.selection.extend(at, by, &order);
        if let Some(handle) = target.and_then(|to| self.row_handle(&order[to].key)) {
            window.focus(handle, cx);
        }
        cx.notify();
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
    pub(super) fn rows(&self, cx: &App) -> Vec<directory::Entry> {
        self.drawn_rows(&self.sidebar(cx))
            .into_iter()
            .filter(|row| row.mirror.is_none())
            .map(|row| row.entry)
            .collect()
    }

    /// `▸ N more` or `▾ Show fewer`: the workspace at `at` lists every session,
    /// or the newest few. Not kept between launches.
    pub fn toggle_fold(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get_mut(at) else {
            return;
        };
        group.show_all = !group.show_all;
        cx.notify();
    }

    /// The workspace at `at` collapses to its header (its rows and its fold
    /// row are not drawn), or opens again. Kept between launches.
    pub fn toggle_collapse(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get_mut(at) else {
            return;
        };
        group.collapsed = !group.collapsed;
        self.keep_soon(cx);
        cx.notify();
    }

    /// Collapse the workspace at `at` to its header, or open it again, as the
    /// keyboard's `←` and `→` on its header do; nothing when it is so already.
    pub fn set_collapsed(&mut self, at: usize, collapsed: bool, cx: &mut Context<Self>) {
        if self
            .groups
            .get(at)
            .is_some_and(|group| group.collapsed != collapsed)
        {
            self.toggle_collapse(at, cx);
        }
    }

    /// The Pinned section collapses to its heading, or opens again. Kept
    /// between launches.
    pub fn toggle_pinned_collapse(&mut self, cx: &mut Context<Self>) {
        self.pinned_collapsed = !self.pinned_collapsed;
        self.keep_soon(cx);
        cx.notify();
    }

    /// Collapse the Pinned section, or open it, as `←` and `→` on its heading
    /// do; nothing when it is so already.
    pub fn set_pinned_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.pinned_collapsed != collapsed {
            self.toggle_pinned_collapse(cx);
        }
    }

    /// Whether the Pinned section is collapsed to its heading.
    #[must_use]
    pub const fn pinned_collapsed(&self) -> bool {
        self.pinned_collapsed
    }

    /// `▸ N more` or `▾ Show fewer` on a day group of the By time view. Not
    /// kept between launches.
    pub fn toggle_day(&mut self, age: sessions::Age, cx: &mut Context<Self>) {
        if !self.unfolded_days.remove(&age) {
            self.unfolded_days.insert(age);
        }
        cx.notify();
    }

    fn slot_of_key(&self, key: u64) -> Option<usize> {
        self.open.iter().position(|slot| slot.key == key)
    }

    fn slot_of_id(&self, id: &str, cx: &App) -> Option<usize> {
        self.open
            .iter()
            .position(|slot| slot.ws.read(cx).current.as_deref() == Some(id))
    }

    /// The place of the group for `path`, added if it is new. It resolves the
    /// path, once: this is for a folder just chosen or met, never for drawing.
    fn group_index(&mut self, path: &Path) -> usize {
        directory::position(&self.groups, path).unwrap_or_else(|| {
            let global = global_of(self.env.as_ref());
            self.groups.push(Group::new(path.to_path_buf(), &global));
            self.groups.len() - 1
        })
    }

    fn group_at(&mut self, path: &Path) -> &mut Group {
        let at = self.group_index(path);
        &mut self.groups[at]
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn glance(ws: &Workspace) -> Glance {
        Glance {
            state: ws.state(),
            id: ws.current.clone(),
            title: ws.title(),
            question: ws.conversation.question.as_ref().map(|q| q.approval_id),
            pane: ws.pane_width().round() as i32,
            pane_open: ws.pane_open(),
            pane_tab: ws.pane_tab(),
            view: ws.view(),
            saves: ws.saves,
        }
    }

    // -- opening sessions -----------------------------------------------

    /// Take `ws` as an open session, listed under `path`, and bring it to the
    /// front.
    pub fn adopt(
        &mut self,
        ws: Entity<Workspace>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let group = self.group_index(&path);
        let key = self.next_key;
        self.next_key += 1;
        let weak = cx.weak_entity();
        let pane = self.kept.pane_width;
        // The first session of a launch gets the pane as it was left; those
        // that come later start with it closed.
        let restore = self.pane_to_restore.take();
        // ...and a workspace collapsed at the last quit stays so, even when
        // the session this launch opens in front is in it, as does Pinned.
        let launch_collapse = restore
            .is_some()
            .then(|| (self.groups[group].collapsed, self.pinned_collapsed));
        ws.update(cx, |ws, cx| {
            ws.shell = Some(weak);
            if let Some(width) = pane {
                ws.set_pane_width(width, cx);
            }
            if let Some((open, tab)) = restore {
                ws.restore_pane(open, tab, cx);
            }
        });
        let last = Self::glance(ws.read(cx));
        // A session whose folder is a worktree under its workspace's.
        let tree = Some(ws.read(cx).folder())
            .filter(|folder| agent::worktree::belongs_to(folder, &path))
            .and_then(Tree::of);
        let watch = cx.observe(&ws, move |shell, _, cx| shell.changed(key, cx));
        self.open.push(Slot {
            key,
            ws,
            group,
            tree,
            last,
            glow: None,
            opened: self.clock.stamp(),
            _watch: watch,
        });
        let at = self.open.len() - 1;
        self.switch_to(at, window, cx);
        if let Some((collapsed, pinned)) = launch_collapse {
            self.groups[group].collapsed = collapsed;
            self.pinned_collapsed = pinned;
        }
        self.refresh_groups(cx);
        self.refresh_git(cx);
        self.keep_soon(cx);
        at
    }

    /// Take the session the app starts with: adopted, and given its starters.
    pub fn adopt_first(
        &mut self,
        ws: Entity<Workspace>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.adopt(ws.clone(), path.clone(), window, cx);
        self.gather_starters(&ws, path, cx);
    }

    /// Bring the open session `at` to the front.
    pub fn switch_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at >= self.open.len() {
            return;
        }
        // A session chosen closes the floating sidebar it was chosen from.
        self.dock.close_float();
        self.front = at;
        if !self.history.is_cycling() {
            self.history.touch(self.open[at].key);
        }
        // The session in front always has its row in sight: a fold that hides
        // it opens (until it is folded again; it is not kept), and so does the
        // collapse of its workspace, a session not saved yet included, or of
        // Pinned for a pinned one, whose row is there.
        let id = self.open[at].ws.read(cx).current.clone();
        if let Some(id) = &id {
            self.unfold_for(id, cx);
        }
        let pinned = id.is_some_and(|id| self.is_pinned(&id));
        if !self.time_shown() && !pinned {
            self.reveal_group(self.open[at].group);
        }
        self.keep_soon(cx);
        self.refocus = true;
        self.sync_looking(cx);
        // What was saved while this session was behind: its tray follows.
        if let Some(env) = &self.env {
            let config = env.saver.config_in(&self.groups[self.open[at].group].key);
            self.open[at].ws.update(cx, |ws, cx| {
                ws.facts.set_config(config);
                cx.notify();
            });
        }
        let key = self.open[at].key;
        self.withdraw(key, cx);
        // The session just left may be waiting on you, and no one is looking.
        self.announce_waiting(cx);
        if let Some(link) = self.open[at].ws.read(cx).link().cloned() {
            let weak = self.open[at].ws.downgrade();
            settings::register(&link, weak, cx);
        }
        let _ = window;
        cx.notify();
    }

    /// Everything about the session `key` that was announced is taken back:
    /// the person is looking at it.
    fn withdraw(&mut self, key: u64, cx: &mut Context<Self>) {
        if self.notices.withdraw(key, cx) {
            cx.notify();
        }
    }

    fn sync_looking(&mut self, cx: &mut Context<Self>) {
        for (at, slot) in self.open.iter().enumerate() {
            let looking = at == self.front && self.notices.is_active();
            slot.ws.update(cx, |ws, cx| ws.set_looking(looking, cx));
        }
        // The running line follows the session in front.
        let front = self.front().cloned();
        self.line
            .update(cx, |line, cx| line.follow(front.clone(), cx));
        self.mark
            .update(cx, |mark, cx| mark.follow(front.clone(), cx));
        self.neurons
            .update(cx, |neurons, cx| neurons.follow(front, cx));
    }

    /// The running line over the centre column.
    #[must_use]
    pub fn run_line(&self) -> &Entity<super::run_line::RunLine> {
        &self.line
    }

    /// The critter on the running line.
    #[must_use]
    pub fn live_mark(&self) -> &Entity<super::live_mark::LiveMark> {
        &self.mark
    }

    /// The neurons under an empty session.
    #[must_use]
    pub fn neurons(&self) -> &Entity<super::neurons::Neurons> {
        &self.neurons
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
        // The workspace's, never a worktree's: a session in a worktree is
        // listed under its workspace and the next one starts there.
        self.front_group()
            .or_else(|| self.groups.first())
            .map(|group| group.path.clone())
    }

    /// The branch the strip shows (`app.md` §5): the front session's own, a
    /// worktree's, else its workspace's (the one the sidebar's header shows).
    #[must_use]
    pub fn front_branch(&self) -> Option<String> {
        let slot = self.open.get(self.front)?;
        match &slot.tree {
            Some(tree) => tree.branch.clone(),
            None => self.groups.get(slot.group)?.branch.clone(),
        }
    }

    /// A session in the folder `path`, new: the one already there if it is
    /// empty (outside a worktree, with nothing written in its composer), else
    /// a fresh agent.
    pub fn new_session(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_session(path, None, window, cx);
    }

    /// Open the session `id`: in front if it is open, else on an agent
    /// started in its folder, with its turns put back. `find` brings the
    /// turn that holds it into view.
    pub fn open_session(
        &mut self,
        id: &str,
        find: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_float(cx);
        if let Some(at) = self.slot_of_id(id, cx) {
            self.switch_to(at, window, cx);
            if let Some(find) = find {
                self.reveal(at, &find, cx);
            }
            return;
        }
        let Some(env) = self.env.clone() else {
            return;
        };
        let id = id.to_string();
        // On its way already (a double click, a second press of the same
        // key): it comes to the front when it is there.
        if self.starting.contains(&Starting::Saved(id.clone())) {
            return;
        }
        // The folder it was saved in: a listed session says so (a session in a
        // worktree is listed under its workspace and starts in the worktree);
        // one found by search may be in a workspace not listed yet.
        let known = self.groups.iter().find_map(|group| {
            group
                .saved
                .iter()
                .chain(&group.archived)
                .find(|row| row.id == id)
                .map(|row| {
                    (
                        group.path.clone(),
                        row.tree
                            .as_ref()
                            .map_or(Place::Folder, |tree| Place::Tree(tree.folder.clone())),
                    )
                })
        });
        if let Some((path, place)) = known {
            let marker = Starting::Saved(id.clone());
            self.start(path, marker, Some(Resume { id, find }), place, window, cx);
            return;
        }
        self.starting.insert(Starting::Saved(id.clone()));
        let memory = Arc::clone(&env.memory);
        let wanted = id.clone();
        let meta = env
            .bridge
            .run(async move { memory.session_meta(&wanted).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(meta)) = meta.await else {
                let _ = this.update(cx, |shell, _| {
                    shell.starting.remove(&Starting::Saved(id));
                });
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                let cwd = PathBuf::from(&meta.cwd);
                // A session saved in a worktree belongs to the workspace that
                // made it and runs in the worktree.
                let (path, place) = match agent::worktree::of_cwd(&cwd) {
                    Some((workspace, _)) => (workspace, Place::Tree(cwd)),
                    None => (cwd, Place::Folder),
                };
                let marker = Starting::Saved(id.clone());
                // Counted already, above, while the folder was being found.
                shell.starting.remove(&marker);
                shell.start(path, marker, Some(Resume { id, find }), place, window, cx);
            });
        })
        .detach();
    }

    /// Start an agent for a session of the workspace `path`, in the folder
    /// `place` says, and adopt it as a session, resuming one if asked.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn start(
        &mut self,
        path: PathBuf,
        marker: Starting,
        resume: Option<Resume>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            self.say(
                "Sessions start with the app's agents; this window has none.",
                cx,
            );
            return;
        };
        // One agent at a time for each thing asked for.
        if !self.starting.insert(marker.clone()) {
            return;
        }
        let fleet = env.fleet.clone();
        let workspace = path.clone();
        // The workspace may be closed while this agent is on its way: the
        // folder's close count tells (see [`closing`]).
        let key = directory::resolve(&path);
        let closes = self.closes_of(&key);
        let started = env
            .bridge
            .run(async move { trees::launch(fleet, workspace, place).await });
        cx.spawn_in(window, async move |this, cx| {
            let (started, note) = match started.await {
                Ok(Ok(started)) => started,
                Ok(Err(why)) => return start_failed(&this, &marker, why, cx),
                Err(failed) => return start_failed(&this, &marker, failed.to_string(), cx),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.starting.remove(&marker);
                let carry = shell.carries.remove(&marker);
                let front = shell.front_to_keep(carry.as_ref(), cx);
                if shell.closes_of(&key) == closes {
                    if let Some(ws) = shell.adopt_started(started, path, resume, window, cx) {
                        if let Some(note) = note {
                            ws.update(cx, |ws, cx| ws.notice(note, cx));
                        }
                        if let Some(carry) = carry {
                            shell.carry_over(&ws, carry, window, cx);
                        }
                        if let Some(front) = front {
                            shell.keep_front(front, window, cx);
                        }
                    }
                } else {
                    // Its workspace was closed meanwhile: it does not bring
                    // the workspace back.
                    shell.stop_agents(vec![started.op_tx.clone()], Some(key), cx);
                }
            });
        })
        .detach();
    }

    /// Make the session of an agent just started, and give it what it opens
    /// with.
    fn adopt_started(
        &mut self,
        started: Started,
        path: PathBuf,
        resume: Option<Resume>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Workspace>> {
        let env = self.env.clone()?;
        let Started {
            op_tx,
            events,
            workspace,
            folders,
            facts,
            notices,
            ..
        } = started;
        let events = env.bridge.forward(events, |event| event);
        let link = Link {
            bridge: env.bridge.clone(),
            op_tx,
            memory: Arc::clone(&env.memory),
            saver: Arc::clone(&env.saver),
        };
        let clock = self.clock;
        let resuming = resume.as_ref().map(|resume| resume.id.clone());
        let ws = cx.new(|cx| {
            let mut ws = Workspace::new(Some(link), Some(events), facts, workspace, window, cx);
            if clock == Clock::Still {
                ws.hold_clock_still();
            }
            // Its session from the first moment, not once the transcript has
            // been read: asking for the session meanwhile finds this one.
            ws.current = resuming;
            // What the folder's project config may not set, said once, as at
            // the TUI's start.
            ws.notices = notices;
            ws.set_run_folders(folders);
            ws
        });
        self.adopt(ws.clone(), path.clone(), window, cx);
        match resume {
            Some(resume) => self.load(&ws, resume, cx),
            None => self.gather_starters(&ws, path, cx),
        }
        Some(ws)
    }

    /// Put the saved turns of `resume.id` into `ws`, and bring the one with
    /// `resume.find` into view.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn load(&mut self, ws: &Entity<Workspace>, resume: Resume, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let wanted = resume.id.clone();
        // The transcript and what its turns did, read together off the
        // window's thread: a record that does not read is turns shown as
        // saved, never a failed open.
        let loaded = env.bridge.run(async move {
            let messages = memory
                .load_transcript(&wanted)
                .await
                .map_err(|e| e.to_string())?;
            let recorded = agent::turn::trace::Recorded::read(&memory.load_trace(&wanted).await);
            Ok::<_, String>((messages, recorded))
        });
        let ws = ws.downgrade();
        cx.spawn(async move |_, cx| {
            let (messages, recorded) = match loaded.await {
                Ok(Ok(loaded)) => loaded,
                Ok(Err(why)) => return fail_in(&ws, why, cx),
                Err(failed) => return fail_in(&ws, failed.to_string(), cx),
            };
            let turn = resume
                .find
                .as_deref()
                .and_then(|find| turn_holding(&messages, find));
            let _ = ws.update(cx, |ws, cx| {
                ws.resume_saved(resume.id, &messages, &recorded, cx);
                if let Some(turn) = turn {
                    ws.reveal_turn(turn);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Read what the empty session of `ws` offers, off the window's thread:
    /// the workspace's saved sessions are listed there, after they have been
    /// read, so the last one's record is found.
    fn gather_starters(&mut self, ws: &Entity<Workspace>, path: PathBuf, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let gathered = env.bridge.run(starters::gather(path, memory));
        let ws = ws.downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(starters) = gathered.await {
                let _ = ws.update(cx, |ws, cx| ws.set_starters(starters, cx));
            }
        })
        .detach();
    }

    /// Bring turn `find` of the session at `at` into view.
    fn reveal(&mut self, at: usize, find: &str, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let (Some(id), find) = (self.open[at].ws.read(cx).current.clone(), find.to_string()) else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let loaded = env
            .bridge
            .run(async move { memory.load_transcript(&id).await.ok() });
        let ws = self.open[at].ws.downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(Some(messages)) = loaded.await {
                if let Some(turn) = turn_holding(&messages, &find) {
                    let _ = ws.update(cx, |ws, cx| {
                        ws.reveal_turn(turn);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Open another folder as a project (`⌘O`, the sidebar's Open project…):
    /// the project dialog (`project.rs`) in its Open mode, with no folder
    /// chosen and the keyboard on Choose…, so the way to a project of one
    /// main folder and others is in view; the quick path is `⌘O`, `enter`,
    /// a folder picked, `enter`. With the dialog already up, `⌘O` is Choose…:
    /// the platform's chooser for the main folder.
    pub fn choose_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.projects.opening() {
            self.choose_project_folder(project::Pick::Main, window, cx);
        } else {
            self.open_project_dialog(Draft::opening(), window, cx);
        }
    }

    /// Add `path` to the sidebar and put a session in it in front.
    pub fn open_workspace(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.group_index(&path);
        self.refresh_groups(cx);
        let there = self.open.iter().position(|slot| slot.group == group);
        match there {
            Some(at) => self.switch_to(at, window, cx),
            None => self.new_session(path, window, cx),
        }
        self.keep_soon(cx);
    }

    fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(front) = self.front().cloned() {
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
            Act::CloseTop if self.projects.is_up() => self.close_project_dialog(window, cx),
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
                let Some(front) = self.front().cloned() else {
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
                let Some(front) = self.front().cloned() else {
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

    /// The keys of the open sessions, in the window's order.
    fn open_keys(&self) -> Vec<u64> {
        self.open.iter().map(|slot| slot.key).collect()
    }

    /// The places of the open sessions in the order they were last in front.
    #[must_use]
    pub fn recent_slots(&self) -> Vec<usize> {
        self.history
            .keys(&self.open_keys())
            .into_iter()
            .filter_map(|key| self.slot_of_key(key))
            .collect()
    }

    /// `ctrl-tab` (`by` 1) or `ctrl-shift-tab` (`by` -1): the session `by`
    /// places along the recent sessions comes to the front, and the chooser is
    /// up until `ctrl` goes ([`FrontHistory::step`]).
    pub fn cycle_recent(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let Some(key) = self.history.step(by, &self.open_keys()) else {
            return;
        };
        if let Some(slot) = self.slot_of_key(key) {
            self.switch_to(slot, window, cx);
        }
        cx.notify();
    }

    /// `ctrl` was let go, or the window left the front: the chooser closes and
    /// the session reached is the one last in front.
    pub(super) fn end_cycle(&mut self, cx: &mut Context<Self>) {
        if !self.history.end() {
            return;
        }
        if let Some(key) = self.open.get(self.front).map(|slot| slot.key) {
            self.history.touch(key);
        }
        cx.notify();
    }

    /// Back or Forward: the session one step `way` along the history comes to
    /// the front ([`FrontHistory::walk`]). Nowhere to go does nothing.
    pub fn go(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        self.end_cycle(cx);
        self.close_menu(cx);
        let reached = self.history.walk(way, &self.open_keys());
        match reached.and_then(|key| self.slot_of_key(key)) {
            Some(at) => self.switch_to(at, window, cx),
            None => cx.notify(),
        }
    }

    // -- where the folders stand with git --------------------------------

    /// Where each folder the sidebar lists stands with git.
    #[must_use]
    pub fn git(&self) -> &GitReads {
        &self.git
    }

    /// Every folder a row can show the state of, each with the workspace whose
    /// branch it is measured against when its branch has no upstream (none for
    /// a workspace's own folder): the workspaces, the worktrees of the open
    /// sessions and those of the saved ones.
    fn git_folders(&self) -> Vec<git::Folder> {
        let mut found: Vec<git::Folder> = Vec::new();
        let mut add = |folder: &Path, workspace: Option<&Path>| {
            if !found.iter().any(|(known, _)| known == folder) {
                found.push((folder.to_path_buf(), workspace.map(Path::to_path_buf)));
            }
        };
        for group in &self.groups {
            add(&group.path, None);
        }
        for group in &self.groups {
            for tree in group.saved.iter().filter_map(|row| row.tree.as_ref()) {
                add(&tree.folder, Some(&group.path));
            }
        }
        for slot in &self.open {
            if let (Some(tree), Some(group)) = (&slot.tree, self.groups.get(slot.group)) {
                add(&tree.folder, Some(&group.path));
            }
        }
        found
    }

    /// The folders the sidebar lists that have no state yet and are not being
    /// read: a worktree whose row has just come into the list.
    #[must_use]
    pub fn unread_git_folders(&self) -> Vec<PathBuf> {
        self.git
            .unread(self.git_folders())
            .into_iter()
            .map(|(folder, _)| folder)
            .collect()
    }

    /// The folder the open session `at` works in, as the sidebar lists it (its
    /// worktree's, else its workspace's, in the spelling the list keeps).
    #[must_use]
    pub fn git_folder_of(&self, at: usize) -> Option<PathBuf> {
        let slot = self.open.get(at)?;
        slot.tree.as_ref().map_or_else(
            || self.groups.get(slot.group).map(|group| group.path.clone()),
            |tree| Some(tree.folder.clone()),
        )
    }

    /// Read every folder again.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let folders = self.git_folders();
        self.git.refresh(folders, self.env.as_ref(), cx);
    }

    /// Read the folders that have no state and are not being read
    /// ([`GitReads::read_unread`]).
    pub(super) fn read_unread_git(&mut self, cx: &mut Context<Self>) {
        let folders = self.git_folders();
        self.git.read_unread(folders, self.env.as_ref(), cx);
    }

    /// Read the folder `folder` again, when the sidebar lists it.
    pub fn refresh_git_in(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let found = self
            .git_folders()
            .into_iter()
            .find(|(known, _)| known == folder);
        if let Some((folder, workspace)) = found {
            self.git.read(folder, workspace, self.env.as_ref(), cx);
        }
    }

    /// Read the folder of the open session `at` again: a turn began or ended in
    /// it.
    pub(super) fn refresh_git_of_slot(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(folder) = self.git_folder_of(at) {
            self.refresh_git_in(&folder, cx);
        }
    }

    /// Read the folder of the session whose workspace entity is `session`
    /// again: a commit was made in it. The session says who it is, not where:
    /// the folder it names may be spelled otherwise than the sidebar's.
    pub fn refresh_git_of_session(&mut self, session: gpui_kit::EntityId, cx: &mut Context<Self>) {
        if let Some(at) = self
            .open
            .iter()
            .position(|slot| slot.ws.entity_id() == session)
        {
            self.refresh_git_of_slot(at, cx);
        }
    }

    /// `folder` stands as `status` says (none: it is not a repository, or is
    /// gone). Whether that changed what the sidebar shows; for a scripted
    /// window, which reads nothing, this is how a test gives a folder its
    /// state.
    pub fn set_git(&mut self, folder: &Path, status: Option<agent::worktree::Status>) -> bool {
        self.git.set(folder, status)
    }

    // -- the sidebar's search --------------------------------------------

    /// The sidebar's search.
    pub(in crate::views) fn search(&self) -> &Search {
        &self.search
    }

    /// `⇧⌘F`: the sidebar's search takes the keyboard.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock.show();
        self.search.refresh_all(self.env.as_ref(), cx);
        self.search.focus(window, cx);
        cx.notify();
    }

    fn on_search_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let query = self.search.input().read(cx).value().to_string();
                self.set_query(query, window, cx);
            }
            InputEvent::PressEnter { .. } => {
                if let Some(hit) = self.results(cx).first().cloned() {
                    self.open_hit(&hit, window, cx);
                }
            }
            _ => {}
        }
    }

    /// The search is for `query` now: titles match at once, transcripts once
    /// the typing pauses, and the selection goes.
    pub fn set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.set_query(&query) {
            self.clear_selection(cx);
            self.search.refresh_all(self.env.as_ref(), cx);
            self.search
                .search_transcripts(query, self.env.as_ref(), window, cx);
        }
        cx.notify();
    }

    /// What the search lists ([`Search::results`]).
    pub(in crate::views) fn results(&self, _cx: &App) -> Vec<Hit> {
        self.search.results(&self.groups, self.clock.now_utc())
    }

    /// Open a match: its session, at the turn that holds the words.
    pub(in crate::views) fn open_hit(
        &mut self,
        hit: &Hit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let find = hit
            .quote
            .as_ref()
            .map(|_| self.search.query().trim().to_string())
            .filter(|query| !query.is_empty());
        self.clear_search(window, cx);
        self.open_session(&hit.id.clone(), find, window, cx);
    }

    /// Leave the search: the filter is emptied and the keyboard goes back to
    /// the session.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.clear(window, cx);
        self.refocus = true;
        cx.notify();
    }

    /// `⌘1…9`: the session in the sidebar's `n`th place, opened if it is
    /// only saved.
    fn switch_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.rows(cx).into_iter().nth(n.saturating_sub(1)) else {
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

    /// Read each workspace's saved sessions and branch again, off the
    /// window's thread. The archived sessions are read too, but only while the
    /// Archived view is shown (the only thing that draws them): they cost a
    /// read of the store of their own.
    pub fn refresh_groups(&mut self, cx: &mut Context<Self>) {
        self.name_groups();
        self.read_lists(false, cx);
        if self.view == directory::View::Archived {
            self.read_lists(true, cx);
        }
        self.refresh_branches(cx);
    }

    /// Read each workspace's sessions, those put away when `archived`, else
    /// the others (`agent::sessions::listed` is the one place that tells
    /// them). A result is dropped when a change was made since the read was
    /// issued or a newer read of the list landed first ([`directory::Fence`]),
    /// and leaves out the sessions on their way
    /// between the lists. Every workspace's list comes from one read of the
    /// store ([`sessions::lists`]), however many folders the sidebar has.
    fn read_lists(&mut self, archived: bool, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        if self.groups.is_empty() {
            return;
        }
        let stamp = self.fence.issue();
        let paths: Vec<PathBuf> = self.groups.iter().map(|group| group.path.clone()).collect();
        let (memory, wanted) = (Arc::clone(&env.memory), paths.clone());
        let listed = env
            .bridge
            .run(async move { sessions::lists(memory.as_ref(), &wanted, archived).await });
        let clock = self.clock;
        cx.spawn(async move |this, cx| {
            let Ok(lists) = listed.await else {
                return;
            };
            let (now, zone) = (clock.now_utc(), clock.zone());
            let _ = this.update(cx, |shell, cx| {
                let mut landed = false;
                for (path, listed) in paths.iter().zip(lists) {
                    if !shell.fence.lands(stamp, path, archived) {
                        continue;
                    }
                    let Some(at) = directory::position(&shell.groups, path) else {
                        continue;
                    };
                    let mut rows: Vec<SessionRow> = sessions::rows(listed, now, zone)
                        .into_iter()
                        .filter(|row| !shell.moving.contains(&row.id))
                        .collect();
                    // A worktree's branch is read apart (below): the one known
                    // stays until the next reading.
                    let known = if archived {
                        &shell.groups[at].archived
                    } else {
                        &shell.groups[at].saved
                    };
                    sessions::carry_branches(known, &mut rows);
                    if archived {
                        shell.groups[at].archived = rows;
                    } else {
                        shell.groups[at].saved = rows;
                    }
                    landed = true;
                }
                if !landed {
                    return;
                }
                if !archived {
                    shell.share_pins(cx);
                }
                // A worktree that came into the list is read now, not at the
                // next round.
                shell.read_unread_git(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Sessions are on their way between the lists, or being deleted: the
    /// lists read meanwhile leave them out.
    pub(super) fn begin_change(&mut self, ids: &[String]) {
        self.moving.extend(ids.iter().cloned());
    }

    /// The change to `ids` is made: the reads issued before it are out of date
    /// and the ones to come see it.
    pub(super) fn end_change(&mut self, ids: &[String]) {
        for id in ids {
            self.moving.remove(id);
        }
        self.fence.settle();
    }

    /// Read each worktree's branch, those of the open sessions and those of
    /// the saved rows, as the workspace-context capability does: a title
    /// renames the branch and `git switch` changes it, neither of which the
    /// window is told.
    fn refresh_tree_branches(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let mut folders: Vec<PathBuf> = self
            .open
            .iter()
            .filter_map(|slot| slot.tree.as_ref())
            .chain(
                self.groups
                    .iter()
                    .flat_map(|group| group.saved.iter().chain(&group.archived))
                    .filter_map(|row| row.tree.as_ref()),
            )
            .map(|tree| tree.folder.clone())
            .collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            let wanted = folder.clone();
            let read = env.bridge.run(async move {
                lulu_sdk::capabilities::workspace_context::git_branch(&wanted).await
            });
            cx.spawn(async move |this, cx| {
                let Ok(branch) = read.await else {
                    return;
                };
                let _ = this.update(cx, |shell, cx| shell.set_tree_branch(&folder, branch, cx));
            })
            .detach();
        }
    }

    /// The worktree at `folder` is on `branch` (none when `HEAD` is detached or
    /// the folder is gone): the sessions in it say so.
    pub fn set_tree_branch(
        &mut self,
        folder: &Path,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        let trees = self
            .open
            .iter_mut()
            .filter_map(|slot| slot.tree.as_mut())
            .chain(
                self.groups
                    .iter_mut()
                    .flat_map(|group| group.saved.iter_mut().chain(group.archived.iter_mut()))
                    .filter_map(|row| row.tree.as_mut()),
            )
            .filter(|tree| tree.folder == folder);
        for tree in trees {
            if tree.branch != branch {
                tree.branch.clone_from(&branch);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Read each workspace's branch as the workspace-context capability does.
    fn refresh_branches(&mut self, cx: &mut Context<Self>) {
        self.refresh_tree_branches(cx);
        let Some(env) = self.env.clone() else {
            return;
        };
        for group in &self.groups {
            let path = group.path.clone();
            let wanted = path.clone();
            let read = env.bridge.run(async move {
                lulu_sdk::capabilities::workspace_context::git_branch(&wanted).await
            });
            cx.spawn(async move |this, cx| {
                let Ok(branch) = read.await else {
                    return;
                };
                let _ = this.update(cx, |shell, cx| {
                    if let Some(at) = directory::position(&shell.groups, &path) {
                        if shell.groups[at].branch != branch {
                            shell.groups[at].branch = branch;
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
    }

    /// Move the tray of each session whose agent rebuilt in the background
    /// from a config the Settings sheet saved (`Saver::land`).
    fn watch_reloads(&mut self, cx: &mut Context<Self>) {
        let Some(env) = &self.env else {
            return;
        };
        let (tx, mut rx) = crate::bridge::channel();
        env.saver.landed_to(tx);
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(landed) = rx.next().await {
                if this
                    .update(cx, |shell, cx| shell.landed(landed, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// An agent answered a reload of the config: when it took it, its
    /// session's tray follows, with the renames, as the front session's does.
    fn landed(&mut self, landed: crate::settings::Landed, cx: &mut Context<Self>) {
        let Ok(model) = landed.answer else {
            return;
        };
        for slot in &self.open {
            let same = slot
                .ws
                .read(cx)
                .link()
                .is_some_and(|link| link.op_tx.same_channel(&landed.op_tx));
            if same {
                let (config, renames, model) =
                    (landed.config.clone(), landed.renames.clone(), model.clone());
                slot.ws.update(cx, |ws, cx| {
                    ws.facts.reloaded(config, &renames, model);
                    ws.check_provider(cx);
                    cx.notify();
                });
            }
        }
    }

    /// Keep the branches live while the app runs.
    fn watch_branches(&mut self, cx: &mut Context<Self>) {
        if self.env.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BRANCH_EVERY).await;
            let more = this.update(cx, |shell, cx| {
                if shell.notices.is_active() {
                    shell.refresh_branches(cx);
                }
            });
            if more.is_err() {
                break;
            }
        })
        .detach();
    }

    // -- what is kept between launches ------------------------------------

    /// Keep the window's state a moment from now (changes come in bursts).
    fn keep_soon(&mut self, cx: &mut Context<Self>) {
        if self
            .env
            .as_ref()
            .and_then(|env| env.state_path.as_ref())
            .is_none()
        {
            return;
        }
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP_AFTER).await;
            let _ = this.update(cx, Shell::keep_now);
        }));
    }

    /// Write the window's state: its size, the pane's width, the sidebar, the
    /// workspaces, which of them are collapsed and whether Pinned is.
    pub fn keep_now(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.env.as_ref().and_then(|env| env.state_path.clone()) else {
            return;
        };
        let front = self.front().map(|ws| ws.read(cx));
        let pane_width = front.map(Workspace::pane_width).or(self.kept.pane_width);
        let (pane_open, pane_tab) = front.map_or((self.kept.pane_open, self.kept.pane_tab), |ws| {
            (ws.pane_open(), ws.pane_tab())
        });
        let state = WindowState {
            size: self.size,
            pane_width,
            pane_open,
            pane_tab,
            sidebar_hidden: self.dock.is_hidden(),
            sidebar_width: self.dock.kept_width(),
            workspaces: self.groups.iter().map(|group| group.path.clone()).collect(),
            collapsed: self
                .groups
                .iter()
                .filter(|group| group.collapsed)
                .map(|group| group.path.clone())
                .collect(),
            pinned_collapsed: self.pinned_collapsed,
            group_by: self.group_by,
        };
        if state != self.kept {
            // Written off the window's thread: the home may be on a slow
            // volume.
            if let Some(env) = &self.env {
                let (to, what) = (path, state.clone());
                drop(env.bridge.run(async move {
                    let written = tokio::task::spawn_blocking(move || what.save(&to)).await;
                    if let Ok(Err(error)) = written {
                        tracing::warn!(%error, "the app's state was not kept");
                    }
                }));
            }
            self.kept = state;
        }
    }

    /// The pane's width when the window was last left.
    #[must_use]
    pub fn kept_pane_width(&self) -> Option<f32> {
        self.kept.pane_width
    }
}

/// The turn of a saved transcript that holds `find` (any case), as the
/// window shows its turns: the first whose message or answer does, or that
/// shows a `!cmd` run whose command or output does. A run saved into a
/// message is shown at the end of the turn before, as it was live; one saved
/// into the first message is a turn of its own above it.
fn turn_holding(messages: &[agent::model::Message], find: &str) -> Option<usize> {
    let find = find.to_lowercase();
    let holds = |text: &str| text.to_lowercase().contains(&find);
    let turns = crate::conversation::saved_words(messages);
    let led = usize::from(turns.first().is_some_and(|turn| !turn.runs.is_empty()));
    turns.iter().enumerate().find_map(|(at, turn)| {
        let shown = at + led;
        if turn
            .runs
            .iter()
            .any(|run| holds(&run.command) || holds(&run.output))
        {
            // Never 0 - 1: a first message's runs lead a turn of their own.
            Some(shown - 1)
        } else {
            (holds(&turn.said) || holds(&turn.answer)).then_some(shown)
        }
    })
}

/// An agent did not start: say why in the session in front, and let the
/// same be asked for again.
fn start_failed(
    this: &WeakEntity<Shell>,
    marker: &Starting,
    why: String,
    cx: &mut gpui_kit::AsyncApp,
) {
    let _ = this.update(cx, |shell, cx| {
        shell.starting.remove(marker);
        shell.carries.remove(marker);
        shell.say(&why, cx);
    });
}

fn fail_in(ws: &WeakEntity<Workspace>, why: String, cx: &mut gpui_kit::AsyncApp) {
    let _ = ws.update(cx, |ws, cx| ws.notice(why, cx));
}

/// The user's own config, whose projects name the workspaces: none in a
/// window of scripted sessions, whose workspaces are named by their folders.
fn global_of(env: Option<&Env>) -> agent::Config {
    env.map_or_else(agent::Config::default, |env| env.saver.global())
}

/// What the window says when every workspace has been closed.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn nothing_open(t: &theme::Tokens) -> impl IntoElement {
    gpui_kit::component::v_flex()
        .id("no-workspace")
        .test_support()
        .size_full()
        .items_center()
        .justify_center()
        .gap(gpui_kit::px(8.))
        .slot(theme::Slot::Ui, t)
        .text_color(t.muted)
        .child("No project is open")
        .child({
            use gpui_kit::StatefulInteractiveElement as _;
            let (raised, text) = (t.raised, t.text);
            gpui_kit::component::h_flex()
                .id("no-workspace-open")
                .test_support()
                .aria_label(Act::OpenWorkspace.name())
                .gap(gpui_kit::px(6.))
                .items_center()
                .h(gpui_kit::px(30.))
                .px(gpui_kit::px(12.))
                .rounded(gpui_kit::px(6.))
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .cursor_pointer()
                .hover(move |button| button.bg(raised))
                .slot(theme::Slot::Ui, t)
                .text_color(text)
                .child(crate::icons::Chrome::OpenWorkspace.icon())
                .child(Act::OpenWorkspace.name())
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(Do(Act::OpenWorkspace)), cx);
                })
        })
}

impl Render for Shell {
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let t = *tokens(cx);
        self.dock.set_width(window.bounds().size.width.as_f32());
        let width = self.dock.width();
        // The sidebar went away with the keyboard on it: the keyboard is on
        // nothing drawn, so a key, or a button that asks for what a key does
        // (the strip's Show sidebar), would be heard by the window's root
        // alone, never by the shell. The session in front takes it back.
        let stranded = !self.dock.drawn() && self.keyboard_in_sidebar(window, cx);
        self.refocus |= stranded;
        // A sheet has the keyboard: the session in front takes it back when
        // the sheet is gone.
        let refocus = self.sheet.is_none() && std::mem::take(&mut self.refocus);
        if let Some(front) = self.front().cloned() {
            // What its welcome's setup row says of where it is, read here
            // because the session cannot read the others while it draws.
            let setup = self.setup();
            front.update(cx, |ws, cx| {
                // The session is drawn from its own cache (below): what the
                // shell hands it draws it again only when it changes.
                if ws.setup != setup {
                    ws.setup = setup;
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
        if window.focused(cx).is_none() || (stranded && self.front().is_none()) {
            window.focus(&self.keys, cx);
        }
        let sidebar = self
            .dock
            .docked()
            .then(|| sidebar::render(self, window, cx));
        // Where the sidebar floats, it is drawn over everything but the menus
        // and the sheet.
        let float = self
            .dock
            .float_open()
            .then(|| sidebar::floating(self, window, cx));
        let strip = strip::render(self, window, cx);
        let front = self.front().cloned();
        // The running line over the strip's rule, across the centre column
        // only: the sidebar's edge to the pane's, or the whole width where the
        // pane is the column. The last child of the column, so it is painted
        // after the strip and its rule: 2 px over the rule and the row above
        // it. Its own view, drawn from its cache when the shell is.
        let viewport = window.viewport_size().width.as_f32();
        let line = front.as_ref().map(|ws| {
            let column = ws.read(cx).column_width(viewport);
            self.line.clone().cached(
                StyleRefinement::default()
                    .absolute()
                    .left_0()
                    .top(TITLE_BAR_HEIGHT - gpui_kit::px(super::run_line::HEIGHT))
                    .h(gpui_kit::px(super::run_line::HEIGHT))
                    .w(gpui_kit::px(column)),
            )
        });
        // The resting cells and the light over them are two views side by
        // side, not one inside the other: a cached view drawn again draws
        // everything inside it again, so the cells, under a light drawn each
        // frame, would never come from their cache.
        // They lie under the centre column only, not under the pane beside
        // it, so their quiet middle is where the welcome's block is.
        let neurons = front
            .as_ref()
            .filter(|ws| super::neurons::shows(ws.read(cx)))
            .map(|ws| ws.read(cx).column_width(viewport));
        let neurons = neurons.map(|column| {
            let whole = || {
                StyleRefinement::default()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(gpui_kit::px(column))
            };
            let resting = self.neurons.read(cx).resting().clone();
            [
                resting.cached(whole()).into_any_element(),
                self.neurons.clone().cached(whole()).into_any_element(),
            ]
        });
        let mark = front.as_ref().map(|_| {
            self.mark.clone().cached(
                StyleRefinement::default()
                    .absolute()
                    .left_0()
                    .top_0()
                    .size_full(),
            )
        });
        let sheet = sheet::render(self, window, cx);
        // The sheet is drawn beside the window's root, not inside it: the
        // window's chords (`⌘N`, `⌘O`, `⌘1…9`) are bound in the root's key
        // context and are not heard while the sheet has the keyboard.
        div()
            .size_full()
            .child(
                gpui_kit::component::h_flex()
                    .id("shell")
                    .test_support()
                    .key_context(keymap::WORKSPACE)
                    .relative()
                    .size_full()
                    .bg(t.bg)
                    .text_color(t.text)
                    .on_action(cx.listener(Self::on_do))
                    // Each press and release on the top rows, as the window
                    // got it, before anything under it does (`POINTER_LOG`).
                    .capture_any_mouse_down(cx.listener(
                        |shell, event: &MouseDownEvent, window, cx| {
                            shell.log_top_row("press", event.button, event.position, window, cx);
                        },
                    ))
                    .capture_any_mouse_up(cx.listener(|shell, event: &MouseUpEvent, window, cx| {
                        shell.log_top_row("release", event.button, event.position, window, cx);
                    }))
                    // The mouse's back and forward buttons (and the system's
                    // swipe, which arrives as them) go along the history. A
                    // layer over the window takes the press before it gets here.
                    .on_mouse_down(
                        MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                        cx.listener(|shell, _, window, cx| shell.go(Way::Back, window, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                        cx.listener(|shell, _, window, cx| shell.go(Way::Forward, window, cx)),
                    )
                    // The sidebar's edge, held, follows the pointer over the
                    // whole window; let go anywhere, it is dropped.
                    .on_mouse_move(cx.listener(Self::drag_sidebar_edge))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|shell, _, _, cx| shell.drop_sidebar_edge(cx)),
                    )
                    // `ctrl` let go ends the cycle through the recent sessions.
                    .on_modifiers_changed(cx.listener(
                        |shell, event: &ModifiersChangedEvent, _, cx| {
                            if !event.modifiers.control {
                                shell.end_cycle(cx);
                            }
                        },
                    ))
                    // Where the shell's own keyboard is: an empty child, under the
                    // shell's actions, that no press lands on (a focusable element
                    // takes the keyboard from whatever a press inside it lands on).
                    .child(div().absolute().size_0().track_focus(&self.keys))
                    .children(sidebar)
                    .child(
                        // The strip over the session in front.
                        gpui_kit::component::v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(strip)
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    // Under an empty session, the neurons: its
                                    // own view, drawn from its cache when the
                                    // shell is, and alone when it moves.
                                    .children(neurons.into_iter().flatten())
                                    .child(match front {
                                        // Cached: a notice to the shell draws the
                                        // sidebar, not the session in front again;
                                        // the session draws itself when it is
                                        // notified.
                                        Some(front) => front
                                            .cached(StyleRefinement::default().size_full())
                                            .into_any_element(),
                                        None => nothing_open(&t).into_any_element(),
                                    })
                                    // Over the session, the critter on the
                                    // running line: its own view, painted
                                    // into the slot the session lays out
                                    // (`views::live_mark`).
                                    .children(mark)
                                    .children(recent::chooser(self, window, cx)),
                            )
                            .children(line),
                    )
                    // Over both columns, so its half over the centre column
                    // is pressed as well as its half over the sidebar.
                    .children(self.dock.edge_shown().then(|| sidebar::edge(width, cx)))
                    .children(float)
                    .children(toast::render(self, cx))
                    .children(closing::render(self, window, cx))
                    .children(project::render(self, window, cx))
                    .children(menu_layer(self, window, cx)),
            )
            .children(sheet)
    }
}

#[cfg(test)]
mod tests;
