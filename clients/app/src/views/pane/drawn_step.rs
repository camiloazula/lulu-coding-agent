//! The step the Steps tab drew last, and what reads it: whether it must be
//! drawn again, its lines for the search and for a copy, and the step it
//! was drawn from.

use std::rc::Rc;

use agent::turn::detail::{self, Content, DetailRow, PieceTone};
use agent::turn::diff::Extent;
use agent::turn::job::JobLink;
use agent::turn::{Block, ToolStatus};
use gpui_kit::{App, ClipboardItem, Context};

use super::{Pane, StepKey};
use crate::theme::{highlight_theme, Tokens};
use crate::views::transcript::DiffBlock;
use crate::views::SessionView;

/// The step shown, drawn: its lines, and its diff when it is one.
pub(super) struct DrawnStep {
    pub(super) key: StepKey,
    /// Which block it was drawn from (a step that settles is another block).
    pub(super) block: usize,
    /// How far a step had got when it was drawn (whether it ran, the bytes it
    /// printed, whether it said its budget was spent), `None` for a block that
    /// is not a call: more lines, or the end, draw it again whatever block it is.
    pub(super) progress: Option<(bool, usize, bool)>,
    /// The background job the step was drawn as part of, when it is a
    /// `wait` or a `stop` (it opens on the job's command).
    pub(super) link: Option<JobLink>,
    pub(super) dark: bool,
    pub(super) lines: Rc<Vec<DetailRow>>,
    pub(super) diff: Option<Rc<DiffBlock>>,
    /// The view of its page it was drawn from, when the page has views.
    pub(super) tab: Option<agent::turn::trace::PageTab>,
    /// How its rows fold, when they do (a Prompt node's Tools view).
    pub(super) folds: Option<Rc<agent::turn::trace::PageRead>>,
}

impl Pane {
    /// The Steps tab is on a page of the Trace view that holds no text.
    pub(super) fn page_holds_no_text(&self) -> bool {
        self.shown.as_ref().is_some_and(StepKey::is_page) && self.shown_lines().is_empty()
    }

    /// The lines of the step shown, for the search to look in.
    pub(super) fn shown_lines(&self) -> Rc<Vec<DetailRow>> {
        self.drawn
            .as_ref()
            .map(|drawn| drawn.lines.clone())
            .unwrap_or_default()
    }
}

impl SessionView {
    /// The step shown and its block, when the Steps tab is on a step.
    pub(super) fn shown_step(&self) -> Option<&Block> {
        let key = self.pane.shown.as_ref().filter(|key| !key.is_page())?;
        self.transcript
            .steps()
            .into_iter()
            .find(|(step, _)| step == key)
            .map(|(_, block)| block)
    }

    /// `y`: the shown step's content, as plain text, on the clipboard.
    pub(super) fn copy_step(&mut self, cx: &mut Context<Self>) {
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
}

/// How far a call had got: whether it still runs, the bytes it printed and
/// whether its budget was spent; `None` for any other block.
fn printed(block: &Block) -> Option<(bool, usize, bool)> {
    match block {
        Block::ToolCall {
            status, progress, ..
        } => Some((
            *status == ToolStatus::Running,
            progress.text.len(),
            progress.spent,
        )),
        _ => None,
    }
}

/// What a step is drawn from: its key, the block it is now, the background
/// job it is part of and what a turn read back from its record did not
/// keep of it.
pub(super) struct StepSource<'a> {
    pub key: &'a StepKey,
    pub block: &'a Block,
    pub link: Option<&'a JobLink>,
    pub not_kept: Option<&'a agent::turn::trace::NotKept>,
}

/// Draw `block` again if it is not what the pane drew last: another step, a
/// step that settled or printed more, a theme that changed. Says whether it
/// did.
pub(super) fn refresh(pane: &mut Pane, source: StepSource<'_>, tokens: &Tokens, cx: &App) -> bool {
    let StepSource {
        key,
        block,
        link,
        not_kept,
    } = source;
    let id = std::ptr::from_ref(block).addr();
    let progress = printed(block);
    let same = pane.drawn.as_ref().is_some_and(|drawn| {
        drawn.key == *key
            && drawn.block == id
            && drawn.progress == progress
            && drawn.link.as_ref() == link
            && drawn.dark == tokens.dark
    });
    if same {
        return false;
    }
    let content = detail::content_in(block, link);
    let diff = match &content {
        Content::Diff(change) => Some(Rc::new(DiffBlock::build(
            change,
            Extent::Whole,
            &highlight_theme(cx),
            tokens,
        ))),
        _ => None,
    };
    pane.drawn = Some(DrawnStep {
        key: key.clone(),
        block: id,
        progress,
        link: link.cloned(),
        dark: tokens.dark,
        lines: Rc::new(kept_lines(content.lines(), not_kept)),
        diff,
        tab: None,
        folds: None,
    });
    true
}

/// `lines`, then what the record of a turn read back did not keep of the
/// step, each in a hint under a blank row.
fn kept_lines(
    mut lines: Vec<DetailRow>,
    not_kept: Option<&agent::turn::trace::NotKept>,
) -> Vec<DetailRow> {
    let said = not_kept.map(detail::not_kept).unwrap_or_default();
    if !said.is_empty() {
        lines.push(DetailRow {
            text: String::new(),
            tone: PieceTone::Hint,
        });
        lines.extend(said.into_iter().map(|piece| DetailRow {
            text: piece.text,
            tone: piece.tone,
        }));
    }
    lines
}
