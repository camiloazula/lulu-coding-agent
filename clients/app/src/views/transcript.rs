//! The transcript (`app.md` §9.4): a virtual list of rows over the turn
//! reducer's turns (`agent::turn::Transcript::turns`). A finished turn that
//! is not the last folds to one row; an open turn is your message behind the
//! `accent` bar, its steps, its answer as Markdown and its footer, each its
//! own row, so that two thousand steps cost the few rows in view. An earlier
//! turn unfolded by a click is drawn in a band (`banded`), so that it reads
//! apart from the last one. The list
//! follows what streams in while the reader is at the end, and a button
//! brings back one who scrolled up. Under it, the live area (`live`).
//!
//! Content starts where the composer's box does, at the composer's side
//! margin (`COLUMN_MARGIN`), and ends at the turn rail's gutter
//! (`rail::Metrics::gutter`), so no tick of the rail lands on a row's words,
//! at every window width.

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
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, ClickEvent, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

pub(in crate::views) use self::button::{icon_button, open_in_editor, openable};
pub(in crate::views) use self::cards::button::pill;
use self::diff::Edits;
pub(in crate::views) use self::diff::{
    language_of, render as render_diff, DiffBlock, DiffRow, Marks,
};
use self::frame::Frame;
use self::plan::{Band, Opened, Place, Row};
use self::prose::Linked;
use self::scroller::Scroller;
pub use self::scroller::ScrollerState;
use super::pane::StepKey;
use super::{rail, Workspace};
use crate::conversation::Conversation;
use crate::icons::Glyph;
use crate::pictures::{Picture, Pictures};
use crate::theme::{self, tokens, TextSize, Tokens};

use super::COLUMN_MARGIN;

/// What the transcript remembers between frames: its list, the reducer's
/// turns as the list reads them, the rows, and what the person opened.
pub struct TranscriptState {
    list: Entity<ScrollerState>,
    /// The text size and the face the list's rows were last measured at: a
    /// row's height depends on both, and the list keeps the heights it
    /// measured until it is told otherwise.
    measured: Option<(TextSize, SharedString)>,
    frame: Rc<Frame>,
    rows: Rc<Vec<Row>>,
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
    /// The images the turns' messages carried, decoded for their thumbnails
    /// and for the pane.
    pictures: Entity<Pictures>,
    /// The part whose copy control was just pressed, by its key: it shows a
    /// tick for a moment (`button::Copier`).
    copied: Option<SharedString>,
}

impl TranscriptState {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let pictures = crate::pictures::shared(cx);
        // A decode that ends draws the window again.
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self {
            list: cx.new(|cx| ScrollerState::new(0, cx)),
            measured: None,
            frame: Rc::new(Frame::default()),
            rows: Rc::new(Vec::new()),
            opened: Rc::new(Opened::default()),
            edits: Rc::new(RefCell::new(Edits::new())),
            linked: Rc::new(HashMap::new()),
            known_files: HashSet::new(),
            cards: cards::Cards::new(cx),
            stale: true,
            revision: 0,
            reveal: None,
            pictures,
            copied: None,
        }
    }

    /// The rows are about to be drawn at `size` in the face `family`: when
    /// either is not what they were last measured at, every row is measured
    /// again: the list keeps the height of a row it has measured, and keeps
    /// the reader's place in the row at its top as pixels, where the row's
    /// height has changed.
    fn measured_at(&mut self, size: TextSize, family: SharedString, cx: &mut Context<Workspace>) {
        let now = (size, family);
        if self.measured.as_ref() == Some(&now) {
            return;
        }
        // The first frame measures everything anyway.
        if self.measured.replace(now).is_some() {
            self.list.update(cx, ScrollerState::remeasure);
        }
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
        self.frame = Rc::new(Frame::default());
        self.opened = Rc::new(Opened::default());
        self.edits.borrow_mut().clear();
        self.linked = Rc::new(HashMap::new());
        self.cards.reset();
        self.stale = true;
        self.revision += 1;
        self.reveal = None;
    }

    /// Bring turn `at` into view, unfolded, at the next frame: a search hit
    /// opens its session at the turn that holds it.
    pub fn reveal_turn(&mut self, at: usize) {
        self.opened_mut().turns.insert(at);
        self.reveal = Some(at);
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
        cx: &mut Context<Workspace>,
    ) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let turns = conversation.turns();
        Rc::make_mut(&mut self.frame).sync(&turns);
        drop(turns);
        self.link_answers(workspace);
        let rows = plan::plan(&self.frame, notices, &self.opened);
        let change = plan::change(&self.rows, &rows);
        self.rows = Rc::new(rows);
        self.list.update(cx, |list, cx| {
            if let Some((old, count)) = change.splice {
                list.splice(old, count, cx);
            }
            for at in change.remeasure {
                list.remeasure_items(at..at + 1, cx);
            }
        });
        if let Some(turn) = self.reveal.take() {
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

    /// Scroll to turn `turn`'s first row (folded or open, as it is) and stop
    /// following the end: the turn rail's press. Nothing is unfolded.
    pub(in crate::views) fn go_to_turn(&self, turn: usize, cx: &mut Context<Workspace>) {
        if let Some(first) = self.first_row_of(turn) {
            self.list
                .update(cx, |list, cx| list.scroll_to_item(first, cx));
        }
    }

    /// Which turn holds the middle of what the list shows, and which turns
    /// it shows (`rail::Seen`), read from where the reader is and the heights
    /// the list measured; with what says where the reader is (`rail::Spot`).
    /// What the turn rail marks in the conversation.
    pub(in crate::views) fn rail_seen(&self, cx: &App) -> (Option<rail::Seen>, rail::Spot) {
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
            if plan::folded(&self.frame, turn, &self.opened) {
                continue;
            }
            for (block, entry) in kept.blocks.iter().enumerate() {
                let Block::Text { text } = &*entry.block else {
                    continue;
                };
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
    pub(super) fn follow(&self, cx: &mut Context<Workspace>) {
        self.list.update(cx, ScrollerState::scroll_to_end);
    }

    fn opened_mut(&mut self) -> &mut Opened {
        self.stale = true;
        Rc::make_mut(&mut self.opened)
    }

    /// Fold a turn the person unfolded, or unfold one that is folded.
    pub(super) fn toggle_turn(&mut self, at: usize) {
        let opened = self.opened_mut();
        if !opened.turns.remove(&at) {
            opened.turns.insert(at);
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

    /// Unfold the turn `at`, for a scripted window.
    pub fn unfold_turn(&mut self, at: usize) {
        self.opened_mut().turns.insert(at);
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
const fn turn_of(place: Place) -> Option<usize> {
    match place {
        Place::Folded(at) | Place::Block(at, _) | Place::Member(at, _, _) => Some(at),
        Place::Notice(_) | Place::Saved => None,
    }
}

/// The most rows the rail reads in view: more than a view holds.
const IN_VIEW_MOST: usize = 400;

/// What the list shows of `rows`, for the turn rail: the turn at its middle,
/// the turns in view, and where the reader is.
fn seen_in(list: &ScrollerState, rows: &[Row]) -> (Option<rail::Seen>, rail::Spot) {
    let (spans, top, bottom) = list.in_view(IN_VIEW_MOST);
    let turns = spans.into_iter().filter_map(|(at, from, to)| {
        rows.get(at)
            .and_then(|row| turn_of(row.place))
            .map(|turn| (turn, from, to))
    });
    let (row, into) = list.spot();
    (
        rail::Seen::of(turns, top, bottom),
        rail::Spot::List(row, into),
    )
}

/// Bring the transcript's frame up to the conversation without drawing the
/// list: the pane reads the steps from it, and it is drawn in the transcript's
/// place when the window is narrow.
pub(super) fn keep_current(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    ws.transcript
        .sync(&ws.conversation, &ws.workspace, ws.notices.len(), cx);
}

/// What a row needs to be drawn, taken once per frame.
pub(super) struct Paint {
    t: Tokens,
    mono: SharedString,
    sans: SharedString,
    workspace: PathBuf,
    view: WeakEntity<Workspace>,
    frame: Rc<Frame>,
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
    highlight: Arc<HighlightTheme>,
    text_style: TextViewStyle,
    /// What the session's tools wrote, from the io capability's record.
    files_changed: usize,
    /// The step the review pane shows, whose row is marked.
    pane_shown: Option<StepKey>,
    /// The images each turn's message carried, and their decoded copies.
    turn_pictures: Arc<Vec<Vec<Picture>>>,
    pictures: Entity<Pictures>,
    /// The part that was just copied (`TranscriptState::copied`).
    copied: Option<SharedString>,
}

impl Paint {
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
            let _ = view.update(cx, |ws, cx| {
                ws.transcript.list.update(cx, |list, _| list.hold());
                change(&mut ws.transcript);
                ws.transcript.stale = true;
                cx.notify();
            });
        }
    }

    /// What draws the parts' copy controls (`button::Copier`).
    fn copier(&self) -> button::Copier {
        button::Copier {
            t: self.t,
            view: self.view.clone(),
            copied: self.copied.clone(),
        }
    }

    /// A click handler that opens the step `key` in the review pane.
    fn open_step(&self, key: StepKey) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |ws, cx| ws.open_step(key.clone(), window, cx));
        }
    }

    /// A click handler that opens `picture` whole in the review pane.
    fn open_picture(
        &self,
        picture: Picture,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |ws, cx| ws.open_picture(picture.clone(), window, cx));
        }
    }

    /// A click handler that opens the pane's Changes tab.
    fn open_changes(&self) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |ws, cx| ws.open_changes(window, cx));
        }
    }

    /// The edit the successful step `call_id` made, if it made one; read
    /// from its result once.
    fn edit(&self, call: &CallRef, name: &str, result: Option<&str>) -> Option<Rc<diff::EditInfo>> {
        self.edits
            .borrow_mut()
            .entry(call.clone())
            .or_insert_with(|| result.and_then(|result| diff::EditInfo::of(name, result)))
            .clone()
    }
}

/// Before a frame: the question's preview, and who has the keyboard. Drawn
/// whether the transcript is or the pane has taken its place.
pub(super) fn sync_cards(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    cards::sync(ws, window, cx);
}

pub(super) fn render(
    ws: &mut Workspace,
    scale: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    keep_current(ws, cx);
    let t = *tokens(cx);
    ws.transcript.measured_at(t.size, theme::sans(cx), cx);
    let mono = theme::mono(cx);
    let running = ws.conversation.running_calls().into_iter().collect();
    let paint = Paint {
        t,
        mono: mono.clone(),
        sans: theme::sans(cx),
        workspace: ws.workspace.clone(),
        view: cx.weak_entity(),
        frame: ws.transcript.frame.clone(),
        opened: ws.transcript.opened.clone(),
        notices: Rc::new(ws.notices.clone()),
        waiting: ws
            .conversation
            .question
            .as_ref()
            .and_then(|asked| asked.call_id.clone()),
        latest_problem: (!ws.conversation.running())
            .then(|| cards::problem::latest(&ws.transcript.frame))
            .flatten(),
        running,
        tick: ws.tick(),
        linked: ws.transcript.linked.clone(),
        edits: ws.transcript.edits.clone(),
        highlight: theme::highlight_theme(cx),
        text_style: theme::text_view_style(cx),
        files_changed: ws.files_changed,
        pane_shown: ws.pane.shown_key(),
        turn_pictures: ws.conversation.pictures(),
        pictures: ws.transcript.pictures.clone(),
        copied: ws.transcript.copied.clone(),
    };
    let rows = ws.transcript.rows.clone();
    let list = ws.transcript.list.clone();
    let scroller = Scroller::new("transcript-list", list, &t, move |ix, _, cx| {
        row_view(&paint, ix, &rows[ix], cx)
    })
    // The rows carry their own spacing (`plan::Row::gap`); at the right they
    // keep the turn rail's gutter, in every session, so a second turn
    // re-flows nothing.
    .sides(COLUMN_MARGIN, rail::Metrics::at(t.size).gutter())
    .ends(24., 16.);
    // The turn rail at the list's right edge, where the plane has it.
    let (seen, spot) = ws.transcript.rail_seen(cx);
    let recheck = ws.transcript.rail_recheck();
    let rail = rail::render(ws, seen, spot, Some(recheck), cx);
    let live = live::area(ws, &t, &mono, scale, cx);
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

/// The live area alone (the question card, the line with Stop, the queued
/// messages): what the Trace view keeps under its plane, as the transcript
/// keeps it under its list.
pub(super) fn live_area(
    ws: &Workspace,
    scale: f32,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let t = *tokens(cx);
    let mono = theme::mono(cx);
    live::area(ws, &t, &mono, scale, cx)
}

/// One row of the list, with the space above it.
fn row_view(p: &Paint, ix: usize, row: &Row, cx: &mut App) -> AnyElement {
    let element = match row.place {
        Place::Notice(at) => prose::notice(
            Glyph::Notice,
            &p.t,
            p.notices.get(at).cloned().unwrap_or_default(),
            ix,
        ),
        Place::Saved => prose::notice(
            Glyph::Notice,
            &p.t,
            agent::present::UNRECORDED.to_string(),
            ix,
        ),
        Place::Folded(at) => turn::folded(p, ix, at, &p.frame.turns[at]),
        Place::Block(turn, block) => block_view(p, ix, turn, block, cx),
        Place::Member(turn, block, member) => {
            let entry = &p.frame.turns[turn].blocks[block];
            match (&*entry.block, entry.calls.get(member)) {
                (Block::Steps { steps }, Some(call)) => {
                    step::step_row(p, ix, call, &steps[member], true)
                }
                _ => div().into_any_element(),
            }
        }
    };
    match row.band {
        Some(band) => banded(p, row, band, element),
        None => div().pt(px(row.gap)).child(element).into_any_element(),
    }
}

/// How far the band reaches past the column on each side, and its inner
/// space at its top and foot.
const BAND_PAD: f32 = 8.;

/// A row of an earlier turn that was unfolded, in its part of the band
/// (§15): `sunk` inside a 1 px `line` border, round at its top and its foot,
/// so the turn reads as one piece of the history and apart from the last
/// one. The space above a row inside the band is the band's, and every row
/// but your message starts where your words do.
fn banded(p: &Paint, row: &Row, band: Band, element: AnyElement) -> AnyElement {
    let t = p.t;
    let top = matches!(band, Band::First | Band::Only);
    let foot = matches!(band, Band::Last | Band::Only);
    let message = matches!(
        row.place,
        Place::Block(turn, block)
            if matches!(*p.frame.turns[turn].blocks[block].block, Block::UserBar { .. })
    );
    let inner = div()
        .mx(px(-BAND_PAD))
        .px(px(BAND_PAD - 1.))
        .bg(t.sunk)
        .border_color(t.line)
        .border_l(px(1.))
        .border_r(px(1.))
        .when(top, |band| {
            band.border_t(px(1.))
                .rounded_t(px(8.))
                .pt(px(BAND_PAD - 1.))
        })
        .when(!top, |band| band.pt(px(row.gap)))
        .when(foot, |band| {
            band.border_b(px(1.))
                .rounded_b(px(8.))
                .pb(px(BAND_PAD - 1.))
        })
        .child(
            div()
                .when(!message, |body| body.pl(px(turn::WORDS_INSET)))
                .child(element),
        );
    div()
        .when(top, |row_box| row_box.pt(px(row.gap)))
        .child(inner)
        .into_any_element()
}

fn block_view(p: &Paint, ix: usize, turn: usize, at: usize, cx: &mut App) -> AnyElement {
    let block = &*p.frame.turns[turn].blocks[at].block;
    match block {
        Block::UserBar { text, verb_len } => {
            let refold = p.opened.turns.contains(&turn) && plan::foldable(&p.frame, turn);
            let pictures = p.turn_pictures.get(turn).map_or(&[][..], Vec::as_slice);
            turn::user_bar(p, ix, turn, text, *verb_len, refold, pictures, cx)
        }
        Block::Thinking { text, elapsed_ms } => {
            step::thought_row(p, ix, turn, at, text, *elapsed_ms)
        }
        Block::Text { .. } => match p.linked.get(&(turn, at)) {
            Some((_, linked)) => prose::answer(p, ix, turn, at, linked),
            None => div().into_any_element(),
        },
        Block::ToolCall { .. } => match p.frame.turns[turn].blocks[at].calls.first() {
            Some(call) => step::step_row(p, ix, call, block, false),
            None => div().into_any_element(),
        },
        Block::Steps { steps } => step::fold_row(p, ix, turn, at, steps),
        // A rejected draft is a step of the pane too: a click opens it there.
        Block::RejectedDraft { .. } => div()
            .id(("draft", ix))
            .test_support()
            .aria_label("Open the rejected draft")
            .cursor_pointer()
            .on_click(p.open_step(StepKey::Block(turn, at)))
            .child(
                prose::aside(p, ix, block, turn + 1 == p.frame.turns.len(), false)
                    .unwrap_or_else(|| div().into_any_element()),
            )
            .into_any_element(),
        other => prose::aside(
            p,
            ix,
            other,
            turn + 1 == p.frame.turns.len(),
            p.latest_problem == Some((turn, at)),
        )
        .unwrap_or_else(|| div().into_any_element()),
    }
}
