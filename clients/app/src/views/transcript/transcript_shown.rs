//! The transcript, drawn: what a row needs to be drawn, taken once per
//! frame, and the frame that writes what it writes, takes it, then draws
//! the list, the turn rail and the live area.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use agent::turn::trace::CallRef;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, App, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

use super::answers::DrawnAnswer;
use super::diff::{self, Edits};
use super::frame::TranscriptFrame;
use super::plan::{Opened, PlanRow};
use super::scroller::{Scroller, ScrollerState};
use super::{button, cards, keep_current, live, row_view, TranscriptState};
use crate::pictures::{Picture, Pictures};
use crate::theme::{self, tokens, Tokens};
use crate::views::pane::StepKey;
use crate::views::{rail, rail::RailShown, SessionView};

/// What a row's text is set in, taken from the theme once per frame: the
/// faces, the code's colours and the prose's style, read together by the
/// prose and the diff.
pub(in crate::views) struct Faces {
    pub(super) mono: SharedString,
    pub(super) sans: SharedString,
    pub(super) highlight: Arc<HighlightTheme>,
    pub(super) text_style: TextViewStyle,
}

/// What a row needs to be drawn, taken once per frame.
pub(in crate::views) struct RowPaint {
    pub(super) tokens: Tokens,
    pub(super) faces: Faces,
    pub(super) workspace: PathBuf,
    pub(super) view: WeakEntity<SessionView>,
    pub(super) frame: Rc<TranscriptFrame>,
    pub(super) opened: Rc<Opened>,
    pub(super) notices: Rc<Vec<String>>,
    /// The call a question waits on: its row says so.
    pub(super) waiting: Option<String>,
    /// The turn and block of the latest problem, while nothing runs: its
    /// buttons are drawn.
    pub(super) latest_problem: Option<(usize, usize)>,
    /// How long each running step has run, by call id.
    pub(super) running: HashMap<String, u64>,
    /// The window's 80 ms tick: what turns the ring.
    pub(super) tick: u32,
    /// Each answer's links, and a long one's view
    /// (`TranscriptState::answers`).
    pub(super) answers: Rc<HashMap<(usize, usize), DrawnAnswer>>,
    pub(super) edits: Rc<RefCell<Edits>>,
    /// What the session's tools wrote, from the io capability's record.
    pub(super) files_changed: usize,
    /// The step the review pane shows, whose row is marked.
    pub(super) pane_shown: Option<StepKey>,
    /// How wide the reading column's content is: what a bubble takes its
    /// share of.
    pub(super) measure: f32,
    /// How tall the window is: what an answer not yet parsed holds.
    pub(super) window_height: f32,
    /// The images each turn's message carried, and their decoded copies.
    pub(super) turn_pictures: Arc<Vec<Vec<Picture>>>,
    pub(super) pictures: Entity<Pictures>,
    /// The part that was just copied (`TranscriptState::copied`).
    pub(super) copied: Option<SharedString>,
}

impl RowPaint {
    /// A click handler that changes what is open and draws again. The rows
    /// in view stay where they are, the clicked one with them: a reader at
    /// the end is held there rather than taken to the new end, and the rows
    /// a fold opens grow below it.
    pub(super) fn act(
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
    pub(super) fn copier(&self) -> button::Copier {
        button::Copier {
            tokens: self.tokens,
            view: self.view.clone(),
            copied: self.copied.clone(),
        }
    }

    /// A click handler that opens the step `key` in the review pane.
    pub(super) fn open_step(
        &self,
        key: StepKey,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view.open_step(key.clone(), window, cx);
            });
        }
    }

    /// A click handler that opens `picture` whole in the review pane.
    pub(super) fn open_picture(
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
    pub(super) fn open_changes(&self) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, window, cx| {
            let _ = view.update(cx, |session_view, cx| session_view.open_changes(window, cx));
        }
    }

    /// The edit the successful step `call_id` made, if it made one; read
    /// from its result once.
    pub(super) fn edit(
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

/// What a frame of the transcript wrote, and what its draw reads.
pub(in crate::views) struct TranscriptShown {
    tokens: Tokens,
    mono: SharedString,
    /// The list's space at the left of every row, and at its right.
    side: f32,
    right: f32,
    paint: RowPaint,
    rows: Rc<Vec<PlanRow>>,
    list: Entity<ScrollerState>,
    rail: Option<RailShown>,
}

impl TranscriptShown {
    /// The frame's writes, in order: the transcript's frame kept current,
    /// the rows measured again at a new text size, and the turn rail's
    /// state; between them, what a row needs is taken.
    pub(in crate::views) fn of(
        session_view: &mut SessionView,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> Self {
        keep_current(session_view, cx);
        let tokens = *tokens(cx);
        // The reading column: the composer's side, held to the measure and
        // centred; at the right the rows end at the composer's too, or at the
        // rail's gutter where that is further in.
        let column = session_view.column_width(window.viewport_size().width.as_f32());
        let side = crate::views::column::column_side(column);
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
            answers: session_view.transcript.answers.clone(),
            edits: session_view.transcript.edits.clone(),
            files_changed: session_view.files_changed,
            pane_shown: session_view.pane.shown_key(),
            measure,
            window_height: window.viewport_size().height.as_f32(),
            turn_pictures: session_view.conversation.pictures(),
            pictures: session_view.transcript.pictures.clone(),
            copied: session_view.transcript.copied.clone(),
        };
        let rows = session_view.transcript.rows.clone();
        let list = session_view.transcript.list.clone();
        // The turn rail at the list's right edge, where the plane has it.
        let (seen, spot) = session_view.transcript.rail_seen(cx);
        let recheck = Some(session_view.transcript.rail_recheck());
        let rail = RailShown::of(session_view, seen, spot, recheck, cx);
        Self {
            tokens,
            mono,
            side,
            right,
            paint,
            rows,
            list,
            rail,
        }
    }

    /// The list, the turn rail over its right edge and the live area under
    /// it, from what [`Self::of`] took; it only reads.
    pub(in crate::views) fn draw(
        self,
        session_view: &SessionView,
        cx: &mut Context<SessionView>,
    ) -> impl IntoElement {
        let Self {
            tokens,
            mono,
            side,
            right,
            paint,
            rows,
            list,
            rail,
        } = self;
        let scroller = Scroller::new("transcript-list", list, &tokens, move |row_index, _, cx| {
            row_view(&paint, row_index, &rows[row_index], cx)
        })
        // The rows carry their own spacing (`plan::PlanRow::gap`); at the right they
        // keep the turn rail's gutter, in every session, so a second turn
        // re-flows nothing.
        .sides(side, right)
        .ends(24., 16.);
        let rail = rail.map(|shown| shown.draw(cx));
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
}
