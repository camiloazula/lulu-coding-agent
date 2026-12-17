//! The detail view's state (design spec §9.15): the step it shows, how far
//! its content is scrolled, and its search. `ctrl+o` opens it on the last
//! step; nothing printed to scrollback takes a focus (§2), so there is no
//! other step to open it on, and `←` `→` reach the rest.
//!
//! The steps are read from the conversation on every frame and key, oldest
//! first (printed, then held in the live area, then waiting to print, then
//! the ones still running), so a step that settles while the view is open
//! joins the count, and a running command shows the lines it has printed so
//! far.

use std::sync::Arc;

use agent::field::{FieldEdit, TextField};
use agent::turn::detail::{self as shared, Search};
use agent::turn::job;
use ratatui::text::Line;

use crate::app::App;
use crate::turn::{detail, TurnBlock};

/// Rows the view gives to its frame: the title row, the two rules, the hint
/// row and the status row. The step's content has the rest.
pub(crate) const FRAME_ROWS: u16 = 5;

/// The screen a view is sized for until it is first drawn.
const FIRST_SCREEN: (u16, u16) = (80, 24);

#[derive(Debug)]
pub(crate) struct DetailView {
    /// The step shown, counted from the conversation's first step.
    pub(crate) step: usize,
    /// The call the step is, when it is a call: the view follows the call, not
    /// the index, which moves when a step that ran in parallel settles and
    /// joins the printed steps ahead of one still running.
    call: Option<String>,
    /// The first content row on screen.
    pub(crate) scroll: usize,
    /// The search field, while it is open.
    pub(crate) search: Option<Search>,
    /// What the last key did, when it says so (a copy): shown until the
    /// next key. `true` for a failure.
    pub(crate) notice: Option<(String, bool)>,
    /// The screen it was last drawn on, width and height: what the keys
    /// scroll within.
    pub(crate) screen: (u16, u16),
    content: Cached,
}

/// A step's row and content, rendered for one step, width and count.
#[derive(Clone)]
pub(crate) struct Content {
    step: usize,
    width: u16,
    count: usize,
    /// How far a running step has got (the bytes it printed), `None` once it
    /// settled: what the content is read again for when the count is the
    /// same.
    progress: Option<usize>,
    /// Where the step is among the steps: `step 3 of 7`.
    pub(crate) counter: String,
    /// The step's row, as wide as the counter leaves it.
    pub(crate) row: Line<'static>,
    pub(crate) body: Arc<Vec<Line<'static>>>,
}

/// Cells between the step's row and its counter.
pub(crate) const COUNTER_GAP: usize = 2;

/// The last content rendered, so a frame does not diff or wrap it again.
#[derive(Default)]
struct Cached(Option<Content>);

impl std::fmt::Debug for Cached {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("…")
    }
}

impl DetailView {
    fn on(step: usize, call: Option<String>) -> Self {
        Self {
            step,
            call,
            scroll: 0,
            search: None,
            notice: None,
            screen: FIRST_SCREEN,
            content: Cached::default(),
        }
    }

    /// Content rows on screen.
    pub(crate) fn body_rows(&self) -> usize {
        usize::from(self.screen.1.saturating_sub(FRAME_ROWS))
    }

    /// The occurrences of the search's query in `body`, the rows as drawn.
    pub(crate) fn occurrences(&self, body: &[Line<'_>]) -> Vec<(usize, usize)> {
        self.search
            .as_ref()
            .map(|search| {
                shared::occurrences(
                    body.iter().map(|line| {
                        line.spans
                            .iter()
                            .map(|span| span.content.as_ref())
                            .collect::<String>()
                    }),
                    &search.query,
                )
            })
            .unwrap_or_default()
    }

    /// Scroll so that content row `row` is on screen, at the top when it can
    /// be.
    fn show_row(&mut self, row: usize, body_len: usize) {
        self.scroll = row.min(body_len.saturating_sub(self.body_rows()));
    }
}

/// The call a step is, by which the view follows it; none for a thought or a
/// draft (and for a block with no id), which it follows by place.
fn call_of(step: &TurnBlock) -> Option<String> {
    step.call_id()
        .filter(|call| !call.is_empty())
        .map(str::to_string)
}

/// What a running step has printed so far, in bytes; `None` for a step that
/// is not running.
fn running_progress(step: &TurnBlock) -> Option<usize> {
    match step {
        TurnBlock::ToolCall {
            progress,
            status: agent::turn::ToolStatus::Running,
            ..
        } => Some(progress.text.len() + usize::from(progress.spent)),
        _ => None,
    }
}

impl App {
    /// Every step of the conversation, oldest first.
    pub(crate) fn detail_steps(&self) -> Vec<&TurnBlock> {
        let conversation = &self.conversation;
        shared::steps(
            conversation
                .transcript
                .transcript_cells
                .iter()
                .map(|cell| &cell.block)
                .chain(&conversation.transcript.held_steps)
                .chain(&conversation.transcript.pending_blocks)
                .chain(&conversation.transcript.running_steps)
                .chain(
                    conversation
                        .transcript
                        .active_block
                        .as_ref()
                        .filter(|block| block.is_running_step()),
                ),
        )
    }

    /// Whether the conversation has a step to open: what binds `ctrl+o` on
    /// the input. Looks from the newest block back, so it stops early.
    pub(crate) fn has_detail_step(&self) -> bool {
        let conversation = &self.conversation;
        conversation
            .transcript
            .active_block
            .iter()
            .filter(|block| block.is_running_step())
            .chain(conversation.transcript.running_steps.iter().rev())
            .chain(conversation.transcript.pending_blocks.iter().rev())
            .chain(conversation.transcript.held_steps.iter().rev())
            .chain(
                conversation
                    .transcript
                    .transcript_cells
                    .iter()
                    .rev()
                    .map(|cell| &cell.block),
            )
            .any(shared::has_step)
    }

    /// `ctrl+o` and `/expand`: open the detail view on the last step.
    /// `false` when there is no step yet.
    pub(crate) fn open_detail(&mut self) -> bool {
        let count = self.detail_steps().len();
        if count == 0 {
            return false;
        }
        let call = self.detail_steps().last().and_then(|step| call_of(step));
        self.detail = Some(DetailView::on(count - 1, call));
        true
    }

    /// The shown step's row and content at the view's width, and how many
    /// steps there are. `None` when the view is closed; a view whose steps
    /// went (the conversation was cleared) closes.
    pub(crate) fn detail_content(&mut self) -> Option<(Content, usize)> {
        let view = self.detail.as_ref()?;
        let (step, width) = (view.step, view.screen.0);
        let followed = view.call.clone();
        let steps = self.detail_steps();
        let count = steps.len();
        if count == 0 {
            self.detail = None;
            return None;
        }
        // The call the view is on, wherever it is among the steps now.
        let step = followed
            .as_deref()
            .and_then(|call| steps.iter().position(|step| step.call_id() == Some(call)))
            .unwrap_or(step)
            .min(count - 1);
        let progress = running_progress(steps[step]);
        let cached = view
            .content
            .0
            .as_ref()
            .filter(|content| {
                content.step == step
                    && content.width == width
                    && content.count == count
                    && content.progress == progress
            })
            .cloned();
        let content = cached.unwrap_or_else(|| {
            let block = steps[step];
            let counter = shared::counter(step, count);
            // The row's right margin is the gap before the counter.
            let row_width = usize::from(width)
                .saturating_sub(crate::ui_text::display_width(&counter) + COUNTER_GAP);
            Content {
                step,
                width,
                count,
                progress,
                row: detail::row(block, row_width),
                counter,
                body: Arc::new(detail::body(
                    block,
                    usize::from(width),
                    job::about_at(&steps, step).as_ref(),
                )),
            }
        });
        let view = self.detail.as_mut()?;
        view.step = step;
        view.content.0 = Some(content.clone());
        Some((content, count))
    }

    /// The content the view shows as [`Self::fit_detail`] last worked it
    /// out, for a draw to read: `None` when the view is closed.
    pub(crate) fn fitted_detail(&self) -> Option<&Content> {
        self.detail.as_ref()?.content.0.as_ref()
    }

    /// Size the view for a `width` × `height` screen, keeping its scroll in
    /// the content.
    pub(crate) fn fit_detail(&mut self, width: u16, height: u16) {
        if let Some(view) = self.detail.as_mut() {
            view.screen = (width, height);
        }
        let Some((content, _)) = self.detail_content() else {
            return;
        };
        if let Some(view) = self.detail.as_mut() {
            let last = content.body.len().saturating_sub(view.body_rows());
            view.scroll = view.scroll.min(last);
        }
    }

    /// `↑` `↓`: scroll the content a row, never past its end.
    pub(crate) fn scroll_detail(&mut self, down: bool) {
        let Some((content, _)) = self.detail_content() else {
            return;
        };
        if let Some(view) = self.detail.as_mut() {
            let last = content.body.len().saturating_sub(view.body_rows());
            view.scroll = if down {
                (view.scroll + 1).min(last)
            } else {
                view.scroll.saturating_sub(1)
            };
        }
    }

    /// `←` `→`: the previous or the next step, from its top.
    pub(crate) fn step_detail(&mut self, next: bool) {
        // Where the view is among the steps now: the call it follows, not the
        // index it last had.
        let (at, count, calls) = {
            let steps = self.detail_steps();
            let calls: Vec<Option<String>> = steps.iter().map(|step| call_of(step)).collect();
            let followed = self.detail.as_ref().and_then(|view| view.call.clone());
            let at = followed
                .as_deref()
                .and_then(|call| steps.iter().position(|step| step.call_id() == Some(call)))
                .or_else(|| self.detail.as_ref().map(|view| view.step))
                .unwrap_or(0);
            (at, steps.len(), calls)
        };
        if let Some(view) = self.detail.as_mut() {
            let step = shared::neighbour(at, count, next);
            view.step = step;
            view.call = calls.get(step).cloned().flatten();
            if step != at {
                view.scroll = 0;
            }
        }
    }

    /// `/`: open the search field.
    pub(crate) fn open_detail_search(&mut self) {
        if let Some(view) = self.detail.as_mut() {
            view.search = Some(Search::default());
        }
    }

    /// Edit the search field around its caret (§6.1), then, when the query
    /// changed, go to the first occurrence at or below the top row. A caret
    /// move alone keeps the occurrence the view is on.
    pub(crate) fn type_detail_search(&mut self, edit: FieldEdit) {
        self.edit_detail_search(|query| query.apply(edit));
    }

    /// A paste into the search field: its first line, at the caret.
    pub(crate) fn paste_detail_search(&mut self, text: &str) {
        let line = text.lines().next().unwrap_or_default();
        self.edit_detail_search(|query| query.paste(line));
    }

    fn edit_detail_search(&mut self, edit: impl FnOnce(&mut TextField)) {
        let Some(search) = self.detail.as_mut().and_then(|view| view.search.as_mut()) else {
            return;
        };
        let before = search.query.text().to_string();
        edit(&mut search.query);
        if search.query != before.as_str() {
            self.seek_detail(false);
        }
    }

    /// `ctrl+u` in the search field: clear it.
    pub(crate) fn clear_detail_search(&mut self) {
        if let Some(search) = self.detail.as_mut().and_then(|view| view.search.as_mut()) {
            search.clear();
        }
    }

    /// `enter` in the search field: the next occurrence, from the last back
    /// to the first.
    pub(crate) fn next_detail_match(&mut self) {
        self.seek_detail(true);
    }

    /// Go to an occurrence: the one after the current (`next`), or the first
    /// at or below the top row. The search is over the rows as drawn, so the
    /// view scrolls to the screen row of the match.
    fn seek_detail(&mut self, next: bool) {
        let Some((content, _)) = self.detail_content() else {
            return;
        };
        let Some(view) = self.detail.as_mut() else {
            return;
        };
        let found = view.occurrences(&content.body);
        let top = view.scroll;
        let Some(search) = view.search.as_mut() else {
            return;
        };
        let row = if next {
            search.advance(found.len());
            found.get(search.current).map(|(row, _)| *row)
        } else {
            search.seek(&found, top)
        };
        if let Some(row) = row {
            view.show_row(row, content.body.len());
        }
    }

    /// `y`: the shown step's content as the clipboard gets it.
    pub(crate) fn detail_text(&mut self) -> Option<String> {
        self.detail_content()?;
        let step = self.detail.as_ref()?.step;
        let steps = self.detail_steps();
        Some(shared::content_in(steps.get(step)?, job::about_at(&steps, step).as_ref()).plain())
    }
}

#[cfg(test)]
pub(crate) mod tests;
