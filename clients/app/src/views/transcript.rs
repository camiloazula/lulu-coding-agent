//! The transcript (`app.md` §9.4): a virtual list of rows over the turn
//! reducer's turns (`agent::turn::Transcript::turns`). A turn is your message
//! in a bubble at the column's right, its work, its answer as Markdown and its
//! footer, each its own row, so that two thousand steps cost the few rows in
//! view; the work of a finished turn is one row until a click opens it in
//! place (the last turn's too, unless it ended in a problem). The list follows what streams in while the reader
//! is at the end, and a button brings back one who scrolled up. Under it, the
//! live area (`live`).
//!
//! Content starts where the composer's box does, and is held to the same
//! centred measure (`super::column::column_side`, `app.md` §15 "The column"): the
//! composer's side margin (`COLUMN_MARGIN`) in a narrow column, and ends at
//! the turn rail's gutter (`rail::RailMetrics::gutter`) at the most, so no dot of
//! the rail lands on a row's words, at every window width.

mod button;
mod cards;
mod diff;
mod frame;
mod images;
mod live;
mod plan;
mod prose;
mod scroller;
mod step;
mod turn;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use agent::turn::trace::CallRef;
use agent::turn::Block;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, ClickEvent, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

pub(in crate::views) use self::button::{icon_button, open_in_editor, openable};
pub(in crate::views) use self::cards::card_button::{pill, pill_off};
use self::diff::Edits;
pub(in crate::views) use self::diff::{
    language_of, render as render_diff, DiffBlock, DiffRow, Marks,
};
use self::frame::TranscriptFrame;
use self::plan::{Opened, PlanRow, RowId};
use self::prose::Linked;
use self::scroller::Scroller;
pub use self::scroller::ScrollerState;
use super::pane::StepKey;
use super::{rail, rail::RailShown, SessionView};
use crate::conversation::Conversation;
use crate::icons::Glyph;
use crate::pictures::{Picture, Pictures};
use crate::theme::{self, tokens, TextSize, Tokens};

/// What the transcript remembers between frames: its list, the reducer's
/// turns as the list reads them, the rows, and what the person opened.
pub struct TranscriptState {
    list: Entity<ScrollerState>,
    /// The text size and the face the list's rows were last measured at: a
    /// row's height depends on both, and the list keeps the heights it
    /// measured until it is told otherwise.
    measured: Option<(TextSize, SharedString)>,
    frame: Rc<TranscriptFrame>,
    rows: Rc<Vec<PlanRow>>,
    opened: Rc<Opened>,
    edits: Rc<RefCell<Edits>>,
    /// Each answer's text with its file spans made links, by turn and block,
    /// for the stamp of the text it was made from: made once when the text
    /// changes, never while drawing (it asks the file system).
    linked: Rc<HashMap<(usize, usize), (u64, Linked)>>,
    /// Files found to be files of the workspace, for `linked`.
    known_files: HashSet<String>,
    /// The cards of the live area: the question, the `!cmd` runs, the aside.
    cards: cards::Cards,
    /// The conversation or what is open changed: read the turns again
    /// before the next frame.
    stale: bool,
    /// How many times the conversation moved on: what reads it once per
    /// change (the pane's facts) keys on it.
    revision: u64,
    /// A turn to bring into view once the rows are planned (a search hit
    /// opened at its turn).
    reveal: Option<usize>,
    /// A turn whose work a scripted window opens where the reader is, with
    /// no scroll to it ([`Self::unfold_turn`]).
    unfold: Option<usize>,
    /// The images the turns' messages carried, decoded for their thumbnails
    /// and for the pane.
    pictures: Entity<Pictures>,
    /// The part whose copy control was just pressed, by its key: it shows a
    /// tick for a moment (`button::Copier`).
    copied: Option<SharedString>,
}

impl TranscriptState {
    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
        let pictures = crate::pictures::shared(cx);
        // A decode that ends draws the window again.
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self {
            list: cx.new(|cx| ScrollerState::new(0, cx)),
            measured: None,
            frame: Rc::new(TranscriptFrame::default()),
            rows: Rc::new(Vec::new()),
            opened: Rc::new(Opened::default()),
            edits: Rc::new(RefCell::new(Edits::new())),
            linked: Rc::new(HashMap::new()),
            known_files: HashSet::new(),
            cards: cards::Cards::new(cx),
            stale: true,
            revision: 0,
            reveal: None,
            unfold: None,
            pictures,
            copied: None,
        }
    }

    /// The rows are about to be drawn at `size` in the face `family`: when
    /// either is not what they were last measured at, every row is measured
    /// again: the list keeps the height of a row it has measured, and keeps
    /// the reader's place in the row at its top as pixels, where the row's
    /// height has changed.
    fn measured_at(&mut self, size: TextSize, family: SharedString, cx: &mut Context<SessionView>) {
        let now = (size, family);
        if self.measured.as_ref() == Some(&now) {
            return;
        }
        // The first frame measures everything anyway.
        if self.measured.replace(now).is_some() {
            self.list.update(cx, ScrollerState::remeasure);
        }
    }

    /// The text size the rows were last measured at, for a pin.
    #[cfg(test)]
    pub(in crate::views) fn measured_size(&self) -> Option<TextSize> {
        self.measured.as_ref().map(|(size, _)| *size)
    }

    /// The images of the conversation, decoded.
    pub(in crate::views) fn pictures(&self) -> &Entity<Pictures> {
        &self.pictures
    }

    /// Whether a card holds the live area (a `!cmd`, an aside), so the
    /// session is not the empty one.
    pub fn has_cards(&self) -> bool {
        self.cards.is_up()
    }

    /// How many times the conversation has moved on.
    pub(in crate::views) const fn revision(&self) -> u64 {
        self.revision
    }

    /// The conversation moved on: read its turns again before the next frame.
    pub(super) fn touch(&mut self) {
        self.stale = true;
        self.revision += 1;
    }

    /// A new conversation: nothing read, opened or linked before belongs to
    /// it.
    pub(super) fn reset(&mut self) {
        self.frame = Rc::new(TranscriptFrame::default());
        self.opened = Rc::new(Opened::default());
        self.edits.borrow_mut().clear();
        self.linked = Rc::new(HashMap::new());
        self.cards.reset();
        self.stale = true;
        self.revision += 1;
        self.reveal = None;
        self.unfold = None;
    }

    /// Bring turn `at` into view, its work open, at the next frame: a search
    /// hit opens its session at the turn that holds it.
    pub fn reveal_turn(&mut self, at: usize) {
        self.reveal = Some(at);
        self.stale = true;
    }

    /// The list's scroll state: whether the reader follows the end, whether
    /// they scrolled up.
    pub fn list(&self) -> &Entity<ScrollerState> {
        &self.list
    }

    /// How many rows the list shows now.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Read the turns again if anything changed, and tell the list which of
    /// its rows are new or show something else.
    fn sync(
        &mut self,
        conversation: &Conversation,
        workspace: &Path,
        notices: usize,
        cx: &mut Context<SessionView>,
    ) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let turns = conversation.turns();
        Rc::make_mut(&mut self.frame).sync(&turns);
        drop(turns);
        // A search hit opens the work of the turn that holds it, if that
        // folds: read against the turns as they are now, so a turn that does
        // not fold (one still running, or the last that ended in a problem)
        // is not remembered as opened.
        let reveal = self.reveal.take();
        for turn in reveal.into_iter().chain(self.unfold.take()) {
            Rc::make_mut(&mut self.opened).reveal(&self.frame, turn);
        }
        self.link_answers(workspace);
        let rows = plan::plan(&self.frame, notices, &self.opened);
        let change = plan::change(&self.rows, &rows);
        self.rows = Rc::new(rows);
        self.list.update(cx, |list, cx| {
            // Last first, so the runs before each are where the old list had
            // them.
            for (old, count) in change.splices.into_iter().rev() {
                list.splice(old, count, cx);
            }
            for at in change.remeasure {
                list.remeasure_items(at..at + 1, cx);
            }
        });
        if let Some(turn) = reveal {
            if let Some(first) = self.first_row_of(turn) {
                self.list.update(cx, |list, cx| {
                    list.scroll_to_item(first, cx);
                });
            }
        }
    }

    /// The first row of turn `turn` (from 0), as the rows were last planned.
    fn first_row_of(&self, turn: usize) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| turn_of(row.place) == Some(turn))
    }

    /// Scroll to turn `turn`'s first row, its message, and stop following the
    /// end: the turn rail's press. Nothing is opened.
    pub(in crate::views) fn go_to_turn(&self, turn: usize, cx: &mut Context<SessionView>) {
        if let Some(first) = self.first_row_of(turn) {
            self.list
                .update(cx, |list, cx| list.scroll_to_item(first, cx));
        }
    }

    /// Which turn holds the middle of what the list shows, and which turns
    /// it shows (`rail::Seen`), read from where the reader is and the heights
    /// the list measured; with what says where the reader is (`rail::ReadingSpot`).
    /// What the turn rail marks in the conversation.
    pub(in crate::views) fn rail_seen(&self, cx: &App) -> (Option<rail::Seen>, rail::ReadingSpot) {
        seen_in(self.list.read(cx), &self.rows)
    }

    /// [`Self::rail_seen`] again once the list is laid out: what the rail
    /// checks its marks by, after the list placed its rows in the frame.
    pub(in crate::views) fn rail_recheck(&self) -> rail::Recheck {
        let (list, rows) = (self.list.clone(), self.rows.clone());
        Box::new(move |cx: &App| seen_in(list.read(cx), &rows))
    }

    /// Make the links of every answer whose text changed since it was last
    /// linked, in the turns that are drawn open.
    fn link_answers(&mut self, workspace: &Path) {
        let mut linked = (*self.linked).clone();
        let mut changed = false;
        let mut seen = HashSet::new();
        for (turn, kept) in self.frame.turns.iter().enumerate() {
            // Narration in a work that is folded is not drawn.
            let folded = plan::folded_work(&self.frame, turn, &self.opened).unwrap_or_default();
            for (block, entry) in kept.blocks.iter().enumerate() {
                let Block::Text { text } = &*entry.block else {
                    continue;
                };
                if folded.contains(&block) {
                    continue;
                }
                seen.insert((turn, block));
                if linked
                    .get(&(turn, block))
                    .is_some_and(|(stamp, _)| *stamp == entry.stamp)
                {
                    continue;
                }
                let made = prose::linkify(text, workspace, &mut self.known_files);
                linked.insert((turn, block), (entry.stamp, made));
                changed = true;
            }
        }
        if linked.len() != seen.len() {
            linked.retain(|key, _| seen.contains(key));
            changed = true;
        }
        if changed {
            self.linked = Rc::new(linked);
        }
    }

    /// Show the end of the conversation and follow it again.
    pub(super) fn follow(&self, cx: &mut Context<SessionView>) {
        self.list.update(cx, ScrollerState::scroll_to_end);
    }

    fn opened_mut(&mut self) -> &mut Opened {
        self.stale = true;
        Rc::make_mut(&mut self.opened)
    }

    /// Open the work of turn `at`, or shut it again.
    pub(super) fn toggle_turn(&mut self, at: usize) {
        let opened = self.opened_mut();
        if !opened.turns.remove(&at) {
            opened.turns.insert(at);
        }
    }

    /// Show the message of turn `at` whole, or cut again.
    pub(super) fn toggle_message(&mut self, at: usize) {
        let opened = self.opened_mut();
        if !opened.messages.remove(&at) {
            opened.messages.insert(at);
        }
    }

    pub(super) fn toggle_fold(&mut self, turn: usize, block: usize) {
        let opened = self.opened_mut();
        if !opened.folds.remove(&(turn, block)) {
            opened.folds.insert((turn, block));
        }
    }

    pub(super) fn toggle_diff(&mut self, call: &CallRef) {
        let opened = self.opened_mut();
        if !opened.diffs.remove(call) {
            opened.diffs.insert(call.clone());
        }
    }

    pub(super) fn open_whole_diff(&mut self, call: &CallRef) {
        self.opened_mut().whole_diffs.insert(call.clone());
    }

    /// Open the diff of the first step `call_id` of turn `turn`, for a
    /// scripted window.
    pub fn show_diff(&mut self, turn: usize, call_id: &str) {
        self.opened_mut().diffs.insert(CallRef::new(turn, call_id));
    }

    /// Open the work of turn `at`, for a scripted window, as a click on its
    /// work row does and with the same check a reveal makes: a turn whose work
    /// does not fold (one still running, or the last that ended in a problem)
    /// is not remembered as opened. The reader stays where they are, at the
    /// end if they follow it, where a search hit would bring the turn to the
    /// top.
    pub fn unfold_turn(&mut self, at: usize) {
        self.unfold = Some(at);
        self.stale = true;
    }

    /// Every step of the conversation, oldest first, each with the key the
    /// pane knows it by: the detail view's list (`agent::turn::detail`), a
    /// folded run of reads as each of its reads. Read from the frame, so it
    /// is as current as the last [`Self::sync`].
    pub(in crate::views) fn steps(&self) -> Vec<(StepKey, &Block)> {
        self.steps_by_turn()
            .into_iter()
            .map(|(_, key, step)| (key, step))
            .collect()
    }

    /// Which `bash` step started a background job and which `wait` and `stop`
    /// steps are about it, as of the last [`Self::sync`].
    pub(in crate::views) fn jobs(&self) -> &agent::turn::job::JobLinks {
        &self.frame.jobs
    }

    /// [`Self::steps`], each with the turn (from 0) it is in.
    pub(in crate::views) fn steps_by_turn(&self) -> Vec<(usize, StepKey, &Block)> {
        let mut out = Vec::new();
        for (turn, kept) in self.frame.turns.iter().enumerate() {
            let blocks = kept.blocks.iter().map(|entry| &*entry.block);
            for (_, step, block) in agent::turn::trace::steps_of(turn, blocks) {
                out.push((turn, StepKey::of_ref(step), block));
            }
        }
        out
    }
}

/// The turn (from 0) a row is part of; `None` for a notice.
const fn turn_of(place: RowId) -> Option<usize> {
    match place {
        RowId::Work(at) | RowId::Block(at, _) | RowId::Member(at, _, _) => Some(at),
        RowId::Notice(_) | RowId::Saved => None,
    }
}

/// The most rows the rail reads in view: more than a view holds.
const IN_VIEW_MOST: usize = 400;

/// What the list shows of `rows`, for the turn rail: the turn at its middle,
/// the turns in view, and where the reader is.
fn seen_in(list: &ScrollerState, rows: &[PlanRow]) -> (Option<rail::Seen>, rail::ReadingSpot) {
    let (spans, top, bottom) = list.in_view(IN_VIEW_MOST);
    let turns = spans.into_iter().filter_map(|(at, from, to)| {
        rows.get(at)
            .and_then(|row| turn_of(row.place))
            .map(|turn| (turn, from, to))
    });
    let (row, into) = list.spot();
    (
        rail::Seen::of(turns, top, bottom),
        rail::ReadingSpot::List(row, into),
    )
}

/// Bring the transcript's frame up to the conversation without drawing the
/// list: the pane reads the steps from it, and it is drawn in the transcript's
/// place when the window is narrow.
pub(super) fn keep_current(session_view: &mut SessionView, cx: &mut Context<SessionView>) {
    session_view.transcript.sync(
        &session_view.conversation,
        session_view.folders.folder(),
        session_view.notices.len(),
        cx,
    );
}

/// What a row's text is set in, taken from the theme once per frame: the
/// faces, the code's colours and the prose's style, read together by the
/// prose and the diff.
pub(super) struct Faces {
    mono: SharedString,
    sans: SharedString,
    highlight: Arc<HighlightTheme>,
    text_style: TextViewStyle,
}

/// What a row needs to be drawn, taken once per frame.
pub(super) struct RowPaint {
    tokens: Tokens,
    faces: Faces,
    workspace: PathBuf,
    view: WeakEntity<SessionView>,
    frame: Rc<TranscriptFrame>,
    opened: Rc<Opened>,
    notices: Rc<Vec<String>>,
    /// The call a question waits on: its row says so.
    waiting: Option<String>,
    /// The turn and block of the latest problem, while nothing runs: its
    /// buttons are drawn.
    latest_problem: Option<(usize, usize)>,
    /// How long each running step has run, by call id.
    running: HashMap<String, u64>,
    /// The window's 80 ms tick: what turns the ring.
    tick: u32,
    /// Each answer's links (`TranscriptState::linked`).
    linked: Rc<HashMap<(usize, usize), (u64, Linked)>>,
    edits: Rc<RefCell<Edits>>,
    /// What the session's tools wrote, from the io capability's record.
    files_changed: usize,
    /// The step the review pane shows, whose row is marked.
    pane_shown: Option<StepKey>,
    /// How wide the reading column's content is: what a bubble takes its
    /// share of.
    measure: f32,
    /// The images each turn's message carried, and their decoded copies.
    turn_pictures: Arc<Vec<Vec<Picture>>>,
    pictures: Entity<Pictures>,
    /// The part that was just copied (`TranscriptState::copied`).
    copied: Option<SharedString>,
}

impl RowPaint {
    /// A click handler that changes what is open and draws again. The rows
    /// in view stay where they are, the clicked one with them: a reader at
    /// the end is held there rather than taken to the new end, and the rows
    /// a fold opens grow below it.
    fn act(
        &self,
        change: impl Fn(&mut TranscriptState) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, _, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view
                    .transcript
                    .list
                    .update(cx, |list, _| list.hold());
                change(&mut session_view.transcript);
                session_view.transcript.stale = true;
                cx.notify();
            });
        }
    }

    /// What draws the parts' copy controls (`button::Copier`).
    fn copier(&self) -> button::Copier {
        button::Copier {
            tokens: self.tokens,
            view: self.view.clone(),
            copied: self.copied.clone(),
        }
    }

    /// A click handler that opens the step `key` in the review pane.
    fn open_step(&self, key: StepKey) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view.open_step(key.clone(), window, cx);
            });
        }
    }

    /// A click handler that opens `picture` whole in the review pane.
    fn open_picture(
        &self,
        picture: Picture,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view.open_picture(picture.clone(), window, cx);
            });
        }
    }

    /// A click handler that opens the pane's Changes tab.
    fn open_changes(&self) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |session_view, cx| session_view.open_changes(window, cx));
        }
    }

    /// The edit the successful step `call_id` made, if it made one; read
    /// from its result once.
    fn edit(
        &self,
        call: &CallRef,
        name: &str,
        result: Option<&str>,
    ) -> Option<Rc<diff::EditFacts>> {
        self.edits
            .borrow_mut()
            .entry(call.clone())
            .or_insert_with(|| result.and_then(|result| diff::EditFacts::of(name, result)))
            .clone()
    }
}

/// Before a frame: the question's preview, and who has the keyboard. Drawn
/// whether the transcript is or the pane has taken its place.
pub(super) fn sync_cards(
    session_view: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) {
    cards::sync(session_view, window, cx);
}

pub(super) fn render(
    session_view: &mut SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    keep_current(session_view, cx);
    let tokens = *tokens(cx);
    // The reading column: the composer's side, held to the measure and
    // centred; at the right the rows end at the composer's too, or at the
    // rail's gutter where that is further in.
    let column = session_view.column_width(window.viewport_size().width.as_f32());
    let side = super::column::column_side(column);
    let right = side.max(rail::RailMetrics::at(tokens.size).gutter());
    let measure = (column - side - right).max(0.);
    session_view
        .transcript
        .measured_at(tokens.size, theme::sans(cx), cx);
    let mono = theme::mono(cx);
    let running = session_view
        .conversation
        .running_calls()
        .into_iter()
        .collect();
    let paint = RowPaint {
        tokens,
        faces: Faces {
            mono: mono.clone(),
            sans: theme::sans(cx),
            highlight: theme::highlight_theme(cx),
            text_style: theme::text_view_style(cx),
        },
        workspace: session_view.folder().to_path_buf(),
        view: cx.weak_entity(),
        frame: session_view.transcript.frame.clone(),
        opened: session_view.transcript.opened.clone(),
        notices: Rc::new(session_view.notices.clone()),
        waiting: session_view
            .conversation
            .question
            .as_ref()
            .and_then(|asked| asked.call_id.clone()),
        latest_problem: (!session_view.conversation.running())
            .then(|| cards::problem::latest(&session_view.transcript.frame))
            .flatten(),
        running,
        tick: session_view.ticker().tick(),
        linked: session_view.transcript.linked.clone(),
        edits: session_view.transcript.edits.clone(),
        files_changed: session_view.files_changed,
        pane_shown: session_view.pane.shown_key(),
        measure,
        turn_pictures: session_view.conversation.pictures(),
        pictures: session_view.transcript.pictures.clone(),
        copied: session_view.transcript.copied.clone(),
    };
    let rows = session_view.transcript.rows.clone();
    let list = session_view.transcript.list.clone();
    let scroller = Scroller::new("transcript-list", list, &tokens, move |row_index, _, cx| {
        row_view(&paint, row_index, &rows[row_index], cx)
    })
    // The rows carry their own spacing (`plan::PlanRow::gap`); at the right they
    // keep the turn rail's gutter, in every session, so a second turn
    // re-flows nothing.
    .sides(side, right)
    .ends(24., 16.);
    // The turn rail at the list's right edge, where the plane has it.
    let (seen, spot) = session_view.transcript.rail_seen(cx);
    let recheck = Some(session_view.transcript.rail_recheck());
    let rail = RailShown::of(session_view, seen, spot, recheck, cx).map(|shown| shown.draw(cx));
    let live = live::area(session_view, &tokens, &mono, cx);
    v_flex()
        .id("transcript")
        .test_support()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(scroller)
                .children(rail),
        )
        .children(live)
}

/// The live area alone (the question card, the line, the queued
/// messages): what the Trace view keeps under its plane, as the transcript
/// keeps it under its list.
pub(super) fn live_area(
    session_view: &SessionView,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let tokens = *tokens(cx);
    let mono = theme::mono(cx);
    live::area(session_view, &tokens, &mono, cx)
}

/// One row of the list, with the space above it.
fn row_view(paint: &RowPaint, row_index: usize, row: &PlanRow, cx: &mut App) -> AnyElement {
    let element = match row.place {
        RowId::Notice(at) => prose::notice(
            Glyph::Notice,
            &paint.tokens,
            paint.notices.get(at).cloned().unwrap_or_default(),
            row_index,
        ),
        RowId::Saved => prose::notice(
            Glyph::Notice,
            &paint.tokens,
            agent::present::UNRECORDED.to_string(),
            row_index,
        ),
        RowId::Work(at) => turn::work_row(
            paint,
            row_index,
            at,
            &paint.frame.turns[at],
            paint.opened.turns.contains(&at),
        ),
        RowId::Block(turn, block) => block_view(paint, row_index, turn, block, cx),
        RowId::Member(turn, block, member) => {
            let entry = &paint.frame.turns[turn].blocks[block];
            match (&*entry.block, entry.calls.get(member)) {
                (Block::Steps { steps }, Some(call)) => {
                    step::step_row(paint, row_index, call, &steps[member], true)
                }
                _ => div().into_any_element(),
            }
        }
    };
    // Inside an opened work the rows stand behind a 1 px `line` rule, which
    // runs through the space above each row so that it is one line (§15).
    if row.inside {
        div()
            .ml(px(WORK_RULE_AT))
            .pl(px(WORK_INDENT))
            .pt(px(row.gap))
            .border_l(px(1.))
            .border_color(paint.tokens.line)
            .child(element)
            .into_any_element()
    } else {
        div().pt(px(row.gap)).child(element).into_any_element()
    }
}

/// Where the rule of an opened work stands, from the column's left edge:
/// under the middle of the work row's `▾`.
const WORK_RULE_AT: f32 = 6.;
/// How far the rows of an opened work are from the rule.
const WORK_INDENT: f32 = 16.;

fn block_view(
    paint: &RowPaint,
    row_index: usize,
    turn: usize,
    at: usize,
    cx: &mut App,
) -> AnyElement {
    let block = &*paint.frame.turns[turn].blocks[at].block;
    match block {
        Block::UserBar { text, verb_len } => {
            let whole = paint.opened.messages.contains(&turn);
            let pictures = paint.turn_pictures.get(turn).map_or(&[][..], Vec::as_slice);
            turn::user_bubble(paint, row_index, turn, text, *verb_len, whole, pictures, cx)
        }
        Block::Thinking { text, elapsed_ms } => {
            step::thought_row(paint, row_index, turn, at, text, *elapsed_ms)
        }
        Block::Text { .. } => match paint.linked.get(&(turn, at)) {
            Some((_, linked)) => prose::answer(paint, row_index, turn, at, linked),
            None => div().into_any_element(),
        },
        Block::ToolCall { .. } => match paint.frame.turns[turn].blocks[at].calls.first() {
            Some(call) => step::step_row(paint, row_index, call, block, false),
            None => div().into_any_element(),
        },
        Block::Steps { steps } => step::fold_row(paint, row_index, turn, at, steps),
        // A rejected draft is a step of the pane too: a click opens it there.
        Block::RejectedDraft { .. } => div()
            .id(("draft", row_index))
            .test_support()
            .aria_label("Open the rejected draft")
            .cursor_pointer()
            .on_click(paint.open_step(StepKey::Block(turn, at)))
            .child(
                prose::aside(
                    paint,
                    row_index,
                    block,
                    turn + 1 == paint.frame.turns.len(),
                    false,
                )
                .unwrap_or_else(|| div().into_any_element()),
            )
            .into_any_element(),
        other => prose::aside(
            paint,
            row_index,
            other,
            turn + 1 == paint.frame.turns.len(),
            paint.latest_problem == Some((turn, at)),
        )
        .unwrap_or_else(|| div().into_any_element()),
    }
}
