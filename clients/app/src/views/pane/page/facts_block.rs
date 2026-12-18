//! The facts block over a step or a page, and how it lays out: a name
//! column as wide as its longest name, two facts to a row only when both fit
//! whole; and where a turn's time went.

use agent::present;
use agent::turn::trace::{Fact, FactTone, Share, Track};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use crate::icons::TraceNodeKind;
use crate::theme::{space, text_width, Colour, TextRole, Tokens, Type as _};
use crate::views::pane::sections::{self, PaneSection};
use crate::views::SessionView;

/// One fact (number `at` of its block): its name in `hint` in a column
/// `name_w` wide, its value in its tone, its box never under `least` wide.
fn fact(
    fact: &Fact,
    at: usize,
    name_w: f32,
    least: f32,
    one_line: bool,
    tokens: &Tokens,
) -> AnyElement {
    let colour = match fact.tone {
        FactTone::Plain => tokens.text,
        FactTone::Quiet => tokens.hint,
        FactTone::Warn => tokens.warn,
        FactTone::Err => tokens.err,
    };
    h_flex()
        .min_w_0()
        .gap(px(space::SMALL))
        .items_start()
        .child(
            div()
                .id(("pane-fact-name", at))
                .test_support()
                .flex_none()
                .w(px(name_w))
                .text_color(tokens.hint)
                .truncate()
                .child(fact.name),
        )
        .child(
            div()
                .id(("pane-fact-value", at))
                .test_support()
                .aria_label(SharedString::from(fact.value.clone()))
                .flex_1()
                .min_w(px(least))
                .text_color(colour)
                .when(one_line, |value| value.min_w_0().truncate())
                .child(SharedString::from(fact.value.clone())),
        )
        .into_any_element()
}

/// The facts as a caption sets them: one under the other, the names in a
/// column, each value on one line cut with `…` (a list says how many).
pub(in crate::views) fn fact_rows(facts: &[Fact], tokens: &Tokens) -> AnyElement {
    let name_w = names_width(tokens);
    v_flex()
        .gap(px(space::XS))
        .slot(TextRole::Meta, tokens)
        .children(facts.iter().enumerate().map(|(at, one)| {
            div()
                .min_w_0()
                .child(fact(one, at, name_w, 0., true, tokens))
        }))
        .into_any_element()
}

/// A fact's value longer than this many characters takes a row of its own
/// in the facts block (a model's name), whatever the room.
const LONG_VALUE: usize = 16;

/// The room a caption's fact name takes: the longest name, `Waited on you`
/// (a caption is as wide at every text size, and holds few facts).
pub(super) fn names_width(tokens: &Tokens) -> f32 {
    (7.5 * TextRole::Meta.size_at(tokens.size)).round()
}

/// A kind's tile and its type's word in the kind's colour.
pub(in crate::views) fn kind_word(kind: TraceNodeKind, word: &str, tokens: &Tokens) -> AnyElement {
    h_flex()
        .flex_none()
        .gap(px(space::SMALL))
        .items_center()
        .child(crate::views::trace::tile(
            kind,
            space::compact(tokens.size),
            tokens,
        ))
        .child(
            div()
                .slot(TextRole::Meta, tokens)
                .strong()
                .text_color(kind.paint(tokens))
                .child(SharedString::from(word.to_string())),
        )
        .into_any_element()
}

/// How the facts block lays its facts out in a row `room` wide, from how
/// wide their words are drawn (`width`): the name column, as wide as the
/// longest name; each fact's least width, its name column and its widest
/// word (a value never breaks inside a word that fits the row), never more
/// than the row (a word wider than the row, a long id or a run of text with
/// no space, breaks by character as the last resort); and whether it shares its row
/// with the next: two short facts to a row when every short value fits
/// whole in half of it (so the names of both columns line up), else one. A
/// long value (a model's name) takes a row of its own, and a fact left alone
/// on its row takes all of it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::views) struct FactsLayout {
    pub name_w: f32,
    pub least: Vec<f32>,
    pub shares: Vec<bool>,
}

/// The room between a fact's name and its value, and after its value.
const FACT_GAP: f32 = space::SMALL;

impl FactsLayout {
    pub(in crate::views) fn of(facts: &[Fact], room: f32, width: impl Fn(&str) -> f32) -> Self {
        let name_w = facts
            .iter()
            .map(|fact| width(fact.name))
            .fold(0., f32::max)
            .ceil();
        let around = name_w + 2. * FACT_GAP;
        let least = facts
            .iter()
            .map(|fact| {
                let word = fact
                    .value
                    .split_whitespace()
                    .map(&width)
                    .fold(0., f32::max)
                    .ceil();
                // A word wider than the row breaks where it must, and
                // never leaves the pane.
                (around + word).min(room)
            })
            .collect();
        let long = |fact: &Fact| fact.value.chars().count() > LONG_VALUE;
        let cell = facts
            .iter()
            .filter(|fact| !long(fact))
            .map(|fact| width(&fact.value).ceil())
            .fold(0., f32::max);
        let two = 2. * (around + cell) <= room;
        let shares = facts.iter().map(|fact| two && !long(fact)).collect();
        Self {
            name_w,
            least,
            shares,
        }
    }
}

/// What the facts over a step or a page are drawn from: the node's word,
/// its facts, the room they lay out in and the theme's tokens.
pub(in crate::views::pane) struct FactsOf<'a> {
    pub word: &'a str,
    pub facts: &'a [Fact],
    pub width: f32,
    pub tokens: &'a Tokens,
}

/// The sections over a step or a page (`sections`): its Details, the facts
/// two to a row where they fit whole ([`facts_block`]), then a section for
/// each fact that is a long list, which the details leave out.
pub(in crate::views::pane) fn fact_sections(
    session_view: &SessionView,
    facts: FactsOf<'_>,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Vec<AnyElement> {
    let FactsOf {
        word,
        facts,
        width,
        tokens,
    } = facts;
    let (lists, short): (Vec<&Fact>, Vec<&Fact>) =
        facts.iter().partition(|fact| !fact.items.is_empty());
    let short: Vec<Fact> = short.into_iter().cloned().collect();
    let mut out = Vec::new();
    if !short.is_empty() {
        let copy = sections::facts_text(&short);
        let block = facts_block(word, &short, width, tokens, window, cx);
        out.push(sections::section(
            session_view,
            sections::Head {
                section: PaneSection::Details,
                title: present::DETAILS,
                summary: None,
                copy,
            },
            move || block,
            tokens,
            cx,
        ));
    }
    for fact in lists {
        let body = sections::list(session_view, fact, tokens, cx);
        out.push(sections::section(
            session_view,
            sections::Head {
                section: PaneSection::List(fact.name),
                title: fact.name,
                summary: Some(sections::list_summary(fact)),
                copy: fact.items.join("\n"),
            },
            move || body,
            tokens,
            cx,
        ));
    }
    out
}

/// The facts of a step or a page (`pane-facts`) in a pane `width` wide,
/// two to a row where they fit whole, so the step under it keeps its room
/// ([`FactsLayout`]); its section names it.
fn facts_block(
    word: &str,
    facts: &[Fact],
    width: f32,
    tokens: &Tokens,
    window: &Window,
    cx: &App,
) -> AnyElement {
    // The pane's padding at each side and its rule at the left.
    let room = width - 2. * space::LARGE - 1.;
    let layout = FactsLayout::of(facts, room, |text| {
        text_width(text, TextRole::Meta, tokens, window, cx)
    });
    v_flex()
        .id("pane-facts")
        .test_support()
        .aria_label(SharedString::from(word.to_string()))
        .aria_value(SharedString::from(
            facts
                .iter()
                .map(|fact| format!("{}: {}", fact.name, fact.value))
                .collect::<Vec<_>>()
                .join(present::FACT_SEPARATOR),
        ))
        .flex_none()
        .px(px(space::LARGE))
        .pb(px(space::MEDIUM))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_y(px(space::XS))
                .slot(TextRole::Meta, tokens)
                .children(facts.iter().enumerate().map(|(at, one)| {
                    let least = layout.least[at];
                    let cell = div().min_w(px(least)).pr(px(FACT_GAP));
                    // Two that share a row split it evenly; one alone, or
                    // a long one, takes the row.
                    let cell = if layout.shares[at] {
                        cell.flex_grow(1.).flex_basis(relative(0.5))
                    } else {
                        cell.w_full()
                    };
                    cell.child(fact(
                        one,
                        at,
                        layout.name_w,
                        (least - layout.name_w - 2. * FACT_GAP).max(0.),
                        false,
                        tokens,
                    ))
                })),
        )
        .into_any_element()
}

/// A lane's colour, as the Far block paints it.
fn share_colour(track: Track, tokens: &Tokens) -> Colour {
    match track {
        Track::You => tokens.muted,
        Track::Model => tokens.ahead,
        Track::Tools => tokens.tag_path,
        Track::Waiting => tokens.warn,
    }
}

/// Where a turn's time went: a row a lane, its name, a bar of its share and
/// its words (`36% · 2.2s`).
pub(super) fn shares(shares: &[Share], tokens: &Tokens) -> AnyElement {
    let name_w = names_width(tokens);
    v_flex()
        .id("pane-shares")
        .test_support()
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::LARGE))
        .pb(px(space::MEDIUM))
        .slot(TextRole::Meta, tokens)
        .children(shares.iter().map(|share| {
            let filled = f32::from(share.percent) / 100.;
            h_flex()
                .gap(px(space::SMALL))
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(tokens.hint)
                        .truncate()
                        .child(share.name()),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(space::SMALL))
                        .rounded(px(2.))
                        .bg(tokens.raised)
                        .child(
                            div()
                                .h_full()
                                .w(relative(filled))
                                .rounded(px(2.))
                                .bg(share_colour(share.track, tokens)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(tokens.text)
                        .child(SharedString::from(share.words())),
                )
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(name: &'static str, value: &str) -> Fact {
        Fact {
            name,
            value: value.to_string(),
            tone: FactTone::Plain,
            items: Vec::new(),
        }
    }

    /// Every letter 8 px wide.
    fn width(text: &str) -> f32 {
        text.chars().count() as f32 * 8.
    }

    /// The name column is the longest name; a value's least room is its
    /// widest word, never more than the row; short facts share a row only
    /// when every short value fits whole in half of it; a long value never
    /// shares.
    #[test]
    fn facts_share_a_row_only_when_they_fit_whole() {
        let facts = [
            fact("Model", "nemotron-3.5-lightning"),
            fact("Status", "Answered"),
            fact("Waited on you", "3.1s, allowed"),
            fact("Cache", "not kept"),
        ];
        let wide = FactsLayout::of(&facts, 728., width);
        assert_eq!(wide.name_w, 13. * 8., "the longest name");
        assert_eq!(
            wide.least,
            [
                104. + 16. + 22. * 8.,
                104. + 16. + 8. * 8.,
                104. + 16. + 7. * 8.,
                104. + 16. + 4. * 8.,
            ],
            "the name column, the gaps and the widest word"
        );
        assert_eq!(wide.shares, [false, true, true, true]);
        // Half the row is less than a name and the widest short value whole.
        let narrow = FactsLayout::of(&facts, 288., width);
        assert_eq!(narrow.shares, [false; 4]);
        assert_eq!(
            narrow.least[1..],
            wide.least[1..],
            "a word that fits keeps its room"
        );
        assert_eq!(
            narrow.least[0], 288.,
            "a word wider than the row takes the row and no more: it breaks"
        );
    }
}
