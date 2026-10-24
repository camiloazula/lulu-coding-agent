//! A turn's first row (`app.md` §9.4): your message behind an `accent` bar,
//! or, once the turn is done and is not the last, the one row it folds to.

use agent::present;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, TestSupportExt as _,
};

use super::frame::FrameTurn;
use super::images;
use super::plan;
use super::Paint;
use crate::icons::Glyph;
use crate::pictures::Picture;

/// What a folded row's words may take of its width.
const WORDS_SHARE: f32 = 0.36;

/// Where your words start in the message row of a turn that folds again
/// (`user_bar`): the chevron's 14 px and its 2 px margin, the 10 px gap,
/// the 3 px bar and the 10 px gap. The rest of an unfolded earlier turn
/// starts there too, in its band.
pub(super) const WORDS_INSET: f32 = 14. + 2. + 10. + 3. + 10.;

/// A finished turn as one row: `▸`, your words cut to a third of the width
/// behind the bar, the summary in muted, `N steps · +A −D · time`.
pub(super) fn folded(p: &Paint, ix: usize, at: usize, turn: &FrameTurn) -> AnyElement {
    let t = p.t;
    let meta = folded_meta(turn);
    h_flex()
        .id(("folded", ix))
        .test_support()
        .aria_label(first_line(plan::message_words(turn)))
        .aria_value(meta.clone())
        .aria_expanded(false)
        .cursor_pointer()
        .items_center()
        .gap(px(12.))
        .mx(px(-8.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(4.))
        .font_family(p.mono.clone())
        .text_size(px(12.5))
        .line_height(px(20.))
        .hover(move |row| row.bg(t.raised))
        .on_click(p.act(move |state| state.toggle_turn(at)))
        .child(div().w(px(14.)).flex_none().child(Glyph::Folded.icon(&t)))
        .child(
            div()
                .flex_none()
                .max_w(relative(WORDS_SHARE))
                .truncate()
                .border_l(px(3.))
                .border_color(t.accent)
                .pl(px(8.))
                .text_color(t.text)
                .child(first_line(plan::message_words(turn))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(p.sans.clone())
                .text_size(px(13.))
                .text_color(t.muted)
                .child(turn.summary.clone()),
        )
        .child(div().flex_none().text_color(t.hint).child(meta))
        .into_any_element()
}

/// `3 steps · +4 −2 · 8.1s`: what the turn did, in the words of
/// `agent::present`; a turn replayed from a saved session did not keep it, and
/// says nothing rather than a count of nothing (the notice above the saved
/// turns says why).
pub(super) fn folded_meta(turn: &FrameTurn) -> String {
    if turn.saved {
        return String::new();
    }
    let mut facts = Vec::new();
    if turn.steps > 0 {
        facts.push(format!(
            "{} {}",
            turn.steps,
            if turn.steps == 1 { "step" } else { "steps" }
        ));
    }
    if turn.added > 0 || turn.removed > 0 {
        facts.push(format!("+{} −{}", turn.added, turn.removed));
    }
    if let Some(ms) = turn.elapsed_ms {
        facts.push(present::duration(ms));
    }
    facts.join(present::FACT_SEPARATOR)
}

fn first_line(words: &str) -> String {
    words.lines().next().unwrap_or_default().to_string()
}

/// Your message behind the bar; the `@path`s in it in their colour, and a
/// `/command` in `accent`. A turn that can fold carries the chevron that
/// folds it again, before the bar where the folded row's `▸` is. The images it carried are thumbnails under
/// the words (`images`).
#[allow(clippy::too_many_arguments)]
pub(super) fn user_bar(
    p: &Paint,
    ix: usize,
    at: usize,
    text: &str,
    verb_len: Option<usize>,
    refold: bool,
    pictures: &[Picture],
    cx: &mut App,
) -> AnyElement {
    let t = p.t;
    let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    if let Some(len) = verb_len {
        let end = text
            .char_indices()
            .nth(len)
            .map_or(text.len(), |(at, _)| at);
        marks.push((
            0..end,
            HighlightStyle {
                color: Some(t.accent),
                font_weight: Some(FontWeight::BOLD),
                ..HighlightStyle::default()
            },
        ));
    }
    for range in at_paths(text) {
        if marks.last().is_none_or(|(last, _)| last.end <= range.start) {
            marks.push((
                range,
                HighlightStyle {
                    color: Some(t.tag_path),
                    ..HighlightStyle::default()
                },
            ));
        }
    }
    let words: SharedString = text.to_string().into();
    let group: SharedString = format!("user-{ix}").into();
    h_flex()
        .id(("user", ix))
        .test_support()
        .group(group.clone())
        .items_stretch()
        .gap(px(10.))
        .font_family(p.mono.clone())
        .text_size(px(12.5))
        .line_height(px(20.))
        .when(refold, |row| {
            row.cursor_pointer()
                .hover(move |row| row.bg(t.raised))
                .on_click(p.act(move |state| state.toggle_turn(at)))
        })
        .when(refold, |row| {
            // The chevron sits where the folded row's `▸` does, so that the bar
            // lines up with the folded rows' bars.
            row.child(
                div()
                    .w(px(14.))
                    .mr(px(2.))
                    .flex_none()
                    .pt(px(3.))
                    .child(Glyph::Unfolded.icon(&t)),
            )
        })
        .child(div().w(px(3.)).flex_none().rounded(px(1.)).bg(t.accent))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .text_color(t.text)
                .child(StyledText::new(words).with_highlights(marks))
                .children((!pictures.is_empty()).then(|| images::row(p, ix, at, pictures, cx))),
        )
        // Your words alone, at the message's end (§15).
        .child(div().flex_none().self_end().child(p.copier().control(
            group,
            format!("copy-message-{at}").into(),
            "Copy your message",
            text.to_string(),
        )))
        .into_any_element()
}

/// The `@path` words of a message, as byte ranges. This is the TUI's
/// typed-text rule (`tui/typed.rs`) for paths alone; #472 promotes it to
/// `agent::typed`, and this goes when that lands.
pub(super) fn at_paths(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, c.is_whitespace()) {
            (None, false) if c == '@' => start = Some(at),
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
            summary: "The card lives in tui/shell.rs.".to_string(),
            raw_len: 0,
            last_stamp: 0,
        }
    }

    #[test]
    fn a_folded_turn_says_its_steps_its_lines_and_its_time() {
        assert_eq!(folded_meta(&turn(3, 0, 0, Some(8_100))), "3 steps · 8.1s");
        assert_eq!(
            folded_meta(&turn(5, 4, 2, Some(24_800))),
            "5 steps · +4 −2 · 24.8s"
        );
        assert_eq!(folded_meta(&turn(1, 0, 0, None)), "1 step");
        assert_eq!(folded_meta(&turn(0, 0, 0, Some(900))), "900ms");
    }

    #[test]
    fn a_turn_replayed_from_a_saved_session_counts_nothing() {
        let saved = FrameTurn {
            saved: true,
            ..turn(0, 0, 0, Some(0))
        };
        assert_eq!(folded_meta(&saved), "", "not `0ms`: it kept no time");
    }

    #[test]
    fn the_at_paths_of_a_message_are_found_by_their_bytes() {
        let text = "the card should say @clients/cli/src/tui/shell.rs esc skip @ alone @a.rs";
        let found: Vec<&str> = at_paths(text).iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(found, ["@clients/cli/src/tui/shell.rs", "@a.rs"]);
        assert!(at_paths("no tags here").is_empty());
    }
}
