//! The live area (`app.md` §9.4, §7): under the transcript, while a turn
//! runs, its line (the critter doing the phase's scene, the word for what the
//! turn does with the light crossing it, the time and the tokens),
//! and the messages queued behind it, each with edit and remove. The line
//! lays out the box the critter is painted in and leaves the painting to
//! `views::live_mark`: a frame of the critter draws that view and never this
//! one.

use std::rc::Rc;

use agent::present;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    canvas, div, px, AnyElement, Context, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, StyledText,
    TestSupportExt as _,
};

use super::button::icon_button;
use super::turn::at_paths;
use crate::glint as light;
use crate::icons::{Chrome, Glyph};
use crate::scene;
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::column::{centred, COLUMN_MARGIN};
use crate::views::live_mark::MarkBox;
use crate::views::SessionView;

/// What the turn is doing, for its line.
pub(super) struct LiveLine<'a> {
    pub word: &'a str,
    pub elapsed_ms: u64,
    pub tokens: u32,
    /// How long the stream has delivered nothing, once it is quiet
    /// (`Phase::Quiet`): the line says so beside the time.
    pub quiet_ms: Option<u64>,
    /// How long the word has been the word: the light sweeps from then.
    pub word_ms: u64,
    /// A question waits on you: the light stops (the line is not drawn then,
    /// the question's card is).
    pub waiting: bool,
}

/// The cards, the line, then the queue: `None` when a turn does not run,
/// no card is up and nothing waits behind it.
///
/// A question is the one place for the eye while it waits: the line gives
/// way to its card (the step it is about says `waiting on you`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn area(
    session_view: &SessionView,
    t: &Tokens,
    mono: &SharedString,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let asking = session_view.conversation.question.is_some();
    let line = (session_view.conversation.running() && !asking).then(|| LiveLine {
        word: session_view.conversation.live().phase.label(),
        elapsed_ms: session_view
            .conversation
            .turn_elapsed_ms()
            .unwrap_or_default(),
        tokens: session_view.conversation.live().out_tokens,
        quiet_ms: session_view
            .conversation
            .live()
            .phase
            .quiet_since()
            .map(|since| since.elapsed().as_millis() as u64),
        word_ms: session_view.conversation.phase_ms(),
        waiting: false,
    });
    let waiting_behind = session_view.queued_messages();
    if line.is_none() && waiting_behind.is_empty() && !super::cards::any(session_view) {
        return None;
    }
    let still = session_view.ticker().is_still();
    let slot = session_view.live_slot();
    let view = cx.weak_entity();
    let cards = super::cards::live(session_view, t, mono, cx);
    Some(
        centred(
            v_flex()
                .id("live")
                .test_support()
                .gap(px(10.))
                .px(px(COLUMN_MARGIN))
                .pb(px(8.))
                .slot(TextRole::Ui, t)
                .children(cards)
                .children(line.map(|line| live_line(&line, t, still, &slot)))
                .children(
                    waiting_behind
                        .iter()
                        .enumerate()
                        .map(|(at, text)| queued(at, text, t, view.clone())),
                ),
        )
        .into_any_element(),
    )
}

/// Milliseconds the light takes to move one letter (the window's tick).
const GLINT_STEP_MS: u64 = 80;
/// The steps of nothing lit before the light comes round again.
const GLINT_GAP: usize = 6;

/// The highlights of the line's word: where the light is `word_ms` after the
/// word appeared. It enters from the left, crosses and leaves, so a new word
/// always begins its own sweep. Nothing while a question waits.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn sweep(line: &LiveLine<'_>, t: &Tokens) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    if line.waiting {
        return Vec::new();
    }
    let head = light::head(
        line.word_ms / GLINT_STEP_MS,
        line.word.chars().count(),
        GLINT_GAP,
    );
    light::marks(line.word, head, t)
}

/// The box the critter is painted in, the scene's stage (`crate::scene`: 44 px
/// of mark, 53 by 41 round it), reported to `slot` as it is laid out. It is
/// set in a column as tall as the critter is on both sides of its middle, so
/// that the line's row, which centres what it holds, centres the word and
/// the time on the critter and not on the stage, which has the room for
/// props above it.
fn mark_slot(slot: &Rc<MarkBox>) -> impl gpui_kit::IntoElement {
    let slot = slot.clone();
    let (width, height) = scene::stage_px();
    div()
        .flex_none()
        .relative()
        .w(px(width))
        .h(px(2. * scene::middle()))
        .child(
            div()
                .id("live-mark")
                .test_support()
                .absolute()
                .top_0()
                .left_0()
                .w(px(width))
                .h(px(height))
                .child(
                    canvas(
                        move |bounds, _, cx| slot.place(bounds, cx),
                        |_, (), _, _| {},
                    )
                    .size_full(),
                ),
        )
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn live_line(line: &LiveLine<'_>, t: &Tokens, still: bool, slot: &Rc<MarkBox>) -> AnyElement {
    let t = *t;
    let marks = if still { Vec::new() } else { sweep(line, &t) };
    let word = StyledText::new(line.word.to_string()).with_highlights(marks);
    h_flex()
        .id("liveline")
        .test_support()
        .items_center()
        .gap(px(10.))
        .child(mark_slot(slot))
        .child(div().strong().text_color(t.accent).child(word))
        .child(div().text_color(t.hint).child(facts(line)))
        .into_any_element()
}

/// The line's facts after its word: the turn's time, the tokens so far, and,
/// while the stream is quiet, what may be going on and for how long
/// (`present::QUIET_CALL`): `42s · writing a tool call, no output yet 14s`.
fn facts(line: &LiveLine<'_>) -> String {
    let mut facts = vec![present::whole_seconds(line.elapsed_ms / 1_000)];
    if line.tokens > 0 {
        facts.push(format!(
            "{} tokens",
            present::tokens(u64::from(line.tokens))
        ));
    }
    if let Some(quiet_ms) = line.quiet_ms {
        facts.push(format!(
            "{} {}",
            present::QUIET_CALL,
            present::whole_seconds(quiet_ms / 1_000)
        ));
    }
    facts.join(present::FACT_SEPARATOR)
}

/// `↳ then update @docs/design/tui.md`, and the icons that edit it or take
/// it out.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn queued(
    at: usize,
    text: &str,
    t: &Tokens,
    view: gpui_kit::WeakEntity<SessionView>,
) -> AnyElement {
    let t = *t;
    let marks: Vec<_> = at_paths(text)
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(t.tag_path),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    let (edit_view, remove_view) = (view.clone(), view);
    h_flex()
        .id(("queued", at))
        .test_support()
        .items_center()
        .gap(px(10.))
        .text_color(t.hint)
        .child(Glyph::Queued.icon(&t))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(StyledText::new(first_line(text)).with_highlights(marks)),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(2.))
                .child(icon_button(
                    ("edit-queued", at),
                    Chrome::Edit.icon(),
                    "Edit the queued message",
                    &t,
                    move |_, window, cx| {
                        let _ = edit_view.update(cx, |session_view, cx| {
                            session_view.edit_queued(at, window, cx);
                        });
                    },
                ))
                .child(icon_button(
                    ("remove-queued", at),
                    Chrome::Dismiss.icon(),
                    "Remove the queued message",
                    &t,
                    move |_, _, cx| {
                        let _ = remove_view
                            .update(cx, |session_view, cx| session_view.remove_queued(at, cx));
                    },
                )),
        )
        .into_any_element()
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(word: &'static str, ms: u64, waiting: bool) -> Vec<String> {
        let line = LiveLine {
            word,
            elapsed_ms: 0,
            tokens: 0,
            quiet_ms: None,
            word_ms: ms,
            waiting,
        };
        sweep(&line, &Tokens::dark())
            .into_iter()
            .map(|(range, _)| word[range].to_string())
            .collect()
    }

    #[test]
    fn a_new_word_starts_its_sweep_at_its_first_letter() {
        assert_eq!(lit("Running", 0, false), ["R"]);
        assert_eq!(lit("Running", 80, false), ["R", "u"]);
        assert_eq!(lit("Running", 3 * 80, false), ["u", "n", "n"]);
    }

    #[test]
    fn the_light_leaves_the_word_and_comes_round_again() {
        // Past the last letter plus the light's width: nothing is lit.
        assert!(lit("Running", 10 * 80, false).is_empty());
        let round = (7 + light::WIDTH + GLINT_GAP) as u64 * GLINT_STEP_MS;
        assert_eq!(lit("Running", round, false), ["R"]);
    }

    #[test]
    fn the_light_stops_while_a_question_waits() {
        assert!(lit("Running", 240, true).is_empty());
    }

    #[test]
    fn a_quiet_stream_adds_what_may_be_going_on_and_for_how_long() {
        let mut line = LiveLine {
            word: "Calling",
            elapsed_ms: 42_000,
            tokens: 1_200,
            quiet_ms: None,
            word_ms: 0,
            waiting: false,
        };
        assert_eq!(facts(&line), "42s · 1.2k tokens");
        line.quiet_ms = Some(14_500);
        assert_eq!(
            facts(&line),
            "42s · 1.2k tokens · writing a tool call, no output yet 14s"
        );
    }
}
