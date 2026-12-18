//! A turn's two rows of its own (`app.md` §9.4, §15): your message, a bubble
//! at the column's right, and the one row a finished turn's work folds to.

use agent::present;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, HighlightStyle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _,
};

use super::frame::FrameTurn;
use super::images;
use super::RowPaint;
use crate::icons::Glyph;
use crate::pictures::Picture;
use crate::theme::{TextRole, Type as _, STRONG};

/// How much of the column a message's bubble may take.
const BUBBLE_SHARE: f32 = 0.78;

/// Your message shows at most this many lines; a longer one shows one fewer,
/// then `… N more lines` (the terminal's rule, `tui.md`).
const MESSAGE_MAX_LINES: usize = 6;

/// The finished turn's work as one row: `▸`, then `N steps · +A −D · time` in
/// `muted`, `▾` once opened. A click shows or hides the rows of the work in
/// place, behind a 1 px `line` rule.
pub(super) fn work_row(
    paint: &RowPaint,
    row_index: usize,
    at: usize,
    turn: &FrameTurn,
    open: bool,
) -> AnyElement {
    let tokens = paint.tokens;
    let meta = work_meta(turn);
    let present::WorkFacts { steps, lines, time } = work_facts(turn);
    // A separator stands between two facts, never before the first.
    let mut first = steps.is_none();
    let mut separator = move |row: gpui_kit::Div| {
        if std::mem::take(&mut first) {
            row
        } else {
            row.child(present::FACT_SEPARATOR)
        }
    };
    // The row is as wide as its words; the list gives it the column.
    h_flex()
        .child(
            h_flex()
                .id(("work", row_index))
                .test_support()
                .aria_label(format!("Work of turn {}", at + 1))
                .aria_value(meta)
                .aria_expanded(open)
                .cursor_pointer()
                .items_center()
                .gap(px(8.))
                .mx(px(-8.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(4.))
                .slot(TextRole::Ui, &paint.tokens)
                .text_color(tokens.muted)
                .hover(move |row| row.bg(tokens.raised).text_color(tokens.text))
                .on_click(paint.act(move |state| state.toggle_turn(at)))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .child(Glyph::fold(open).icon(&tokens)),
                )
                .child(
                    h_flex()
                        .child(steps.unwrap_or_default())
                        .when_some(lines, |row, (added, removed)| {
                            separator(row)
                                .child(div().text_color(tokens.ok).child(format!("+{added}")))
                                .child(" ")
                                .child(div().text_color(tokens.err).child(format!("−{removed}")))
                        })
                        .when_some(time, |row, time| separator(row).child(time)),
                ),
        )
        .into_any_element()
}

/// The facts of a turn's work, apart (`agent::present::WorkFacts`): `3
/// steps`, the lines its edits added and removed, and how long the turn
/// took; a turn replayed from a saved session did not keep them and has
/// none.
fn work_facts(turn: &FrameTurn) -> present::WorkFacts {
    if turn.saved {
        return present::WorkFacts::default();
    }
    present::WorkFacts::new(turn.steps, turn.added, turn.removed, turn.elapsed_ms)
}

/// `3 steps · +4 −2 · 8.1s`: what the turn did, in the words of
/// `agent::present`; a turn replayed from a saved session did not keep it, and
/// says nothing rather than a count of nothing (the notice above the saved
/// turns says why).
pub(super) fn work_meta(turn: &FrameTurn) -> String {
    work_facts(turn).text()
}

/// `text` as a bubble shows it: all of it, or when it runs past
/// [`MESSAGE_MAX_LINES`] lines and is not `whole`, its first lines and how
/// many it leaves out. Lines are the message's own (one that wraps is one).
pub(super) fn shown(text: &str, whole: bool) -> (&str, usize) {
    let text = text.trim_end();
    let lines = text.lines().count();
    if whole || lines <= MESSAGE_MAX_LINES {
        return (text, 0);
    }
    let keep = MESSAGE_MAX_LINES - 1;
    let end = text
        .match_indices('\n')
        .nth(keep - 1)
        .map_or(text.len(), |(at, _)| at);
    (text[..end].trim_end_matches('\r'), lines - keep)
}

/// Your message as its row draws it: the row, the turn (from 0) it opens,
/// its words, how many of their first characters are a `/command`, whether
/// it is shown whole, and the images it carried.
pub(super) struct Bubble<'a> {
    pub(super) row_index: usize,
    pub(super) at: usize,
    pub(super) text: &'a str,
    pub(super) verb_len: Option<usize>,
    pub(super) whole: bool,
    pub(super) pictures: &'a [Picture],
}

/// Your message: a bubble on `surface` at the column's right edge, as wide
/// as its words and no wider than 78% of the column, round, with no bar; the
/// `@path`s in it in their colour, and a `/command` in `accent`. Its copy
/// control shows under the pointer, left of the bubble, at its foot. A long
/// message shows its first lines and `… N more lines` (a click shows it
/// whole); the images it carried are thumbnails under the words (`images`).
pub(super) fn user_bubble(paint: &RowPaint, bubble: Bubble<'_>, cx: &mut App) -> AnyElement {
    let Bubble {
        row_index,
        at,
        text,
        verb_len,
        whole,
        pictures,
    } = bubble;
    let tokens = paint.tokens;
    let (cut, more) = shown(text, whole);
    let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    if let Some(len) = verb_len {
        let end = cut.char_indices().nth(len).map_or(cut.len(), |(at, _)| at);
        marks.push((
            0..end,
            HighlightStyle {
                color: Some(tokens.accent),
                font_weight: Some(STRONG),
                ..HighlightStyle::default()
            },
        ));
    }
    for range in at_paths(cut) {
        if marks.last().is_none_or(|(last, _)| last.end <= range.start) {
            marks.push((
                range,
                HighlightStyle {
                    color: Some(tokens.tag_path),
                    ..HighlightStyle::default()
                },
            ));
        }
    }
    let words: SharedString = cut.to_string().into();
    let group: SharedString = format!("user-{row_index}").into();
    let long = text.trim_end().lines().count() > MESSAGE_MAX_LINES;
    let bubble = v_flex()
        .id(("bubble", row_index))
        .test_support()
        .flex_shrink(1.)
        .min_w_0()
        .max_w(px(paint.measure * BUBBLE_SHARE))
        .px(px(14.))
        .py(px(8.))
        .rounded(px(12.))
        .bg(tokens.surface)
        .slot(TextRole::Body, &paint.tokens)
        .text_color(tokens.text)
        .child(StyledText::new(words).with_highlights(marks))
        .when(long, |bubble| {
            bubble.child(
                div()
                    .id(("more-lines", row_index))
                    .test_support()
                    .aria_label(if whole {
                        "Show less"
                    } else {
                        "Show the whole message"
                    })
                    .cursor_pointer()
                    .slot(TextRole::Ui, &paint.tokens)
                    .text_color(tokens.hint)
                    .hover(move |row| row.text_color(tokens.muted))
                    .on_click(paint.act(move |state| state.toggle_message(at)))
                    .child(if whole {
                        "Show less".to_string()
                    } else {
                        format!("… {more} more lines")
                    }),
            )
        })
        .children((!pictures.is_empty()).then(|| images::row(paint, row_index, at, pictures, cx)));
    // The bubble and its copy are one box at the column's right edge, so the
    // pointer over either shows the copy; the room left of the bubble is
    // always free.
    h_flex()
        .w_full()
        .justify_end()
        .child(
            h_flex()
                .id(("user", row_index))
                .test_support()
                .group(group.clone())
                .items_end()
                .gap(px(6.))
                .child(div().flex_none().pb(px(6.)).child(paint.copier().control(
                    group,
                    format!("copy-message-{at}").into(),
                    "Copy your message",
                    text.to_string(),
                )))
                .child(bubble),
        )
        .into_any_element()
}

/// The `@path` words of a message, as byte ranges. This is the TUI's
/// typed-text rule (`tui/typed.rs`) for paths alone.
pub(super) fn at_paths(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, ch) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, ch.is_whitespace()) {
            (None, false) if ch == '@' => start = Some(at),
            (None, false) => start = Some(usize::MAX),
            (Some(from), true) => {
                if from != usize::MAX && at - from > 1 {
                    found.push(from..at);
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(steps: usize, added: usize, removed: usize, ms: Option<u64>) -> FrameTurn {
        FrameTurn {
            message: Some("map the shell card code".to_string()),
            blocks: Vec::new(),
            done: true,
            steps,
            added,
            removed,
            elapsed_ms: ms,
            problem: false,
            saved: false,
            work: 0..0,
            raw_len: 0,
            last_stamp: 0,
        }
    }

    #[test]
    fn a_work_row_says_its_steps_its_lines_and_its_time() {
        assert_eq!(work_meta(&turn(3, 0, 0, Some(8_100))), "3 steps · 8.1s");
        assert_eq!(
            work_meta(&turn(5, 4, 2, Some(24_800))),
            "5 steps · +4 −2 · 24.8s"
        );
        assert_eq!(work_meta(&turn(1, 0, 0, None)), "1 step");
        assert_eq!(work_meta(&turn(0, 0, 0, Some(900))), "900ms");
    }

    #[test]
    fn a_turn_replayed_from_a_saved_session_counts_nothing() {
        let saved = FrameTurn {
            saved: true,
            ..turn(0, 0, 0, Some(0))
        };
        assert_eq!(work_meta(&saved), "", "not `0ms`: it kept no time");
    }

    #[test]
    fn the_at_paths_of_a_message_are_found_by_their_bytes() {
        let text = "the card should say @clients/cli/src/tui/shell.rs esc skip @ alone @a.rs";
        let found: Vec<&str> = at_paths(text)
            .iter()
            .map(|range| &text[range.clone()])
            .collect();
        assert_eq!(found, ["@clients/cli/src/tui/shell.rs", "@a.rs"]);
        assert!(at_paths("no tags here").is_empty());
    }

    #[test]
    fn a_short_message_is_shown_whole() {
        assert_eq!(shown("one\ntwo", false), ("one\ntwo", 0));
        let six = "1\n2\n3\n4\n5\n6";
        assert_eq!(shown(six, false), (six, 0), "six lines is not over six");
        assert_eq!(shown("trailing\n\n", false), ("trailing", 0));
    }

    #[test]
    fn a_long_message_shows_five_lines_and_counts_the_rest() {
        let text = "1\n2\n3\n4\n5\n6\n7\n8";
        assert_eq!(shown(text, false), ("1\n2\n3\n4\n5", 3));
        assert_eq!(shown(text, true), (text, 0), "a press shows it whole");
        let crlf = "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7";
        assert_eq!(shown(crlf, false), ("1\r\n2\r\n3\r\n4\r\n5", 2));
    }
}
