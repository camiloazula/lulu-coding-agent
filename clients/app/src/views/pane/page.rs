//! What the Steps tab says of a node of the Trace view (`app.md` §14, §16):
//! the facts block over a step, and the page of a node that is no step (a
//! request, your message, a fold, a wait, a hook or a cut, a saved answer, a
//! whole turn). Every fact and word is the SDK's (`agent::turn::trace`'s
//! facts); this reads the turn and draws them.
//!
//! A page is a stop of the walk as a step is (`walk`): previous and next go
//! from it to the stops around it, and its rule says where it is. A page that
//! holds a text (a request's reply, your message, a saved answer) is searched
//! and copied as a step is; one that holds none leaves search and copy
//! unbound.
//!
//! The facts block never breaks a word: its name column is as wide as its
//! longest name, a value's box never narrower than its widest word, two facts
//! share a row only when both fit whole, and a lone fact takes the row.

use std::rc::Rc;

use agent::present;
use agent::turn::detail::{Row, Tone};
use agent::turn::trace::{Fact, FactTone, NodeKind, Outcome, Share, TraceTurn, Track};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, relative, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::{Drawn, StepKey};
use crate::icons::Kind;
use crate::theme::{space, text_width, Colour, Slot, Tokens, Type as _};
use crate::views::{View, Workspace};

/// How many turns' traces the pane keeps read ([`Workspace::pane_trace_turn`]).
const TRACED: usize = 2;

/// A call a page lists: a row that opens its step.
pub(super) struct CallRow {
    pub key: StepKey,
    pub kind: Kind,
    pub word: String,
    pub title: String,
    pub meta: Option<String>,
}

/// A page, read: its type, title and facts, and what it holds.
pub(super) struct PageView {
    pub kind: Kind,
    pub word: String,
    pub title: String,
    pub turn: usize,
    pub facts: Vec<Fact>,
    /// Where a turn's time went.
    pub shares: Vec<Share>,
    /// Its text whole: a request's reply, your message, the answer.
    pub text: Option<String>,
    /// The calls it lists, each opening its step: a request's that wrote
    /// nothing, a fold's.
    pub calls: Vec<CallRow>,
    /// What the list of calls is called: a request's, or a fold's.
    pub calls_title: &'static str,
}

/// What the facts block over a step says: its type and its facts.
pub(super) struct StepFacts {
    pub kind: Kind,
    pub word: String,
    pub facts: Vec<Fact>,
}

/// The rows that list the calls `calls` of `turn`.
fn call_rows<'a>(
    turn: &TraceTurn,
    calls: impl Iterator<Item = &'a agent::turn::trace::TraceNode>,
) -> Vec<CallRow> {
    calls
        .filter_map(|node| {
            let NodeKind::Tool(facts) = &node.kind else {
                return None;
            };
            let words = turn.words(node);
            Some(CallRow {
                key: StepKey::Call(facts.call_id.clone()),
                kind: Kind::of(&node.kind),
                word: words.word,
                title: words.title,
                meta: words.meta,
            })
        })
        .collect()
}

impl Workspace {
    /// The trace of turn `turn` as the pane reads it: the Trace view's when
    /// it is on and has read it, else read here once per change of the
    /// conversation (its revision, and the tick while it runs, which moves
    /// a running step's time), and kept once it has ended (a turn that ended
    /// never changes). The last [`TRACED`] turns read are kept: the turn
    /// that runs (the walk's) and the one the step shown is of (its facts')
    /// are read once each, not each in turn.
    pub(super) fn pane_trace_turn(&mut self, turn: usize) -> Option<Rc<TraceTurn>> {
        // The plane's read, once it has read the conversation as it is now.
        if self.view() == View::Trace && self.trace.is_current() {
            if let Some(read) = self.trace.turn(turn) {
                return Some(read);
            }
        }
        let (revision, tick) = (self.transcript.revision(), self.tick());
        let kept = self.pane.traced.iter().position(|kept| kept.turn == turn);
        if let Some(kept) = kept.map(|at| &self.pane.traced[at]) {
            if kept.ended || (kept.revision, kept.tick) == (revision, tick) {
                return Some(kept.read.clone());
            }
        }
        let read = Rc::new(self.conversation.trace_turn(turn)?);
        if let Some(at) = kept {
            self.pane.traced.remove(at);
        } else if self.pane.traced.len() >= TRACED {
            self.pane.traced.remove(0);
        }
        self.pane.traced.push(super::Traced {
            turn,
            ended: read.outcome != Outcome::Running,
            revision,
            tick,
            read: read.clone(),
        });
        Some(read)
    }

    /// The facts block over the step `key` of turn `turn`: its node's type
    /// and facts. Nothing for a step the trace has no node for (your own
    /// `!cmd`).
    pub(super) fn step_facts(&mut self, turn: usize, key: &StepKey) -> Option<StepFacts> {
        let step = key.step_ref()?;
        let read = self.pane_trace_turn(turn)?;
        let node = read.node_of_step(&step)?;
        let offset = self.conversation.clock().offset();
        Some(StepFacts {
            kind: Kind::of(&node.kind),
            word: read.words(node).word,
            facts: read.facts(node, offset),
        })
    }

    /// The page `key` opens, read; `None` when it is no page, or its node is
    /// no longer in its turn.
    pub(super) fn page_view(&mut self, key: &StepKey) -> Option<PageView> {
        let offset = self.conversation.clock().offset();
        match key {
            StepKey::Turn(turn) => {
                let read = self.pane_trace_turn(*turn)?;
                let caption = read.turn_caption();
                Some(PageView {
                    kind: Kind::of(&NodeKind::End(read.outcome)),
                    word: caption.word,
                    title: caption.title,
                    turn: *turn,
                    facts: read.turn_facts(offset),
                    shares: read.shares(),
                    text: None,
                    calls: Vec::new(),
                    calls_title: present::CALLS_MADE,
                })
            }
            StepKey::Node { turn, id } => {
                let read = self.pane_trace_turn(*turn)?;
                let node = read.node(*id)?;
                let words = read.words(node);
                let mut calls_title = present::CALLS_MADE;
                let (text, calls) = match &node.kind {
                    NodeKind::Request(facts) => {
                        match self.conversation.request_text(*turn, facts.n) {
                            Some(text) => (Some(text), Vec::new()),
                            None => (None, call_rows(&read, read.calls_of(facts.n))),
                        }
                    }
                    NodeKind::You => (self.conversation.message_of(*turn), Vec::new()),
                    NodeKind::Text { answer: true } => (
                        self.conversation
                            .answer_of(*turn)
                            .or_else(|| Some(node.label.clone())),
                        Vec::new(),
                    ),
                    NodeKind::Text { .. } => (Some(node.label.clone()), Vec::new()),
                    NodeKind::Fold { calls } => {
                        calls_title = present::CALLS_HELD;
                        (
                            None,
                            call_rows(&read, calls.iter().filter_map(|call| read.node(*call))),
                        )
                    }
                    NodeKind::Waiting { held } => {
                        calls_title = present::CALL_HELD;
                        (None, call_rows(&read, read.node(*held).into_iter()))
                    }
                    NodeKind::Hook | NodeKind::Context => (None, Vec::new()),
                    _ => return None,
                };
                Some(PageView {
                    kind: Kind::of(&node.kind),
                    word: words.word,
                    title: words.title,
                    turn: *turn,
                    facts: read.facts(node, offset),
                    shares: Vec::new(),
                    text: text.filter(|text| !text.trim().is_empty()),
                    calls,
                    calls_title,
                })
            }
            StepKey::Call(_) | StepKey::Block(..) => None,
        }
    }
}

/// One fact (number `at` of its block): its name in `hint` in a column
/// `name_w` wide, its value in its tone, its box never under `least` wide.
fn fact(fact: &Fact, at: usize, name_w: f32, least: f32, t: &Tokens) -> AnyElement {
    let colour = match fact.tone {
        FactTone::Plain => t.text,
        FactTone::Quiet => t.hint,
        FactTone::Warn => t.warn,
        FactTone::Err => t.err,
    };
    h_flex()
        .min_w_0()
        .gap(px(space::S))
        .items_start()
        .child(
            div()
                .id(("pane-fact-name", at))
                .test_support()
                .flex_none()
                .w(px(name_w))
                .text_color(t.hint)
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
                .child(SharedString::from(fact.value.clone())),
        )
        .into_any_element()
}

/// The facts as a caption sets them: one under the other, the names in a
/// column.
pub(in crate::views) fn fact_rows(facts: &[Fact], t: &Tokens) -> AnyElement {
    let name_w = names_width(t);
    v_flex()
        .gap(px(space::XS))
        .slot(Slot::Meta, t)
        .children(
            facts
                .iter()
                .enumerate()
                .map(|(at, one)| fact(one, at, name_w, 0., t)),
        )
        .into_any_element()
}

/// A fact's value longer than this many characters takes a row of its own
/// in the facts block (a model's name), whatever the room.
const LONG_VALUE: usize = 16;

/// The room a caption's fact name takes: the longest name, `Waited on you`
/// (a caption is as wide at every text size, and holds few facts).
fn names_width(t: &Tokens) -> f32 {
    (7.5 * Slot::Meta.size_at(t.size)).round()
}

/// A kind's tile and its type's word in the kind's colour.
pub(in crate::views) fn kind_word(kind: Kind, word: &str, t: &Tokens) -> AnyElement {
    h_flex()
        .flex_none()
        .gap(px(space::S))
        .items_center()
        .child(crate::views::trace::tile(kind, space::compact(t.size), t))
        .child(
            div()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(kind.paint(t))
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
const FACT_GAP: f32 = space::S;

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

/// The facts block over a step or a page (`pane-facts`) in a pane `width`
/// wide: the type's tile and word, then the facts, two to a row where they
/// fit whole, so the step under it keeps its room ([`FactsLayout`]).
pub(super) fn facts_block(
    kind: Kind,
    word: &str,
    facts: &[Fact],
    width: f32,
    t: &Tokens,
    window: &Window,
    cx: &App,
) -> AnyElement {
    // The pane's padding at each side and its rule at the left.
    let room = width - 2. * space::L - 1.;
    let layout = FactsLayout::of(facts, room, |text| {
        text_width(text, Slot::Meta, t, window, cx)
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
        .gap(px(space::S))
        .px(px(space::L))
        .py(px(space::M))
        .border_b_1()
        .border_color(t.line)
        .child(kind_word(kind, word, t))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_y(px(space::XS))
                .slot(Slot::Meta, t)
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
                        t,
                    ))
                })),
        )
        .into_any_element()
}

/// A lane's colour, as the Far block paints it.
fn share_colour(track: Track, t: &Tokens) -> Colour {
    match track {
        Track::You => t.muted,
        Track::Model => t.ahead,
        Track::Tools => t.tag_path,
        Track::Waiting => t.warn,
    }
}

/// Where a turn's time went: a row a lane, its name, a bar of its share and
/// its words (`36% · 2.2s`).
fn shares(shares: &[Share], t: &Tokens) -> AnyElement {
    let name_w = names_width(t);
    v_flex()
        .id("pane-shares")
        .test_support()
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::L))
        .py(px(space::M))
        .border_b_1()
        .border_color(t.line)
        .slot(Slot::Meta, t)
        .child(div().text_color(t.muted).strong().child(present::TIME_WENT))
        .children(shares.iter().map(|share| {
            let filled = f32::from(share.percent) / 100.;
            h_flex()
                .gap(px(space::S))
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(t.hint)
                        .truncate()
                        .child(share.name()),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(space::S))
                        .rounded(px(2.))
                        .bg(t.raised)
                        .child(
                            div()
                                .h_full()
                                .w(relative(filled))
                                .rounded(px(2.))
                                .bg(share_colour(share.track, t)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(t.text)
                        .child(SharedString::from(share.words())),
                )
        }))
        .into_any_element()
}

/// A page's head: its type's tile and word, its title, and at its right
/// end where it is in the walk (`7 of 27 · turn 2`), as a step's says.
fn head(page: &PageView, place: &str, t: &Tokens) -> AnyElement {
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
        .border_color(t.line)
        .slot(Slot::Ui, t)
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(t.text)
                .child(SharedString::from(page.word.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.muted)
                .child(SharedString::from(page.title.clone())),
        )
        .child(
            div()
                .id("pane-counter")
                .test_support()
                .flex_none()
                .slot(Slot::Meta, t)
                .text_color(t.hint)
                .child(SharedString::from(place.to_string())),
        )
        .into_any_element()
}

/// The calls a page lists, a row each: its tile and word, its title and
/// what qualifies it; a press opens its step.
fn calls(
    title: &'static str,
    rows: Vec<CallRow>,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let raised = t.raised;
    v_flex()
        .id("pane-calls")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(space::L))
        .py(px(space::M))
        .gap(px(space::XS))
        .child(
            div()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(t.muted)
                .child(title),
        )
        .children(rows.into_iter().enumerate().map(|(at, row)| {
            let key = row.key.clone();
            h_flex()
                .id(("pane-call", at))
                .test_support()
                .aria_label(SharedString::from(format!("{}: {}", row.word, row.title)))
                .flex_none()
                .gap(px(space::S))
                .items_center()
                .px(px(space::S))
                .py(px(space::XS))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |row| row.bg(raised))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.open_step(key.clone(), window, cx);
                }))
                .child(kind_word(row.kind, &row.word, t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .slot(Slot::Ui, t)
                        .text_color(t.text)
                        .child(SharedString::from(row.title)),
                )
                .children(row.meta.map(|meta| {
                    div()
                        .flex_none()
                        .slot(Slot::Meta, t)
                        .text_color(t.muted)
                        .child(SharedString::from(meta))
                }))
        }))
        .into_any_element()
}

/// The text a page holds as the rows the search looks in and `y` copies.
fn rows_of(text: &str) -> Vec<Row> {
    text.split('\n')
        .map(|line| Row {
            text: line.to_string(),
            tone: Tone::Text,
        })
        .collect()
}

/// The Steps tab on a page: its head, its facts, and its text (searched and
/// copied as a step's content), its calls or where its time went.
pub(super) fn tab(
    ws: &mut Workspace,
    key: &StepKey,
    t: &Tokens,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Some(page) = ws.page_view(key) else {
        // Nothing of the step shown before stays to be searched or copied.
        ws.pane.drawn = None;
        return super::empty(present::NODE_GONE, t);
    };
    // The text drawn again only when it changed: the search reads it.
    let text = page.text.clone().unwrap_or_default();
    let same = ws.pane.drawn.as_ref().is_some_and(|drawn| {
        drawn.key == *key && drawn.block == text.len() && drawn.dark == t.dark
    });
    if !same {
        ws.pane.drawn = Some(Drawn {
            key: key.clone(),
            block: text.len(),
            progress: None,
            dark: t.dark,
            lines: Rc::new(if text.is_empty() {
                Vec::new()
            } else {
                rows_of(&text)
            }),
            diff: None,
        });
    }
    let place = ws.place_of(key, Some(page.turn));
    let head = head(&page, &place, t);
    let width = ws.pane_room(window);
    let facts = facts_block(page.kind, &page.word, &page.facts, width, t, window, cx);
    let shared = (!page.shares.is_empty()).then(|| shares(&page.shares, t));
    let held = if page.text.is_some() {
        Some(super::steps::content(&mut ws.pane, t, cx))
    } else if !page.calls.is_empty() {
        Some(calls(page.calls_title, page.calls, t, cx))
    } else {
        None
    };
    let lower = super::steps::notice(&ws.pane, t);
    v_flex()
        .id("pane-page")
        .test_support()
        .flex_1()
        .min_h_0()
        .child(head)
        .child(facts)
        .children(shared)
        .children(held)
        .children(lower)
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
