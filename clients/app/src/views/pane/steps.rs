//! The Steps tab (`app.md` §14, tui.md §9.15): the step's row and where it
//! is in the walk (`7 of 27 · turn 2`, `walk`) on a rule, its whole content
//! below. What a step opens and how it is searched is `agent::turn::detail`'s,
//! the TUI's own rules; this draws it.
//!
//! A running command shows the lines it has printed so far
//! (`AgentEvent::ToolProgress`, which the reducer puts on the step), and
//! follows them while the tab is at its end; the result takes over when the
//! command ends.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use agent::capabilities_core::ToolIdentity;
use agent::model::LabelTarget;
use agent::present;
use agent::turn::detail::{self, Content, PieceTone};
use agent::turn::diff::Extent;
use agent::turn::job::JobLink;
use agent::turn::{Block, ToolStatus};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, Context, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window,
};

use super::page::{call_row, CallRow};
use super::{row as row_height, DrawnStep, Pane, StepKey};
use crate::conversation::target_words;
use crate::icons::TraceNodeKind;
use crate::icons::{self, Glyph};
use crate::theme::{highlight_theme, mono, space, TextRole, TextSize, Tokens, Type, STRONG};
use crate::views::transcript::{render_diff, DiffBlock, DiffRow, Marks};
use crate::views::SessionView;

/// Chars before the code in a diff's row of content: the sign and a space.
const PREFIX: usize = 2;
/// Chars a tab is drawn as in a diff.
const TAB: usize = 4;

/// The tab's body: the title rule, the facts of the step, the content, and
/// the lower rule; a page of the Trace view in place of a step.
pub(super) fn tab(
    session_view: &mut SessionView,
    running: &[(String, u64)],
    tick: u32,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    if let Some(key) = session_view.pane.shown.clone().filter(StepKey::is_page) {
        return super::page::tab(session_view, &key, tokens, window, cx);
    }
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
    let width = session_view.pane_room(window);
    let upper = facts.map(|facts| {
        super::page::fact_sections(
            session_view,
            &facts.word,
            &facts.facts,
            width,
            tokens,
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
    let Some(at) = at else {
        return super::empty(
            "No step yet. The steps of the conversation open here as they happen.",
            tokens,
        );
    };
    let (key, block) = (&steps[at].0, steps[at].1);
    // The background job a `wait`, a `stop` or the `bash` step that started
    // it is about: a `wait` opens on its command, and each links to the
    // other steps of the job.
    let link = match key {
        StepKey::Call(call) => transcript.jobs().of(call).cloned(),
        _ => None,
    };
    let linked = link
        .as_ref()
        .and_then(|link| job_links(link, &steps, tokens, cx));
    // A running command that printed more while the reader was at the end of
    // what it had printed: the tab goes on showing the end.
    let following = block.is_running_step() && at_end(&pane.scroll, tokens.size);
    // A turn read back from its record says what the record did not keep.
    let not_kept = key
        .step_ref()
        .and_then(|step| conversation.transcript().not_kept(&step).cloned());
    if refresh(
        pane,
        key,
        block,
        link.as_ref(),
        not_kept.as_ref(),
        tokens,
        cx,
    ) && following
    {
        pane.scroll.scroll_to_bottom();
    }
    if pane.drawn.is_none() {
        return div().into_any_element();
    }
    let body = content(pane, tokens, cx);
    let lower = notice(pane, tokens);
    v_flex()
        .flex_1()
        .min_h_0()
        .child(head(block, &place, running, tick, tokens))
        .children(linked)
        .children(upper)
        .child(body)
        .children(lower)
        .into_any_element()
}

/// The content of what the tab shows (`pane.drawn`): a diff through the
/// transcript's diff block, else its lines in their tones, the search's
/// matches marked in either, in a scrolled box.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(super) fn content(
    pane: &mut Pane,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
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
    if let Some(row) = pane.reveal.take() {
        if diff.is_some() {
            pane.scroll
                .set_offset(point(px(0.), px(-(row as f32) * row_height(tokens.size))));
        } else {
            pane.scroll.scroll_to_item(row);
        }
    }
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
                    div()
                        .id(("pane-row", row_index))
                        .h(px(0.))
                        .overflow_hidden()
                        .into_any_element()
                }
                (Some((at, fold)), _) if fold.head == row_index => fold_head(
                    row_index,
                    row,
                    marks,
                    open.contains(&at),
                    &fold.summary,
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
                _ => {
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
            });
        }
        v_flex()
            .id("pane-content")
            .test_support()
            .children(rows)
            .into_any_element()
    };

    let holds = !lines.is_empty();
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

/// The row that heads a fold (a tool's name, `pane-row-N`): its chevron, its
/// name in its marks, and while folded what it holds in a line (the first
/// line of its description); a press opens it or folds it, and the pane
/// keeps that for the tool on the next Prompt node.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn fold_head(
    row_index: usize,
    row: &detail::DetailRow,
    marks: Vec<(Range<usize>, HighlightStyle)>,
    open: bool,
    summary: &str,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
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

/// Most of a job's `wait` and `stop` steps its `bash` step lists; the rest are
/// counted.
const WAITS_LISTED: usize = 3;

/// What links a step to the others of its background job (`agent::turn::job`),
/// under its title: a `wait` or a `stop` the `bash` step that started the job
/// (`Started by`), a `bash` step the `wait` and `stop` steps about its job
/// (`Waited on by`). Each is a row that opens its step. Nothing when the other
/// steps are not in the conversation.
fn job_links(
    link: &JobLink,
    steps: &[(StepKey, &Block)],
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let row = |call: &agent::turn::trace::CallRef| -> Option<CallRow> {
        let key = StepKey::Call(call.clone());
        let (_, Block::ToolCall { name, label, .. }) =
            steps.iter().find(|(step, _)| *step == key)?
        else {
            return None;
        };
        let run = ToolIdentity::parse(name) == Some(ToolIdentity::Bash);
        Some(CallRow {
            key,
            kind: if run {
                TraceNodeKind::Run
            } else {
                TraceNodeKind::Tool
            },
            word: label.verb.clone(),
            title: target_words(&label.target),
            meta: None,
        })
    };
    let (title, rows, more) = match link {
        JobLink::About { started_by, .. } => {
            let rows: Vec<CallRow> = started_by.iter().filter_map(row).collect();
            (present::STARTED_BY, rows, 0)
        }
        JobLink::Started { waited_by, .. } => {
            let rows: Vec<CallRow> = waited_by
                .iter()
                .take(WAITS_LISTED)
                .filter_map(row)
                .collect();
            (
                present::WAITED_BY,
                rows,
                waited_by.len().saturating_sub(WAITS_LISTED),
            )
        }
    };
    if rows.is_empty() {
        return None;
    }
    Some(
        v_flex()
            .id("pane-job")
            .test_support()
            .flex_none()
            .px(px(space::LARGE - space::SMALL))
            .pt(px(space::XS))
            .child(
                div()
                    .px(px(space::SMALL))
                    .slot(TextRole::Meta, tokens)
                    .strong()
                    .text_color(tokens.muted)
                    .child(title),
            )
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(at, row)| call_row(at, row, tokens, cx)),
            )
            .when(more > 0, |section| {
                section.child(
                    div()
                        .px(px(space::SMALL))
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.hint)
                        .child(format!("+{more} more")),
                )
            })
            .into_any_element(),
    )
}

/// Whether the content is scrolled to its end, or too short to scroll.
fn at_end(scroll: &ScrollHandle, size: TextSize) -> bool {
    let (offset, max) = (scroll.offset().y, scroll.max_offset().y);
    max <= px(1.) || offset <= -max + px(row_height(size))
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

/// Draw `block` again if it is not what the pane drew last: another step, a
/// step that settled or printed more, a theme that changed. Says whether it
/// did.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn refresh(
    pane: &mut Pane,
    key: &StepKey,
    block: &Block,
    link: Option<&JobLink>,
    not_kept: Option<&agent::turn::trace::NotKept>,
    tokens: &Tokens,
    cx: &App,
) -> bool {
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

/// The title rule: the step's row, where it is in the walk at its end.
fn head(
    block: &Block,
    place: &str,
    running: &[(String, u64)],
    tick: u32,
    tokens: &Tokens,
) -> AnyElement {
    let (icon, verb, target, meta): (AnyElement, String, String, String) = match block {
        Block::ToolCall {
            call_id,
            name,
            label,
            status,
            result,
            ..
        } => {
            let icon = match status {
                ToolStatus::Running => icons::ring(tokens, tick),
                ToolStatus::Done => Glyph::Done.element(tokens),
                ToolStatus::Error => Glyph::Failed.element(tokens),
                ToolStatus::Held(_) => Glyph::Notice.element(tokens),
            };
            let meta = running
                .iter()
                .find(|(id, _)| id == call_id)
                .filter(|_| *status == ToolStatus::Running)
                .map(|(_, ms)| format!("running {}", present::whole_seconds(ms / 1_000)))
                .or_else(|| {
                    matches!(status, ToolStatus::Held(_)).then(|| present::HELD_META.to_string())
                })
                .unwrap_or_default();
            let target = match &label.target {
                LabelTarget::None => String::new(),
                _ => target_words(&label.target),
            };
            let verb = present::settled_verb(name, &label.verb, result.as_deref());
            (icon, verb, target, meta)
        }
        Block::Thinking { elapsed_ms, .. } => (
            Glyph::Reasoning.element(tokens),
            elapsed_ms.map_or_else(
                || "Thinking…".to_string(),
                |ms| format!("Thought for {}", present::duration(ms)),
            ),
            String::new(),
            String::new(),
        ),
        Block::RejectedDraft {
            capability, reason, ..
        } => (
            Glyph::Retried.element(tokens),
            format!("{capability} rejected this draft"),
            agent::first_line(reason).to_string(),
            String::new(),
        ),
        _ => (
            div().into_any_element(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    h_flex()
        .id("pane-head")
        .test_support()
        .aria_value(SharedString::from(place.to_string()))
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(12.))
        .border_b_1()
        .border_color(tokens.line)
        .slot(TextRole::Ui, tokens)
        .child(div().w(px(14.)).flex_none().child(icon))
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(verb),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .child(target),
        )
        .child(div().flex_none().text_color(tokens.hint).child(meta))
        .child(
            div()
                .id("pane-counter")
                .test_support()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(SharedString::from(place.to_string())),
        )
        .into_any_element()
}

/// The matches of a search in a diff, by row of the block. A row of the
/// content is `<sign> <code>` (`agent::turn::detail`), so a match in the code
/// starts two chars in; a tab in it is the four spaces the block draws.
fn diff_marks(
    lines: &[detail::DetailRow],
    block: &DiffBlock,
    found: &[(usize, usize)],
    current: Option<usize>,
    query_len: usize,
    tokens: &Tokens,
) -> Marks {
    let mut marks = Marks::new();
    for (nth, (row, from)) in found.iter().enumerate() {
        let (Some(content), Some(DiffRow::Line(drawn))) = (lines.get(*row), block.rows.get(*row))
        else {
            continue;
        };
        let Some(start) = from.checked_sub(PREFIX) else {
            continue;
        };
        let code: Vec<char> = content.text.chars().skip(PREFIX).collect();
        // Chars of the drawn text up to the original char `at`.
        let drawn_chars = |at: usize| -> usize {
            code.iter()
                .take(at)
                .map(|ch| if *ch == '\t' { TAB } else { 1 })
                .sum()
        };
        let end = (start + query_len).min(code.len());
        let byte = |chars: usize| {
            drawn
                .text
                .char_indices()
                .nth(chars)
                .map_or(drawn.text.len(), |(at, _)| at)
        };
        let range = byte(drawn_chars(start))..byte(drawn_chars(end));
        let style = HighlightStyle {
            background_color: Some(tokens.accent_soft),
            font_weight: (current == Some(nth)).then_some(STRONG),
            ..HighlightStyle::default()
        };
        marks.entry(*row).or_default().push((range, style));
    }
    marks
}

/// The matches in line `row` as highlight ranges (bytes): on `accent_soft`,
/// the current one bold.
fn marks_in(
    text: &str,
    row: usize,
    found: &[(usize, usize)],
    current: Option<usize>,
    query_len: usize,
    tokens: &Tokens,
) -> Vec<(Range<usize>, HighlightStyle)> {
    found
        .iter()
        .enumerate()
        .filter(|(_, (at, _))| *at == row)
        .map(|(nth, (_, from))| {
            let start = text
                .char_indices()
                .nth(*from)
                .map_or(text.len(), |(byte, _)| byte);
            let end = text
                .char_indices()
                .nth(from + query_len)
                .map_or(text.len(), |(byte, _)| byte);
            let style = HighlightStyle {
                background_color: Some(tokens.accent_soft),
                font_weight: (current == Some(nth)).then_some(STRONG),
                ..HighlightStyle::default()
            };
            (start..end, style)
        })
        .collect()
}

/// `lines`, then what the record of a turn read back did not keep of the
/// step, each in a hint under a blank row.
fn kept_lines(
    mut lines: Vec<detail::DetailRow>,
    not_kept: Option<&agent::turn::trace::NotKept>,
) -> Vec<detail::DetailRow> {
    let said = not_kept.map(detail::not_kept).unwrap_or_default();
    if !said.is_empty() {
        lines.push(detail::DetailRow {
            text: String::new(),
            tone: PieceTone::Hint,
        });
        lines.extend(said.into_iter().map(|piece| detail::DetailRow {
            text: piece.text,
            tone: piece.tone,
        }));
    }
    lines
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// A match in a diff is marked on its row of the block, after the sign
    /// and through the four spaces a tab is drawn as.
    #[test]
    fn a_match_in_a_diff_is_marked_where_the_code_is_drawn() {
        let t = Tokens::dark();
        let change = present::FileChange {
            path: "a.txt".to_string(),
            before: Some("keep\n\told thing\n".to_string()),
            after: "keep\n\tnew thing\n".to_string(),
        };
        let block = DiffBlock::build(
            &change,
            Extent::Whole,
            &gpui_kit::component::highlighter::HighlightTheme::default_dark(),
            &t,
        );
        let lines = Content::Diff(change).lines();
        let found = detail::occurrences(lines.iter().map(|row| row.text.as_str()), "thing");
        assert_eq!(found.len(), 2, "one in the removed line, one in the added");
        let marks = diff_marks(&lines, &block, &found, Some(1), 5, &t);
        for (row, ranges) in &marks {
            let Some(DiffRow::Line(line)) = block.rows.get(*row) else {
                panic!("a code row");
            };
            let (range, style) = &ranges[0];
            assert_eq!(&line.text[range.clone()], "thing", "{}", line.text);
            assert_eq!(
                style.font_weight.is_some(),
                found[1].0 == *row,
                "only the current match is bold"
            );
        }
        assert_eq!(marks.len(), 2);
        // A match in the sign cell is not in the code.
        assert!(diff_marks(&lines, &block, &[(found[0].0, 0)], None, 1, &t).is_empty());
    }

    #[test]
    fn a_match_is_marked_by_bytes_not_chars() {
        let t = Tokens::dark();
        let marks = marks_in("é timeout", 0, &[(0, 2)], Some(0), 7, &t);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].0, 3..10, "after the two-byte é and the space");
        assert_eq!(marks[0].1.font_weight, Some(STRONG));
        let others = marks_in("é timeout", 0, &[(0, 2)], Some(1), 7, &t);
        assert_eq!(others[0].1.font_weight, None, "only the current is bold");
        assert!(marks_in("x", 1, &[(0, 0)], None, 1, &t).is_empty());
    }
}
