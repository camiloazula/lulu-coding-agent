//! The Steps tab (`app.md` §14, tui.md §9.15): the step's row and where it
//! is in the walk (`7 of 27 · turn 2`, `walk`) on a rule, its whole content
//! below. What a step opens and how it is searched is `agent::turn::detail`'s,
//! the TUI's own rules; this draws it.
//!
//! A running command shows the lines it has printed so far
//! (`AgentEvent::ToolProgress`, which the reducer puts on the step), and
//! follows them while the tab is at its end; the result takes over when the
//! command ends.

mod step_head;
mod step_marks;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use agent::turn::detail::{self, PieceTone};
use agent::turn::job::JobLink;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, Context, HighlightStyle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestSupportExt as _, Window,
};

use self::step_head::{head, job_links};
use self::step_marks::{diff_marks, marks_in};
use super::drawn_step::{refresh, StepSource};
use super::page::{FactsOf, StepFacts};
use super::{row as row_height, Pane, StepKey};
use crate::icons::{self, Glyph};
use crate::theme::{mono, space, TextRole, TextSize, Tokens, Type};
use crate::views::transcript::render_diff;
use crate::views::SessionView;

/// What a frame of the Steps tab wrote, and what its draw reads: the facts
/// of the step shown, its place in the walk, which step of the list it is
/// and the background job it is part of.
pub(super) struct StepsShown {
    running: Vec<(String, u64)>,
    tick: u32,
    facts: Option<StepFacts>,
    place: String,
    /// The step drawn, by its place in the list of steps; `None` while there
    /// is none.
    at: Option<usize>,
    link: Option<JobLink>,
}

impl StepsShown {
    /// The frame's writes, in the order the tab has always made them: the
    /// page reads the facts come from, the walk the place is read in, the
    /// step drawn again (and followed to its end while it prints), and the
    /// line a search brings into view.
    pub(super) fn of(
        session_view: &mut SessionView,
        running: Vec<(String, u64)>,
        tick: u32,
        tokens: &Tokens,
        cx: &mut Context<SessionView>,
    ) -> Self {
        // The facts of the step shown (the last when none is), from its turn's
        // trace, whichever way it was opened.
        let shown = {
            let steps = session_view.transcript.steps_by_turn();
            let wanted = session_view.pane.shown.as_ref();
            steps
                .iter()
                .find(|(_, step, _)| Some(step) == wanted)
                .or_else(|| steps.last())
                .map(|(turn, key, _)| (*turn, key.clone()))
        };
        let facts = shown.clone().and_then(|(turn, key)| {
            let (pages, source) = session_view.page_reads();
            pages.step_facts(turn, &key, &source)
        });
        let place = shown.map_or_else(String::new, |(turn, key)| {
            session_view.place_of(&key, Some(turn))
        });
        let SessionView {
            transcript,
            pane,
            conversation,
            ..
        } = session_view;
        let steps = transcript.steps();
        let count = steps.len();
        let at = pane
            .shown
            .as_ref()
            .and_then(|key| steps.iter().position(|(step, _)| step == key))
            .or(count.checked_sub(1));
        let mut shown = Self {
            running,
            tick,
            facts,
            place,
            at,
            link: None,
        };
        let Some(at) = at else {
            return shown;
        };
        let (key, block) = (&steps[at].0, steps[at].1);
        // The background job a `wait`, a `stop` or the `bash` step that started
        // it is about: a `wait` opens on its command, and each links to the
        // other steps of the job.
        let link = match key {
            StepKey::Call(call) => transcript.jobs().of(call).cloned(),
            _ => None,
        };
        // A running command that printed more while the reader was at the end of
        // what it had printed: the tab goes on showing the end.
        let following = block.is_running_step() && at_end(&pane.scroll, tokens.size);
        // A turn read back from its record says what the record did not keep.
        let not_kept = key
            .step_ref()
            .and_then(|step| conversation.transcript().not_kept(&step).cloned());
        if refresh(
            pane,
            StepSource {
                key,
                block,
                link: link.as_ref(),
                not_kept: not_kept.as_ref(),
            },
            tokens,
            cx,
        ) && following
        {
            pane.scroll.scroll_to_bottom();
        }
        reveal(pane, tokens);
        shown.link = link;
        shown
    }

    /// The tab's body: the title rule, the facts of the step, the content,
    /// and the lower rule.
    pub(super) fn draw(
        &self,
        session_view: &SessionView,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> AnyElement {
        let width = session_view.pane_room(window);
        let upper = self.facts.as_ref().map(|facts| {
            super::page::fact_sections(
                session_view,
                FactsOf {
                    word: &facts.word,
                    facts: &facts.facts,
                    width,
                    tokens,
                },
                window,
                cx,
            )
        });
        let upper = upper.and_then(|parts| {
            super::sections::upper(
                parts,
                super::page::upper_most(window),
                &session_view.pane.upper_scroll,
            )
        });
        let pane = &session_view.pane;
        let steps = session_view.transcript.steps();
        let Some(at) = self.at else {
            return super::empty(
                "No step yet. The steps of the conversation open here as they happen.",
                tokens,
            );
        };
        let block = steps[at].1;
        let linked = self
            .link
            .as_ref()
            .and_then(|link| job_links(link, &steps, tokens, cx));
        if pane.drawn.is_none() {
            return div().into_any_element();
        }
        let body = content(pane, tokens, cx);
        let lower = notice(pane, tokens);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(head(block, &self.place, &self.running, self.tick, tokens))
            .children(linked)
            .children(upper)
            .child(body)
            .children(lower)
            .into_any_element()
    }
}

/// The line a search asked to bring into view, taken: the content is
/// scrolled to it, by its offset in a diff and as an item in lines. Nothing
/// while no step is drawn.
pub(super) fn reveal(pane: &mut Pane, tokens: &Tokens) {
    let Some(drawn) = pane.drawn.as_ref() else {
        return;
    };
    let diff = drawn.diff.is_some();
    if let Some(row) = pane.reveal.take() {
        if diff {
            pane.scroll
                .set_offset(point(px(0.), px(-(row as f32) * row_height(tokens.size))));
        } else {
            pane.scroll.scroll_to_item(row);
        }
    }
}

/// The content of what the tab shows (`pane.drawn`): a diff through the
/// transcript's diff block, else its lines in their tones, the search's
/// matches marked in either, in a scrolled box.
pub(super) fn content(pane: &Pane, tokens: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let Some(drawn) = pane.drawn.as_ref() else {
        return div().into_any_element();
    };
    let lines = drawn.lines.clone();
    let diff = drawn.diff.clone();
    let found = pane.find.as_ref().map_or_else(Vec::new, |find| {
        detail::occurrences(
            lines.iter().map(|row| row.text.as_str()),
            &find.search.query,
        )
    });
    let current = pane.find.as_ref().map(|find| find.search.current);
    let query_len = pane
        .find
        .as_ref()
        .map_or(0, |find| find.search.query.chars().count());
    let mono = mono(cx);
    let content: AnyElement = if let Some(diff) = diff {
        // The matches of a search lie over the code, as in the other content.
        let marks = diff_marks(&lines, &diff, &found, current, query_len, tokens);
        let shown = if marks.is_empty() {
            diff
        } else {
            Rc::new(diff.marked(&marks))
        };
        div()
            .id("pane-content")
            .test_support()
            .child(render_diff(
                "pane-diff",
                &shown,
                tokens,
                &mono,
                |_, _, _| {},
            ))
            .into_any_element()
    } else {
        let folds = drawn.folds.clone();
        // The folds open: those the reader opened, and those a match of the
        // search is in, so a match is never hidden.
        let open: HashSet<usize> = folds.as_ref().map_or_else(HashSet::new, |read| {
            read.folds
                .iter()
                .enumerate()
                .filter(|(_, fold)| {
                    pane.sections.tools.contains(&lines[fold.head].text)
                        || found
                            .iter()
                            .any(|(row, _)| *row == fold.head || fold.body.contains(row))
                })
                .map(|(at, _)| at)
                .collect()
        });
        let mut rows = Vec::with_capacity(lines.len());
        for (row_index, row) in lines.iter().enumerate() {
            let marks = marks_in(&row.text, row_index, &found, current, query_len, tokens);
            let fold = folds.as_ref().and_then(|read| {
                read.fold_of(row_index)
                    .map(|at| (at, read.folds[at].clone()))
            });
            let group = folds.as_ref().and_then(|read| {
                read.groups
                    .iter()
                    .find(|group| group.row == row_index)
                    .cloned()
            });
            rows.push(match (fold, group) {
                // A row of a folded tool: kept as an empty row, so a row's
                // place among the rows is still its number.
                (Some((at, fold)), _) if fold.body.contains(&row_index) && !open.contains(&at) => {
                    folded_row(row_index)
                }
                (Some((at, fold)), _) if fold.head == row_index => fold_head(
                    Fold {
                        row_index,
                        row,
                        marks,
                        open: open.contains(&at),
                        summary: &fold.summary,
                    },
                    tokens,
                    cx,
                ),
                (_, Some(group)) => {
                    let names: Vec<String> = folds.as_ref().map_or_else(Vec::new, |read| {
                        read.folds[group.folds.clone()]
                            .iter()
                            .map(|fold| lines[fold.head].text.clone())
                            .collect()
                    });
                    let all_open = group.folds.clone().all(|at| open.contains(&at));
                    group_head(row_index, row, names, all_open, tokens, cx)
                }
                _ => plain_row(row_index, row, marks, tokens),
            });
        }
        v_flex()
            .id("pane-content")
            .test_support()
            .children(rows)
            .into_any_element()
    };

    let holds = !lines.is_empty();
    content_box(pane, holds, content, mono, tokens, cx)
}

/// A row of a folded tool: kept as an empty row, so a row's place among
/// the rows is still its number.
fn folded_row(row_index: usize) -> AnyElement {
    div()
        .id(("pane-row", row_index))
        .h(px(0.))
        .overflow_hidden()
        .into_any_element()
}

/// A row of lines in its tone, the search's matches in it marked.
fn plain_row(
    row_index: usize,
    row: &detail::DetailRow,
    marks: Vec<(Range<usize>, HighlightStyle)>,
    tokens: &Tokens,
) -> AnyElement {
    let colour = match row.tone {
        PieceTone::Text | PieceTone::Strong => tokens.text,
        PieceTone::Muted => tokens.muted,
        PieceTone::Hint => tokens.hint,
        PieceTone::Err => tokens.err,
    };
    div()
        .id(("pane-row", row_index))
        .test_support()
        .aria_label(row.text.clone())
        .min_h(px(row_height(tokens.size)))
        .text_color(colour)
        .when(row.tone == PieceTone::Strong, Type::strong)
        .child(StyledText::new(row.text.clone()).with_highlights(marks))
        .into_any_element()
}

/// The box the content scrolls in: it holds still, the content scrolls
/// inside it under a scrollbar that shows it does, and its copy button
/// (while it `holds` lines) stays in the corner.
fn content_box(
    pane: &Pane,
    holds: bool,
    content: AnyElement,
    mono: SharedString,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
    div()
        .flex_1()
        .min_h_0()
        .px(px(space::LARGE))
        .py(px(space::LARGE))
        .child(
            // The box holds still: the content scrolls inside it, under a
            // scrollbar that shows it does, and its copy button stays in
            // the corner.
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(tokens.bg)
                .border_1()
                .border_color(tokens.line)
                .rounded(px(4.))
                .child(
                    div()
                        .id("pane-body")
                        .test_support()
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&pane.scroll)
                        .code(TextRole::Ui, tokens, mono)
                        .pl(px(12.))
                        .pr(px(12. + COPY_ROOM))
                        .py(px(10.))
                        .child(content),
                )
                .when(holds, |frame| {
                    frame.child(
                        div()
                            .id("pane-content-copy")
                            .test_support()
                            .aria_label("Copy the content")
                            .absolute()
                            .top(px(space::XS + 2.))
                            .right(px(space::SMALL + 4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(COPY_BUTTON))
                            .rounded(px(4.))
                            .bg(tokens.bg)
                            .border_1()
                            .border_color(tokens.line)
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |button| button.bg(raised).text_color(text))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Copy the content")
                                    .build(window, cx)
                            })
                            .on_click(
                                cx.listener(|session_view, _, _, cx| session_view.copy_step(cx)),
                            )
                            .child(
                                gpui_kit::component::Icon::new(icons::Chrome::Copy.shape())
                                    .with_size(px(13.)),
                            ),
                    )
                })
                .vertical_scrollbar(&pane.scroll),
        )
        .into_any_element()
}

/// The content's copy button, square, in its box's top right corner.
const COPY_BUTTON: f32 = 24.;
/// The room the content keeps clear at its right for the copy button and
/// the scrollbar.
const COPY_ROOM: f32 = 20.;

/// The row that heads a fold, as the content found it: its number, its
/// line, the search's marks in it, whether the fold is open and what it
/// holds in a line.
struct Fold<'a> {
    row_index: usize,
    row: &'a detail::DetailRow,
    marks: Vec<(Range<usize>, HighlightStyle)>,
    open: bool,
    summary: &'a str,
}

/// The row that heads a fold (a tool's name, `pane-row-N`): its chevron, its
/// name in its marks, and while folded what it holds in a line (the first
/// line of its description); a press opens it or folds it, and the pane
/// keeps that for the tool on the next Prompt node.
fn fold_head(fold: Fold<'_>, tokens: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let Fold {
        row_index,
        row,
        marks,
        open,
        summary,
    } = fold;
    let name = row.text.clone();
    let raised = tokens.raised;
    h_flex()
        .id(("pane-row", row_index))
        .test_support()
        .aria_label(row.text.clone())
        .aria_expanded(open)
        .min_w_0()
        .min_h(px(row_height(tokens.size)))
        .gap(px(space::SMALL))
        .items_center()
        .mx(px(-space::XS))
        .px(px(space::XS))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .on_click(cx.listener(move |session_view, _, _, cx| {
            if !session_view.pane.sections.tools.remove(&name) {
                session_view.pane.sections.tools.insert(name.clone());
            }
            cx.notify();
        }))
        .child(if open {
            Glyph::Unfolded.element(tokens)
        } else {
            Glyph::Folded.element(tokens)
        })
        .child(
            div()
                .flex_none()
                .text_color(tokens.text)
                .strong()
                .child(StyledText::new(row.text.clone()).with_highlights(marks)),
        )
        .when(!open && !summary.is_empty(), |head| {
            head.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(tokens.muted)
                    .child(SharedString::from(summary.to_string())),
            )
        })
        .into_any_element()
}

/// The row that heads a group of folds (a server's tools, `pane-row-N`):
/// its words in `muted`, and at its end `Expand all`, or `Fold all` once
/// every one of them is open.
fn group_head(
    row_index: usize,
    row: &detail::DetailRow,
    names: Vec<String>,
    all_open: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let raised = tokens.raised;
    let words = if all_open { "Fold all" } else { "Expand all" };
    h_flex()
        .id(("pane-row", row_index))
        .test_support()
        .aria_label(row.text.clone())
        .min_h(px(row_height(tokens.size)))
        .items_center()
        .when(row_index > 0, |head| head.mt(px(space::SMALL)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .strong()
                .child(row.text.clone()),
        )
        .child(
            div()
                .id(("pane-fold-all", row_index))
                .test_support()
                .aria_label(words)
                .flex_none()
                .px(px(space::XS))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(tokens.accent)
                .hover(move |button| button.bg(raised))
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    for name in &names {
                        if all_open {
                            session_view.pane.sections.tools.remove(name);
                        } else {
                            session_view.pane.sections.tools.insert(name.clone());
                        }
                    }
                    cx.notify();
                }))
                .child(words),
        )
        .into_any_element()
}

/// Under the content, only a notice (`Copied the content`): the search field
/// is the toolbar's, over it.
pub(super) fn notice(pane: &Pane, tokens: &Tokens) -> Option<AnyElement> {
    pane.notice.as_ref().map(|(words, failed)| {
        let glyph = if *failed {
            Glyph::Failed
        } else {
            Glyph::Notice
        };
        let colour = glyph.paint(tokens);
        h_flex()
            .id("pane-notice")
            .test_support()
            .flex_none()
            .gap(px(8.))
            .px(px(16.))
            .py(px(8.))
            .border_t_1()
            .border_color(tokens.line)
            .text_color(colour)
            .child(glyph.icon(tokens))
            .child(words.clone())
            .into_any_element()
    })
}

/// Whether the content is scrolled to its end, or too short to scroll.
fn at_end(scroll: &ScrollHandle, size: TextSize) -> bool {
    let (offset, max) = (scroll.offset().y, scroll.max_offset().y);
    max <= px(1.) || offset <= -max + px(row_height(size))
}
