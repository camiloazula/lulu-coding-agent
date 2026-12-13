//! The review pane (`app.md` §7, §14): 480 px on the right, `sunk`, four tabs
//! (three with their counts), a close button, and under the Steps tab a toolbar of
//! buttons (previous, next, search, copy). Under 1280 px
//! it replaces the transcript. It opens with `⇧⌘O`, with `/expand`, or with a
//! click on a row of the transcript or on the turn footer's `N files changed`.
//!
//! **Steps** is the TUI's detail view (`agent::turn::detail` holds what is
//! shared: which steps exist, what a step opens, search, copy): the step's
//! row, the whole content, `/` search, `y` copy. Previous and next (`←→`)
//! walk the trace's stops, steps and pages alike, and whatever the tab
//! shows is what the Trace view's plane has chosen (`walk`). **Changes** is the io capability's record of what the session's
//! tools wrote: a row per file, the chosen file's diff against its base,
//! Open in editor, Revert file (asks) and Commit N files…, which runs through
//! the shell backend and shows as a `Run` step.
//!
//! A node of the Trace view opens in the Steps tab too: its step with the
//! trace's facts over it, or a page of its own for a node that is no step
//! (`page`).
//!
//! **Terminal** is the person's own shell (`terminal`, `app.md` §14, The Terminal tab): a
//! PTY under Alacritty's emulator, drawn by the window in the theme's palette.
//! It starts the first time the tab draws, in the session's folder, and is the
//! person's alone: nothing in it reaches the agent or the model.
//!
//! A click on a thumbnail in the transcript shows the image in the Steps tab
//! in place of a step (`picture`); a click on a path opens the file in the
//! Files tab, a sub-tab per file (`file`).
//!
//! `Pane` is the state; this module draws it and turns its keys into the
//! window's changes. What the pane asks of the agent lives in `actions`.

mod actions;
mod changes;
pub(super) mod commit;
mod file;
mod page;
mod picture;
mod sections;
mod steps;
mod terminal;
mod walk;
mod widgets;

pub use file::{read, split_line, Read, ShownFile, MOST_BYTES, MOST_LINES};
pub(super) use page::{fact_rows, kind_word};
pub(in crate::views) use walk::{Choosing, Showing};
pub(super) use widgets::{search_box, Named};

use std::cell::RefCell;
use std::rc::Rc;

use agent::turn::detail::{self, Row, Search};
use agent::turn::Block;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

use super::transcript::DiffBlock;
use super::Workspace;
use crate::icons::Chrome;
use crate::pictures::Picture;
use crate::review::ChangeRow;
use crate::theme::{space, text_width_in, tokens, Slot, TextSize, Tokens, Type as _};

/// The pane's width beside the transcript (§7), until the person drags its
/// edge; the width they leave it at is kept between launches.
pub const WIDTH: f32 = 480.;
/// The least and the most the pane may be dragged to, and the room the
/// transcript keeps beside it (the sidebar's drag keeps it too).
pub const WIDTH_RANGE: (f32, f32) = (320., 760.);
pub const TRANSCRIPT_LEAST: f32 = 360.;
/// A row of content text: the pane's line height, a `Ui` line (the slot its
/// content is set in).
fn row(size: TextSize) -> f32 {
    Slot::Ui.line_at(size)
}

/// A tab of the pane. The window keeps the one it was left on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    #[default]
    Steps,
    Changes,
    /// The files of the workspace opened from the transcript, a sub-tab each.
    Files,
    /// The person's own shell, in the session's folder.
    Terminal,
}

/// A step, by something that does not change as the conversation grows: a
/// tool call by what no other call shares (its turn, its id and how many of
/// the turn's calls had that id before it), a thought or a rejected draft by
/// its place in its turn.
///
/// A node of the Trace view that is no step opens a page of its own in the
/// Steps tab: a request, your message, a fold, a hook or a cut, a saved
/// answer (`Node`, by its turn and its trace id) and a whole turn (`Turn`,
/// its end or its block at Far).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StepKey {
    Call(agent::turn::trace::CallRef),
    Block(usize, usize),
    Node {
        turn: usize,
        id: agent::turn::trace::NodeId,
    },
    Turn(usize),
}

impl StepKey {
    /// A page of the Trace view, not a step of the conversation.
    #[must_use]
    pub const fn is_page(&self) -> bool {
        matches!(self, Self::Node { .. } | Self::Turn(_))
    }

    /// The trace's name for a step, when it is one.
    pub(in crate::views) fn step_ref(&self) -> Option<agent::turn::trace::StepRef> {
        use agent::turn::trace::StepRef;
        match self {
            Self::Call(call) => Some(StepRef::Call(call.clone())),
            Self::Block(turn, at) => Some(StepRef::Block {
                turn: *turn,
                at: *at,
            }),
            Self::Node { .. } | Self::Turn(_) => None,
        }
    }

    /// The key of the step the trace names `step`
    /// (`agent::turn::trace::steps_of`).
    pub(in crate::views) fn of_ref(step: agent::turn::trace::StepRef) -> Self {
        use agent::turn::trace::StepRef;
        match step {
            StepRef::Call(call) => Self::Call(call),
            StepRef::Block { turn, at } => Self::Block(turn, at),
        }
    }
}

/// The step shown, drawn: its lines, and its diff when it is one.
struct Drawn {
    key: StepKey,
    /// Which block it was drawn from (a step that settles is another block).
    block: usize,
    /// How far a step had got when it was drawn (whether it ran, the bytes it
    /// printed, whether it said its budget was spent), `None` for a block that
    /// is not a call: more lines, or the end, draw it again whatever block it is.
    progress: Option<(bool, usize, bool)>,
    /// The background job the step was drawn as part of, when it is a
    /// `wait` or a `stop` (it opens on the job's command).
    link: Option<agent::turn::job::JobLink>,
    dark: bool,
    lines: Rc<Vec<Row>>,
    diff: Option<Rc<DiffBlock>>,
    /// The view of its page it was drawn from, when the page has views.
    tab: Option<agent::turn::trace::PageTab>,
    /// How its rows fold, when they do (a Prompt node's Tools view).
    folds: Option<Rc<agent::turn::trace::PageRead>>,
}

/// The field on the Changes tab's toolbar that narrows its list of files.
struct Filter {
    input: Entity<InputState>,
    /// The words typed, as typed.
    query: String,
    _events: Subscription,
}

/// The search field on the Steps tab's toolbar.
struct Find {
    input: Entity<InputState>,
    search: Search,
    _events: Subscription,
}

/// A file of the Changes tab, compared with its base.
pub(super) struct Compared {
    pub change: agent::present::FileChange,
    /// What a revert would discard that the session did not write.
    pub outside: agent::capabilities_core::Outside,
    /// The diff, drawn for the theme in force.
    drawn: RefCell<Option<(bool, Rc<DiffBlock>)>>,
}

/// The revert the Changes tab asks about before it does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Asking {
    /// Put this file back.
    File(String),
    /// Put every file of the list back.
    All,
}

/// A turn's trace as the Steps tab last read it for its facts.
pub(super) struct Traced {
    pub turn: usize,
    /// It had ended, and so never changes.
    pub ended: bool,
    /// The conversation's revision and the window's tick it was read at.
    pub revision: u64,
    pub tick: u32,
    pub read: Rc<agent::turn::trace::TraceTurn>,
}

/// The pane's state.
pub struct Pane {
    focus: FocusHandle,
    open: bool,
    tab: Tab,
    shown: Option<StepKey>,
    scroll: ScrollHandle,
    /// A line to bring into view at the next frame (a search match).
    reveal: Option<usize>,
    find: Option<Find>,
    /// The Changes tab's filter of its files.
    filter: Option<Filter>,
    /// What the last key did, when it says so (a copy). `true` for a failure.
    notice: Option<(String, bool)>,
    drawn: Option<Drawn>,
    rows: Vec<ChangeRow>,
    /// The file the keys and the `…` menu act on.
    chosen: Option<String>,
    /// The files whose diff is open under their row, any number at once.
    expanded: std::collections::HashSet<String>,
    /// Each file's diff as last read, by path.
    diffs: std::collections::HashMap<String, Compared>,
    /// The file whose `…` menu is open, and where (window coordinates).
    menu: Option<(String, gpui_kit::Point<gpui_kit::Pixels>)>,
    /// The session whose record this pane follows: it asked to hear of each
    /// change to it (`AgentOp::WatchChanges`) and read its list once.
    followed: Option<String>,
    /// Cold reads of the record in flight, and the changes heard while they
    /// are: a read answers as of when it was taken, so they are told again
    /// over it.
    reads: u32,
    heard: Vec<agent::capabilities_core::ChangeEvent>,
    /// The revert being asked: of one file, or of every file.
    asking: Option<Asking>,
    /// The commit dialog, while it is open.
    commit: Option<commit::Commit>,
    /// A revert or a commit is with the agent.
    busy: bool,
    /// A revert or a commit asked during a model turn, held until it ends.
    queued: Option<actions::Queued>,
    /// Quit was asked while one was held, and said so.
    quit_asked: bool,
    /// Steps the window added itself, for their ids.
    runs: u32,
    /// How wide it is beside the transcript.
    width: f32,
    /// The edge is being dragged.
    resizing: bool,
    /// The image of a message the Steps tab shows in place of a step.
    picture: Option<Picture>,
    /// The files of the workspace open in the pane, a tab each after Changes.
    files: Vec<file::Viewer>,
    /// The open file the Files tab shows.
    front: Option<usize>,
    /// The search field on the Files tab's toolbar.
    file_find: Option<file::FileFind>,
    /// It takes the session's place, transcript and composer both.
    wide: bool,
    /// The trace of the turn the Steps tab last read for its facts, by
    /// turn, with whether that turn had ended (and so is read once).
    traced: Vec<Traced>,
    /// The walk previous and next go along, as last read.
    walked: walk::Walked,
    /// The view a Prompt node's page shows, and a request's: kept from one
    /// page of the kind to the next, so a walk compares like with like.
    prompt_tab: agent::turn::trace::PageTab,
    request_tab: agent::turn::trace::PageTab,
    /// The view of a page last read ([`page::PageView::read`]).
    page_read: Option<PageReadKept>,
    /// The sections folded, the lists shown whole and the tools open, kept
    /// from one step to the next.
    sections: sections::Folds,
    /// Where the sections over a step or a page are scrolled to.
    upper_scroll: ScrollHandle,
    /// The Terminal tab's shell, made the first time the tab is shown and
    /// kept (running, in the background) until the session closes.
    terminal: Option<Entity<terminal::Terminal>>,
}

/// A view of a page as it was read, for the page, view and state of what
/// the requests were sent it was read at.
pub(super) struct PageReadKept {
    key: StepKey,
    tab: agent::turn::trace::PageTab,
    generation: u64,
    read: Rc<agent::turn::trace::PageRead>,
}

impl Pane {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            focus: cx.focus_handle(),
            open: false,
            tab: Tab::Steps,
            shown: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            find: None,
            filter: None,
            notice: None,
            drawn: None,
            rows: Vec::new(),
            chosen: None,
            expanded: std::collections::HashSet::new(),
            diffs: std::collections::HashMap::new(),
            menu: None,
            followed: None,
            reads: 0,
            heard: Vec::new(),
            asking: None,
            commit: None,
            busy: false,
            queued: None,
            quit_asked: false,
            runs: 0,
            width: WIDTH,
            resizing: false,
            picture: None,
            files: Vec::new(),
            front: None,
            file_find: None,
            wide: false,
            traced: Vec::new(),
            walked: walk::Walked::default(),
            prompt_tab: agent::turn::trace::PageTab::Diff,
            request_tab: agent::turn::trace::PageTab::Reply,
            page_read: None,
            sections: sections::Folds::default(),
            upper_scroll: ScrollHandle::new(),
            terminal: None,
        }
    }

    /// Follow the session's record again (`follow_changes`), as a session
    /// boundary ended the watch.
    pub(in crate::views) fn unfollow(&mut self) {
        self.followed = None;
    }

    /// The step the transcript marks as open in the pane.
    pub(in crate::views) fn shown_key(&self) -> Option<StepKey> {
        (self.open && self.tab == Tab::Steps && !self.opened())
            .then(|| self.shown.clone())
            .flatten()
    }

    /// Something in the pane takes `esc` before the pane itself does.
    fn has_layer(&self) -> bool {
        self.commit.is_some()
            || self.asking.is_some()
            || self.menu.is_some()
            || self
                .find
                .as_ref()
                .is_some_and(|find| find.search.query.chars().next().is_some())
            || self.open
    }

    /// Forget everything about the conversation that was cleared.
    pub(in crate::views) fn reset(&mut self) {
        self.shown = None;
        self.traced.clear();
        self.page_read = None;
        self.walked = walk::Walked::default();
        self.back_to_steps();
        self.files.clear();
        self.front = None;
        self.drawn = None;
        self.find = None;
        self.rows.clear();
        self.chosen = None;
        self.expanded.clear();
        self.diffs.clear();
        self.menu = None;
        self.followed = None;
        self.heard.clear();
        self.asking = None;
        self.commit = None;
        self.notice = None;
    }
}

impl Workspace {
    /// A revert or a commit of the pane's waits on a question: `esc` and Stop
    /// cancel it (`AgentOp::Cancel` answers it `Denied`, nothing runs).
    pub(in crate::views) fn pane_run_waits(&self) -> bool {
        self.pane.busy && self.conversation.waiting.is_some()
    }

    /// The width the pane was dragged to: what the window keeps.
    #[must_use]
    pub fn pane_width(&self) -> f32 {
        self.pane.width
    }

    /// How wide the pane is drawn beside the transcript in a window of
    /// `viewport`: the width it was dragged to, less what the transcript
    /// needs for its least beside a sidebar widened while this pane was
    /// closed or in another session; never under the pane's own least.
    #[must_use]
    pub fn pane_shown_width(&self, viewport: f32) -> f32 {
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.pane.width.min(room).max(WIDTH_RANGE.0)
    }

    /// How wide the pane is drawn in `window`: beside the centre column, or
    /// in its place.
    fn pane_room(&self, window: &Window) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        if self.pane_beside() {
            self.pane_shown_width(viewport)
        } else {
            self.column_width(viewport)
        }
    }

    /// Set the pane's width, within what it may be.
    pub fn set_pane_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1);
        if (self.pane.width - width).abs() > 0.5 {
            self.pane.width = width;
            cx.notify();
        }
    }

    /// The pointer moved while the pane's edge is held: the pane is as wide
    /// as the window is from the pointer to its right edge, leaving the
    /// transcript room.
    pub(super) fn drag_pane_edge(
        &mut self,
        event: &gpui_kit::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pane.resizing {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.pane.resizing = false;
            return;
        }
        let viewport = window.viewport_size().width.as_f32();
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.set_pane_width((viewport - event.position.x.as_f32()).min(room), cx);
    }

    /// Whether the pane's edge is held and dragged.
    pub(in crate::views) const fn pane_resizing(&self) -> bool {
        self.pane.resizing
    }

    /// The pointer was let go: the edge is dropped.
    pub(super) fn drop_pane_edge(&mut self, cx: &mut Context<Self>) {
        if self.pane.resizing {
            self.pane.resizing = false;
            cx.notify();
        }
    }

    /// Whether the pane is open.
    #[must_use]
    pub fn pane_open(&self) -> bool {
        self.pane.open
    }

    /// Whether the pane is open in the session's place.
    #[must_use]
    pub fn pane_expanded(&self) -> bool {
        self.pane.open && self.pane.wide
    }

    /// Put the pane in the session's place (it opens if it is closed), or
    /// the session back beside it.
    pub fn set_pane_expanded(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on && !self.pane.open {
            self.open_pane(self.pane.tab, window, cx);
        }
        self.pane.wide = on;
        cx.notify();
    }

    /// The pane is open on the Steps tab, on a step or a page (not an
    /// image): what a choice on the plane shows at once.
    pub(in crate::views) fn pane_shows_steps(&self) -> bool {
        self.pane.open && self.pane.tab == Tab::Steps && !self.pane.opened()
    }

    /// The tab the pane is on.
    #[must_use]
    pub fn pane_tab(&self) -> Tab {
        self.pane.tab
    }

    /// The step the pane shows, if it is on the Steps tab.
    #[must_use]
    pub fn pane_step(&self) -> Option<StepKey> {
        self.pane.shown_key()
    }

    /// The stop the pane shows when it is open on the Steps tab, open or
    /// not: the pane's half of the one selection.
    #[must_use]
    pub fn pane_shown(&self) -> Option<StepKey> {
        self.pane.shown.clone()
    }

    /// Open the pane on `tab` and give it the keyboard.
    pub fn open_pane(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.show_pane(tab, cx);
        let shell = self
            .pane
            .terminal
            .as_ref()
            .filter(|_| tab == Tab::Terminal)
            .map(|shell| shell.read(cx).focus().clone());
        // The shell is what the Terminal tab is for: the keys are its.
        window.focus(shell.as_ref().unwrap_or(&self.pane.focus), cx);
    }

    /// Whether a shell is running in this session's Terminal tab: closing the
    /// session hangs it up, and what it runs with it.
    #[must_use]
    pub fn terminal_running(&self, cx: &gpui_kit::App) -> bool {
        self.pane
            .terminal
            .as_ref()
            .is_some_and(|shell| shell.read(cx).is_running())
    }

    /// Have the Terminal tab show `bytes` as a shell's output, from its next
    /// draw, in place of a shell: the emulator fed them at the size its grid
    /// fits, with no pty and no process, so a scripted window (the Terminal
    /// board of §11) draws the same on every run. The app never calls it: its
    /// tab starts the person's shell as it first draws.
    pub fn feed_terminal(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.ensure_terminal(cx);
        if let Some(shell) = &self.pane.terminal {
            shell.update(cx, |shell, cx| shell.feed(bytes.to_vec(), cx));
        }
    }

    /// Ctrl and the backtick: the Terminal tab with the keyboard in the shell, or, with the
    /// keyboard in it already, the pane closed.
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.pane.open
            && self.pane.tab == Tab::Terminal
            && self
                .pane
                .terminal
                .as_ref()
                .is_some_and(|shell| shell.read(cx).focus().is_focused(window));
        if held {
            self.close_pane(window, cx);
        } else {
            self.open_pane(Tab::Terminal, window, cx);
        }
    }

    /// Open the pane on `tab`, what is in it read: the one way it opens, with
    /// or without the keyboard. An overlay that has the keyboard closes first:
    /// `⇧⌘O` is bound in the workspace, so it reaches here from any of them.
    fn show_pane(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.close_popover_keeping_focus(cx);
        self.pane.open = true;
        self.pane.tab = tab;
        self.pane.notice = None;
        match tab {
            Tab::Steps => self.show_last_step_unless_shown(cx),
            Tab::Changes => self.read_changes(cx),
            Tab::Files => {}
            Tab::Terminal => self.ensure_terminal(cx),
        }
        cx.notify();
    }

    /// The Terminal tab's shell, made the first time and kept: it starts
    /// when the tab first draws it.
    fn ensure_terminal(&mut self, cx: &mut Context<Self>) {
        if self.pane.terminal.is_none() {
            let folder = self.folder().to_path_buf();
            self.pane.terminal = Some(cx.new(|cx| terminal::Terminal::new(folder, cx)));
        }
    }

    /// Put the pane back as the last launch left it: on `tab`, open or not.
    /// The keyboard stays where it is (the composer's), as it is at a start.
    pub fn restore_pane(&mut self, open: bool, tab: Tab, cx: &mut Context<Self>) {
        if open {
            self.show_pane(tab, cx);
        } else {
            self.pane.tab = tab;
        }
    }

    /// Close the pane and give the keyboard back to the composer, or, on the
    /// Trace view, to its plane (unless a question waits: its card keeps
    /// the keys).
    pub fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_pane_keeping_focus(cx);
        if self.view() == super::View::Trace && self.trace_has_keys_to_take() {
            self.trace_takes_keys(window, cx);
            return;
        }
        self.composer
            .editor
            .update(cx, |state, cx| state.focus(window, cx));
    }

    /// Close the pane and leave the keyboard where it is: a question gives
    /// the pane way while the window's sheet has the keyboard.
    pub(in crate::views) fn close_pane_keeping_focus(&mut self, cx: &mut Context<Self>) {
        self.pane.open = false;
        self.pane.wide = false;
        // An image is looked at once: `⇧⌘O` reopens on the steps. The open
        // files stay in the Files tab.
        self.pane.picture = None;
        self.pane.find = None;
        self.pane.asking = None;
        self.pane.menu = None;
        self.pane.commit = None;
        cx.notify();
    }

    /// Take away the pane's commit dialog or question, as `esc` does, and
    /// leave the keyboard where it is: the window's sheet opens over them.
    pub(in crate::views) fn close_pane_dialog_keeping_focus(&mut self, cx: &mut Context<Self>) {
        if self.pane.commit.take().is_some()
            || self.pane.asking.take().is_some()
            || self.pane.menu.take().is_some()
        {
            cx.notify();
        }
    }

    /// `⇧⌘O`: open the pane on the tab it was on, or close it.
    pub(super) fn toggle_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.open {
            self.close_pane(window, cx);
        } else {
            self.open_pane(self.pane.tab, window, cx);
        }
    }

    /// A click on a row: the pane on that step (or page), and the plane's
    /// choice with it (`walk::open_key`); for a scripted window too.
    pub fn open_step(&mut self, key: StepKey, window: &mut Window, cx: &mut Context<Self>) {
        self.open_key(key, window, cx);
    }

    /// `key` is what the Steps tab shows next, from its top.
    fn choose_step(&mut self, key: StepKey) {
        self.pane.back_to_steps();
        self.pane.shown = Some(key);
        self.pane.scroll = ScrollHandle::new();
        self.pane.find = None;
    }

    /// A click on the footer's `N files changed`: the Changes tab.
    pub(super) fn open_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_pane(Tab::Changes, window, cx);
    }

    /// `/expand`: the last step in the pane, as `ctrl+o` opens it in the
    /// terminal. With no step yet, it says so.
    pub fn expand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pane.back_to_steps();
        self.pane.shown = None;
        self.pane.scroll = ScrollHandle::new();
        self.pane.find = None;
        if self.transcript.steps().is_empty() {
            self.notice("No step to open yet".to_string(), cx);
            return;
        }
        self.open_pane(Tab::Steps, window, cx);
    }

    /// `esc` and `⌘W`: the innermost thing the pane has open closes first.
    pub(super) fn close_pane_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.pane;
        if pane.menu.take().is_some()
            || pane.commit.take().is_some()
            || pane.asking.take().is_some()
        {
            window.focus(&self.pane.focus, cx);
            cx.notify();
        } else if self.pane.tab == Tab::Changes
            && (self.filter_words().is_some() || self.find_focused(window, cx))
        {
            self.clear_filter(window, cx);
        } else if self.pane.tab == Tab::Steps
            && (self.find_holds_words() || self.find_focused(window, cx))
        {
            self.close_find(window, cx);
        } else if self.pane.tab == Tab::Files && self.file_find_holds_words() {
            self.close_file_find(window, cx);
        } else {
            self.close_pane(window, cx);
        }
    }

    /// Whether `⌘W` and `esc` would close something of the pane's.
    pub(super) fn pane_has_layer(&self) -> bool {
        self.pane.has_layer()
    }

    /// The step shown and its block, when the Steps tab is on a step.
    fn shown_step(&self) -> Option<&Block> {
        let key = self.pane.shown.as_ref().filter(|key| !key.is_page())?;
        self.transcript
            .steps()
            .into_iter()
            .find(|(step, _)| step == key)
            .map(|(_, block)| block)
    }

    /// `↑` `↓` on the Steps tab: scroll the content a row, never past its end.
    fn scroll_by(&mut self, rows: f32, cx: &mut Context<Self>) {
        let scroll = &self.pane.scroll;
        let mut at = scroll.offset();
        let last = scroll.max_offset().y;
        at.y = (at.y - px(rows * row(tokens(cx).size))).clamp(-last, px(0.));
        scroll.set_offset(at);
        cx.notify();
    }

    /// `y`: the shown step's content, as plain text, on the clipboard.
    fn copy_step(&mut self, cx: &mut Context<Self>) {
        let text = if self.pane.shown.as_ref().is_some_and(StepKey::is_page) {
            // A page copies its text, when it holds one.
            Some(self.shown_lines())
                .filter(|lines| !lines.is_empty())
                .map(|lines| {
                    lines
                        .iter()
                        .map(|row| row.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
        } else {
            let link = match self.pane.shown.as_ref() {
                Some(StepKey::Call(call)) => self.transcript.jobs().of(call),
                _ => None,
            };
            self.shown_step()
                .map(|block| detail::content_in(block, link).plain())
        };
        let Some(text) = text else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.pane.notice = Some(("Copied the content".to_string(), false));
        cx.notify();
    }

    /// `/`: the keyboard in the search field, which is always on the toolbar.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.tab != Tab::Steps {
            return;
        }
        self.ensure_find(window, cx);
        if let Some(find) = &self.pane.find {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.pane.notice = None;
        cx.notify();
    }

    /// The search field, made the first time the Steps tab draws it.
    fn ensure_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this step"));
        let events = cx.subscribe_in(
            &input,
            window,
            |ws, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    ws.search_for(query, cx);
                }
                InputEvent::PressEnter { .. } => ws.next_match(cx),
                _ => {
                    let _ = window;
                }
            },
        );
        self.pane.find = Some(Find {
            input,
            search: Search::default(),
            _events: events,
        });
    }

    /// `esc` in the search field: clear it and give the keys back to the
    /// pane, as the sessions' search does. The field stays.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = self.pane.find.as_mut() {
            find.search = Search::default();
            find.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.pane.reveal = None;
        window.focus(&self.pane.focus, cx);
        cx.notify();
    }

    /// Whether the search field holds words.
    fn find_holds_words(&self) -> bool {
        self.pane
            .find
            .as_ref()
            .is_some_and(|find| find.search.query.chars().next().is_some())
    }

    /// Whether the keyboard is in the Steps search field or the Changes
    /// filter: the pane's own keys are the field's then.
    fn find_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        let focused =
            |input: &Entity<InputState>| input.read(cx).focus_handle(cx).is_focused(window);
        self.pane
            .find
            .as_ref()
            .is_some_and(|find| focused(&find.input))
            || self
                .pane
                .filter
                .as_ref()
                .is_some_and(|filter| focused(&filter.input))
    }

    /// The Changes tab's filter, made the first time the tab draws it.
    fn ensure_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.filter.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let events = cx.subscribe_in(&input, window, |ws, input, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                let query = input.read(cx).value().to_string();
                if let Some(filter) = ws.pane.filter.as_mut() {
                    filter.query = query;
                }
                cx.notify();
            }
        });
        self.pane.filter = Some(Filter {
            input,
            query: String::new(),
            _events: events,
        });
    }

    /// `/` on the Changes tab: the keyboard in the filter.
    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_filter(window, cx);
        if let Some(filter) = &self.pane.filter {
            filter.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// `esc` in the filter: clear it and give the keys back to the pane.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = self.pane.filter.as_mut() {
            filter.query.clear();
            filter
                .input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        window.focus(&self.pane.focus, cx);
        cx.notify();
    }

    /// The words the Changes filter holds, if any.
    fn filter_words(&self) -> Option<&str> {
        self.pane
            .filter
            .as_ref()
            .map(|filter| filter.query.trim())
            .filter(|query| !query.is_empty())
    }

    /// The query changed: the first occurrence at or below the top.
    fn search_for(&mut self, query: String, cx: &mut Context<Self>) {
        let rows = self.shown_lines();
        let Some(find) = self.pane.find.as_mut() else {
            return;
        };
        find.search.query = agent::field::Field::new(query);
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        self.pane.reveal = find.search.seek(&found, 0);
        cx.notify();
    }

    /// `enter` in the search field: the next occurrence, the last to the first.
    fn next_match(&mut self, cx: &mut Context<Self>) {
        let rows = self.shown_lines();
        let Some(find) = self.pane.find.as_mut() else {
            return;
        };
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        find.search.advance(found.len());
        self.pane.reveal = found.get(find.search.current).map(|(row, _)| *row);
        cx.notify();
    }

    /// The Steps tab is on a page of the Trace view that holds no text.
    fn page_holds_no_text(&self) -> bool {
        self.pane.shown.as_ref().is_some_and(StepKey::is_page) && self.shown_lines().is_empty()
    }

    /// The rows of the step or page shown, or of the view of its page shown:
    /// what the search looks in and `y` copies.
    #[must_use]
    pub fn pane_lines(&self) -> Rc<Vec<Row>> {
        self.shown_lines()
    }

    /// The lines of the step shown, for the search to look in.
    fn shown_lines(&self) -> Rc<Vec<Row>> {
        self.pane
            .drawn
            .as_ref()
            .map(|drawn| drawn.lines.clone())
            .unwrap_or_default()
    }

    /// The pane's keys, while it has the keyboard and nothing in it is being
    /// typed into.
    pub(super) fn pane_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if self.pane.commit.is_some()
            || self.find_focused(window, cx)
            || modifiers.control
            || modifiers.alt
            || modifiers.platform
        {
            return;
        }
        // The keys typed into the file's search field are the field's, and
        // those pressed in its code the editor's, but `esc`.
        if self.pane.tab == Tab::Files
            && self.file_has_keys(window, cx)
            && (keystroke.key != "escape" || !self.file_editor_has_keys(window, cx))
        {
            return;
        }
        let tab = self.pane.tab;
        let handled = match (tab, keystroke.key.as_str()) {
            // A question of the pane's own run is answered with its safe
            // choice first: nothing runs.
            (_, "escape") if self.pane_run_waits() => {
                self.stop(cx);
                true
            }
            (_, "escape") => {
                self.close_pane_top(window, cx);
                true
            }
            // An image or a file has no steps, no content to search and none
            // to copy: a file's keys are its editor's.
            (Tab::Steps, "left" | "right" | "up" | "down" | "/" | "y") if self.pane.opened() => {
                false
            }
            // A page with no text has nothing to search or copy.
            (Tab::Steps, "/" | "y") if self.page_holds_no_text() => false,
            (Tab::Steps, "left") => {
                self.step_by(false, cx);
                true
            }
            (Tab::Steps, "right") => {
                self.step_by(true, cx);
                true
            }
            (Tab::Steps, "up") => {
                self.scroll_by(-1., cx);
                true
            }
            (Tab::Steps, "down") => {
                self.scroll_by(1., cx);
                true
            }
            (Tab::Steps, "/") => {
                self.open_find(window, cx);
                true
            }
            (Tab::Steps, "y") => {
                self.copy_step(cx);
                true
            }
            (Tab::Files, "left") => {
                self.file_by(false, window, cx);
                true
            }
            (Tab::Files, "right") => {
                self.file_by(true, window, cx);
                true
            }
            (Tab::Files, "/") => {
                self.focus_file_find(window, cx);
                true
            }
            (Tab::Files, "y") => {
                self.copy_file(cx);
                true
            }
            (Tab::Changes, "/") => {
                self.focus_filter(window, cx);
                true
            }
            (Tab::Changes, "up") => {
                self.move_file(false, cx);
                true
            }
            (Tab::Changes, "down") => {
                self.move_file(true, cx);
                true
            }
            (Tab::Changes, "enter") => {
                if self.pane.asking.is_some() {
                    self.revert_asked(cx);
                } else {
                    self.open_chosen(cx);
                }
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }
}

/// The pane, drawn: `beside` the transcript at 480 px, or in its place.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    beside: bool,
) -> impl IntoElement {
    super::transcript::keep_current(ws, cx);
    let t = *tokens(cx);
    let running = ws.conversation.running_calls();
    let tick = ws.ticker().tick();
    let on_steps = ws.pane.tab == Tab::Steps;
    let step_count = ws.walk().len();
    let change_count = ws.pane.rows.len();

    let body: AnyElement = if let Some(shown) = ws.pane.picture.clone().filter(|_| on_steps) {
        picture::tab(ws, &shown, &t, cx)
    } else if ws.pane.tab == Tab::Terminal {
        terminal::tab(ws.pane.terminal.as_ref())
    } else if ws.pane.tab == Tab::Files {
        file::tab(ws, window, &t, cx)
    } else if on_steps {
        steps::tab(ws, &running, tick, &t, window, cx)
    } else {
        changes::tab(ws, window, &t, cx)
    };
    if on_steps && !ws.pane.opened() {
        ws.ensure_find(window, cx);
    } else if ws.pane.tab == Tab::Changes {
        ws.ensure_filter(window, cx);
    } else if !ws.pane.files.is_empty() {
        ws.ensure_file_find(window, cx);
    }
    let toolbar = toolbar(ws, &t, cx);

    v_flex()
        .id("pane")
        .test_support()
        .key_context("Pane")
        .track_focus(&ws.pane.focus)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.pane_key(event, window, cx);
        }))
        // A press anywhere in it gives it the keyboard.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, _, window, cx| {
                if ws.pane.commit.is_none() {
                    window.focus(&ws.pane.focus, cx);
                }
            }),
        )
        .relative()
        .when(beside, |pane| {
            pane.w(px(
                ws.pane_shown_width(window.viewport_size().width.as_f32())
            ))
            .flex_none()
        })
        .when(!beside, |pane| pane.flex_1().min_w_0())
        .h_full()
        .bg(t.sunk)
        .when(beside, |pane| pane.border_l_1().border_color(t.line))
        .slot(Slot::Ui, &t)
        .children(beside.then(|| {
            // The edge: held and dragged, it sets the pane's width; a double
            // click puts it back to its own, as the sidebar's edge does.
            div()
                .id("pane-edge")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(6.))
                .cursor_col_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ws, _, _, cx| {
                        ws.pane.resizing = true;
                        cx.stop_propagation();
                    }),
                )
                .on_double_click(cx.listener(|ws, _, _, cx| ws.set_pane_width(WIDTH, cx)))
                // After `on_double_click`, which is implemented for `Stateful` only.
                .test_support()
        }))
        .child(tabs(
            ws.pane.tab,
            [step_count, change_count, ws.pane.files.len()],
            ws.pane_room(window) - if beside { 1. } else { 0. },
            &t,
            window,
            cx,
        ))
        .children(toolbar)
        .child(body)
}

/// The controls over the step, between the tabs and the step's row: the
/// search field (always there, like the sessions' one), copy, then the previous and the next stop of the walk; `Back to
/// steps` over an image. On the Changes tab: Revert all… and Commit N
/// files…, what is done to every file. An empty tab has nothing to act on.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn toolbar(ws: &mut Workspace, t: &Tokens, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if ws.pane.tab == Tab::Terminal {
        return None;
    }
    if ws.pane.tab == Tab::Files {
        return file_toolbar(ws, t, cx);
    }
    if ws.pane.tab == Tab::Changes {
        let buttons = changes::toolbar_buttons(ws, t, cx);
        return (!buttons.is_empty()).then(|| widgets::toolbar(buttons, t).into_any_element());
    }
    if ws.pane.picture.is_some() {
        let back = widgets::tool_with_words(
            "pane-back",
            Chrome::Back,
            "Back to steps",
            t,
            cx.listener(|ws, _, _, cx| {
                ws.pane.back_to_steps();
                cx.notify();
            }),
        );
        return Some(widgets::toolbar(vec![back], t).into_any_element());
    }
    // Whether there is a stop before and after in the walk, and a text to
    // search and copy: a page of the Trace view may hold none.
    let shown = ws.pane.shown.clone()?;
    let (before, after) = ws.neighbours(&shown);
    let (before, after) = (before.is_some(), after.is_some());
    let text = !shown.is_page() || !ws.shown_lines().is_empty();
    // The field the sessions' search is (`sidebar::search_field`): a search
    // icon and the words in a bordered box; its place among the matches at
    // its end once it holds words. No button opens it: it is always there.
    let field: AnyElement = match ws.pane.find.as_ref().filter(|_| text) {
        Some(find) => {
            let rows = ws.shown_lines();
            let found =
                detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
            let holds_words = find.search.query.chars().next().is_some();
            search_box(
                Named {
                    id: "pane-find",
                    place_id: "pane-place",
                    label: "Search in this step",
                },
                &find.input,
                find.search.query.to_string(),
                holds_words.then(|| find.search.place(found.len())),
                t,
                cx.listener(|ws, _: &Escape, window, cx| ws.close_find(window, cx)),
            )
        }
        None => div().flex_1().into_any_element(),
    };
    let controls = vec![
        field,
        widgets::tool(
            "pane-copy",
            Chrome::Copy,
            "Copy this step",
            text,
            false,
            t,
            cx.listener(|ws, _, _, cx| ws.copy_step(cx)),
        ),
        widgets::tool(
            "pane-previous",
            Chrome::PreviousStep,
            "Previous step",
            before,
            false,
            t,
            cx.listener(|ws, _, _, cx| ws.step_by(false, cx)),
        ),
        widgets::tool(
            "pane-next",
            Chrome::NextStep,
            "Next step",
            after,
            false,
            t,
            cx.listener(|ws, _, _, cx| ws.step_by(true, cx)),
        ),
    ];
    Some(widgets::toolbar(controls, t).into_any_element())
}

/// The Files tab's toolbar, as the Steps tab's: the search field for the
/// file shown, copy it, and the previous and the next file.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn file_toolbar(ws: &Workspace, t: &Tokens, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let at = ws.pane.front?;
    let count = ws.pane.files.len();
    let field: AnyElement = match ws.pane.file_find.as_ref() {
        Some(find) => search_box(
            Named {
                id: "pane-file-find",
                place_id: "pane-file-place",
                label: "Search in this file",
            },
            &find.input,
            find.query.clone(),
            ws.file_place(cx),
            t,
            cx.listener(|ws, _: &Escape, window, cx| ws.close_file_find(window, cx)),
        ),
        None => div().flex_1().into_any_element(),
    };
    let controls = vec![
        field,
        widgets::tool(
            "pane-file-copy",
            Chrome::Copy,
            "Copy this file",
            ws.pane_file_editor().is_some(),
            false,
            t,
            cx.listener(|ws, _, _, cx| ws.copy_file(cx)),
        ),
        widgets::tool(
            "pane-file-previous",
            Chrome::PreviousStep,
            "Previous file",
            at > 0,
            false,
            t,
            cx.listener(|ws, _, window, cx| ws.file_by(false, window, cx)),
        ),
        widgets::tool(
            "pane-file-next",
            Chrome::NextStep,
            "Next file",
            at + 1 < count,
            false,
            t,
            cx.listener(|ws, _, window, cx| ws.file_by(true, window, cx)),
        ),
    ];
    Some(widgets::toolbar(controls, t).into_any_element())
}

/// How much of the tab strip is drawn, the first of these that fits the pane
/// ([`Strip::of`]); the strip gives up one thing at a time, the counts first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strip {
    /// Every label with its count, a tab 12 px in from its words at each side
    /// and 2 px between tabs.
    Whole,
    /// The counts dropped: the labels whole, the same spacing.
    NoCounts,
    /// And the spacing tightened: 8 px in from the words at each side, no gap
    /// between tabs.
    Tight,
    /// And, as the labels are still wider than the pane, each cut short with
    /// an ellipsis, by flex: every label gives up a share of its words as
    /// large as its share of the strip's width, so the longest loses the most.
    Shrunk,
}

/// What the strip is made of, in pixels.
impl Strip {
    /// The pane's rule and padding are the caller's: `room` is what the tabs
    /// have. The widest a tab can be is its label in the strong weight, so a
    /// tab made active does not move the others.
    const GAP: f32 = 2.;
    const COUNT_GAP: f32 = 6.;
    /// What a measured width is short of a laid-out one: text is laid out in
    /// whole pixels, and a strip that is a pixel over cuts a label.
    const SLACK: f32 = 2.;

    /// The tab's padding at each side.
    fn pad(self) -> f32 {
        match self {
            Self::Whole | Self::NoCounts => space::M,
            Self::Tight | Self::Shrunk => space::S,
        }
    }

    /// The gap between tabs.
    fn gap(self) -> f32 {
        match self {
            Self::Whole | Self::NoCounts => Self::GAP,
            Self::Tight | Self::Shrunk => 0.,
        }
    }

    /// Whether the counts are drawn.
    fn counts(self) -> bool {
        self == Self::Whole
    }

    /// How wide the strip is in this form, `tabs` being each label's width
    /// and its count's, if it has one.
    fn width(self, tabs: &[(f32, Option<f32>)]) -> f32 {
        let tab = |(label, count): &(f32, Option<f32>)| {
            let count = count
                .filter(|_| self.counts())
                .map_or(0., |count| Self::COUNT_GAP + count);
            2. * self.pad() + label + count
        };
        tabs.iter().map(tab).sum::<f32>() + self.gap() * tabs.len().saturating_sub(1) as f32
    }

    /// The form of the strip for `tabs` in `room`: the whole, else with no
    /// counts, else tightened, else shrunk. It depends on the measured widths
    /// and the room alone.
    fn of(tabs: &[(f32, Option<f32>)], room: f32) -> Self {
        [Self::Whole, Self::NoCounts, Self::Tight]
            .into_iter()
            .find(|form| form.width(tabs) + Self::SLACK <= room)
            .unwrap_or(Self::Shrunk)
    }
}

/// The four tabs, three with their counts (`counts`: Steps, Changes, Files),
/// in `room` pixels. They give up, in this order as the room narrows, their
/// counts, their spacing, and last their words ([`Strip`]). The strip's Hide
/// Side Panel closes it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn tabs(
    current: Tab,
    counts: [usize; 3],
    room: f32,
    t: &Tokens,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let t = *t;
    let [steps, changes, files] = counts;
    let all: [(&'static str, &'static str, Option<usize>, Tab); 4] = [
        ("tab-steps", "Steps", Some(steps), Tab::Steps),
        ("tab-changes", "Changes", Some(changes), Tab::Changes),
        ("tab-files", "Files", Some(files), Tab::Files),
        ("tab-terminal", "Terminal", None, Tab::Terminal),
    ];
    let measured: Vec<(f32, Option<f32>)> = all
        .iter()
        .map(|(_, label, count, _)| {
            let width = |text: &str, strong| text_width_in(text, Slot::Ui, strong, &t, window, cx);
            (
                width(label, true),
                count.map(|count| width(&count.to_string(), false)),
            )
        })
        .collect();
    // The room the tabs have is the pane less its padding at each side.
    let form = Strip::of(&measured, room - 2. * space::L);
    let tab = |(id, label, count, which): (&'static str, &'static str, Option<usize>, Tab)| {
        let active = current == which;
        h_flex()
            .id(id)
            .test_support()
            .aria_label(label)
            .aria_expanded(active)
            .when_some(count, |tab, count| tab.aria_value(count.to_string()))
            // Shrinks, its label cut with an ellipsis, only in the last form,
            // when even the labels are wider than the pane.
            .min_w_0()
            .gap(px(Strip::COUNT_GAP))
            .px(px(form.pad()))
            .py(px(space::S))
            .mb(px(-1.))
            .cursor_pointer()
            .border_b_2()
            .border_color(if active { t.accent } else { t.sunk })
            .slot(Slot::Ui, &t)
            .text_color(if active { t.text } else { t.muted })
            .emphasis(active)
            .on_click(cx.listener(move |ws, _, window, cx| match which {
                Tab::Steps => {
                    ws.pane.back_to_steps();
                    ws.open_pane(Tab::Steps, window, cx);
                }
                Tab::Changes | Tab::Files | Tab::Terminal => ws.open_pane(which, window, cx),
            }))
            .child(div().min_w_0().truncate().child(label))
            .children(count.filter(|_| form.counts()).map(|count| {
                div()
                    .flex_none()
                    .text_color(t.hint)
                    .regular()
                    .child(count.to_string())
            }))
    };
    h_flex()
        .id("pane-tabs")
        .flex_none()
        .items_end()
        .gap(px(form.gap()))
        .px(px(space::L))
        .pt(px(space::S))
        .border_b_1()
        .border_color(t.line)
        .children(all.map(tab))
}

/// A line of muted words in the pane's body: an empty tab says why.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn empty(words: impl Into<SharedString>, t: &Tokens) -> AnyElement {
    div()
        .id("pane-empty")
        .test_support()
        .px(px(16.))
        .py(px(16.))
        .text_color(t.muted)
        .child(words.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps, Changes, Files and Terminal at the largest text size (the `Ui`
    /// slot is 16 px then): the labels in Inter Medium as the font's own
    /// advances give them, the counts of one digit.
    fn narrow_tabs() -> [(f32, Option<f32>); 4] {
        [
            (43.7, Some(9.)),
            (67.9, Some(9.)),
            (35.5, Some(9.)),
            (67., None),
        ]
    }

    #[test]
    fn the_strip_gives_up_its_counts_then_its_spacing_then_its_words() {
        let tabs = narrow_tabs();
        let whole = Strip::Whole.width(&tabs);
        let no_counts = Strip::NoCounts.width(&tabs);
        let tight = Strip::Tight.width(&tabs);
        assert!(whole > no_counts && no_counts > tight);
        assert_eq!(Strip::of(&tabs, 480. - 33.), Strip::Whole);
        assert_eq!(Strip::of(&tabs, whole + Strip::SLACK), Strip::Whole);
        assert_eq!(
            Strip::of(&tabs, whole + Strip::SLACK - 0.5),
            Strip::NoCounts
        );
        assert_eq!(Strip::of(&tabs, no_counts + Strip::SLACK), Strip::NoCounts);
        assert_eq!(
            Strip::of(&tabs, no_counts + Strip::SLACK - 0.5),
            Strip::Tight
        );
        assert_eq!(Strip::of(&tabs, tight + Strip::SLACK), Strip::Tight);
        assert_eq!(Strip::of(&tabs, tight + Strip::SLACK - 0.5), Strip::Shrunk);
        // The labels cut short only when nothing else is left to give.
        assert_eq!(Strip::of(&tabs, 0.), Strip::Shrunk);
    }

    #[test]
    fn the_narrow_pane_at_the_largest_text_keeps_its_four_labels_whole() {
        // 320 px less the rule and the padding at each side.
        let room = 320. - 1. - 2. * space::L;
        assert_eq!(Strip::of(&narrow_tabs(), room), Strip::Tight);
    }

    #[test]
    fn a_step_is_known_by_its_call_or_its_place() {
        let call = Block::ToolCall {
            call_id: "c1".to_string(),
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::None,
            },
            args: serde_json::json!({}),
            status: agent::turn::ToolStatus::Done,
            result: None,
            progress: agent::turn::Progress::default(),
            elapsed_ms: None,
        };
        let thought = Block::Thinking {
            text: "hm".to_string(),
            elapsed_ms: None,
        };
        let keys: Vec<StepKey> = agent::turn::trace::steps_of(2, [&thought, &call, &call])
            .into_iter()
            .map(|(_, step, _)| StepKey::of_ref(step))
            .collect();
        let call_of = |nth| {
            StepKey::Call(agent::turn::trace::CallRef {
                turn: 2,
                id: "c1".to_string(),
                nth,
            })
        };
        // A call given its id again in the same turn is another call.
        assert_eq!(keys, [StepKey::Block(2, 0), call_of(0), call_of(1)]);
    }
}
