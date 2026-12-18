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
//! window's changes. What the pane asks of the agent lives in `actions`, and
//! its tab strip and the toolbar under it in `tabs`.

mod actions;
mod changes;
pub(super) mod commit;
mod file;
mod page;
mod picture;
mod sections;
mod step_key;
mod steps;
mod tabs;
mod terminal;
mod walk;
mod widgets;

pub use file::{read, split_line, Read, ShownFile, MOST_BYTES, MOST_LINES};
pub(super) use page::{fact_rows, kind_word};
pub use step_key::StepKey;
pub(in crate::views) use walk::{Choosing, Showing};
pub(super) use widgets::{search_box, Named};

use std::cell::RefCell;
use std::rc::Rc;

use agent::turn::detail::{self, DetailRow, Search};
use agent::turn::Block;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    ScrollHandle, SharedString, Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::transcript::DiffBlock;
use super::SessionView;
use crate::keymap::{self, KeyName, PaneKey};
use crate::pictures::Picture;
use crate::theme::{tokens, TextRole, TextSize, Tokens, Type as _};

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
    TextRole::Ui.line_at(size)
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

/// The step shown, drawn: its lines, and its diff when it is one.
struct DrawnStep {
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
    lines: Rc<Vec<DetailRow>>,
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

/// The pane's edge: how wide it was dragged to, and whether the edge is
/// held.
pub(super) struct PaneEdge {
    /// How wide it is beside the transcript.
    width: f32,
    /// The edge is being dragged.
    resizing: bool,
}

impl Default for PaneEdge {
    fn default() -> Self {
        Self {
            width: WIDTH,
            resizing: false,
        }
    }
}

impl PaneEdge {
    /// The width it was dragged to.
    const fn width(&self) -> f32 {
        self.width
    }

    /// How wide it is drawn with `room` beside it: the width it was dragged
    /// to, at most `room`, never under its least.
    fn shown_width(&self, room: f32) -> f32 {
        self.width.min(room).max(WIDTH_RANGE.0)
    }

    /// Take `width`, within what it may be; whether it changed.
    fn set_width(&mut self, width: f32) -> bool {
        let width = width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1);
        if (self.width - width).abs() > 0.5 {
            self.width = width;
            return true;
        }
        false
    }

    /// Whether the edge is held and dragged.
    const fn is_resizing(&self) -> bool {
        self.resizing
    }

    /// The edge is held.
    const fn hold(&mut self) {
        self.resizing = true;
    }

    /// The edge is let go; whether it was held.
    const fn let_go(&mut self) -> bool {
        std::mem::replace(&mut self.resizing, false)
    }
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
    drawn: Option<DrawnStep>,
    /// The Changes tab: its rows, the file chosen, the diffs open, its menu,
    /// question and commit dialog, and the revert or commit with the agent
    /// (see [`actions`]).
    changes: actions::Changes,
    /// Its width beside the transcript, and its edge held.
    edge: PaneEdge,
    /// It takes the session's place, transcript and composer both.
    wide: bool,
    /// The image of a message the Steps tab shows in place of a step.
    picture: Option<Picture>,
    /// The files of the workspace open in the pane, a tab each after
    /// Changes, and the Files tab's search (see [`file`]).
    files: file::OpenFiles,
    /// The traces and the page views the Steps tab read, and the view of a
    /// page of each kind (see [`page`]).
    pages: page::PageReads,
    /// The walk previous and next go along, as last read.
    walked: walk::Walked,
    /// The sections folded, the lists shown whole and the tools open, kept
    /// from one step to the next.
    sections: sections::Folds,
    /// Where the sections over a step or a page are scrolled to.
    upper_scroll: ScrollHandle,
    /// The Terminal tab's shell, made the first time the tab is shown and
    /// kept (running, in the background) until the session closes.
    terminal: Option<Entity<terminal::Terminal>>,
}

impl Pane {
    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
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
            changes: actions::Changes::default(),
            edge: PaneEdge::default(),
            wide: false,
            picture: None,
            files: file::OpenFiles::default(),
            pages: page::PageReads::default(),
            walked: walk::Walked::default(),
            sections: sections::Folds::default(),
            upper_scroll: ScrollHandle::new(),
            terminal: None,
        }
    }

    /// Follow the session's record again (`follow_changes`), as a session
    /// boundary ended the watch.
    pub(in crate::views) fn unfollow(&mut self) {
        self.changes.unfollow();
    }

    /// The step the transcript marks as open in the pane.
    pub(in crate::views) fn shown_key(&self) -> Option<StepKey> {
        (self.open && self.tab == Tab::Steps && !self.opened())
            .then(|| self.shown.clone())
            .flatten()
    }

    /// Something in the pane takes `esc` before the pane itself does.
    fn has_layer(&self) -> bool {
        self.changes.has_layer()
            || self
                .find
                .as_ref()
                .is_some_and(|find| find.search.query.chars().next().is_some())
            || self.open
    }

    /// The Steps tab shows `picture` in place of a step.
    fn show_picture(&mut self, picture: Picture) {
        self.picture = Some(picture);
        self.find = None;
    }

    /// Leave an image for the steps.
    pub(super) fn back_to_steps(&mut self) {
        self.picture = None;
    }

    /// The Steps tab shows an image in place of a step.
    pub(super) fn opened(&self) -> bool {
        self.picture.is_some()
    }

    /// Forget everything about the conversation that was cleared.
    pub(in crate::views) fn reset(&mut self) {
        self.shown = None;
        self.pages.reset();
        self.walked = walk::Walked::default();
        self.back_to_steps();
        self.files.clear();
        self.drawn = None;
        self.find = None;
        self.changes.reset();
        self.notice = None;
    }

    /// `key` is what the Steps tab shows next, from its top.
    fn choose_step(&mut self, key: StepKey) {
        self.back_to_steps();
        self.shown = Some(key);
        self.scroll = ScrollHandle::new();
        self.find = None;
    }

    /// `↑` `↓` on the Steps tab: scroll the content a row, never past its end.
    fn scroll_by(&mut self, rows: f32, cx: &mut Context<SessionView>) {
        let scroll = &self.scroll;
        let mut at = scroll.offset();
        let last = scroll.max_offset().y;
        at.y = (at.y - px(rows * row(tokens(cx).size))).clamp(-last, px(0.));
        scroll.set_offset(at);
        cx.notify();
    }

    /// `/`: the keyboard in the search field, which is always on the toolbar.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.tab != Tab::Steps {
            return;
        }
        self.ensure_find(window, cx);
        if let Some(find) = &self.find {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.notice = None;
        cx.notify();
    }

    /// The search field, made the first time the Steps tab draws it.
    fn ensure_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this step"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    session_view.pane.search_for(query, cx);
                }
                InputEvent::PressEnter { .. } => session_view.pane.next_match(cx),
                _ => {
                    let _ = window;
                }
            },
        );
        self.find = Some(Find {
            input,
            search: Search::default(),
            _events: events,
        });
    }

    /// `esc` in the search field: clear it and give the keys back to the
    /// pane, as the sessions' search does. The field stays.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if let Some(find) = self.find.as_mut() {
            find.search = Search::default();
            find.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.reveal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether the search field holds words.
    fn find_holds_words(&self) -> bool {
        self.find
            .as_ref()
            .is_some_and(|find| find.search.query.chars().next().is_some())
    }

    /// Whether the keyboard is in the Steps search field or the Changes
    /// filter: the pane's own keys are the field's then.
    fn find_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        let focused =
            |input: &Entity<InputState>| input.read(cx).focus_handle(cx).is_focused(window);
        self.find.as_ref().is_some_and(|find| focused(&find.input))
            || self
                .filter
                .as_ref()
                .is_some_and(|filter| focused(&filter.input))
    }

    /// The Changes tab's filter, made the first time the tab draws it.
    fn ensure_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.filter.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let query = input.read(cx).value().to_string();
                    if let Some(filter) = session_view.pane.filter.as_mut() {
                        filter.query = query;
                    }
                    cx.notify();
                }
            },
        );
        self.filter = Some(Filter {
            input,
            query: String::new(),
            _events: events,
        });
    }

    /// `/` on the Changes tab: the keyboard in the filter.
    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        self.ensure_filter(window, cx);
        if let Some(filter) = &self.filter {
            filter.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// `esc` in the filter: clear it and give the keys back to the pane.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if let Some(filter) = self.filter.as_mut() {
            filter.query.clear();
            filter
                .input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The words the Changes filter holds, if any.
    fn filter_words(&self) -> Option<&str> {
        self.filter
            .as_ref()
            .map(|filter| filter.query.trim())
            .filter(|query| !query.is_empty())
    }

    /// The query changed: the first occurrence at or below the top.
    fn search_for(&mut self, query: String, cx: &mut Context<SessionView>) {
        let rows = self.shown_lines();
        let Some(find) = self.find.as_mut() else {
            return;
        };
        find.search.query = agent::field::TextField::new(query);
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        self.reveal = find.search.seek(&found, 0);
        cx.notify();
    }

    /// `enter` in the search field: the next occurrence, the last to the first.
    fn next_match(&mut self, cx: &mut Context<SessionView>) {
        let rows = self.shown_lines();
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        find.search.advance(found.len());
        self.reveal = found.get(find.search.current).map(|(row, _)| *row);
        cx.notify();
    }

    /// The Steps tab is on a page of the Trace view that holds no text.
    fn page_holds_no_text(&self) -> bool {
        self.shown.as_ref().is_some_and(StepKey::is_page) && self.shown_lines().is_empty()
    }

    /// The lines of the step shown, for the search to look in.
    fn shown_lines(&self) -> Rc<Vec<DetailRow>> {
        self.drawn
            .as_ref()
            .map(|drawn| drawn.lines.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
impl Pane {
    /// The step or page drawn, by its key, its block and its page's view:
    /// what a frame writes, for a pin.
    pub(in crate::views) fn drawn_at(
        &self,
    ) -> Option<(StepKey, usize, Option<agent::turn::trace::PageTab>)> {
        self.drawn
            .as_ref()
            .map(|drawn| (drawn.key.clone(), drawn.block, drawn.tab))
    }

    /// Which of the toolbars' fields were made: the Steps search, the
    /// Changes filter and the Files search.
    pub(in crate::views) fn fields_made(&self) -> [bool; 3] {
        [
            self.find.is_some(),
            self.filter.is_some(),
            self.files.find().is_some(),
        ]
    }

    /// The turns the page reads keep, each with the address of its read.
    pub(in crate::views) fn traced(&self) -> Vec<(usize, usize)> {
        self.pages.traced()
    }

    /// How far the front file is in bringing its line into view.
    pub(in crate::views) fn file_reveal(&self) -> Option<String> {
        self.files.front_reveal()
    }

    /// What the commit dialog says is wrong, when it is open and says so.
    pub(in crate::views) fn commit_error(&self) -> Option<String> {
        self.changes.commit()?.error.clone()
    }

    /// The Steps search: the line it brings into view and the occurrence
    /// it is on.
    pub(in crate::views) fn found(&self) -> (Option<usize>, Option<usize>) {
        (
            self.reveal,
            self.find.as_ref().map(|find| find.search.current),
        )
    }
}

impl SessionView {
    /// A revert or a commit of the pane's waits on a question: `esc` and Stop
    /// cancel it (`AgentOp::Cancel` answers it `Denied`, nothing runs).
    pub(in crate::views) fn pane_run_waits(&self) -> bool {
        self.pane.changes.is_busy() && self.conversation.waiting.is_some()
    }

    /// The width the pane was dragged to: what the window keeps.
    #[must_use]
    pub fn pane_width(&self) -> f32 {
        self.pane.edge.width()
    }

    /// How wide the pane is drawn beside the transcript in a window of
    /// `viewport`: the width it was dragged to, less what the transcript
    /// needs for its least beside a sidebar widened while this pane was
    /// closed or in another session; never under the pane's own least.
    #[must_use]
    pub fn pane_shown_width(&self, viewport: f32) -> f32 {
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.pane.edge.shown_width(room)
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
        if self.pane.edge.set_width(width) {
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
        if !self.pane.edge.is_resizing() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.pane.edge.let_go();
            return;
        }
        let viewport = window.viewport_size().width.as_f32();
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.set_pane_width((viewport - event.position.x.as_f32()).min(room), cx);
    }

    /// Whether the pane's edge is held and dragged.
    pub(in crate::views) const fn pane_resizing(&self) -> bool {
        self.pane.edge.is_resizing()
    }

    /// The pointer was let go: the edge is dropped.
    pub(super) fn drop_pane_edge(&mut self, cx: &mut Context<Self>) {
        if self.pane.edge.let_go() {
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

    /// Whether the pane is drawn beside the centre column: open and not
    /// expanded, at every window width (the narrowest window holds the
    /// transcript's least and the pane's). Expanded (the strip's Expand Side
    /// Panel), an open pane takes the column's place, its composer's too.
    #[must_use]
    pub fn pane_beside(&self) -> bool {
        self.pane_open() && !self.pane_expanded()
    }

    /// How wide the centre column is in a window `viewport` wide: what is
    /// right of the sidebar, less the pane when it is beside. Where the pane
    /// replaces the column, it is the column. The running line spans it.
    #[must_use]
    pub fn column_width(&self, viewport: f32) -> f32 {
        let content = (viewport - self.sidebar_width()).max(0.);
        if self.pane_beside() {
            (content - self.pane_shown_width(viewport)).max(0.)
        } else {
            content
        }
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

    /// A click on a thumbnail: the pane on that image.
    pub(in crate::views) fn open_picture(
        &mut self,
        picture: Picture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_pane(Tab::Steps, window, cx);
        self.pane.show_picture(picture);
        cx.notify();
    }

    /// The image the pane shows, if it is on one.
    #[must_use]
    pub fn pane_picture(&self) -> Option<&Picture> {
        self.pane.picture.as_ref().filter(|_| self.pane.open)
    }

    /// The pane's reads of the trace, and what they read: the conversation,
    /// the Trace view's plane while the Trace view is shown and the plane has
    /// read the conversation as it is now, the revision and the tick.
    fn page_reads(&mut self) -> (&mut page::PageReads, page::PageSource<'_>) {
        let plane = (self.view() == super::CentreColumn::Trace && self.trace.is_current())
            .then_some(&self.trace);
        let source = page::PageSource::new(
            &self.conversation,
            plane,
            self.transcript.revision(),
            self.ticker().tick(),
        );
        (&mut self.pane.pages, source)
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
        if self.view() == super::CentreColumn::Trace && self.trace_has_keys_to_take() {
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
        self.pane.changes.close_asking();
        self.pane.changes.close_menu();
        self.pane.changes.close_commit();
        cx.notify();
    }

    /// Take away the pane's commit dialog or question, as `esc` does, and
    /// leave the keyboard where it is: the window's sheet opens over them.
    pub(in crate::views) fn close_pane_dialog_keeping_focus(&mut self, cx: &mut Context<Self>) {
        if self.pane.changes.close_commit()
            || self.pane.changes.close_asking()
            || self.pane.changes.close_menu()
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
        let changes = &mut self.pane.changes;
        if changes.close_menu() || changes.close_commit() || changes.close_asking() {
            window.focus(&self.pane.focus, cx);
            cx.notify();
        } else if self.pane.tab == Tab::Changes
            && (self.pane.filter_words().is_some() || self.pane.find_focused(window, cx))
        {
            self.pane.clear_filter(window, cx);
        } else if self.pane.tab == Tab::Steps
            && (self.pane.find_holds_words() || self.pane.find_focused(window, cx))
        {
            self.pane.close_find(window, cx);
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

    /// `y`: the shown step's content, as plain text, on the clipboard.
    fn copy_step(&mut self, cx: &mut Context<Self>) {
        let text = if self.pane.shown.as_ref().is_some_and(StepKey::is_page) {
            // A page copies its text, when it holds one.
            Some(self.pane.shown_lines())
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

    /// The rows of the step or page shown, or of the view of its page shown:
    /// what the search looks in and `y` copies.
    #[must_use]
    pub fn pane_lines(&self) -> Rc<Vec<DetailRow>> {
        self.pane.shown_lines()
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
        if self.pane.changes.commit().is_some()
            || self.pane.find_focused(window, cx)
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
            && (!KeyName::Escape.is(keystroke) || !self.file_editor_has_keys(window, cx))
        {
            return;
        }
        let Some(key) = keymap::pane_key(keystroke) else {
            return;
        };
        let tab = self.pane.tab;
        let handled = match (tab, key) {
            // A question of the pane's own run is answered with its safe
            // choice first: nothing runs.
            (_, PaneKey::Escape) if self.pane_run_waits() => {
                self.stop(cx);
                true
            }
            (_, PaneKey::Escape) => {
                self.close_pane_top(window, cx);
                true
            }
            // An image or a file has no steps, no content to search and none
            // to copy: a file's keys are its editor's.
            (
                Tab::Steps,
                PaneKey::Left
                | PaneKey::Right
                | PaneKey::Up
                | PaneKey::Down
                | PaneKey::Find
                | PaneKey::Copy,
            ) if self.pane.opened() => false,
            // A page with no text has nothing to search or copy.
            (Tab::Steps, PaneKey::Find | PaneKey::Copy) if self.pane.page_holds_no_text() => false,
            (Tab::Steps, PaneKey::Left) => {
                self.step_by(false, cx);
                true
            }
            (Tab::Steps, PaneKey::Right) => {
                self.step_by(true, cx);
                true
            }
            (Tab::Steps, PaneKey::Up) => {
                self.pane.scroll_by(-1., cx);
                true
            }
            (Tab::Steps, PaneKey::Down) => {
                self.pane.scroll_by(1., cx);
                true
            }
            (Tab::Steps, PaneKey::Find) => {
                self.pane.open_find(window, cx);
                true
            }
            (Tab::Steps, PaneKey::Copy) => {
                self.copy_step(cx);
                true
            }
            (Tab::Files, PaneKey::Left) => {
                self.file_by(false, window, cx);
                true
            }
            (Tab::Files, PaneKey::Right) => {
                self.file_by(true, window, cx);
                true
            }
            (Tab::Files, PaneKey::Find) => {
                self.focus_file_find(window, cx);
                true
            }
            (Tab::Files, PaneKey::Copy) => {
                self.copy_file(cx);
                true
            }
            (Tab::Changes, PaneKey::Find) => {
                self.pane.focus_filter(window, cx);
                true
            }
            (Tab::Changes, PaneKey::Up) => {
                self.move_file(false, cx);
                true
            }
            (Tab::Changes, PaneKey::Down) => {
                self.move_file(true, cx);
                true
            }
            (Tab::Changes, PaneKey::Enter) => {
                if self.pane.changes.asking().is_some() {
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
pub(super) fn render(
    session_view: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
    beside: bool,
) -> impl IntoElement {
    super::transcript::keep_current(session_view, cx);
    let tokens = *tokens(cx);
    let running = session_view.conversation.running_calls();
    let tick = session_view.ticker().tick();
    let on_steps = session_view.pane.tab == Tab::Steps;
    let step_count = session_view.walk().len();
    let change_count = session_view.pane.changes.rows().len();

    let body: AnyElement =
        if let Some(shown) = session_view.pane.picture.clone().filter(|_| on_steps) {
            picture::tab(session_view, &shown, &tokens, cx)
        } else if session_view.pane.tab == Tab::Terminal {
            terminal::tab(session_view.pane.terminal.as_ref())
        } else if session_view.pane.tab == Tab::Files {
            file::tab(session_view, window, &tokens, cx)
        } else if on_steps {
            steps::tab(session_view, &running, tick, &tokens, window, cx)
        } else {
            changes::tab(session_view, window, &tokens, cx)
        };
    if on_steps && !session_view.pane.opened() {
        session_view.pane.ensure_find(window, cx);
    } else if session_view.pane.tab == Tab::Changes {
        session_view.pane.ensure_filter(window, cx);
    } else if !session_view.pane.files.is_empty() {
        session_view.ensure_file_find(window, cx);
    }
    // The stops before and after the step shown, for the toolbar's previous
    // and next: the walk is read here, before the toolbar draws.
    let around = session_view
        .pane
        .shown
        .clone()
        .filter(|_| session_view.pane.tab == Tab::Steps && session_view.pane.picture.is_none())
        .map(|shown| {
            let (before, after) = session_view.neighbours(&shown);
            (before.is_some(), after.is_some())
        });
    let toolbar = tabs::toolbar(session_view, around, &tokens, cx);

    v_flex()
        .id("pane")
        .test_support()
        .key_context("Pane")
        .track_focus(&session_view.pane.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.pane_key(event, window, cx);
            }),
        )
        // A press anywhere in it gives it the keyboard.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|session_view, _, window, cx| {
                if session_view.pane.changes.commit().is_none() {
                    window.focus(&session_view.pane.focus, cx);
                }
            }),
        )
        .relative()
        .when(beside, |pane| {
            pane.w(px(
                session_view.pane_shown_width(window.viewport_size().width.as_f32())
            ))
            .flex_none()
        })
        .when(!beside, |pane| pane.flex_1().min_w_0())
        .h_full()
        .bg(tokens.sunk)
        .when(beside, |pane| pane.border_l_1().border_color(tokens.line))
        .slot(TextRole::Ui, &tokens)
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
                    cx.listener(|session_view, _, _, cx| {
                        session_view.pane.edge.hold();
                        cx.stop_propagation();
                    }),
                )
                .on_double_click(
                    cx.listener(|session_view, _, _, cx| session_view.set_pane_width(WIDTH, cx)),
                )
                // After `on_double_click`, which is implemented for `Stateful` only.
                .test_support()
        }))
        .child(tabs::tabs(
            session_view.pane.tab,
            [step_count, change_count, session_view.pane.files.len()],
            session_view.pane_room(window) - if beside { 1. } else { 0. },
            &tokens,
            window,
            cx,
        ))
        .children(toolbar)
        .child(body)
}

/// A line of muted words in the pane's body: an empty tab says why.
pub(super) fn empty(words: impl Into<SharedString>, tokens: &Tokens) -> AnyElement {
    div()
        .id("pane-empty")
        .test_support()
        .px(px(16.))
        .py(px(16.))
        .text_color(tokens.muted)
        .child(words.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The edge keeps a width within its range, says when it moved, and is
    /// let go once.
    #[test]
    fn the_edge_keeps_its_width_in_range_and_is_let_go_once() {
        let mut edge = PaneEdge::default();
        assert!(!edge.set_width(WIDTH + 0.4), "under half a pixel");
        assert!(edge.set_width(10_000.));
        assert!((edge.width() - WIDTH_RANGE.1).abs() < f32::EPSILON);
        assert!((edge.shown_width(400.) - 400.).abs() < f32::EPSILON);
        assert!((edge.shown_width(0.) - WIDTH_RANGE.0).abs() < f32::EPSILON);
        edge.hold();
        assert!(edge.is_resizing() && edge.let_go() && !edge.let_go());
    }
}
