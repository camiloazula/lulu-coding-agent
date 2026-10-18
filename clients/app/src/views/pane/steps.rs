//! The Steps tab (`app.md` §14, tui.md §9.15): the step's row and `step N of
//! M` on a rule, its whole content below, the search field on the lower
//! rule. What a step opens and how it is searched is `agent::turn::detail`'s,
//! the TUI's own rules; this draws it.
//!
//! A command's output streams here only if the shell backend reports it as
//! it goes; the io capability's `bash` returns it whole when the command
//! ends, so a running command shows its command line and says so.

use std::ops::Range;
use std::rc::Rc;

use agent::model::LabelTarget;
use agent::present;
use agent::turn::detail::{self, Content, Tone};
use agent::turn::diff::Extent;
use agent::turn::{Block, ToolStatus, Verb};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _,
};

use super::{Drawn, Pane, StepKey, ROW};
use crate::conversation::target_words;
use crate::theme::{highlight_theme, mono, Tokens};
use crate::views::transcript::{render_diff, ring, DiffBlock, DiffRow, Marks};
use crate::views::Workspace;

/// Chars before the code in a diff's row of content: the sign and a space.
const PREFIX: usize = 2;
/// Chars a tab is drawn as in a diff.
const TAB: usize = 4;

/// What a running `Run` says in place of the output it cannot show yet.
pub(super) const NOT_STREAMED: &str =
    "Output arrives when the command ends: the shell backend does not stream it yet.";

/// The tab's body: the title rule, the content, and the lower rule.
pub(super) fn tab(
    ws: &mut Workspace,
    running: &[(String, u64)],
    tick: u32,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Workspace {
        transcript, pane, ..
    } = ws;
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
            t,
        );
    };
    let (key, block) = (&steps[at].0, steps[at].1);
    refresh(pane, key, block, t, cx);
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
                .set_offset(point(px(0.), px(-(row as f32) * ROW)));
        } else {
            pane.scroll.scroll_to_item(row);
        }
    }
    let streams_later = block.is_running_step()
        && matches!(block, Block::ToolCall { name, .. } if Verb::of(name) == Some(Verb::Run));

    let mono = mono(cx);
    let content: AnyElement = if let Some(diff) = diff {
        // The matches of a search lie over the code, as in the other content.
        let marks = diff_marks(&lines, &diff, &found, current, query_len, t);
        let shown = if marks.is_empty() {
            diff
        } else {
            Rc::new(diff.marked(&marks))
        };
        div()
            .id("pane-content")
            .test_support()
            .child(render_diff("pane-diff", &shown, t, &mono, |_, _, _| {}))
            .into_any_element()
    } else {
        let rows = lines.iter().enumerate().map(|(ix, row)| {
            let marks = marks_in(&row.text, ix, &found, current, query_len, t);
            let colour = match row.tone {
                Tone::Text | Tone::Strong => t.text,
                Tone::Muted => t.muted,
                Tone::Hint => t.hint,
                Tone::Err => t.err,
            };
            div()
                .id(("pane-row", ix))
                .test_support()
                .aria_label(row.text.clone())
                .min_h(px(ROW))
                .text_color(colour)
                .when(row.tone == Tone::Strong, |row| {
                    row.font_weight(FontWeight::BOLD)
                })
                .child(StyledText::new(row.text.clone()).with_highlights(marks))
        });
        v_flex()
            .id("pane-content")
            .test_support()
            .children(rows)
            .when(streams_later, |content| {
                content.child(
                    div()
                        .id("pane-not-streamed")
                        .test_support()
                        .mt(px(10.))
                        .text_color(t.hint)
                        .child(NOT_STREAMED),
                )
            })
            .into_any_element()
    };

    let body = div().flex_1().min_h_0().px(px(16.)).py(px(14.)).child(
        div()
            .id("pane-body")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&pane.scroll)
            .font_family(mono.clone())
            .text_size(px(12.5))
            .line_height(px(ROW))
            .bg(t.bg)
            .border_1()
            .border_color(t.line)
            .rounded(px(4.))
            .px(px(12.))
            .py(px(10.))
            .child(content),
    );

    let lower: Option<AnyElement> = if let Some(find) = pane.find.as_ref() {
        let place = find.search.place(found.len());
        Some(
            h_flex()
                .id("pane-find")
                .test_support()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(6.))
                .border_t_1()
                .border_color(t.line)
                .font_family(mono)
                .text_size(px(12.5))
                .on_action(cx.listener(|ws, _: &Escape, window, cx| ws.close_find(window, cx)))
                .child(div().font_weight(FontWeight::BOLD).child("/"))
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&find.input).appearance(false).bordered(false)),
                )
                .child(
                    div()
                        .id("pane-place")
                        .test_support()
                        .text_color(t.hint)
                        .child(place),
                )
                .into_any_element(),
        )
    } else {
        pane.notice.as_ref().map(|(words, failed)| {
            let (icon, colour) = if *failed {
                (IconName::CircleX, t.err)
            } else {
                (IconName::Info, t.muted)
            };
            h_flex()
                .id("pane-notice")
                .test_support()
                .flex_none()
                .gap(px(8.))
                .px(px(16.))
                .py(px(8.))
                .border_t_1()
                .border_color(t.line)
                .text_color(colour)
                .child(Icon::new(icon).small())
                .child(words.clone())
                .into_any_element()
        })
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .child(head(block, at, count, running, tick, t, cx))
        .child(body)
        .children(lower)
        .into_any_element()
}

/// Draw `block` again if it is not what the pane drew last: another step, a
/// step that settled, a theme that changed.
fn refresh(pane: &mut Pane, key: &StepKey, block: &Block, t: &Tokens, cx: &App) {
    let id = std::ptr::from_ref(block).addr();
    let same = pane
        .drawn
        .as_ref()
        .is_some_and(|drawn| drawn.key == *key && drawn.block == id && drawn.dark == t.dark);
    if same {
        return;
    }
    let content = detail::content(block);
    let diff = match &content {
        Content::Diff(change) => Some(Rc::new(DiffBlock::build(
            change,
            Extent::Whole,
            &highlight_theme(cx),
            t,
        ))),
        _ => None,
    };
    pane.drawn = Some(Drawn {
        key: key.clone(),
        block: id,
        dark: t.dark,
        lines: Rc::new(content.lines()),
        diff,
    });
}

/// The title rule: the step's row, `step N of M` at its end.
fn head(
    block: &Block,
    at: usize,
    count: usize,
    running: &[(String, u64)],
    tick: u32,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let (icon, verb, target, meta): (AnyElement, String, String, String) = match block {
        Block::ToolCall {
            call_id,
            label,
            status,
            ..
        } => {
            let icon = match status {
                ToolStatus::Running => ring(t, tick),
                ToolStatus::Done => Icon::new(IconName::CircleCheck)
                    .small()
                    .text_color(t.ok)
                    .into_any_element(),
                ToolStatus::Error => Icon::new(IconName::CircleX)
                    .small()
                    .text_color(t.err)
                    .into_any_element(),
            };
            let meta = running
                .iter()
                .find(|(id, _)| id == call_id)
                .filter(|_| *status == ToolStatus::Running)
                .map(|(_, ms)| format!("running {}", present::whole_seconds(ms / 1_000)))
                .unwrap_or_default();
            let target = match &label.target {
                LabelTarget::None => String::new(),
                _ => target_words(&label.target),
            };
            (icon, label.verb.clone(), target, meta)
        }
        Block::Thinking { elapsed_ms, .. } => (
            Icon::new(IconName::Sparkles)
                .small()
                .text_color(t.hint)
                .into_any_element(),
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
            Icon::new(IconName::RotateCcw)
                .small()
                .text_color(t.muted)
                .into_any_element(),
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
        .aria_value(detail::counter(at, count))
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(12.))
        .border_b_1()
        .border_color(t.line)
        .font_family(mono(cx))
        .text_size(px(12.5))
        .child(div().w(px(14.)).flex_none().child(icon))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(verb),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.muted)
                .child(target),
        )
        .child(div().flex_none().text_color(t.hint).child(meta))
        .child(
            div()
                .id("pane-counter")
                .test_support()
                .flex_none()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(detail::counter(at, count)),
        )
        .into_any_element()
}

/// The matches of a search in a diff, by row of the block. A row of the
/// content is `<sign> <code>` (`agent::turn::detail`), so a match in the code
/// starts two chars in; a tab in it is the four spaces the block draws.
fn diff_marks(
    lines: &[detail::Row],
    block: &DiffBlock,
    found: &[(usize, usize)],
    current: Option<usize>,
    query_len: usize,
    t: &Tokens,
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
            background_color: Some(t.accent_soft),
            font_weight: (current == Some(nth)).then_some(FontWeight::BOLD),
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
    t: &Tokens,
) -> Vec<(Range<usize>, HighlightStyle)> {
    found
        .iter()
        .enumerate()
        .filter(|(_, (at, _))| *at == row)
        .map(|(nth, (_, from))| {
            let start = text
                .char_indices()
                .nth(*from)
                .map_or(text.len(), |(b, _)| b);
            let end = text
                .char_indices()
                .nth(from + query_len)
                .map_or(text.len(), |(b, _)| b);
            let style = HighlightStyle {
                background_color: Some(t.accent_soft),
                font_weight: (current == Some(nth)).then_some(FontWeight::BOLD),
                ..HighlightStyle::default()
            };
            (start..end, style)
        })
        .collect()
}

#[cfg(test)]
mod tests {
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
        assert_eq!(marks[0].1.font_weight, Some(FontWeight::BOLD));
        let others = marks_in("é timeout", 0, &[(0, 2)], Some(1), 7, &t);
        assert_eq!(others[0].1.font_weight, None, "only the current is bold");
        assert!(marks_in("x", 1, &[(0, 0)], None, 1, &t).is_empty());
    }
}
